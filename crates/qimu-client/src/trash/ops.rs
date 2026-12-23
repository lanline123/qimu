//! Trash operations: moving objects into the trash, restoring
//! them and purging them for good.

use super::*;

impl App {
    /// The batch delete funnel for the bottom bar / Delete
    /// key / card menus (the single-item trash_add channel
    /// retired into this one, S7)
    /// (user ruling 2026-11-25: every selected object, of every
    /// kind, deletes in one click; failures report per item and
    /// never block the rest — the one exception stands in
    /// deckbar_delete_selection, which refuses a batch naming
    /// organization decks whole, before anything reaches this
    /// funnel; user ruling 2026-12-20). Each local target goes through
    /// the same POST /v1/trash the single-item path uses — the
    /// importing guard rides here, reporting its reason
    /// per item. Server decks never reach the trash route:
    /// their delete is the takedown door or a local list
    /// removal (2026-12-15 fifth item, below), creating no
    /// trash row. Returns the failures as (target,
    /// reason), the ids of the server decks removed
    /// locally, and the ids taken down for the whole
    /// organization; successes only mark the trash stale — the
    /// caller refreshes once, scoped to the kinds that
    /// actually went away (refresh_after_trash_delete).
    pub(crate) fn trash_add_many(
        &mut self,
        targets: &[DelTarget],
    ) -> (Vec<(DelTarget, String)>, Vec<String>, Vec<String>) {
        let mut failures = Vec::new();
        let mut removed_org: Vec<String> = Vec::new();
        // Line YS: the trash rows this batch writes, collected
        // from the route responses for the history record.
        let mut trash_rows: Vec<qimu_core::store::TrashRec> = Vec::new();
        // Decks taken down for the whole organization
        // (2026-12-15): the corresponding-or-higher admin
        // / group owner path, and the submitter only for
        // a not-yet-approved / private row.
        let mut published_down: Vec<String> = Vec::new();
        let mut any_ok = false;
        // Shortcuts removed by this batch, for the undo
        // record (show, release, folder, seats).
        let mut removed_shortcuts: Vec<(
            String,
            String,
            String,
            Option<usize>,
            Option<usize>,
        )> = Vec::new();
        for t in targets {
            // A shortcut deletes by KIND, never by the `@`
            // in its id: a history row carries the same
            // composite shape (kind "release", handled by
            // the history face) and must never land here.
            // The shortcut never reaches the showroom trash
            // route, which would resolve it to its owner.
            if t.kind == "shortcut" {
                let folder = self.library_folder_of(&t.id);
                let uni_seat = self.uni_seats.iter().position(|x| x == &t.id);
                let all_seat =
                    self.all_wall_seats.iter().position(|x| x == &t.id);
                let result = self.local.as_ref().ok_or_else(|| tr("本地库未打开").to_owned())
                    .and_then(|local| local.store.lock().unwrap().remove_release_shortcut(&t.id));
                match result {
                    Ok(()) => {
                        if let Some((show, release)) = t.id.split_once('@') {
                            removed_shortcuts.push((
                                show.to_string(),
                                release.to_string(),
                                folder,
                                uni_seat,
                                all_seat,
                            ));
                        }
                        self.set_library_item_folder(&t.id, "");
                        let seats: Vec<String> = self
                            .uni_seats
                            .iter()
                            .filter(|x| *x != &t.id)
                            .cloned()
                            .collect();
                        self.set_uni_seats(seats);
                        let seats: Vec<String> = self
                            .all_wall_seats
                            .iter()
                            .filter(|x| *x != &t.id)
                            .cloned()
                            .collect();
                        self.set_all_wall_seats(seats);
                        any_ok = true;
                    }
                    Err(e) => failures.push((t.clone(), e)),
                }
                continue;
            }
            // A server deck (user ruling 2026-12-15,
            // fifth item): first ask the server's
            // takedown door — it admits an admin of the
            // corresponding level or above and the group
            // owner (the submitter only before approval /
            // at private scope; an approved publication
            // belongs to the admin level, so the
            // publisher's own delete lands in the local
            // removal below), and then the deck is
            // down for the whole organization. A refusal
            // （没有权限） is the ordinary member's verdict:
            // the delete becomes a local list removal
            // (shadow; a cached copy stands). Any other
            // failure (offline, server error) is reported
            // as a failure rather than silently pretending
            // either semantics happened — except when no
            // server session stands at all, where the
            // local removal is the only lawful landing.
            if t.kind == "showroom"
                && self.local.is_some()
                && !self.showroom_is_local(&t.id)
            {
                {
                    let item = self
                        .showroom_live
                        .iter()
                        .find(|it| s(it, "id") == t.id)
                        .cloned()
                        .or_else(|| {
                            self.group_spaces
                                .iter()
                                .filter_map(|space| {
                                    space["items"].as_array()
                                })
                                .flatten()
                                .find(|it| s(it, "item_id") == t.id)
                                .cloned()
                        })
                        .or_else(|| {
                            self.canon_group_rows
                                .iter()
                                .find(|it| s(it, "id") == t.id)
                                .cloned()
                        });
                    let can_take_down = item.as_ref().is_some_and(|it| self.can_takedown_showroom_item(it));
                    if !can_take_down {
                        self.org_remove_local(&t.id);
                        removed_org.push(t.id.clone());
                        any_ok = true;
                        continue;
                    }
                    if self.user.is_none() || !self.org_online() {
                        failures.push((t.clone(), "下架需要连接组织服务器".into()));
                        continue;
                    }
                    match self.call(
                        "POST",
                        &format!("/v1/showroom/{}/takedown", t.id),
                        Some(json!({})),
                    ) {
                        Ok(_) => {
                            self.org_drop_from_lists(&t.id);
                            published_down.push(t.id.clone());
                            any_ok = true;
                            continue;
                        }
                        Err(e) => {
                            failures.push((t.clone(), e));
                            continue;
                        }
                    }
                }
            }
            match self.call_work(
                "POST",
                "/v1/trash",
                Some(json!({ "kind": t.kind, "object_id": t.id })),
            ) {
                Ok(resp) => {
                    any_ok = true;
                    if let Ok(rec) =
                        serde_json::from_value::<qimu_core::store::TrashRec>(resp)
                    {
                        trash_rows.push(rec);
                    }
                }
                Err(e) => failures.push((t.clone(), e)),
            }
        }
        if any_ok {
            self.trash.loaded = false;
        }
        // Line YS: one history record for the whole batch —
        // the local trash rows plus, when server decks were
        // removed locally in the same gesture, their shadow
        // ids (one entry, one Ctrl+Z, however the batch was
        // mixed — the retired system's own discipline).
        if !removed_shortcuts.is_empty() {
            self.hist_record_local(
                crate::page_history::RefOpRecord::ShortcutRemoved {
                    entries: removed_shortcuts,
                },
            );
        }
        if !trash_rows.is_empty() || !removed_org.is_empty() {
            if removed_org.is_empty() {
                self.hist_record_local(
                    crate::page_history::RefOpRecord::TrashBatch { rows: trash_rows },
                );
            } else {
                self.hist_record_local(
                    crate::page_history::RefOpRecord::RemovedDecks {
                        rows: trash_rows,
                        org_ids: removed_org.clone(),
                    },
                );
            }
        }
        (failures, removed_org, published_down)
    }

