//! Trash operations: moving objects into the trash, restoring
//! them and purging them for good.

use super::*;

impl App {
    /// Move an object to the trash (soft delete) — the producers:
    /// unit detail, index detail, showroom cards.
    pub(crate) fn trash_add(&mut self, kind: &str, object_id: &str) -> bool {
        // Trashing a staged import's wrapper mid-grouping fails
        // the whole group stage after half of it already landed
        // (audit N1); refuse until the import settles.
        if kind == "unit"
            && self.importing.is_some()
            && self.import_open_units.iter().any(|u| u == object_id)
        {
            self.say("正在导入成块，暂不能移入回收站");
            return false;
        }
        // A showroom item this library does not hold is a
        // server (organization) deck, and deleting one is the
        // standing exception to the copy rule (user ruling
        // 2026-12-02 15:36): no copy is materialized — the
        // deck is REMOVED LOCALLY (org_copy.rs's
        // org_remove_local: shadowed, cache bundle dropped),
        // the server original is never written, and the
        // removal cannot fail for want of a server. The
        // deck returns through the server-directory sync.
        // Local decks, and every unit
        // / index / version, go through the local face below
        // with no network at all.
        if kind == "showroom"
            && self.local.is_some()
            && !self.showroom_is_local(object_id)
        {
            // Retirement (line XK, rulings 2026-12-06
            // 23:28 + 2026-12-07 01:06): the publish-side
            // takedown that used to fire here — an own
            // published deck also deleted on the server
            // through the old /v1/trash face — is retired
            // with the organization trash funnel. Deleting
            // an own published deck now ends at the local
            // removal below: the server original stays
            // published for everyone else.
            let name = self
                .showroom_live
                .iter()
                .chain(self.local_showroom.iter())
                .find(|x| s(x, "id") == object_id)
                .map(|x| s(x, "title"))
                .unwrap_or_default();
            self.org_remove_local(object_id);
            // Line YS: the removal joins the application
            // history — a pure shadow record (no trash rows).
            self.hist_record_local(
                crate::page_history::RefOpRecord::RemovedDecks {
                    rows: Vec::new(),
                    org_ids: vec![object_id.to_string()],
                },
            );
            self.say(tr("已从本地移除，服务器原件保留"));
            self.changed(Change::ShowroomLive);
            return true;
        }
        let trash_id = object_id.to_string();
        match self.call_work(
            "POST",
            "/v1/trash",
            Some(json!({ "kind": kind, "object_id": trash_id })),
        ) {
            Ok(resp) => {
                // Line YS: record the delete with the trash
                // row the route wrote (the response IS the
                // row), so its undo drops exactly that row.
                if let Ok(rec) =
                    serde_json::from_value::<qimu_core::store::TrashRec>(resp)
                {
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::TrashBatch {
                            rows: vec![rec],
                        },
                    );
                }
                self.say("已移入回收站，可随时恢复");
                self.trash.loaded = false;
                // Phase-1 (design §3.1 point 18): the source
                // slice follows the trashed kind (this funnel
                // serves the unit / index / showroom walls);
                // Trash itself is invalidated above and marked
                // here for the slice machinery's bookkeeping.
                // (The per-kind set is delete-freeze round 2's
                // narrowing, in event form.)
                match kind {
                    "unit" => self.changed(Change::Units),
                    "index" => self.changed(Change::Indexes),
                    "showroom" => self.changed(Change::ShowroomLive),
                    _ => {
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                    }
                }
                self.changed(Change::Trash);
                true
            }
            Err(e) => {
                self.say(format!("删除失败：{e}"));
                false
            }
        }
    }

    /// The batch face of trash_add for the bottom bar's delete
    /// (user ruling 2026-11-25: every selected object, of every
    /// kind, deletes in one click; failures report per item and
    /// never block the rest). Each local target goes through
    /// the same POST /v1/trash the single-item path uses — the
    /// importing guard is trash_add's own, repeated here
    /// because trash_add folds its verdict into the message
    /// bar, while the batch needs the reason per item. Server
    /// decks never reach the route at all: their delete is a
    /// local removal (the 15:36 exception in trash_add), so
    /// they cannot fail and create no trash row. (One's OWN
    /// published decks used to delete publish-side here —
    /// the server trashed the item and the ids rode the
    /// third return list; that takedown was retired with
    /// the organization trash funnel, line XK, and the list
    /// now always comes back empty.) Returns the failures
    /// as (target, reason), the ids of the server decks
    /// removed locally, and the (now always empty) third
    /// list; successes only mark the trash stale — the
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
        // Never filled since the publish-side takedown's
        // retirement (line XK); kept as the return's third
        // list so the caller's wording code stands.
        let published_down: Vec<String> = Vec::new();
        let mut any_ok = false;
        for t in targets {
            if t.kind == "unit"
                && self.importing.is_some()
                && self.import_open_units.iter().any(|u| u == &t.id)
            {
                failures.push((
                    t.clone(),
                    "正在导入成块，暂不能移入回收站".to_string(),
                ));
                continue;
            }
            // The deletion exception, as in trash_add (user
            // ruling 2026-12-02 15:36): a server deck is
            // removed locally — shadowed, cache bundle
            // dropped. No materialization, no trash row, no
            // network: this arm cannot fail. (The publish-
            // side takedown an own published deck used to
            // take here — the server's own trash route —
            // was retired with the organization trash
            // funnel, line XK.)
            if t.kind == "showroom"
                && self.local.is_some()
                && !self.showroom_is_local(&t.id)
            {
                self.org_remove_local(&t.id);
                removed_org.push(t.id.clone());
                any_ok = true;
                continue;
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
    /// changed — never a fresh refresh_all). Units and versions
    /// share the units list (its rows carry the version strips);
    /// indexes reload their list and drop the overview graphs;
    /// showroom entries re-run refresh_org's live arm verbatim
    /// (fetch → cache staleness reconciliation → cover
    /// resolution, cache backfill when the fetch fails).
    /// P4 sync-registered: the REST re-reads below are only
    /// the no-local-library fallback arms (with a library
    /// open, the local lists answer); the GETs ride the
    /// backoff gate.
    pub(crate) fn refresh_after_trash_delete(&mut self, kinds: &[&str]) {
        if kinds.iter().any(|k| *k == "unit" || *k == "version") {
            if let Some(local) = self.local.clone() {
                self.units = local.list_units();
            } else if let Ok(v) = self.call("GET", "/v1/units", None) {
                self.units = v
                    .get("units")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
            }
            self.units_gen += 1;
            self.prune_wall_selection();
        }
        if kinds.iter().any(|k| *k == "index") {
            if let Some(local) = self.local.clone() {
                self.indexes = local.list_indexes();
                self.indexes_gen += 1;
            } else if let Ok(v) = self.call("GET", "/v1/indexes", None) {
                self.indexes = v
                    .get("indexes")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
                self.indexes_gen += 1;
            }
        }
        if kinds.iter().any(|k| *k == "showroom") {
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
                self.reconcile_cache_staleness();
                self.index_covers.retain(|_, c| !c.vid.is_empty());
                self.resolve_showroom_covers();
            } else {
                self.backfill_showroom_from_cache();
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
    pub(crate) fn trash_canon_restore(&mut self, row: &CanonTrashRow) {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{}/restore", row.version_id),
            None,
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
                self.changed(Change::Units);
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("{}：{e}", tr("恢复失败")),
        }
    }

    /// Purge one canonical trashed version for good: the
    /// standing module-version purge route, the same one
    /// the #31 face's PurgeVersion arm rides. A purge only
    /// ever touches the bin itself — the version was
    /// already absent from every wall — so no wall refresh
    /// rides along (the delete-freeze caliber).
    pub(crate) fn trash_canon_purge(&mut self, row: &CanonTrashRow) {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{}/purge", row.version_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已彻底删除").into();
                self.trash.loaded = false;
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("{}：{e}", tr("彻底删除失败")),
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
    ) {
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
                self.changed(Change::Units);
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("{}：{e}", tr("恢复失败")),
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
    ) {
        match self.call_work(
            "POST",
            &format!("/v1/modules/{}/purge", row.module_id),
            None,
        ) {
            Ok(_) => {
                self.msg = tr("已彻底删除").into();
                self.trash.loaded = false;
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("{}：{e}", tr("彻底删除失败")),
        }
    }
}
