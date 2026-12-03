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
    /// than blocking the undo.
    /// Write one language back onto every snap's version —
    /// the marking undo/redo body (`to` picks which of the
    /// snap's two languages is written). Every entry is
    /// attempted; the first failure is reported after the
    /// loop, so one stale version never strands the rest of
    /// the batch. The open unit's detail reloads when its own
    /// block is among the snaps.
    fn apply_version_lang_snaps(
        &mut self,
        entries: &[VersionLangSnap],
        to: bool,
    ) -> Result<Vec<Change>, String> {
        let mut first_err: Option<String> = None;
        for e in entries {
            let lang = if to { &e.to_lang } else { &e.from_lang };
            if let Err(err) = self.call_work(
                "POST",
                &format!("/v1/versions/{}/language", e.version_id),
                Some(json!({ "lang": lang })),
            ) {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        let open_unit = match self.content.stack.top() {
            ContentFrame::Unit(st) => Some(st.unit_id.clone()),
            _ => None,
        };
        if let Some(uid) = &open_unit {
            if entries.iter().any(|e| &e.unit_id == uid) {
                self.reload_unit_detail(uid);
            }
        }
        Ok(vec![Change::Units])
    }

    /// Replay an index folder filing through the route the
    /// filing itself used (POST /v1/indexes/{id}/folder —
    /// the local dispatch arm behind both the #20 overview
    /// drop and the #20.1 move dialog): one POST per entry,
    /// in entry order, stopping at the first failure. An
    /// empty folder id goes on the wire as null — the
    /// 未分类 shape the move dialog itself sends.
    pub(crate) fn set_index_folders(
        &mut self,
        entries: &[(String, String)],
    ) -> Result<(), String> {
        for (id, folder_id) in entries {
            self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/folder"),
                Some(if folder_id.is_empty() {
                    json!({ "folder_id": Value::Null })
                } else {
                    json!({ "folder_id": folder_id })
                }),
            )?;
        }
        Ok(())
    }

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
            UndoAction::MergeDualRoute {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself
                    // names the merge's whole product (the
                    // created version rows, the renditions
                    // the absorb route created and the
                    // source snapshot are exactly what
                    // re-applying needs), so no fresh grab
                    // is taken — the redo re-applies the
                    // recorded merge under
                    // redo_merge_dual_route's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergeDualRoute {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        },
                    };
                    match local.undo_merge_dual_route(&source, &created, &created_renditions, &rebinds) {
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
                match self.undo_trash_created("unit", &ids) {
                    Ok(()) => {
                        // Redo capture: the trash rows this undo
                        // just created are the redo's restore
                        // image. All-or-nothing — a partial set
                        // would let the redo restore a subset and
                        // misreport it, so a missing row skips
                        // the redo entry instead.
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
                    Err(e) => Err(e),
                }
            }
            UndoAction::CreatedIndex { id } => {
                match self.undo_trash_created("index", std::slice::from_ref(&id)) {
                    Ok(()) => {
                        // Redo capture: as CreatedUnits, the one
                        // trash row this undo just created.
                        let redo = self.local.as_ref().and_then(|local| {
                            local.undo_trash_find("index", &id).map(|row| RedoEntry {
                                label: label.clone(),
                                action: RedoAction::CreatedIndex { rows: vec![row] },
                            })
                        });
                        Ok((vec![Change::Indexes, Change::Trash], redo))
                    }
                    Err(e) => Err(e),
                }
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
            UndoAction::Ungroup { created, original } => {
                match self.undo_trash_created("unit", &created) {
                    Ok(()) => match &self.local {
                        Some(local) => match local
                            .undo_trash_restore(std::slice::from_ref(&original))
                        {
                            Ok(()) => {
                                // Redo capture: the split blocks'
                                // new trash rows are the redo's
                                // restore image; the original is
                                // named by id (the redo re-trashes
                                // it and captures its fresh row).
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
                    Err(e) => Err(e),
                }
            }
            UndoAction::ReorderDraft {
                version_id,
                unit_id,
                old_page_ids,
            } => {
                // Redo capture: the draft's CURRENT page
                // sequence is the post-drag order the redo must
                // restore (the core grab parses it the same way
                // the reorder itself validates).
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
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": old_page_ids })),
                ) {
                    Ok(_) => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], redo))
                    }
                    Err(e) => Err(e),
                }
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
                match self.apply_version_lang_snaps(&entries, false) {
                    Ok(changes) => Ok((changes, redo)),
                    Err(e) => Err(e),
                }
            }
            UndoAction::FolderCreated { id } => {
                // Redo capture: the folder's full row, taken
                // before the delete below removes it — the redo
                // re-inserts the row verbatim.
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
                    match self.call_work(
                        "POST",
                        &format!("/v1/folders/{id}/delete"),
                        Some(json!({ "mode": "lift" })),
                    ) {
                        Ok(_) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], redo))
                        }
                        Err(e) => Err(e),
                    }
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
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": old_name })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], redo))
                    }
                    Err(e) => Err(e),
                }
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
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/note"),
                    Some(json!({ "note": old_note })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], redo))
                    }
                    Err(e) => Err(e),
                }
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
                match self.set_index_folders(&entries) {
                    Ok(()) => Ok((vec![Change::Indexes], Some(redo))),
                    Err(e) => Err(e),
                }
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
                // Redo capture: the added rows as they currently
                // stand are the write's post-image; the swap
                // returns the ids it mints for the restored
                // rows, which the redo needs as its delete list.
                // All-or-nothing, like CreatedUnits: a partial
                // capture skips the redo entry rather than
                // letting it restore a subset and misreport it.
                let current = self.fetch_page_bindings(&unit_id).unwrap_or_default();
                let added: Vec<Value> = current
                    .iter()
                    .filter(|b| added_ids.contains(&s(b, "id")))
                    .cloned()
                    .collect();
                match self.swap_page_bindings(&unit_id, &added_ids, &removed) {
                    Ok(restored_ids) => {
                        self.reload_unit_detail_if_open(&unit_id);
                        let redo = if added.len() == added_ids.len()
                            && restored_ids.len() == removed.len()
                        {
                            Some(RedoEntry {
                                label: label.clone(),
                                action: RedoAction::PageBindings {
                                    unit_id: unit_id.clone(),
                                    added,
                                    removed_ids: restored_ids,
                                },
                            })
                        } else {
                            None
                        };
                        Ok((vec![Change::Units], redo))
                    }
                    Err(e) => Err(e),
                }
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
                    let mut failure: Option<String> = None;
                    let mut created_units: Vec<String> = Vec::new();
                    if full_in_place {
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{src_version_id}/reorder-pages"),
                            Some(json!({ "page_ids": src_before_ids })),
                        ) {
                            failure = Some(e);
                        }
                    } else {
                        for leg in &legs {
                            if leg.dst_created_unit {
                                created_units.push(leg.dst_unit_id.clone());
                                continue;
                            }
                            if let Err(e) = self.call_work(
                                "POST",
                                &format!("/v1/versions/{}/remove-pages", leg.dst_version_id),
                                Some(json!({ "page_ids": leg.page_ids })),
                            ) {
                                failure = Some(e);
                                break;
                            }
                        }
                        if failure.is_none() {
                            for snap in &moved {
                                if let Err(e) = self.call_work(
                                    "POST",
                                    &format!("/v1/versions/{src_version_id}/insert-pages"),
                                    Some(json!({
                                        "at": snap.slot,
                                        "data_base64": snap.frag_b64.clone(),
                                    })),
                                ) {
                                    failure = Some(e);
                                    break;
                                }
                            }
                        }
                        if failure.is_none() && !created_units.is_empty() {
                            if let Err(e) =
                                self.undo_trash_created("unit", &created_units)
                            {
                                failure = Some(e);
                            }
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&src_unit_id);
                            for leg in &legs {
                                if leg.dst_unit_id != src_unit_id {
                                    self.reload_unit_detail_if_open(&leg.dst_unit_id);
                                }
                            }
                            Ok((
                                if created_units.is_empty() {
                                    vec![Change::Units]
                                } else {
                                    vec![Change::Units, Change::Trash]
                                },
                                Some(RedoEntry {
                                    label: label.clone(),
                                    action: RedoAction::MovedVersionPages {
                                        src_version_id: src_version_id.clone(),
                                        src_unit_id: src_unit_id.clone(),
                                        src_before_ids: src_before_ids.clone(),
                                        moved: moved.clone(),
                                        legs: legs.clone(),
                                    },
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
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
                    let mut failure: Option<String> = None;
                    for snap in &removed {
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{version_id}/insert-pages"),
                            Some(json!({
                                "at": snap.slot,
                                "data_base64": snap.frag_b64.clone(),
                            })),
                        ) {
                            failure = Some(e);
                            break;
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&unit_id);
                            Ok((
                                vec![Change::Units],
                                Some(RedoEntry {
                                    label: label.clone(),
                                    action: RedoAction::RemoveVersionPages {
                                        version_id: version_id.clone(),
                                        unit_id: unit_id.clone(),
                                        before_ids: before_ids.clone(),
                                        removed: removed.clone(),
                                    },
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
                }
            }
        };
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
            RedoAction::MergeDualRoute {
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
                    // and re-inserts exactly those rows, so
                    // the entry's images ARE the state the
                    // redo produces (the MergeNewDraft
                    // redo's discipline).
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::MergeDualRoute {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        }
                    });
                    match local.redo_merge_dual_route(&source, &created, &created_renditions, &rebinds) {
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
            RedoAction::Ungroup {
                created_rows,
                original_id,
            } => {
                // Two steps, mirroring the undo's own shape
                // (trash one side, restore the other): re-trash
                // the original, then restore the split blocks.
                match self.undo_trash_created("unit", std::slice::from_ref(&original_id)) {
                    Ok(()) => match &self.local {
                        Some(local) => {
                            // Counter-capture: the original's
                            // fresh trash row, minted by the
                            // re-trash just above.
                            let counter = local
                                .undo_trash_find("unit", &original_id)
                                .map(|row| UndoAction::Ungroup {
                                    created: created_rows
                                        .iter()
                                        .map(|r| r.object_id.clone())
                                        .collect(),
                                    original: row,
                                });
                            match local.undo_trash_restore(&created_rows) {
                                Ok(()) => {
                                    Ok((vec![Change::Units, Change::Trash], counter))
                                }
                                Err(e) => Err(e),
                            }
                        }
                        None => Err("本地库不可用".into()),
                    },
                    Err(e) => Err(e),
                }
            }
            RedoAction::ReorderDraft {
                version_id,
                unit_id,
                new_page_ids,
            } => {
                // Counter-capture: the draft's CURRENT page
                // sequence (the post-undo order) is what an
                // undo of this redo restores.
                let counter = self.local.as_ref().and_then(|local| {
                    local
                        .redo_snapshot_version_page_ids(&version_id)
                        .map(|old_page_ids| UndoAction::ReorderDraft {
                            version_id: version_id.clone(),
                            unit_id: unit_id.clone(),
                            old_page_ids,
                        })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": new_page_ids })),
                ) {
                    Ok(_) => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], counter))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::VersionLang { entries } => {
                let counter = UndoAction::VersionLang {
                    entries: entries.clone(),
                };
                match self.apply_version_lang_snaps(&entries, true) {
                    Ok(changes) => Ok((changes, Some(counter))),
                    Err(e) => Err(e),
                }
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
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": new_name })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], counter))
                    }
                    Err(e) => Err(e),
                }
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
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/note"),
                    Some(json!({ "note": new_note })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], counter))
                    }
                    Err(e) => Err(e),
                }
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
                match self.set_index_folders(&entries) {
                    Ok(()) => Ok((vec![Change::Indexes], Some(counter))),
                    Err(e) => Err(e),
                }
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
                // Counter-capture: the rows the undo restored
                // (named by removed_ids) as they currently stand
                // are the counter-entry's `removed`; the swap's
                // minted ids for the re-created `added` rows
                // become its `added_ids`. All-or-nothing, as in
                // the undo arm.
                let current = self.fetch_page_bindings(&unit_id).unwrap_or_default();
                let removed_now: Vec<Value> = current
                    .iter()
                    .filter(|b| removed_ids.contains(&s(b, "id")))
                    .cloned()
                    .collect();
                match self.swap_page_bindings(&unit_id, &removed_ids, &added) {
                    Ok(minted) => {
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
                }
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
                    // Re-apply through the same atomic
                    // primitive, leg by leg (an in-place leg
                    // re-runs the primitive's same-version
                    // form with its recorded position, which
                    // addresses the post-removal sequence —
                    // the state the guard just verified).
                    // Restored created legs are skipped:
                    // their pages are already home.
                    if failure.is_none() {
                        for leg in &legs {
                            if restored_units.contains(&leg.dst_unit_id) {
                                continue;
                            }
                            if let Err(e) = self.call_move_pages(
                                &src_version_id,
                                &leg.dst_version_id,
                                &leg.page_ids,
                                Some(leg.dst_pos),
                            ) {
                                failure = Some(e);
                                break;
                            }
                        }
                    }
                    // The restored legs' pages leave the
                    // source through the governed removal
                    // channel, one call for all of them: the
                    // source keeps at least one page (the
                    // gesture's own precondition, and the
                    // guard verified its pre-move list).
                    if failure.is_none() && !restored_units.is_empty() {
                        let page_ids: Vec<String> = legs
                            .iter()
                            .filter(|l| restored_units.contains(&l.dst_unit_id))
                            .flat_map(|l| l.page_ids.iter().cloned())
                            .collect();
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{src_version_id}/remove-pages"),
                            Some(json!({ "page_ids": page_ids })),
                        ) {
                            failure = Some(e);
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&src_unit_id);
                            for leg in &legs {
                                if leg.dst_unit_id != src_unit_id {
                                    self.reload_unit_detail_if_open(&leg.dst_unit_id);
                                }
                            }
                            Ok((
                                if restored_units.is_empty() {
                                    vec![Change::Units]
                                } else {
                                    vec![Change::Units, Change::Trash]
                                },
                                Some(UndoAction::MovedVersionPages {
                                    src_version_id: src_version_id.clone(),
                                    src_unit_id: src_unit_id.clone(),
                                    src_before_ids: src_before_ids.clone(),
                                    moved: moved.clone(),
                                    legs: legs.clone(),
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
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
                    let page_ids: Vec<String> =
                        removed.iter().map(|r| r.page_id.clone()).collect();
                    match self.call_work(
                        "POST",
                        &format!("/v1/versions/{version_id}/remove-pages"),
                        Some(json!({ "page_ids": page_ids })),
                    ) {
                        Ok(_) => {
                            self.reload_unit_detail_if_open(&unit_id);
                            Ok((
                                vec![Change::Units],
                                Some(UndoAction::RemoveVersionPages {
                                    version_id: version_id.clone(),
                                    unit_id: unit_id.clone(),
                                    before_ids: before_ids.clone(),
                                    removed: removed.clone(),
                                }),
                            ))
                        }
                        Err(e) => Err(e),
                    }
                }
            }
        };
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
}
