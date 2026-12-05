//! Session undo/redo: the stacks, their recording faces and
//! the `do_undo` / `do_redo` state machines (Ctrl+Z / Ctrl+Y).

use super::*;

impl App {
    // ---------------- undo (Ctrl+Z) ----------------

    /// Record one completed operation on the undo stack.
    /// Recording is local-library-only (see UndoAction): with
    /// no local library open — or undo turned off in settings
    /// (limit 0) — nothing is ever pushed, so Ctrl+Z stays
    /// inert rather than half-working. Pushing past the limit
    /// drops the OLDEST entries: the stack is a sliding window
    /// of the most recent operations, in order.
    pub(crate) fn push_undo(&mut self, label: String, action: UndoAction) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        // A new operation forks the timeline: the redo stack's
        // captured futures no longer describe reachable states.
        self.redo_stack.clear();
        self.undo_stack.push(UndoEntry { label, action });
        let limit = self.undo_limit as usize;
        while self.undo_stack.len() > limit {
            self.undo_stack.remove(0);
        }
    }

    /// Record the redo entry an undo just captured (see
    /// RedoAction). Internal counterpart of `push_undo` with
    /// the opposite stack discipline: it never touches the
    /// undo stack, and it is gated on the same conditions (a
    /// local library, undo not switched off), so a redo entry
    /// can never outlive the world it was captured from.
    pub(crate) fn push_redo(&mut self, entry: RedoEntry) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        self.redo_stack.push(entry);
        let limit = self.undo_limit as usize;
        while self.redo_stack.len() > limit {
            self.redo_stack.remove(0);
        }
    }

    /// Record the counter-entry a redo just captured back onto
    /// the undo stack. Like `push_redo`, an internal push: it
    /// must NOT clear the redo stack (the entries below the
    /// one being redone stay reachable), which is exactly what
    /// distinguishes it from `push_undo`.
    pub(crate) fn push_undo_counter(&mut self, label: String, action: UndoAction) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        self.undo_stack.push(UndoEntry { label, action });
        let limit = self.undo_limit as usize;
        while self.undo_stack.len() > limit {
            self.undo_stack.remove(0);
        }
    }

    /// After a successful trash operation, gather the LOCAL
    /// trash rows it created for the given (kind, object_id)
    /// pairs and record them as one undo entry. Pairs whose
    /// rows live on the server (organization showroom items)
    /// are simply absent locally and drop out — the entry then
    /// covers exactly the part of the batch this library owns.
    /// Suspended while a composite operation (ungroup, cut) is
    /// running its own sub-steps through the trash funnel.
    pub(crate) fn record_trash_undo(&mut self, label: String, pairs: &[(&str, &str)]) {
        if self.undo_suspend > 0 {
            return;
        }
        let Some(local) = self.local.clone() else {
            return;
        };
        let rows: Vec<TrashRec> = pairs
            .iter()
            .filter_map(|(kind, id)| local.undo_trash_find(kind, id))
            .collect();
        if rows.is_empty() {
            return;
        }
        self.push_undo(label, UndoAction::TrashBatch { rows });
    }

    /// The soft-delete inverse for created objects (combine /
    /// paste / ungroup leftovers): send them to the trash
    /// through the same route every delete uses. Goes through
    /// call_work directly (never the recording trash_add
    /// funnel), so an undo never records itself.
    pub(crate) fn undo_trash_created(&mut self, kind: &str, ids: &[String]) -> Result<(), String> {
        let mut failed: Vec<String> = Vec::new();
        for id in ids {
            if self
                .call_work(
                    "POST",
                    "/v1/trash",
                    Some(json!({ "kind": kind, "object_id": id })),
                )
                .is_err()
            {
                failed.push(id.clone());
            }
        }
        if failed.is_empty() {
            self.trash.loaded = false;
            Ok(())
        } else {
            Err(format!("{} 项未能移入回收站", failed.len()))
        }
    }

    // ---------------- async P3: replay chains ----------------
    //
    // The do_undo / do_redo arms whose inverse runs through
    // call_work no longer block: each builds the arm's calls
    // as ONE WorkChain (strict order on the worker — a replay
    // is a sequence, never a fan-out), parks its continuation
    // in `undo_ctx`, and the landing (`on_undo_chain_landed`)
    // runs the arm's post-chain code. The pre-captures several
    // arms take BEFORE their call (redo snapshots, folder
    // rows, guard images) are taken at submission, from the
    // same state at the same point in the flow; the local
    // follow-ups (trash-row captures, restores, reloads) run
    // at the landing in the synchronous arm's order. Arms a
    // guard refuses at submission finish synchronously
    // through the same finish helpers, so the entry is
    // consumed and spoken for identically either way.

    /// One POST /v1/trash step per id, in order, each
    /// attempted even when an earlier one failed — the
    /// `undo_trash_created` loop's exact shape.
    fn chain_trash_steps(kind: &str, ids: &[String]) -> Vec<ChainStep> {
        ids.iter()
            .map(|id| ChainStep {
                method: "POST".to_string(),
                path: "/v1/trash".to_string(),
                body: Some(json!({ "kind": kind, "object_id": id })),
                cont: true,
            })
            .collect()
    }

    /// One language write per snap, all attempted — the
    /// `apply_version_lang_snaps` loop's exact shape.
    fn chain_lang_steps(entries: &[VersionLangSnap], to: bool) -> Vec<ChainStep> {
        entries
            .iter()
            .map(|e| ChainStep {
                method: "POST".to_string(),
                path: format!("/v1/versions/{}/language", e.version_id),
                body: Some(json!({ "lang": if to { &e.to_lang } else { &e.from_lang } })),
                cont: true,
            })
            .collect()
    }

    /// One folder POST per entry, stopping at the first
    /// failure — the `set_index_folders` loop's exact shape.
    fn chain_index_folder_steps(entries: &[(String, String)]) -> Vec<ChainStep> {
        entries
            .iter()
            .map(|(id, folder_id)| ChainStep {
                method: "POST".to_string(),
                path: format!("/v1/indexes/{id}/folder"),
                body: Some(if folder_id.is_empty() {
                    json!({ "folder_id": Value::Null })
                } else {
                    json!({ "folder_id": folder_id })
                }),
                cont: false,
            })
            .collect()
    }

    /// The restore body `swap_page_bindings` builds for one
    /// row, verbatim (the whole row rides: kind, language
    /// attribution and module order included; a cross-unit
    /// row additionally carries its to_page_id, the field
    /// both dispatchers route cross adds on).
    fn chain_binding_body(&self, unit_id: &str, row: &Value) -> Value {
        let mut body = json!({
            "from_version_id": s(row, "from_version_id"),
            "from_slot": i(row, "from_slot"),
            "to_version_id": s(row, "to_version_id"),
            "to_slot": i(row, "to_slot"),
            "kind": s(row, "kind"),
            "lang": s(row, "lang"),
            "sort": i(row, "sort"),
        });
        if is_cross_binding(&self.units, unit_id, row) {
            body["to_page_id"] = json!(s(row, "to_page_id"));
        }
        body
    }

    /// The binding swap as a chain (async P3): the arm's own
    /// capture GET first (its failure reads as an empty list
    /// and the swap still runs — the arm's
    /// `unwrap_or_default`), then the swap's before GET (its
    /// failure aborts), one delete POST per id, one restore
    /// POST per row, and — only when rows are restored — the
    /// after GET the minted ids are read from. Every leg
    /// after the capture stops the chain at its first
    /// failure, as `swap_page_bindings`' `?`s did.
    fn chain_bindings_steps(
        &self,
        unit_id: &str,
        delete_ids: &[String],
        restore: &[Value],
    ) -> Vec<ChainStep> {
        let get = |cont: bool| ChainStep {
            method: "GET".to_string(),
            path: format!("/v1/units/{unit_id}/page-bindings"),
            body: None,
            cont,
        };
        let mut steps = vec![get(true), get(false)];
        for id in delete_ids {
            steps.push(ChainStep {
                method: "POST".to_string(),
                path: format!("/v1/units/{unit_id}/page-bindings/{id}/delete"),
                body: None,
                cont: false,
            });
        }
        for row in restore {
            steps.push(ChainStep {
                method: "POST".to_string(),
                path: format!("/v1/units/{unit_id}/page-bindings"),
                body: Some(self.chain_binding_body(unit_id, row)),
                cont: false,
            });
        }
        if !restore.is_empty() {
            steps.push(get(false));
        }
        steps
    }

    /// Submit one undo replay chain (async P3). A refusal at
    /// the submission point lands through the undo's own
    /// finish with the refusal's wording — the entry is
    /// consumed either way, exactly as a synchronous refusal
    /// consumed it.
    fn undo_submit(&mut self, steps: Vec<ChainStep>, ctx: UndoChainCtx) {
        match self.remote_submit_chain(
            RemoteKind::UndoChain,
            "undo-chain",
            CallReq::WorkChain { steps },
        ) {
            SubmitResult::Flight(token) => {
                self.undo_ctx.insert(token, ctx);
            }
            SubmitResult::Refused(e) | SubmitResult::Gated(e) => {
                let label = ctx.label.clone();
                self.undo_finish(label, Err(e.into_string()));
            }
        }
    }

    /// Submit one redo replay chain (async P3): the mirror
    /// of `undo_submit`.
    fn redo_submit(&mut self, steps: Vec<ChainStep>, ctx: UndoChainCtx) {
        match self.remote_submit_chain(
            RemoteKind::UndoChain,
            "undo-chain",
            CallReq::WorkChain { steps },
        ) {
            SubmitResult::Flight(token) => {
                self.undo_ctx.insert(token, ctx);
            }
            SubmitResult::Refused(e) | SubmitResult::Gated(e) => {
                let label = ctx.label.clone();
                self.redo_finish(label, Err(e.into_string()));
            }
        }
    }

    /// do_undo's shared finish, verbatim: a successful undo
    /// pushes its redo capture, marks the touched slices
    /// changed, and names itself; a failure names why.
    fn undo_finish(
        &mut self,
        label: String,
        result: Result<(Vec<Change>, Option<RedoEntry>), String>,
    ) {
        match result {
            Ok((changes, redo)) => {
                if let Some(redo) = redo {
                    self.push_redo(redo);
                }
                for c in changes {
                    self.changed(c);
                }
                self.say(format!("已撤回：{label}"));
            }
            Err(e) => self.say(format!("无法撤回「{label}」：{e}")),
        }
    }

    /// do_redo's shared finish, verbatim (the counter-entry
    /// rides `push_undo_counter`, never `push_undo`, so the
    /// redo entries below the redone one stay reachable).
    fn redo_finish(
        &mut self,
        label: String,
        result: Result<(Vec<Change>, Option<UndoAction>), String>,
    ) {
        match result {
            Ok((changes, counter)) => {
                if let Some(counter) = counter {
                    self.push_undo_counter(label.clone(), counter);
                }
                for c in changes {
                    self.changed(c);
                }
                self.say(format!("已重做：{label}"));
            }
            Err(e) => self.say(format!("无法重做「{label}」：{e}")),
        }
    }

    /// The binding rows of one page-bindings payload —
    /// `fetch_page_bindings`' extraction, shared by the
    /// replay landing's three reads (capture / before /
    /// after).
    fn chain_bindings_of(payload: &Value) -> Vec<Value> {
        payload
            .get("bindings")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// The binding swap's landing arithmetic (async P3):
    /// given the chain's step outcomes and the rows the swap
    /// restored, produce the arm's own current-row capture
    /// (step one's payload, a failed read counting as empty)
    /// and the swap's minted ids (the tuple match
    /// `swap_page_bindings` runs against its after list,
    /// skipping ids that already existed before the swap).
    /// Any failed swap leg is the arm's failure.
    fn bindings_landing(
        &self,
        steps: &[Result<Value, String>],
        restore: &[Value],
    ) -> Result<(Vec<Value>, Vec<String>), String> {
        let current = match steps.first() {
            Some(Ok(payload)) => Self::chain_bindings_of(payload),
            _ => Vec::new(),
        };
        for st in steps.iter().skip(1) {
            if let Err(e) = st {
                return Err(e.clone());
            }
        }
        let before = match steps.get(1) {
            Some(Ok(payload)) => Self::chain_bindings_of(payload),
            _ => Vec::new(),
        };
        let before_ids: Vec<String> = before.iter().map(|b| s(b, "id")).collect();
        let minted = if restore.is_empty() {
            Vec::new()
        } else {
            let after = match steps.last() {
                Some(Ok(payload)) => Self::chain_bindings_of(payload),
                _ => Vec::new(),
            };
            let mut minted = Vec::new();
            for row in restore {
                if let Some(found) = after.iter().find(|b| {
                    !before_ids.contains(&s(b, "id"))
                        && s(b, "from_version_id") == s(row, "from_version_id")
                        && i(b, "from_slot") == i(row, "from_slot")
                        && s(b, "to_version_id") == s(row, "to_version_id")
                        && i(b, "to_slot") == i(row, "to_slot")
                        && s(b, "kind") == s(row, "kind")
                }) {
                    minted.push(s(found, "id"));
                }
            }
            minted
        };
        Ok((current, minted))
    }

    /// Whether a replay arm belongs to do_redo (its finish
    /// is the redo finish).
    fn undo_arm_is_redo(arm: &UndoChainArm) -> bool {
        matches!(
            arm,
            UndoChainArm::UngroupRedo { .. }
                | UndoChainArm::ReorderRedo { .. }
                | UndoChainArm::LangRedo { .. }
                | UndoChainArm::FolderRedo { .. }
                | UndoChainArm::IndexFiledRedo { .. }
                | UndoChainArm::BindingsRedo { .. }
                | UndoChainArm::MovedRedo { .. }
                | UndoChainArm::RemoveRedo { .. }
        )
    }

    /// One replay chain's landing (async P3): the step
    /// outcomes are judged by the replayed arm's own rule —
    /// the same rule the synchronous arm applied to its call
    /// results — and the arm's post-chain code (local
    /// captures and restores, reloads, change marks) runs
    /// here, in the synchronous arm's order, through the
    /// shared finishes.
    pub(crate) fn on_undo_chain_landed(
        &mut self,
        outcome: Result<Value, CallFail>,
        ctx: Option<UndoChainCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        let label = ctx.label.clone();
        let report = match outcome {
            Ok(v) => v,
            // A WorkChain execution reports per step; a
            // whole-chain Err has no per-step shape — it is
            // spoken as the arm's own failure.
            Err(e) => {
                let err = e.into_string();
                if Self::undo_arm_is_redo(&ctx.arm) {
                    self.redo_finish(label, Err(err));
                } else {
                    self.undo_finish(label, Err(err));
                }
                return;
            }
        };
        let steps: Vec<Result<Value, String>> = report
            .get("steps")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|st| match st.get("err") {
                        Some(e) => Err(e.as_str().unwrap_or_default().to_string()),
                        None => Ok(st.get("ok").cloned().unwrap_or(Value::Null)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let first_err = |range: &[Result<Value, String>]| -> Option<String> {
            range.iter().find_map(|r| r.as_ref().err().cloned())
        };
        match ctx.arm {
            UndoChainArm::TrashOnly { follow } => {
                let failed = steps.iter().filter(|r| r.is_err()).count();
                if failed > 0 {
                    self.undo_finish(label, Err(format!("{} 项未能移入回收站", failed)));
                    return;
                }
                // `undo_trash_created`'s success side effect.
                self.trash.loaded = false;
                let result = match follow {
                    TrashFollow::CreatedUnits { ids } => {
                        let redo = self.local.as_ref().and_then(|local| {
                            let rows: Vec<TrashRec> = ids
                                .iter()
                                .filter_map(|id| local.undo_trash_find("unit", id))
                                .collect();
                            (rows.len() == ids.len()).then(|| RedoEntry {
                                label: label.clone(),
                                action: RedoAction::CreatedUnits { rows },
                            })
                        });
                        Ok((vec![Change::Units, Change::Trash], redo))
                    }
                    TrashFollow::CreatedIndex { id } => {
                        let redo = self.local.as_ref().and_then(|local| {
                            local.undo_trash_find("index", &id).map(|row| RedoEntry {
                                label: label.clone(),
                                action: RedoAction::CreatedIndex { rows: vec![row] },
                            })
                        });
                        Ok((vec![Change::Indexes, Change::Trash], redo))
                    }
                    TrashFollow::UngroupUndo { created, original } => match &self.local {
                        Some(local) => match local
                            .undo_trash_restore(std::slice::from_ref(&original))
                        {
                            Ok(()) => {
                                let rows: Vec<TrashRec> = created
                                    .iter()
                                    .filter_map(|id| local.undo_trash_find("unit", id))
                                    .collect();
                                let redo = (rows.len() == created.len()).then(|| {
                                    RedoEntry {
                                        label: label.clone(),
                                        action: RedoAction::Ungroup {
                                            created_rows: rows,
                                            original_id: original.object_id.clone(),
                                        },
                                    }
                                });
                                Ok((vec![Change::Units, Change::Trash], redo))
                            }
                            Err(e) => Err(e),
                        },
                        None => Err("本地库不可用".into()),
                    },
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::UngroupRedo {
                created_rows,
                original_id,
            } => {
                let failed = steps.iter().filter(|r| r.is_err()).count();
                if failed > 0 {
                    self.redo_finish(label, Err(format!("{} 项未能移入回收站", failed)));
                    return;
                }
                self.trash.loaded = false;
                let result = match &self.local {
                    Some(local) => {
                        // Counter-capture: the original's
                        // fresh trash row, minted by the
                        // re-trash the chain just ran.
                        let counter = local.undo_trash_find("unit", &original_id).map(|row| {
                            UndoAction::Ungroup {
                                created: created_rows
                                    .iter()
                                    .map(|r| r.object_id.clone())
                                    .collect(),
                                original: row,
                            }
                        });
                        match local.undo_trash_restore(&created_rows) {
                            Ok(()) => Ok((vec![Change::Units, Change::Trash], counter)),
                            Err(e) => Err(e),
                        }
                    }
                    None => Err("本地库不可用".into()),
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::ReorderUndo { unit_id, redo } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], redo))
                    }
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::ReorderRedo { unit_id, counter } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], counter))
                    }
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::LangUndo { entries, redo } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        // `apply_version_lang_snaps`' tail:
                        // the open unit reloads when its own
                        // block is among the snaps.
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => Some(st.unit_id.clone()),
                            _ => None,
                        };
                        if let Some(uid) = &open_unit {
                            if entries.iter().any(|e| &e.unit_id == uid) {
                                self.reload_unit_detail(uid);
                            }
                        }
                        Ok((vec![Change::Units], redo))
                    }
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::LangRedo { entries, counter } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => Some(st.unit_id.clone()),
                            _ => None,
                        };
                        if let Some(uid) = &open_unit {
                            if entries.iter().any(|e| &e.unit_id == uid) {
                                self.reload_unit_detail(uid);
                            }
                        }
                        Ok((vec![Change::Units], counter))
                    }
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::FolderUndo { redo } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], redo))
                    }
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::FolderRedo { counter } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], counter))
                    }
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::IndexFiledUndo { redo } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => Ok((vec![Change::Indexes], redo)),
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::IndexFiledRedo { counter } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => Ok((vec![Change::Indexes], counter)),
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::BindingsUndo {
                unit_id,
                added_ids,
                removed,
            } => {
                let result = match self.bindings_landing(&steps, &removed) {
                    Ok((current, minted)) => {
                        let added: Vec<Value> = current
                            .iter()
                            .filter(|b| added_ids.contains(&s(b, "id")))
                            .cloned()
                            .collect();
                        self.reload_unit_detail_if_open(&unit_id);
                        let redo = if added.len() == added_ids.len()
                            && minted.len() == removed.len()
                        {
                            Some(RedoEntry {
                                label: label.clone(),
                                action: RedoAction::PageBindings {
                                    unit_id: unit_id.clone(),
                                    added,
                                    removed_ids: minted,
                                },
                            })
                        } else {
                            None
                        };
                        Ok((vec![Change::Units], redo))
                    }
                    Err(e) => Err(e),
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::BindingsRedo {
                unit_id,
                added,
                removed_ids,
            } => {
                let result = match self.bindings_landing(&steps, &added) {
                    Ok((current, minted)) => {
                        let removed_now: Vec<Value> = current
                            .iter()
                            .filter(|b| removed_ids.contains(&s(b, "id")))
                            .cloned()
                            .collect();
                        self.reload_unit_detail_if_open(&unit_id);
                        let counter = if removed_now.len() == removed_ids.len()
                            && minted.len() == added.len()
                        {
                            Some(UndoAction::PageBindings {
                                unit_id: unit_id.clone(),
                                removed: removed_now,
                                added_ids: minted,
                            })
                        } else {
                            None
                        };
                        Ok((vec![Change::Units], counter))
                    }
                    Err(e) => Err(e),
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::MovedUndo {
                redo,
                src_unit_id,
                leg_units,
                created_units,
                stop_steps,
            } => {
                let stop = &steps[..stop_steps.min(steps.len())];
                let result = if let Some(e) = first_err(stop) {
                    Err(e)
                } else {
                    let failed = steps[stop.len()..]
                        .iter()
                        .filter(|r| r.is_err())
                        .count();
                    if failed > 0 {
                        Err(format!("{} 项未能移入回收站", failed))
                    } else {
                        if !created_units.is_empty() {
                            self.trash.loaded = false;
                        }
                        self.reload_unit_detail_if_open(&src_unit_id);
                        for uid in &leg_units {
                            if *uid != src_unit_id {
                                self.reload_unit_detail_if_open(uid);
                            }
                        }
                        Ok((
                            if created_units.is_empty() {
                                vec![Change::Units]
                            } else {
                                vec![Change::Units, Change::Trash]
                            },
                            Some(redo),
                        ))
                    }
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::MovedRedo {
                counter,
                src_unit_id,
                leg_units,
                restored_units,
            } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        self.reload_unit_detail_if_open(&src_unit_id);
                        for uid in &leg_units {
                            if *uid != src_unit_id {
                                self.reload_unit_detail_if_open(uid);
                            }
                        }
                        Ok((
                            if restored_units.is_empty() {
                                vec![Change::Units]
                            } else {
                                vec![Change::Units, Change::Trash]
                            },
                            Some(counter),
                        ))
                    }
                };
                self.redo_finish(label, result);
            }
            UndoChainArm::RemoveUndo { redo, unit_id } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        self.reload_unit_detail_if_open(&unit_id);
                        Ok((vec![Change::Units], Some(redo)))
                    }
                };
                self.undo_finish(label, result);
            }
            UndoChainArm::RemoveRedo { counter, unit_id } => {
                let result = match first_err(&steps) {
                    Some(e) => Err(e),
                    None => {
                        self.reload_unit_detail_if_open(&unit_id);
                        Ok((vec![Change::Units], Some(counter)))
                    }
                };
                self.redo_finish(label, result);
            }
        }
    }

    /// Ctrl+Z: run the newest entry's inverse. The entry is
    /// consumed either way — a guard refusal reports why and
    /// does NOT leave the entry on top (it could never succeed
    /// later, and leaving it would wall off every older entry
    /// behind it). Refresh rides the phase-1 change events,
    /// scoped to the slices the inverse touched; the folder
    /// arms reuse the folder operations' own re-reads.
    ///
    /// Each arm ALSO captures the operation's post-image from
    /// the current state before the inverse runs and returns
    /// it as a redo entry; only a successful undo pushes it
    /// (a refused undo changed nothing, so there is nothing to
    /// redo). A capture that comes back empty (the state it
    /// needed is already gone) skips the redo entry rather
    /// than blocking the undo. (Async P3: the call_work arms
    /// submit a replay chain and return at once — their
    /// captures are taken at submission and their results
    /// land through `undo_finish`, this same finish; the
    /// local arms run and finish here.)
    pub(crate) fn do_undo(&mut self) {
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };
        let label = entry.label.clone();
        let result: Result<(Vec<Change>, Option<RedoEntry>), String> = match entry.action {
            UndoAction::MoveUnits { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the whole library's CURRENT
                    // positions are the move's post-image. The
                    // redo's guard image is this entry's
                    // pre-image — the state the undo leaves
                    // behind (multi-open §4.5).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MoveUnits {
                            positions: local.undo_snapshot_unit_positions(),
                            post: positions.clone(),
                        },
                    };
                    local
                        .undo_restore_unit_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Units], Some(redo)))
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MoveIndexes { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the whole library's CURRENT
                    // seats are the reseat's post-image. The
                    // redo's guard image is this entry's
                    // pre-image — the state the undo leaves
                    // behind (multi-open §4.5).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MoveIndexes {
                            positions: local.undo_snapshot_index_positions(),
                            post: positions.clone(),
                        },
                    };
                    local
                        .undo_restore_index_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Indexes], Some(redo)))
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergePage {
                target_id,
                source,
                pre,
                post,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself names
                    // the merge's post-image (the pre/post rows
                    // and the source snapshot are exactly what
                    // re-applying needs), so no fresh grab is
                    // taken — the redo re-applies the recorded
                    // merge under redo_merge's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergePage {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            pre: pre.clone(),
                            post: post.clone(),
                            rebinds: rebinds.clone(),
                        },
                    };
                    match local.undo_merge(&source, &pre, &post, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergeNewDraft {
                target_id,
                source,
                created,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself names
                    // the merge's whole product (the created
                    // draft row and the source snapshot are
                    // exactly what re-applying needs), so no
                    // fresh grab is taken — the redo re-applies
                    // the recorded merge under
                    // redo_merge_new_draft's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergeNewDraft {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                            rebinds: rebinds.clone(),
                        },
                    };
                    match local.undo_merge_new_draft(&source, &created, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergeIntoTarget {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself
                    // names the merge's whole product (the
                    // moved version rows, the renditions
                    // the merge created and the
                    // source snapshot are exactly what
                    // re-applying needs), so no fresh grab
                    // is taken — the redo re-applies the
                    // recorded merge under
                    // redo_merge_into_target's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergeIntoTarget {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        },
                    };
                    match local.undo_merge_into_target(&source, &created, &created_renditions, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::SimpleBind {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
                published_version_id,
                anchor_version_id,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself
                    // names the combo's whole product (the
                    // merge's images plus the formalize's
                    // two ids), so no fresh grab is taken —
                    // the redo re-applies the recorded
                    // chain under the core's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::SimpleBind {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                            published_version_id: published_version_id.clone(),
                            anchor_version_id: anchor_version_id.clone(),
                        },
                    };
                    match local.undo_simple_bind(
                        &source,
                        &created,
                        &created_renditions,
                        &rebinds,
                        &published_version_id,
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::SplitOutLine { record } => match &self.local {
                Some(local) => {
                    // Redo capture: the record itself names
                    // the split's whole product (the new
                    // module, the moved rows' before / after
                    // images and every re-pointed reference),
                    // so no fresh grab is taken — the redo
                    // re-applies the recorded split under
                    // redo_split_out_language_line's own
                    // guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::SplitOutLine {
                            record: record.clone(),
                        },
                    };
                    match local.undo_split_out_language_line(&record) {
                        Ok(()) => {
                            let open_source = match self.content.stack.top() {
                                ContentFrame::Unit(st) => {
                                    st.unit_id == record.source_unit_id
                                }
                                _ => false,
                            };
                            if open_source {
                                self.reload_unit_detail(&record.source_unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergedVersion {
                unit_id,
                src,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself names
                    // the merge's whole product (both endpoint
                    // images and the source's full capture are
                    // exactly what re-applying needs), so no
                    // fresh grab is taken — the redo re-applies
                    // the recorded merge under
                    // redo_merge_version's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergedVersion {
                            unit_id: unit_id.clone(),
                            src: src.clone(),
                            src_tags: src_tags.clone(),
                            src_bindings: src_bindings.clone(),
                            dst_pre: dst_pre.clone(),
                            dst_post: dst_post.clone(),
                        },
                    };
                    match local.undo_merge_version(
                        &src,
                        &src_tags,
                        &src_bindings,
                        &dst_pre,
                        &dst_post,
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == unit_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::InsertedVersionAt {
                unit_id,
                rendition_id,
                new_version_id,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself is the
                    // whole payload (both line images) — the
                    // redo re-applies the recorded insert
                    // under redo_insert_version_at's own
                    // guards, no fresh grab needed.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::InsertedVersionAt {
                            unit_id: unit_id.clone(),
                            rendition_id: rendition_id.clone(),
                            new_version_id: new_version_id.clone(),
                            pre: pre.clone(),
                            post: post.clone(),
                        },
                    };
                    match local.undo_insert_version_at(&new_version_id, &pre, &post) {
                        Ok(()) => {
                            let open_unit = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == *unit_id,
                                _ => false,
                            };
                            if open_unit {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::PageMerged { loser_id, winner_id } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself names the
                    // merge's two ends; re-applying needs
                    // nothing else (the store re-runs its
                    // guards on the redo).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::PageMerged {
                            loser_id: loser_id.clone(),
                            winner_id: winner_id.clone(),
                        },
                    };
                    match local.page_merge_undo(&loser_id) {
                        Ok(()) => {
                            // Cached thumbs of versions whose
                            // slots pointed at the loser were
                            // rendered from the winner while the
                            // alias stood; drop them so the
                            // restored page paints its own face.
                            self.thumbs.clear();
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::TrashBatch { rows } => match &self.local {
                Some(local) => {
                    // Redo capture: the rows themselves are the
                    // redo's template (kind / object / title are
                    // all it re-applies).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::TrashBatch { rows: rows.clone() },
                    };
                    match local.undo_trash_restore(&rows) {
                        Ok(()) => {
                            self.trash.loaded = false;
                            let mut changes = vec![Change::Trash];
                            if rows.iter().any(|r| r.kind == "unit" || r.kind == "version") {
                                changes.push(Change::Units);
                            }
                            if rows.iter().any(|r| r.kind == "index") {
                                changes.push(Change::Indexes);
                            }
                            if rows.iter().any(|r| r.kind == "showroom") {
                                changes.push(Change::ShowroomLive);
                            }
                            Ok((changes, Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::RemovedDecks { rows, org_ids } => {
                // Redo capture: the rows are the redo's trash
                // template and the ids its shadow list — the
                // removal re-applies from exactly these.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::RemovedDecks {
                        rows: rows.clone(),
                        org_ids: org_ids.clone(),
                    },
                };
                let has_rows = !rows.is_empty();
                let restored = if !has_rows {
                    Ok(())
                } else {
                    match &self.local {
                        Some(local) => local.undo_trash_restore(&rows),
                        None => Err("本地库不可用".into()),
                    }
                };
                match restored {
                    Ok(()) => {
                        if has_rows {
                            self.trash.loaded = false;
                        }
                        // Lifting a shadow is client-settings
                        // state, not library state: it needs
                        // nothing but the shadow set itself.
                        for id in &org_ids {
                            self.org_shadow_remove(id);
                        }
                        let mut changes = vec![Change::ShowroomLive];
                        if has_rows {
                            changes.push(Change::Trash);
                        }
                        Ok((changes, Some(redo)))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::CreatedUnits { ids } => {
                // Async P3: the trash POSTs ride one chain;
                // the redo capture (the fresh trash rows, at
                // the landing) rides the continuation. See
                // `on_undo_chain_landed`'s TrashOnly arm.
                let steps = Self::chain_trash_steps("unit", &ids);
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::TrashOnly {
                            follow: TrashFollow::CreatedUnits { ids },
                        },
                    },
                );
            }
            UndoAction::CreatedIndex { id } => {
                // Async P3: as CreatedUnits, one chain step.
                let steps = Self::chain_trash_steps("index", std::slice::from_ref(&id));
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::TrashOnly {
                            follow: TrashFollow::CreatedIndex { id },
                        },
                    },
                );
            }
            UndoAction::InboxFolderFiled { entries } => {
                // Redo capture: every share's CURRENT assignment
                // is the filing the redo re-applies. The restore
                // itself runs through the filing's own channel
                // setter, so undo and the original drop can
                // never disagree about where an assignment
                // lives.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::InboxFolderFiled {
                        entries: entries
                            .iter()
                            .map(|(id, _)| (id.clone(), self.inbox_folder_of(id)))
                            .collect(),
                    },
                };
                for (id, old) in &entries {
                    self.set_inbox_item_folder(id, old);
                }
                Ok((vec![Change::Inbox], Some(redo)))
            }
            UndoAction::DeckOrderMoved { seats } => {
                // Redo capture: the CURRENT seat list is the
                // arrangement the redo re-applies. The restore
                // runs through the drop's own setter, so undo
                // and the drop can never disagree about where
                // the order lives. No Change slice rides
                // along: no data list moved — the wall
                // re-derives its order from the settings on
                // the next frame (the seat list is part of
                // the merged wall's cache fingerprint).
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::DeckOrderMoved {
                        seats: self.all_wall_seats.clone(),
                    },
                };
                self.set_all_wall_seats(seats);
                Ok((vec![], Some(redo)))
            }
            UndoAction::UniOrderMoved { seats } => {
                // The DeckOrderMoved arm one wall over:
                // redo capture is the CURRENT uni seat
                // list, the restore runs through the 全部
                // wall's own setter (set_uni_seats), and no
                // Change slice rides along (the seat list
                // is part of the 全部 merge's cache
                // fingerprint).
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::UniOrderMoved {
                        seats: self.uni_seats.clone(),
                    },
                };
                self.set_uni_seats(seats);
                Ok((vec![], Some(redo)))
            }
            UndoAction::Ungroup { created, original } => {
                // Async P3: the split blocks' trash POSTs
                // ride one chain; the original's local
                // restore and the redo capture run at the
                // landing, in this arm's order.
                let steps = Self::chain_trash_steps("unit", &created);
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::TrashOnly {
                            follow: TrashFollow::UngroupUndo { created, original },
                        },
                    },
                );
            }
            UndoAction::ReorderDraft {
                version_id,
                unit_id,
                old_page_ids,
            } => {
                // Redo capture: the draft's CURRENT page
                // sequence is the post-drag order the redo must
                // restore (the core grab parses it the same way
                // the reorder itself validates). Taken at
                // submission — before the chain's reorder runs,
                // exactly where the synchronous arm took it.
                let redo = self.local.as_ref().and_then(|local| {
                    local
                        .redo_snapshot_version_page_ids(&version_id)
                        .map(|new_page_ids| RedoEntry {
                            label: label.clone(),
                            action: RedoAction::ReorderDraft {
                                version_id: version_id.clone(),
                                unit_id: unit_id.clone(),
                                new_page_ids,
                            },
                        })
                });
                // Async P3: the one reorder POST rides a chain.
                return self.undo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/versions/{version_id}/reorder-pages"),
                        body: Some(json!({ "page_ids": old_page_ids })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::ReorderUndo { unit_id, redo },
                    },
                );
            }
            UndoAction::VersionLang { entries } => {
                // The relabel is its own inverse: the redo
                // re-applies the same snaps' `to_lang`.
                let redo = Some(RedoEntry {
                    label: label.clone(),
                    action: RedoAction::VersionLang {
                        entries: entries.clone(),
                    },
                });
                // Async P3: one language write per snap, all
                // attempted on the chain; the landing judges
                // by the first failure, as
                // `apply_version_lang_snaps` did.
                let steps = Self::chain_lang_steps(&entries, false);
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::LangUndo { entries, redo },
                    },
                );
            }
            UndoAction::FolderCreated { id } => {
                // Redo capture: the folder's full row, taken
                // before the delete below removes it — the redo
                // re-inserts the row verbatim. (Async P3: taken
                // at submission, the same point in the flow.)
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|folder| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderCreated { folder },
                    })
                });
                let has_contents = self
                    .local
                    .as_ref()
                    .map(|l| l.undo_folder_has_contents(&id))
                    .unwrap_or(true);
                if has_contents {
                    Err("文件夹里已有内容，不能撤回新建；可直接删除该文件夹".into())
                } else {
                    // Async P3: the delete POST rides a chain.
                    return self.undo_submit(
                        vec![ChainStep {
                            method: "POST".to_string(),
                            path: format!("/v1/folders/{id}/delete"),
                            body: Some(json!({ "mode": "lift" })),
                            cont: false,
                        }],
                        UndoChainCtx {
                            label: label.clone(),
                            arm: UndoChainArm::FolderUndo { redo },
                        },
                    );
                }
            }
            UndoAction::FolderRenamed { id, old_name } => {
                // Redo capture: the folder's CURRENT name is
                // the post-rename name the redo writes back.
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderRenamed {
                            id: id.clone(),
                            new_name: row.name,
                        },
                    })
                });
                // Async P3: the rename POST rides a chain.
                return self.undo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/folders/{id}/rename"),
                        body: Some(json!({ "name": old_name })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::FolderUndo { redo },
                    },
                );
            }
            UndoAction::FolderNote { id, old_note } => {
                // Redo capture: the folder's CURRENT note is
                // the post-edit note the redo writes back.
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderNote {
                            id: id.clone(),
                            new_note: row.note,
                        },
                    })
                });
                // Async P3: the note POST rides a chain.
                return self.undo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/folders/{id}/note"),
                        body: Some(json!({ "note": old_note })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::FolderUndo { redo },
                    },
                );
            }
            UndoAction::FolderMoved { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the scope's CURRENT tree
                    // positions are the move's post-image. The
                    // positions don't name their scope, so it is
                    // read off any moved folder's row first. The
                    // redo's guard image is this entry's
                    // pre-image, as on MoveUnits (multi-open
                    // §4.5).
                    let redo = positions.first().and_then(|first| {
                        local.redo_snapshot_folder_row(&first.id).map(|row| {
                            RedoEntry {
                                label: label.clone(),
                                action: RedoAction::FolderMoved {
                                    positions: local
                                        .undo_snapshot_folder_positions(&row.scope),
                                    post: positions.clone(),
                                },
                            }
                        })
                    });
                    match local.undo_restore_folder_positions_checked(&positions, &post) {
                        Ok(()) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], redo))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::DeckFolderFiled { library, entries } => {
                // Redo capture: every deck's CURRENT assignment
                // is the filing the redo re-applies. The restore
                // itself runs through the filing's own channel
                // setters, so undo and the original drop can
                // never disagree about where an assignment
                // lives.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::DeckFolderFiled {
                        library,
                        entries: entries
                            .iter()
                            .map(|(id, _)| {
                                let cur = if library {
                                    self.library_folder_of(id)
                                } else {
                                    self.plaza_folder_of(id)
                                };
                                (id.clone(), cur)
                            })
                            .collect(),
                    },
                };
                for (id, old) in &entries {
                    if library {
                        self.set_library_item_folder(id, old);
                    } else {
                        self.set_plaza_item_folder(id, old);
                    }
                }
                Ok((
                    vec![if library {
                        Change::Library
                    } else {
                        Change::ShowroomLive
                    }],
                    Some(redo),
                ))
            }
            UndoAction::IndexFolderFiled { entries } => {
                // Redo capture: every index's CURRENT folder
                // is the filing the redo re-applies. The
                // restore itself replays through the filing's
                // own route (set_index_folders), so undo and
                // the original filing can never disagree
                // about the channel; a route failure stops
                // the replay and fails the undo, as on the
                // other call_work arms.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::IndexFolderFiled {
                        entries: entries
                            .iter()
                            .map(|(id, _)| (id.clone(), self.index_folder_of(id)))
                            .collect(),
                    },
                };
                // Async P3: the filing POSTs ride one chain,
                // in entry order, stopping at the first
                // failure — `set_index_folders`' own shape.
                let steps = Self::chain_index_folder_steps(&entries);
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::IndexFiledUndo {
                            redo: Some(redo),
                        },
                    },
                );
            }
            UndoAction::FolderDeleted { snap } => match &self.local {
                Some(local) => {
                    // Redo capture: the delete's own pre-image
                    // IS the redo's payload — re-running the
                    // delete needs only its root and mode, and
                    // core re-derives the rest from the tree it
                    // finds at redo time.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderDeleted { snap: snap.clone() },
                    };
                    match local.undo_restore_folder_delete(&snap) {
                        Ok(()) => {
                            // The delete drain's own refresh, mirrored:
                            // folder tree + homed lists (+ trash
                            // staleness in trash mode).
                            let mode = if snap.trash_mode { "trash" } else { "lift" };
                            self.refresh_after_folder_delete(mode);
                            Ok((vec![Change::Folders], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::PageBindings {
                unit_id,
                removed,
                added_ids,
            } => {
                // Async P3: the arm's capture read and the
                // whole swap ride one chain (see
                // `chain_bindings_steps`); the landing
                // recomputes the added-row capture and the
                // swap's minted ids from the step payloads
                // and builds the redo under the same
                // all-or-nothing rule the synchronous arm
                // applied (a partial capture skips the redo
                // entry rather than letting it restore a
                // subset and misreport it).
                let steps = self.chain_bindings_steps(&unit_id, &added_ids, &removed);
                return self.undo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::BindingsUndo {
                            unit_id,
                            added_ids,
                            removed,
                        },
                    },
                );
            }
            UndoAction::MovedVersionPages {
                src_version_id,
                src_unit_id,
                src_before_ids,
                moved,
                legs,
            } => {
                // Guard images: every destination must still
                // hold the list the move left it (its leg's
                // after-image), and the source its own
                // post-move list (before minus the moved
                // pages) — unless a leg targets the source
                // version itself (an in-place move), whose
                // post state the leg's own image covers.
                // Checked wherever the local library can read
                // them, the RemoveVersionPages discipline.
                let moved_ids: Vec<String> = moved.iter().map(|r| r.page_id.clone()).collect();
                let src_post_ids: Vec<String> = src_before_ids
                    .iter()
                    .filter(|id| !moved_ids.contains(id))
                    .cloned()
                    .collect();
                let in_place = legs.iter().any(|l| l.dst_version_id == src_version_id);
                let cur = |vid: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.redo_snapshot_version_page_ids(vid))
                };
                let guards_ok = legs.iter().all(|l| {
                    cur(&l.dst_version_id)
                        .map(|c| c == l.dst_after_ids)
                        .unwrap_or(true)
                }) && (in_place
                    || cur(&src_version_id)
                        .map(|c| c == src_post_ids)
                        .unwrap_or(true));
                if !guards_ok {
                    Err("相关版本的页面已变化，无法恢复移动的页面".into())
                } else {
                    // The whole-list in-place leg inverts by
                    // reorder alone: its pages are the
                    // version's entire list, and the removal
                    // step may never empty a version (stage-1
                    // contract). Every other shape inverts
                    // leg by leg: take the moved pages back
                    // out of each destination, then re-insert
                    // them into the source at their recorded
                    // slots, ascending — once every page below
                    // a slot is back, the slot is again the
                    // page's own position. A created-unit leg
                    // is the one exception to the removal
                    // step: its destination holds exactly the
                    // leg's pages, which the removal channel
                    // may never take (it may not empty a
                    // version, and it refuses the formal
                    // 1.0.0 the block was born as), so the
                    // leg inverts by retiring the whole block
                    // into the recycle bin once the pages are
                    // home — the CreatedUnits discipline for
                    // a block a gesture brought into being.
                    // Stop at the first failure: a scrambled
                    // partial restore would be worse than a
                    // short one, and the page entities
                    // persist in the store either way.
                    // Registrations never mix an in-place leg
                    // with cross-version legs.
                    let full_in_place = legs.len() == 1
                        && legs[0].dst_version_id == src_version_id
                        && legs[0].page_ids.len() == legs[0].dst_after_ids.len();
                    // Async P3: the phases above ride ONE
                    // chain in their standing order — the
                    // strict steps (the in-place reorder, or
                    // the removals then the insertions, each
                    // stopping the chain at its first failure)
                    // and then the created blocks' trash
                    // steps (each attempted; a failure count
                    // is the landing's verdict, the
                    // `undo_trash_created` aggregate). The
                    // landing runs the reloads and builds
                    // this arm's result.
                    let mut steps: Vec<ChainStep> = Vec::new();
                    let mut created_units: Vec<String> = Vec::new();
                    if full_in_place {
                        steps.push(ChainStep {
                            method: "POST".to_string(),
                            path: format!("/v1/versions/{src_version_id}/reorder-pages"),
                            body: Some(json!({ "page_ids": src_before_ids })),
                            cont: false,
                        });
                    } else {
                        for leg in &legs {
                            if leg.dst_created_unit {
                                created_units.push(leg.dst_unit_id.clone());
                                continue;
                            }
                            steps.push(ChainStep {
                                method: "POST".to_string(),
                                path: format!(
                                    "/v1/versions/{}/remove-pages",
                                    leg.dst_version_id
                                ),
                                body: Some(json!({ "page_ids": leg.page_ids })),
                                cont: false,
                            });
                        }
                        for snap in &moved {
                            steps.push(ChainStep {
                                method: "POST".to_string(),
                                path: format!(
                                    "/v1/versions/{src_version_id}/insert-pages"
                                ),
                                body: Some(json!({
                                    "at": snap.slot,
                                    "data_base64": snap.frag_b64.clone(),
                                })),
                                cont: false,
                            });
                        }
                    }
                    let stop_steps = steps.len();
                    for uid in &created_units {
                        steps.push(ChainStep {
                            method: "POST".to_string(),
                            path: "/v1/trash".to_string(),
                            body: Some(json!({ "kind": "unit", "object_id": uid })),
                            cont: true,
                        });
                    }
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MovedVersionPages {
                            src_version_id: src_version_id.clone(),
                            src_unit_id: src_unit_id.clone(),
                            src_before_ids: src_before_ids.clone(),
                            moved: moved.clone(),
                            legs: legs.clone(),
                        },
                    };
                    let leg_units: Vec<String> =
                        legs.iter().map(|l| l.dst_unit_id.clone()).collect();
                    return self.undo_submit(
                        steps,
                        UndoChainCtx {
                            label: label.clone(),
                            arm: UndoChainArm::MovedUndo {
                                redo,
                                src_unit_id,
                                leg_units,
                                created_units,
                                stop_steps,
                            },
                        },
                    );
                }
            }

            UndoAction::RemoveVersionPages {
                version_id,
                unit_id,
                before_ids,
                removed,
            } => {
                // Guard image: the version's page list as the
                // delete left it (the pre-delete list minus the
                // removed slots). When the local library holds
                // the version and its list has since moved on,
                // the recorded slots no longer address the
                // recorded pages — refuse rather than insert
                // into the wrong sequence (the MergePage guard
                // discipline). A version this library does not
                // hold skips the guard, like the reorder arm's
                // redo capture. The redo entry is the same
                // snapshot: the pair is its own inverse.
                let post_ids: Vec<String> = before_ids
                    .iter()
                    .enumerate()
                    .filter(|(idx, _)| !removed.iter().any(|r| r.slot == *idx))
                    .map(|(_, id)| id.clone())
                    .collect();
                let guard_ok = self
                    .local
                    .as_ref()
                    .and_then(|local| local.redo_snapshot_version_page_ids(&version_id))
                    .map(|cur| cur == post_ids)
                    .unwrap_or(true);
                if !guard_ok {
                    Err("该版本的页面已变化，无法恢复删除的页面".into())
                } else {
                    // Insert in ascending slot order: once
                    // every page below a slot is back, that
                    // slot is again the page's own position
                    // (the survivors never moved). Stop at the
                    // first failure — a scrambled partial
                    // restore would be worse than a short one,
                    // and the removed pages' entities persist
                    // in the store either way.
                    // Async P3: the insertions ride one chain
                    // in that order; the landing reloads and
                    // builds this arm's result. The redo entry
                    // is the same snapshot: the pair is its
                    // own inverse.
                    let steps: Vec<ChainStep> = removed
                        .iter()
                        .map(|snap| ChainStep {
                            method: "POST".to_string(),
                            path: format!("/v1/versions/{version_id}/insert-pages"),
                            body: Some(json!({
                                "at": snap.slot,
                                "data_base64": snap.frag_b64.clone(),
                            })),
                            cont: false,
                        })
                        .collect();
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::RemoveVersionPages {
                            version_id: version_id.clone(),
                            unit_id: unit_id.clone(),
                            before_ids: before_ids.clone(),
                            removed: removed.clone(),
                        },
                    };
                    return self.undo_submit(
                        steps,
                        UndoChainCtx {
                            label: label.clone(),
                            arm: UndoChainArm::RemoveUndo { redo, unit_id },
                        },
                    );
                }
            }
        };
        self.undo_finish(label, result);
    }

    /// Ctrl+Y / Ctrl+Shift+Z: re-apply the newest redo entry.
    /// The mirror of `do_undo` in every discipline: the entry
    /// is consumed either way (a guard refusal reports why and
    /// does not wall off the entries below it), refresh rides
    /// the same phase-1 change events the matching undo arm
    /// used, and each arm first captures the CURRENT state as
    /// the counter-entry the undo stack gets back — pushed
    /// through `push_undo_counter`, never `push_undo`, so
    /// redoing does not clear the redo entries still below.
    /// Where a counter-capture comes back empty the redo still
    /// runs; only its walk-back is skipped.
    pub(crate) fn do_redo(&mut self) {
        let Some(entry) = self.redo_stack.pop() else {
            return;
        };
        let label = entry.label.clone();
        let result: Result<(Vec<Change>, Option<UndoAction>), String> = match entry.action {
            RedoAction::MoveUnits { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the library's CURRENT
                    // positions — the state this redo replaces,
                    // which is what an undo of the redo restores.
                    // The counter-entry's guard image is this
                    // redo's own restore target: the state the
                    // redo leaves behind (multi-open §4.5).
                    let counter = UndoAction::MoveUnits {
                        positions: local.undo_snapshot_unit_positions(),
                        post: positions.clone(),
                    };
                    local
                        .undo_restore_unit_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Units], Some(counter)))
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MoveIndexes { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the library's CURRENT
                    // seats — the state this redo replaces,
                    // which is what an undo of the redo restores.
                    // The counter-entry's guard image is this
                    // redo's own restore target: the state the
                    // redo leaves behind (multi-open §4.5).
                    let counter = UndoAction::MoveIndexes {
                        positions: local.undo_snapshot_index_positions(),
                        post: positions.clone(),
                    };
                    local
                        .undo_restore_index_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Indexes], Some(counter)))
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergePage {
                target_id,
                source,
                pre,
                post,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected source's
                    // snapshot and the target's current (pre)
                    // row, grabbed before the redo dissolves
                    // and rewrites — exactly the undo entry's
                    // payload, re-read so it names the state the
                    // redo actually found.
                    let counter = local.undo_snapshot_unit(&source.unit.id).and_then(|src| {
                        local
                            .undo_snapshot_version(&pre.id)
                            .map(|pre_now| UndoAction::MergePage {
                                target_id: target_id.clone(),
                                source: src,
                                pre: pre_now,
                                post: post.clone(),
                                rebinds: rebinds.clone(),
                            })
                    });
                    match local.redo_merge(&source, &pre, &post, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergeNewDraft {
                target_id,
                source,
                created,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected source's
                    // snapshot, re-read so it names the state
                    // the redo actually found, and the entry's
                    // own `created` image — the redo re-inserts
                    // exactly those rows, so the entry's image IS
                    // the state the redo produces (the MergePage
                    // redo's discipline).
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::MergeNewDraft {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                            rebinds: rebinds.clone(),
                        }
                    });
                    match local.redo_merge_new_draft(&source, &created, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergeIntoTarget {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected
                    // source's snapshot, re-read so it names
                    // the state the redo actually found, and
                    // the entry's own `created` /
                    // `created_renditions` images — the redo
                    // re-creates exactly those renditions
                    // and returns exactly those rows to
                    // their after-images, so
                    // the entry's images ARE the state the
                    // redo produces (the MergeNewDraft
                    // redo's discipline).
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::MergeIntoTarget {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        }
                    });
                    match local.redo_merge_into_target(&source, &created, &created_renditions, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::SimpleBind {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
                published_version_id,
                anchor_version_id,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected
                    // source's snapshot, re-read (the
                    // MergeIntoTarget redo's discipline);
                    // the rest of the record re-applies
                    // verbatim.
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::SimpleBind {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                            published_version_id: published_version_id.clone(),
                            anchor_version_id: anchor_version_id.clone(),
                        }
                    });
                    match local.redo_simple_bind(
                        &source,
                        &created,
                        &created_renditions,
                        &rebinds,
                        &published_version_id,
                        &anchor_version_id,
                        "",
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::SplitOutLine { record } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded split — the redo
                    // re-applies it only while every recorded
                    // before image still matches, so the
                    // record is exactly the state the undo
                    // must reverse (the MergedVersion redo's
                    // discipline).
                    let counter = UndoAction::SplitOutLine {
                        record: record.clone(),
                    };
                    match local.redo_split_out_language_line(&record) {
                        Ok(()) => {
                            let open_source = match self.content.stack.top() {
                                ContentFrame::Unit(st) => {
                                    st.unit_id == record.source_unit_id
                                }
                                _ => false,
                            };
                            if open_source {
                                self.reload_unit_detail(&record.source_unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergedVersion {
                unit_id,
                src,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded merge (both endpoint
                    // images plus the source's capture) — the
                    // redo dissolves the source only while it
                    // still equals the capture, so the recorded
                    // images are exactly the state the undo
                    // must restore (the MergeNewDraft redo's
                    // discipline).
                    let counter = UndoAction::MergedVersion {
                        unit_id: unit_id.clone(),
                        src: src.clone(),
                        src_tags: src_tags.clone(),
                        src_bindings: src_bindings.clone(),
                        dst_pre: dst_pre.clone(),
                        dst_post: dst_post.clone(),
                    };
                    match local.redo_merge_version(
                        &src,
                        &src_tags,
                        &src_bindings,
                        &dst_pre,
                        &dst_post,
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == unit_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::InsertedVersionAt {
                unit_id,
                rendition_id,
                new_version_id,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded insert (both images).
                    let counter = UndoAction::InsertedVersionAt {
                        unit_id: unit_id.clone(),
                        rendition_id: rendition_id.clone(),
                        new_version_id: new_version_id.clone(),
                        pre: pre.clone(),
                        post: post.clone(),
                    };
                    match local.redo_insert_version_at(&new_version_id, &pre, &post) {
                        Ok(()) => {
                            let open_unit = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == *unit_id,
                                _ => false,
                            };
                            if open_unit {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::PageMerged { loser_id, winner_id } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same alias rollback.
                    let counter = UndoAction::PageMerged {
                        loser_id: loser_id.clone(),
                        winner_id: winner_id.clone(),
                    };
                    match local.page_merge_redo(&winner_id, &loser_id) {
                        Ok(()) => {
                            self.thumbs.clear();
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::TrashBatch { rows } => match &self.local {
                Some(local) => match local.redo_trash_apply(&rows) {
                    Ok(fresh) => {
                        self.trash.loaded = false;
                        let mut changes = vec![Change::Trash];
                        if rows.iter().any(|r| r.kind == "unit" || r.kind == "version") {
                            changes.push(Change::Units);
                        }
                        if rows.iter().any(|r| r.kind == "index") {
                            changes.push(Change::Indexes);
                        }
                        if rows.iter().any(|r| r.kind == "showroom") {
                            changes.push(Change::ShowroomLive);
                        }
                        // Counter-entry: the fresh rows core
                        // just minted are the ones an undo of
                        // this redo must drop.
                        Ok((changes, Some(UndoAction::TrashBatch { rows: fresh })))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::RemovedDecks { rows, org_ids } => {
                // Re-apply the removal: re-trash the rows
                // (core re-mints them; the fresh rows are the
                // counter-entry's restore image) and re-shadow
                // the decks, cache bundles included — the same
                // org_remove_local the delete itself ran.
                let trashed = if rows.is_empty() {
                    Ok(Vec::new())
                } else {
                    match &self.local {
                        Some(local) => local.redo_trash_apply(&rows),
                        None => Err("本地库不可用".into()),
                    }
                };
                match trashed {
                    Ok(fresh) => {
                        if !fresh.is_empty() {
                            self.trash.loaded = false;
                        }
                        for id in &org_ids {
                            self.org_remove_local(id);
                        }
                        let mut changes = vec![Change::ShowroomLive];
                        if !fresh.is_empty() {
                            changes.push(Change::Trash);
                        }
                        let counter = UndoAction::RemovedDecks {
                            rows: fresh,
                            org_ids: org_ids.clone(),
                        };
                        Ok((changes, Some(counter)))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::CreatedUnits { rows } => match &self.local {
                Some(local) => match local.undo_trash_restore(&rows) {
                    Ok(()) => {
                        self.trash.loaded = false;
                        let counter = UndoAction::CreatedUnits {
                            ids: rows.iter().map(|r| r.object_id.clone()).collect(),
                        };
                        Ok((vec![Change::Units, Change::Trash], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::CreatedIndex { rows } => match &self.local {
                Some(local) => match local.undo_trash_restore(&rows) {
                    Ok(()) => {
                        self.trash.loaded = false;
                        let counter = UndoAction::CreatedIndex {
                            id: rows
                                .first()
                                .map(|r| r.object_id.clone())
                                .unwrap_or_default(),
                        };
                        Ok((vec![Change::Indexes, Change::Trash], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::InboxFolderFiled { entries } => {
                // Counter-capture: every share's CURRENT
                // assignment — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::InboxFolderFiled {
                    entries: entries
                        .iter()
                        .map(|(id, _)| (id.clone(), self.inbox_folder_of(id)))
                        .collect(),
                };
                for (id, folder_id) in &entries {
                    self.set_inbox_item_folder(id, folder_id);
                }
                Ok((vec![Change::Inbox], Some(counter)))
            }
            RedoAction::DeckOrderMoved { seats } => {
                // Counter-capture: the CURRENT seat list —
                // the state this redo replaces, which is what
                // an undo of the redo restores.
                let counter = UndoAction::DeckOrderMoved {
                    seats: self.all_wall_seats.clone(),
                };
                self.set_all_wall_seats(seats);
                Ok((vec![], Some(counter)))
            }
            RedoAction::UniOrderMoved { seats } => {
                // Counter-capture: the CURRENT uni seat
                // list — the state this redo replaces,
                // which is what an undo of the redo
                // restores.
                let counter = UndoAction::UniOrderMoved {
                    seats: self.uni_seats.clone(),
                };
                self.set_uni_seats(seats);
                Ok((vec![], Some(counter)))
            }
            RedoAction::Ungroup {
                created_rows,
                original_id,
            } => {
                // Two steps, mirroring the undo's own shape
                // (trash one side, restore the other): re-trash
                // the original, then restore the split blocks.
                // Async P3: the re-trash rides a one-step
                // chain; the counter-capture (the original's
                // fresh row) and the split blocks' local
                // restore run at the landing, in this order.
                let steps =
                    Self::chain_trash_steps("unit", std::slice::from_ref(&original_id));
                return self.redo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::UngroupRedo {
                            created_rows,
                            original_id,
                        },
                    },
                );
            }
            RedoAction::ReorderDraft {
                version_id,
                unit_id,
                new_page_ids,
            } => {
                // Counter-capture: the draft's CURRENT page
                // sequence (the post-undo order) is what an
                // undo of this redo restores. (Async P3: taken
                // at submission, where the synchronous arm
                // took it — before its reorder ran.)
                let counter = self.local.as_ref().and_then(|local| {
                    local
                        .redo_snapshot_version_page_ids(&version_id)
                        .map(|old_page_ids| UndoAction::ReorderDraft {
                            version_id: version_id.clone(),
                            unit_id: unit_id.clone(),
                            old_page_ids,
                        })
                });
                // Async P3: the one reorder POST rides a chain.
                return self.redo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/versions/{version_id}/reorder-pages"),
                        body: Some(json!({ "page_ids": new_page_ids })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::ReorderRedo { unit_id, counter },
                    },
                );
            }
            RedoAction::VersionLang { entries } => {
                let counter = UndoAction::VersionLang {
                    entries: entries.clone(),
                };
                // Async P3: one language write per snap, all
                // attempted on the chain; the landing judges
                // by the first failure, as
                // `apply_version_lang_snaps` did.
                let steps = Self::chain_lang_steps(&entries, true);
                return self.redo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::LangRedo {
                            entries,
                            counter: Some(counter),
                        },
                    },
                );
            }
            RedoAction::FolderCreated { folder } => match &self.local {
                Some(local) => match local.redo_restore_folder_row(&folder) {
                    Ok(()) => {
                        self.reload_folders();
                        let counter = UndoAction::FolderCreated { id: folder.id.clone() };
                        Ok((vec![Change::Folders], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::FolderRenamed { id, new_name } => {
                // Counter-capture: the folder's CURRENT name
                // (the post-undo name) is the undo's write-back.
                let counter = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| {
                        UndoAction::FolderRenamed {
                            id: id.clone(),
                            old_name: row.name,
                        }
                    })
                });
                // Async P3: the rename POST rides a chain.
                return self.redo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/folders/{id}/rename"),
                        body: Some(json!({ "name": new_name })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::FolderRedo { counter },
                    },
                );
            }
            RedoAction::FolderNote { id, new_note } => {
                // Counter-capture: the folder's CURRENT note.
                let counter = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| {
                        UndoAction::FolderNote {
                            id: id.clone(),
                            old_note: row.note,
                        }
                    })
                });
                // Async P3: the note POST rides a chain.
                return self.redo_submit(
                    vec![ChainStep {
                        method: "POST".to_string(),
                        path: format!("/v1/folders/{id}/note"),
                        body: Some(json!({ "note": new_note })),
                        cont: false,
                    }],
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::FolderRedo { counter },
                    },
                );
            }
            RedoAction::FolderMoved { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the scope's CURRENT tree
                    // positions (scope read off a moved folder's
                    // row, as in the undo arm). The counter-
                    // entry's guard image is this redo's restore
                    // target, as on MoveUnits (multi-open §4.5).
                    let counter = positions.first().and_then(|first| {
                        local.redo_snapshot_folder_row(&first.id).map(|row| {
                            UndoAction::FolderMoved {
                                positions: local
                                    .undo_snapshot_folder_positions(&row.scope),
                                post: positions.clone(),
                            }
                        })
                    });
                    match local.undo_restore_folder_positions_checked(&positions, &post) {
                        Ok(()) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::DeckFolderFiled { library, entries } => {
                // Counter-capture: every deck's CURRENT
                // assignment — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::DeckFolderFiled {
                    library,
                    entries: entries
                        .iter()
                        .map(|(id, _)| {
                            let cur = if library {
                                self.library_folder_of(id)
                            } else {
                                self.plaza_folder_of(id)
                            };
                            (id.clone(), cur)
                        })
                        .collect(),
                };
                for (id, folder_id) in &entries {
                    if library {
                        self.set_library_item_folder(id, folder_id);
                    } else {
                        self.set_plaza_item_folder(id, folder_id);
                    }
                }
                Ok((
                    vec![if library {
                        Change::Library
                    } else {
                        Change::ShowroomLive
                    }],
                    Some(counter),
                ))
            }
            RedoAction::IndexFolderFiled { entries } => {
                // Counter-capture: every index's CURRENT
                // folder — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::IndexFolderFiled {
                    entries: entries
                        .iter()
                        .map(|(id, _)| (id.clone(), self.index_folder_of(id)))
                        .collect(),
                };
                // Async P3: the filing POSTs ride one chain,
                // in entry order, stopping at the first
                // failure — `set_index_folders`' own shape.
                let steps = Self::chain_index_folder_steps(&entries);
                return self.redo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::IndexFiledRedo {
                            counter: Some(counter),
                        },
                    },
                );
            }
            RedoAction::FolderDeleted { snap } => match &self.local {
                Some(local) => match local.redo_folder_delete(&snap) {
                    Ok(fresh) => {
                        // The delete drain's own refresh,
                        // mirrored (as in the undo arm).
                        let mode = if snap.trash_mode { "trash" } else { "lift" };
                        self.refresh_after_folder_delete(mode);
                        // Counter-entry: the fresh pre-image
                        // core captured for THIS delete.
                        Ok((
                            vec![Change::Folders],
                            Some(UndoAction::FolderDeleted { snap: fresh }),
                        ))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::PageBindings {
                unit_id,
                added,
                removed_ids,
            } => {
                // Async P3: the counter-capture's read and
                // the whole swap ride one chain (see
                // `chain_bindings_steps`); the landing
                // recomputes the removed-row capture and the
                // swap's minted ids from the step payloads
                // and builds the counter under the same
                // all-or-nothing rule the synchronous arm
                // applied.
                let steps = self.chain_bindings_steps(&unit_id, &removed_ids, &added);
                return self.redo_submit(
                    steps,
                    UndoChainCtx {
                        label: label.clone(),
                        arm: UndoChainArm::BindingsRedo {
                            unit_id,
                            added,
                            removed_ids,
                        },
                    },
                );
            }
            RedoAction::MovedVersionPages {
                src_version_id,
                src_unit_id,
                src_before_ids,
                moved,
                legs,
            } => {
                // Guard images, the undo arm's mirror: the
                // source still holds its pre-move list and
                // every destination its own pre-move list —
                // except a created-unit leg whose block the
                // undo retired into the recycle bin: while
                // the bin still holds it, the guard reads
                // its post-move list (the pages never left
                // its version), and the redo restores the
                // block instead of moving pages into it.
                let cur = |vid: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.redo_snapshot_version_page_ids(vid))
                };
                let in_trash = |unit_id: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.undo_trash_find("unit", unit_id))
                };
                let src_now = cur(&src_version_id);
                let guards_ok = src_now
                    .as_ref()
                    .map(|c| c == &src_before_ids)
                    .unwrap_or(true)
                    && legs.iter().all(|l| {
                        if l.dst_created_unit && in_trash(&l.dst_unit_id).is_some() {
                            cur(&l.dst_version_id)
                                .map(|c| c == l.dst_after_ids)
                                .unwrap_or(true)
                        } else {
                            cur(&l.dst_version_id)
                                .map(|c| c == l.dst_before_ids)
                                .unwrap_or(true)
                        }
                    });
                if !guards_ok {
                    Err("相关版本的页面已变化，无法重做移动".into())
                } else {
                    let mut failure: Option<String> = None;
                    // Restore the retired created blocks
                    // first (the CreatedUnits redo's own
                    // channel): their versions still hold
                    // the moved pages, so no move runs for
                    // their legs — their pages only leave
                    // the source again, below.
                    let mut restored_units: Vec<String> = Vec::new();
                    {
                        let rows: Vec<TrashRec> = legs
                            .iter()
                            .filter(|l| l.dst_created_unit)
                            .filter_map(|l| in_trash(&l.dst_unit_id))
                            .collect();
                        if !rows.is_empty() {
                            match &self.local {
                                Some(local) => {
                                    if let Err(e) = local.undo_trash_restore(&rows) {
                                        failure = Some(e);
                                    } else {
                                        self.trash.loaded = false;
                                        restored_units = rows
                                            .iter()
                                            .map(|r| r.object_id.clone())
                                            .collect();
                                    }
                                }
                                None => failure = Some("本地库不可用".into()),
                            }
                        }
                    }
                    // Async P3: from here the arm rides ONE
                    // chain — a restore failure above already
                    // settled the arm synchronously (the
                    // synchronous seat likewise ran the
                    // restore before any move and spoke its
                    // failure without moving anything).
                    if let Some(e) = failure {
                        return self.redo_finish(label, Err(e));
                    }
                    // Re-apply through the same atomic
                    // primitive, leg by leg (an in-place leg
                    // re-runs the primitive's same-version
                    // form with its recorded position, which
                    // addresses the post-removal sequence —
                    // the state the guard just verified).
                    // Restored created legs are skipped:
                    // their pages are already home.
                    let mut steps: Vec<ChainStep> = Vec::new();
                    for leg in &legs {
                        if restored_units.contains(&leg.dst_unit_id) {
                            continue;
                        }
                        steps.push(ChainStep {
                            method: "POST".to_string(),
                            path: "/v1/versions/move-pages".to_string(),
                            body: Some(json!({
                                "src_version_id": src_version_id,
                                "dst_version_id": leg.dst_version_id,
                                "page_ids": leg.page_ids,
                                "dst_pos": Some(leg.dst_pos),
                            })),
                            cont: false,
                        });
                    }
                    // The restored legs' pages leave the
                    // source through the governed removal
                    // channel, one call for all of them: the
                    // source keeps at least one page (the
                    // gesture's own precondition, and the
                    // guard verified its pre-move list).
                    if !restored_units.is_empty() {
                        let page_ids: Vec<String> = legs
                            .iter()
                            .filter(|l| restored_units.contains(&l.dst_unit_id))
                            .flat_map(|l| l.page_ids.iter().cloned())
                            .collect();
                        steps.push(ChainStep {
                            method: "POST".to_string(),
                            path: format!("/v1/versions/{src_version_id}/remove-pages"),
                            body: Some(json!({ "page_ids": page_ids })),
                            cont: false,
                        });
                    }
                    let counter = UndoAction::MovedVersionPages {
                        src_version_id: src_version_id.clone(),
                        src_unit_id: src_unit_id.clone(),
                        src_before_ids: src_before_ids.clone(),
                        moved: moved.clone(),
                        legs: legs.clone(),
                    };
                    let leg_units: Vec<String> =
                        legs.iter().map(|l| l.dst_unit_id.clone()).collect();
                    return self.redo_submit(
                        steps,
                        UndoChainCtx {
                            label: label.clone(),
                            arm: UndoChainArm::MovedRedo {
                                counter,
                                src_unit_id,
                                leg_units,
                                restored_units,
                            },
                        },
                    );
                }
            }

            RedoAction::RemoveVersionPages {
                version_id,
                unit_id,
                before_ids,
                removed,
            } => {
                // Guard image, the undo arm's mirror: the redo
                // runs only while the version's current list is
                // still the restored pre-delete list, checked
                // wherever the local library can read it.
                let guard_ok = self
                    .local
                    .as_ref()
                    .and_then(|local| local.redo_snapshot_version_page_ids(&version_id))
                    .map(|cur| cur == before_ids)
                    .unwrap_or(true);
                if !guard_ok {
                    Err("该版本的页面已变化，无法重做删除".into())
                } else {
                    // Async P3: the one removal POST rides a
                    // chain; the landing reloads and builds
                    // this arm's result. The counter-entry is
                    // the same snapshot: the pair is its own
                    // inverse.
                    let page_ids: Vec<String> =
                        removed.iter().map(|r| r.page_id.clone()).collect();
                    let counter = UndoAction::RemoveVersionPages {
                        version_id: version_id.clone(),
                        unit_id: unit_id.clone(),
                        before_ids: before_ids.clone(),
                        removed: removed.clone(),
                    };
                    return self.redo_submit(
                        vec![ChainStep {
                            method: "POST".to_string(),
                            path: format!("/v1/versions/{version_id}/remove-pages"),
                            body: Some(json!({ "page_ids": page_ids })),
                            cont: false,
                        }],
                        UndoChainCtx {
                            label: label.clone(),
                            arm: UndoChainArm::RemoveRedo { counter, unit_id },
                        },
                    );
                }
            }
        };
        self.redo_finish(label, result);
    }
}
