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
        // inverse is lifting the shadow, recorded as this
        // delete's undo; the deck returns through the
        // server-directory sync. Local decks, and every unit
        // / index / version, go through the local face below
        // with no network at all.
        if kind == "showroom"
            && self.local.is_some()
            && !self.showroom_is_local(object_id)
        {
            let name = self
                .showroom_live
                .iter()
                .chain(self.local_showroom.iter())
                .find(|x| s(x, "id") == object_id)
                .map(|x| s(x, "title"))
                .unwrap_or_default();
            self.org_remove_local(object_id);
            if self.undo_suspend == 0 {
                self.push_undo(
                    format!("删除演示稿「{name}」"),
                    UndoAction::RemovedDecks {
                        rows: Vec::new(),
                        org_ids: vec![object_id.to_string()],
                    },
                );
            }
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
            Ok(_) => {
                self.say("已移入回收站，可随时恢复");
                // Undo (Ctrl+Z): every single-item delete that
                // lands in the local library records its trash
                // row, so the detail pages' and cards' delete
                // buttons are as undoable as the bottom bar's
                // batch. Composite operations suspend recording
                // while they run their sub-steps through here.
                let undo_label = match kind {
                    "unit" => format!("删除模块「{}」", self.unit_name(object_id)),
                    "index" => {
                        let name = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == object_id)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        format!("删除索引「{name}」")
                    }
                    "showroom" => {
                        let name = self
                            .showroom_live
                            .iter()
                            .chain(self.local_showroom.iter())
                            .find(|x| s(x, "id") == object_id)
                            .map(|x| s(x, "title"))
                            .unwrap_or_default();
                        format!("删除演示稿「{name}」")
                    }
                    "version" => "删除历史版本".to_string(),
                    _ => "移入回收站".to_string(),
                };
                self.record_trash_undo(undo_label, &[(kind, trash_id.as_str())]);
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
    /// they cannot fail and create no trash row. Returns the
    /// failures as (target, reason) plus the ids of the server
    /// decks removed locally (for the caller's undo record and
    /// result wording); successes only mark the trash stale —
    /// the caller refreshes once, scoped to the kinds that
    /// actually went away (refresh_after_trash_delete).
    pub(crate) fn trash_add_many(
        &mut self,
        targets: &[DelTarget],
    ) -> (Vec<(DelTarget, String)>, Vec<String>) {
        let mut failures = Vec::new();
        let mut removed_org: Vec<String> = Vec::new();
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
            // network: this arm cannot fail.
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
                Ok(_) => {
                    any_ok = true;
                }
                Err(e) => failures.push((t.clone(), e)),
            }
        }
        if any_ok {
            self.trash.loaded = false;
        }
        (failures, removed_org)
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
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.indexes = local.list_indexes();
                self.indexes_gen += 1;
            } else if let Ok(v) = self.call("GET", "/v1/indexes", None) {
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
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

    /// Is this loaded trash row one the server owns (merged in
    /// by trash_load and marked "org")? Local rows carry no mark
    /// and never need the network.
    pub(crate) fn trash_row_is_org(&self, trash_id: &str) -> bool {
        self.trash
            .items
            .iter()
            .find(|t| s(t, "id") == trash_id)
            .and_then(|t| t.get("org"))
            .and_then(|v| v.as_bool())
            == Some(true)
    }

    pub(crate) fn trash_restore(&mut self, trash_id: &str) {
        // Org rows live on the server: offline they cannot be
        // restored, and the answer says so plainly instead of
        // surfacing a raw transport error (user ruling
        // 2026-11-30 — the trash is a local feature; server-owned
        // rows are the declared exception).
        if self.trash_row_is_org(trash_id) && !self.org_online() {
            self.msg = "该项属于组织内容，需要连接服务器后才能恢复".into();
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/trash/{trash_id}/restore"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.msg = "已恢复".into();
                self.trash.loaded = false;
                // The restored object re-enters exactly one
                // list (delete-freeze round 2's kind precision,
                // phase-1 §3.1 point 19's event form): the row's
                // kind is known from the loaded trash items —
                // unknown kinds conservatively mark both working
                // lists.
                let kind = self
                    .trash
                    .items
                    .iter()
                    .find(|t| s(t, "id") == trash_id)
                    .map(|t| s(t, "kind"))
                    .unwrap_or_default();
                match kind.as_str() {
                    "unit" => self.changed(Change::Units),
                    "index" => self.changed(Change::Indexes),
                    "showroom" => self.changed(Change::ShowroomLive),
                    _ => {
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                    }
                }
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("恢复失败：{e}"),
        }
    }

    /// The loaded title of one trash row, for failure
    /// reports that name the rows they kept.
    pub(crate) fn trash_row_title(&self, trash_id: &str) -> String {
        self.trash
            .items
            .iter()
            .find(|t| s(t, "id") == trash_id)
            .map(|t| s(t, "title"))
            .unwrap_or_default()
    }

    /// Classify one failed purge's error text for the
    /// batch / empty-bin reports, which name reason
    /// categories instead of raw errors (trash-delete
    /// diagnosis 2026-12-03). The texts matched are the
    /// stable verdicts of the layers below: core's
    /// pin-guard wording, the server's permission body,
    /// and the humanized transport sentence. A permission
    /// refusal must never be bucketed as a connection
    /// problem — that misreport is half of what made kept
    /// rows look undeletable. Two more verdicts earn their
    /// own buckets (purge-orphan diagnosis 2026-12-03): an
    /// object that is already gone has a known cause and a
    /// known remedy, and a busy database is a transient
    /// lock wait the user can simply retry — neither
    /// belongs in the unexplained "other" pile.
    pub(crate) fn purge_fail_kind(error: &str) -> &'static str {
        if error.contains("钉为正式版") {
            "pinned"
        } else if error.contains("没有权限") {
            "permission"
        } else if error.contains("服务器不可达") {
            "connection"
        } else if error.contains("不存在") {
            "gone"
        } else if error.contains("数据库忙") {
            "busy"
        } else {
            "other"
        }
    }

    /// The category counts of a set of failed purges,
    /// rendered for the status line:
    /// "2 项被演示钉版、1 项无权限" style.
    pub(crate) fn purge_fail_summary(fails: &[(String, String)]) -> String {
        let (mut pinned, mut permission, mut connection, mut gone, mut busy, mut other) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for (_, e) in fails {
            match Self::purge_fail_kind(e) {
                "pinned" => pinned += 1,
                "permission" => permission += 1,
                "connection" => connection += 1,
                "gone" => gone += 1,
                "busy" => busy += 1,
                _ => other += 1,
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if pinned > 0 {
            parts.push(format!("{pinned} 项被演示钉版"));
        }
        if permission > 0 {
            parts.push(format!("{permission} 项无权限"));
        }
        if connection > 0 {
            parts.push(format!("{connection} 项连接失败"));
        }
        if gone > 0 {
            parts.push(format!("{gone} 项对象已不存在"));
        }
        if busy > 0 {
            parts.push(format!("{busy} 项数据库忙"));
        }
        if other > 0 {
            parts.push(format!("{other} 项其他原因"));
        }
        parts.join("、")
    }

    pub(crate) fn trash_purge(&mut self, trash_id: &str) {
        // Same org-row gate as trash_restore.
        if self.trash_row_is_org(trash_id) && !self.org_online() {
            self.msg = "该项属于组织内容，需要连接服务器后才能彻底删除".into();
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/trash/{trash_id}/purge"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.msg = "已彻底删除".into();
                self.trash.loaded = false;
                // If the preview frame shows the purged item, leave it.
                let showing = match self.trash.stack.top() {
                    TrashFrame::Preview(p) => p.trash_id == trash_id,
                    _ => false,
                };
                if showing {
                    self.trash.stack.pop();
                }
                // Phase-1 (design §3.1 point 20): a purge only
                // ever touches the bin itself — no wall refresh
                // (the purged object was already absent from
                // every list; delete-freeze round 2 deleted the
                // old refresh_all here as pure cost). The Trash
                // mark is the bin's bookkeeping; the page itself
                // also re-reads via trash.loaded above.
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("彻底删除失败：{e}"),
        }
    }
}