    /// Post-delete refresh for the bottom-bar batch, scoped to
    /// the kinds that were deleted (the delete-freeze line's
    /// rule: a delete re-reads only the slices it can have
    /// changed — never a fresh refresh_all). Module/version
    /// and index deletes prune the wall selection against
    /// the canonical module list and re-run the cover meta
    /// pass (the canonical walls themselves re-read per
    /// frame; retire batch 2 removed the legacy list
    /// re-reads and their REST fallback arms); showroom
    /// entries re-run refresh_org's live arm verbatim
    /// (fetch → cache staleness reconciliation → cover
    /// resolution, cache backfill when the fetch fails).
    pub(crate) fn refresh_after_trash_delete(&mut self, kinds: &[&str]) {
        if kinds
            .iter()
            .any(|k| *k == "unit" || *k == "version" || *k == "index" || *k == "module")
        {
            self.prune_wall_selection();
        }
        if kinds.iter().any(|k| *k == "showroom" || *k == "shortcut") {
            // The local list re-reads first and always: a
            // pure local read, and the #12 / #10 walls
            // render from it — the live fetch below only
            // covers the organization feed (2026-12-13).
            self.reread_local_showroom();
            // Offline, the refresh is the cache backfill below:
            // deleting a local deck must not touch the network
            // at all (user ruling 2026-11-30).
            let live = if self.org_online() {
                self.call("GET", "/v1/showroom?state=live", None).ok()
            } else {
                None
            };
            if let Some(v) = live {
                self.showroom_live = self.org_unshadowed(
                    v.get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
            }
        }
    }
    /// Restore one canonical trashed version from the bin
    /// page: the standing module-version route — the same
    /// one the #31 face's RestoreVersion arm rides. The
    /// outcome carries the renumber verdict (rulings
    /// 2026-12-05 23:47-23:48: the original number if it is
    /// still free, else the standing generation rule
    /// produces a new one) and the user is told when a
    /// renumber happened — the wording mirrors that arm's.
    pub(crate) fn trash_canon_restore(&mut self, row: &CanonTrashRow, restore_locks:bool) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{}/restore", row.version_id),
            Some(json!({"restore_locks":restore_locks})),
        ) {
            Ok(resp) => {
                let renumbered = resp
                    .get("renumbered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if renumbered {
                    let original = resp
                        .get("original_number")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let new_number = resp
                        .get("version")
                        .map(|v| s(v, "number"))
                        .unwrap_or_default();
                    self.msg = format!(
                        "{} v{original} {} v{new_number}",
                        tr("已恢复；原版本号"),
                        tr("已被占用，自动改号为")
                    );
                } else {
                    self.msg = tr("已从回收站恢复").to_string();
                }
                self.trash.loaded = false;
                // The version is active stock again: the
                // module walls re-read, and the bin marks
                // itself (its page reloads on the marks when
                // it is up, and on entry otherwise).
                self.changed(Change::Trash);
                true
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("恢复失败"));
                false
            }
        }
    }

    /// Purge one canonical trashed version for good: the
    /// standing module-version purge route, the same one
    /// the #31 face's PurgeVersion arm rides. A purge only
    /// ever touches the bin itself — the version was
    /// already absent from every wall — so no wall refresh
    /// rides along (the delete-freeze caliber).
    pub(crate) fn trash_canon_purge(&mut self, row: &CanonTrashRow) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{}/purge", row.version_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已彻底删除").into();
                self.trash.loaded = false;
                self.changed(Change::Trash);
                true
            }
            Err(e) => { self.msg = format!("{}：{e}", tr("彻底删除失败")); false },
        }
    }

    /// Restore one whole trashed module from the bin page
    /// (line XT-6, gap G5): the XT-1 module restore route.
    /// The route brings back exactly the versions that went
    /// into the bin with the module (its delete batch) and
    /// reports each one's renumber verdict (rulings
    /// 2026-12-05 23:47-23:48, the version caliber applied
    /// per version); the user is told the count when any
    /// version had to take a new number.
    pub(crate) fn trash_canon_module_restore(
        &mut self,
        row: &CanonTrashModuleRow,
    ) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/modules/{}/restore", row.module_id),
            None,
        ) {
            Ok(resp) => {
                let renumbered = resp
                    .get("versions")
                    .and_then(Value::as_array)
                    .map(|vs| {
                        vs.iter()
                            .filter(|v| {
                                v.get("renumbered")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                self.msg = if renumbered > 0 {
                    format!(
                        "{}；{} {}",
                        tr("已从回收站恢复"),
                        renumbered,
                        tr("个版本因原号被占用已自动改号")
                    )
                } else {
                    tr("已从回收站恢复").to_string()
                };
                self.trash.loaded = false;
                // The module is live stock again: the walls
                // re-read, and the bin marks itself.
                self.changed(Change::Trash);
                true
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("恢复失败"));
                false
            }
        }
    }

    /// Purge one whole trashed module for good (line XT-6,
    /// gap G5): the XT-1 module purge route — the core
    /// refuses while the module still holds an active
    /// version, so a purged module takes exactly its bin
    /// contents with it. As with a version purge, only the
    /// bin itself changes.
    pub(crate) fn trash_canon_module_purge(
        &mut self,
        row: &CanonTrashModuleRow,
    ) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/modules/{}/purge", row.module_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已彻底删除").into();
                self.trash.loaded = false;
                self.changed(Change::Trash);
                true
            }
            Err(e) => { self.msg = format!("{}：{e}", tr("彻底删除失败")); false },
        }
    }

    /// Restore one deleted index from the bin page
    /// (ruling 2026-12-21): the trashed-index restore
    /// route — the index returns to the index list with
    /// its entries, history and pins, the soft delete's
    /// whole point. The module restore's posture: the
    /// bin marks itself stale and the walls re-read.
    pub(crate) fn trash_canon_index_restore(
        &mut self,
        row: &CanonTrashIndexRow,
    ) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{}/restore", row.index_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已从回收站恢复").to_string();
                self.trash.loaded = false;
                self.changed(Change::Trash);
                true
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("恢复失败"));
                false
            }
        }
    }

    /// Purge one deleted index for good (ruling
    /// 2026-12-21): the trashed-index purge route — the
    /// only irreversible index deletion left, and it
    /// lives here in the bin. As with a module purge,
    /// only the bin itself changes.
    pub(crate) fn trash_canon_index_purge(
        &mut self,
        row: &CanonTrashIndexRow,
    ) -> bool {
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{}/purge", row.index_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已彻底删除").into();
                self.trash.loaded = false;
                self.changed(Change::Trash);
                true
            }
            Err(e) => { self.msg = format!("{}：{e}", tr("彻底删除失败")); false },
        }
    }
}
