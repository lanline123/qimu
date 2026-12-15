//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ---------------------------------------------------------------------------
// Pasteboard execution (spec SS4/SS5/SS7; SS8.3: every entry
// point funnels into these functions and nowhere else),
// against the ONE app-level clipboard (App::page_ref, line
// L4). Three payload kinds arrive (page_ref_state::ClipPayload):
//   - Versions — the SS4.5 unit as ruled 2026-12-06 01:21 is
//     (module, version): pasting mints one fixed entry per
//     version, in selection order, pinned at the cut version.
//     Versions never leave their module, so a cut pasted here
//     is executed as a copy and reported as
//     PasteOutcome::CutDowngradedToIndex: the source stays,
//     the cut state is NOT consumed, repeat pastes stay
//     possible, only Esc cancels it.
//   - Entries — this face's own currency: a copy mints fresh
//     entries (payload entry_id stripped; the core issues new
//     IDs, line O); a cut is a true move — within this index
//     by re-seating the same rows in one commit, across
//     indexes by committing the target first and the source
//     removal second (SS7.3: never delete the source before
//     the target exists).
//   - PageRefs — page-level content does NOT enter #20 (the
//     01:21 ruling: pages circulate between page groups
//     only), so that paste fails with the state untouched.
// Every failure leaves the target and the clipboard exactly
// as they were (SS5.2/SS7.3); outcomes are reported through
// PageRefState::on_paste_outcome so each side consumes by
// its own table.
// ---------------------------------------------------------------------------

impl App {
    /// The entry batch an operation on `focus_id` spends
    /// (tail line A): the face's effective multi-selection
    /// in display order when the acted-on card belongs to
    /// it, that card alone otherwise -- dragged_set's rule
    /// read over the stored head, so ids of another index
    /// or branch never ride along. Every entry batch
    /// consumer (drag / copy / cut / delete, the count
    /// chip) resolves through here.
    pub(crate) fn canonical_entry_batch_ids(
        &self,
        focus_id: &str,
        stored: &[Value],
    ) -> Vec<String> {
        let order: Vec<String> = stored.iter().map(canonical_entry_id).collect();
        let effective = effective_selection(
            &self.index.canonical_entry_anchor,
            &self.index.canonical_entry_multi,
        );
        dragged_set(&effective, &order, focus_id)
    }

    /// How many entries the active card's batch holds
    /// (the bottom bar's count chip): 0 when no card of
    /// this face is active.
    pub(crate) fn canonical_entry_batch_len(&self) -> usize {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return 0;
        };
        let list = self.canonical_list_id();
        let entry_id = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card) if card.list == list => {
                card.reference_id.clone()
            }
            _ => return 0,
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        if !stored.iter().any(|e| canonical_entry_id(e) == entry_id) {
            return 0;
        }
        self.canonical_entry_batch_ids(&entry_id, &stored).len()
    }

    /// Copy the active card's entry into the app clipboard
    /// (SS4.3): the source entry stays; every paste mints a
    /// fresh entry carrying a fresh ID.
    pub(crate) fn canonical_service_copy(&mut self) {
        let clips = self.canonical_active_clip_entries();
        if clips.is_empty() {
            self.msg = "复制失败：先点击一张条目卡片".to_string();
            return;
        }
        let count = clips.len();
        let list = self.canonical_list_id();
        self.page_ref.clipboard.set_copy_entries(clips, list);
        self.msg = if count > 1 {
            format!("已复制 {count} 条条目：到目标索引激活插入位置后粘贴")
        } else {
            "已复制条目：到目标索引激活插入位置后粘贴".to_string()
        };
    }

    /// Cut the active card's entry (SS4.4): registration only —
    /// the entry leaves its source index in the paste that
    /// truly moves it, never before.
    pub(crate) fn canonical_service_cut(&mut self) {
        let clips = self.canonical_active_clip_entries();
        if clips.is_empty() {
            self.msg = "剪切失败：先点击一张条目卡片".to_string();
            return;
        }
        let count = clips.len();
        let list = self.canonical_list_id();
        self.page_ref.clipboard.set_cut_entries(clips, list);
        self.msg = if count > 1 {
            format!("已剪切 {count} 条条目：到目标位置粘贴即完成移动")
        } else {
            "已剪切条目：到目标位置粘贴即完成移动".to_string()
        };
    }

    /// Whether the face's active target is a card whose
    /// stored entry the service copy / cut would spend
    /// (line XT-3, gaps G13/G14): the read-only twin of
    /// canonical_active_clip_entry's gate — an index is
    /// open, the activation is a card of this face's list,
    /// and the entry is still in the stored head entries.
    /// The bottom bar's entry clipboard seat and the
    /// footer count chip gate on it; the spend itself
    /// stays with the service copy / cut above.
    pub(crate) fn canonical_entry_clip_ready(&self) -> bool {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return false;
        };
        let list = self.canonical_list_id();
        let entry_id = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card)
                if card.list == list =>
            {
                card.reference_id.clone()
            }
            _ => return false,
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        stored.iter().any(|e| canonical_entry_id(e) == entry_id)
    }

    /// Delete the active entry through the face's own
    /// entry-delete action (the menu's landing): the
    /// resolver's execution for kind "index_entry", so
    /// menu / Delete key / bottom bar land identically.
    pub(crate) fn canonical_delete_active_entry(&mut self) -> bool {
        let Some(entry_id) = self.canonical_active_entry_id() else {
            return false;
        };
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return false;
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let Some(pos) =
            stored.iter().position(|e| canonical_entry_id(e) == entry_id)
        else {
            return false;
        };
        // The handler spends the whole batch when the
        // active card belongs to the multi-selection
        // (tail line A).
        self.canonical_action_delete_entry(pos);
        true
    }

    /// The stored entries behind the active card's batch
    /// (tail line A), when the active target is a card of
    /// THIS face's list: the whole multi-selection in
    /// display order when the active card belongs to it,
    /// the active entry alone otherwise. Empty when no
    /// card of this face is active.
    fn canonical_active_clip_entries(
        &mut self,
    ) -> Vec<crate::page_ref_state::ClipEntry> {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return Vec::new();
        };
        let list = self.canonical_list_id();
        let entry_id = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card) if card.list == list => {
                card.reference_id.clone()
            }
            _ => return Vec::new(),
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let batch = self.canonical_entry_batch_ids(&entry_id, &stored);
        stored
            .iter()
            .filter(|e| batch.contains(&canonical_entry_id(e)))
            .map(canonical_clip_entry)
            .collect()
    }

    /// The face's paste entry point — also the deck bar's
    /// (line DF1: Ctrl+V and the paste buttons route here
    /// while this face stands, never to the fragment landings
    /// keyed on the legacy index stack).
    pub(crate) fn canonical_service_paste(&mut self) {
        use crate::page_ref_state::ClipPayload;
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return;
        };
        // Spec SS5, last row: no target, paste fails — never
        // a default append to the end of the list. A failed
        // paste consumes nothing on either side (SS5.2).
        if matches!(
            self.page_ref.paste_plan(crate::page_ref_state::WorkspaceKind::Index),
            crate::page_ref_state::PasteTargetPlan::NoTarget
        ) {
            self.msg = "粘贴失败：没有激活的插入位置或卡片（规范 §五：不默认追加到末尾）".to_string();
            return;
        }
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let list_id = self.canonical_list_id();
        let Some(at) =
            canonical_paste_position(&stored, self.page_ref.target.current(), &list_id)
        else {
            self.msg = "粘贴失败：激活目标已失效（规范 §3.4）".to_string();
            return;
        };
        // The dispatch table's IndexEntries cells (line S3):
        // Versions / Entries are the standing landings,
        // Modules joins them (one follow-latest entry per
        // module). Every other payload kind has no landing
        // here — the chord never routes it in (it falls back
        // to the external channel), so reaching this arm is
        // the in-face paste seat naming the mismatch.
        match &clip.payload {
            ClipPayload::Versions(versions) => {
                self.canonical_paste_versions(&index_id, &stored, at, &clip, versions);
            }
            ClipPayload::Entries(entries) => {
                self.canonical_paste_entries(&index_id, &stored, at, &clip, entries);
            }
            ClipPayload::Modules(modules) => {
                self.canonical_paste_modules(&index_id, &stored, at, &clip, modules);
            }
            _ => {
                self.msg = "粘贴失败：这类内容不能粘贴到索引条目——跨到 #20 的单位是（模块，版本）（裁定 2026-12-06 01:21）".to_string();
            }
        }
    }

    /// SS4.5 paste execution (rulings 2026-12-06 01:21 and
    /// 02:15/02:19): one fixed entry per cut version, in
    /// selection order — entry granularity is the module
    /// VERSION, so several versions of one module land as
    /// several entries. All validation happens before the
    /// single commit (SS7.2): the payload is one module's
    /// versions, every version an active formal with a
    /// language group, and no version's fixed slot already
    /// occupied in this index — occupied meaning a fixed
    /// entry pinning that very version (a follow-latest entry
    /// of the module is a different slot and never blocks).
    /// Any failure fails the whole paste: no partial entries
    /// land, the target and the clipboard stay untouched.
    fn canonical_paste_versions(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        versions: &[crate::page_ref_state::ClipVersion],
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        let Some(first) = versions.first() else {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        };
        let module_id = first.module_id.clone();
        if versions.iter().any(|v| v.module_id != module_id) {
            self.msg = "粘贴失败：版本载荷跨越多个模块".to_string();
            return;
        }
        // Every version is validated before anything commits.
        // Each must still be an active formal (fixed-purity,
        // ruling 2026-12-06 00:12): never a draft, never one
        // sitting in the recycle bin. The core re-validates all
        // of this at commit (consumed versions included); this
        // read also yields the entry's language and the display
        // number for messages.
        let mut prepared: Vec<(String, String, String)> = Vec::new();
        for cut in versions {
            let version_id = cut.version_id.clone();
            let Some(detail) = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
            else {
                self.msg = "粘贴失败：所剪版本已不存在".to_string();
                return;
            };
            let version = detail.get("version").cloned().unwrap_or(Value::Null);
            if s(&version, "id") != version_id || s(&version, "module_id") != module_id {
                self.msg = "粘贴失败：所剪版本已不存在".to_string();
                return;
            }
            let trashed = version
                .get("trashed_ms")
                .is_some_and(|t| !t.is_null());
            if s(&version, "kind") != "formal" || trashed {
                self.msg = "粘贴失败：固定条目只能指向活动正式版（草稿与回收站版本不可钉）".to_string();
                return;
            }
            let languages: Vec<String> = detail
                .get("languages")
                .and_then(Value::as_array)
                .map(|ls| {
                    ls.iter()
                        .map(|l| s(l, "language"))
                        .filter(|l| !l.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            // The pasted entry's language is the pinned
            // version's ACTUAL display language under the
            // global preference, resolved through the base
            // chain (line L2 / audit G-11) — not a
            // face-private language and not the storage-order
            // first group; the first group remains only when
            // the preference chain resolves to no group at
            // all. Resolved per version: each pasted entry
            // lands in its own version's actual language.
            let resolved_language = self.canonical_resolved_landing_language(&version_id);
            let language = if !resolved_language.is_empty() {
                resolved_language
            } else {
                languages.first().cloned().unwrap_or_default()
            };
            if language.is_empty() {
                self.msg = "粘贴失败：所剪版本没有任何语言页面组".to_string();
                return;
            }
            prepared.push((version_id, s(&version, "number"), language));
        }
        // Slot check: each pasted version takes its
        // fixed:<version_id> slot (keyed by the stable ID,
        // never the display number). A slot already held — by
        // a stored entry, or by an earlier version of this
        // very payload — makes the paste a duplicate entry:
        // fail whole, before any commit.
        let taken: Vec<(String, String)> =
            stored.iter().map(canonical_stored_entry_slot).collect();
        let candidates: Vec<(String, String)> = prepared
            .iter()
            .map(|(version_id, _, _)| (module_id.clone(), format!("fixed:{version_id}")))
            .collect();
        if let Some((_, slot)) = canonical_first_slot_collision(&taken, &candidates) {
            let version_id = slot.strip_prefix("fixed:").unwrap_or(&slot);
            let number = prepared
                .iter()
                .find(|(id, _, _)| id == version_id)
                .map(|(_, number, _)| number.as_str())
                .unwrap_or(version_id);
            self.msg = format!(
                "粘贴失败：版本 {number} 已在本索引中（同一模块的同一版本只能有一条固定条目）"
            );
            return;
        }
        let new_rows: Vec<Value> = prepared
            .iter()
            .map(|(version_id, _, language)| canonical_version_paste_row(version_id, language))
            .collect();
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &new_rows);
        if self.canonical_commit_entries(index_id, rows, "粘贴版本为条目") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(index_id, &branch);
            self.canonical_record_entry_history(vec![(
                index_id.to_string(),
                branch,
                stored.to_vec(),
                after,
            )]);
            // Downgrade bookkeeping (SS4.5/SS5.2): a cut
            // pasted here executed as a copy — reporting
            // CutDowngradedToIndex is exactly what keeps the
            // clipboard side from consuming the cut state.
            let outcome = if clip.op == ClipOp::Cut {
                PasteOutcome::CutDowngradedToIndex
            } else {
                PasteOutcome::CopySucceeded
            };
            self.page_ref.on_paste_outcome(outcome);
            self.msg = if clip.op == ClipOp::Cut {
                format!(
                    "已粘贴 {} 条固定条目（各钉所剪版本）；来源版本保留，剪切状态未消费，可重复粘贴",
                    prepared.len()
                )
            } else {
                format!("已粘贴 {} 条固定条目（各钉所复制版本）", prepared.len())
            };
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
        }
    }

    /// Module-payload paste execution (dispatch table
    /// IndexEntriesFromModules, line S3): one follow-latest
    /// entry per pasted module, in selection order, anchored
    /// on the module's latest formal version — the insert
    /// panel's latest pick, spent from the clipboard. A
    /// module with no formal version, or whose latest slot
    /// this index already holds, fails the whole paste
    /// before any commit (SS7.2). A cut downgrades to a copy
    /// exactly as a versions cut does (SS4.5): the entry
    /// references the module, the module never leaves the
    /// wall, and the cut state is not consumed.
    fn canonical_paste_modules(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        modules: &[crate::page_ref_state::ClipModule],
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        if modules.is_empty() {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        }
        let taken: Vec<(String, String)> =
            stored.iter().map(canonical_stored_entry_slot).collect();
        let candidates: Vec<(String, String)> = modules
            .iter()
            .map(|m| (m.module_id.clone(), "latest".to_string()))
            .collect();
        if canonical_first_slot_collision(&taken, &candidates).is_some() {
            self.msg = "粘贴失败：所粘模块已在本索引中有一条保持最新条目".to_string();
            return;
        }
        let mut new_rows: Vec<Value> = Vec::new();
        for module in modules {
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", module.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let Some(row) = canonical_latest_formal(&versions).and_then(|latest| {
                let language = self.canonical_resolved_landing_language(&latest);
                if language.is_empty() {
                    None
                } else {
                    canonical_pick_entry(&versions, None, &language)
                }
            }) else {
                self.msg = "粘贴失败：所粘模块没有可引用的正式版".to_string();
                return;
            };
            new_rows.push(row);
        }
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &new_rows);
        if self.canonical_commit_entries(index_id, rows, "粘贴模块为条目") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(index_id, &branch);
            self.canonical_record_entry_history(vec![(
                index_id.to_string(),
                branch,
                stored.to_vec(),
                after,
            )]);
            let outcome = if clip.op == ClipOp::Cut {
                PasteOutcome::CutDowngradedToIndex
            } else {
                PasteOutcome::CopySucceeded
            };
            self.page_ref.on_paste_outcome(outcome);
            self.msg = if clip.op == ClipOp::Cut {
                format!(
                    "已粘贴 {} 条保持最新条目；来源模块保留，剪切状态未消费，可重复粘贴",
                    modules.len()
                )
            } else {
                format!("已粘贴 {} 条保持最新条目", modules.len())
            };
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
        }
    }

    /// Entry-payload paste execution (line L4). A copy mints
    /// new entries; a cut is a true move — within this index
    /// by re-seating the same rows in one commit, across
    /// indexes by committing the target first and the source
    /// removal second (SS7.3). Version-slot collisions fail
    /// the whole paste before any commit (SS7.2, and the
    /// core's per-slot commit validation, rulings 2026-12-06
    /// 02:15/02:19): same module + same pinned version, or a
    /// second follow-latest entry of a module. A module's
    /// OTHER versions never block, and fixed entries never
    /// block a follow-latest entry, nor the reverse.
    fn canonical_paste_entries(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        if entries.is_empty() {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        }
        match clip.op {
            ClipOp::Copy => {
                let taken: Vec<(String, String)> =
                    stored.iter().map(canonical_stored_entry_slot).collect();
                let candidates: Vec<(String, String)> = entries
                    .iter()
                    .map(|e| canonical_entry_slot(&e.module_id, &e.version_id, &e.policy_json))
                    .collect();
                if canonical_first_slot_collision(&taken, &candidates).is_some() {
                    self.msg = "粘贴失败：所复制条目与本索引已有条目占用同一版本槽（同一模块的同一版本、或保持最新，各只能有一条）".to_string();
                    return;
                }
                let new_rows: Vec<Value> =
                    entries.iter().map(canonical_copied_entry_row).collect();
                let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                let rows = canonical_spliced_rows(&rows, at, &new_rows);
                if self.canonical_commit_entries(index_id, rows, "粘贴条目（复制）") {
                    let branch = self.index.canonical_branch.clone();
                    let after = self.canonical_stored_entries_on(index_id, &branch);
                    self.canonical_record_entry_history(vec![(
                        index_id.to_string(),
                        branch,
                        stored.to_vec(),
                        after,
                    )]);
                    self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                    self.msg = format!("已粘贴 {} 条新条目", entries.len());
                } else {
                    self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                }
            }
            ClipOp::Cut => {
                if clip.source == self.canonical_list_id() {
                    self.canonical_move_entries_within(index_id, stored, entries);
                } else {
                    self.canonical_move_entries_across(index_id, stored, at, clip, entries);
                }
            }
        }
    }

    /// A cut pasted back into its own index: the entries are
    /// re-seated, not recreated — one commit carries the
    /// whole list with their payloads verbatim, so their IDs
    /// survive (the core's parent-head rule). The landing
    /// position resolves against the list WITHOUT the moving
    /// entries: the seam anchor degrades by the copy rules
    /// (SS3.4); a card target that is itself moving fails.
    fn canonical_move_entries_within(
        &mut self,
        index_id: &str,
        stored: &[Value],
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::{ActivationTarget, AnchorResolution, PasteOutcome};
        let cut_ids: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        // Source verification by ID (SS6.2): every cut entry
        // must still be in this head; unrelated reordering of
        // the other entries is irrelevant.
        let stored_ids: Vec<String> = stored.iter().map(canonical_entry_id).collect();
        if cut_ids.iter().any(|id| !stored_ids.contains(id)) {
            self.msg = "粘贴失败：所剪条目已不在本索引中".to_string();
            return;
        }
        let remaining: Vec<Value> = stored
            .iter()
            .filter(|e| !cut_ids.contains(&canonical_entry_id(e)))
            .cloned()
            .collect();
        let remaining_ids: Vec<String> =
            remaining.iter().map(canonical_entry_id).collect();
        let at = match self.page_ref.target.current() {
            ActivationTarget::Seam(anchor) => match anchor.resolve_for_copy(&remaining_ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => at,
                AnchorResolution::Invalid => {
                    self.msg = "粘贴失败：激活目标已失效（规范 §3.4）".to_string();
                    return;
                }
            },
            ActivationTarget::Card(card) => {
                match remaining_ids.iter().position(|id| id == &card.reference_id) {
                    Some(pos) => pos + 1,
                    None => {
                        self.msg = "粘贴失败：激活卡片正是所剪条目本身".to_string();
                        return;
                    }
                }
            }
            ActivationTarget::None => {
                self.msg = "粘贴失败：没有激活的插入位置或卡片（规范 §五）".to_string();
                return;
            }
        };
        let moved: Vec<Value> = entries.iter().map(canonical_moved_entry_row).collect();
        let rows: Vec<Value> = remaining.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &moved);
        if self.canonical_commit_entries(index_id, rows, "移动条目") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(index_id, &branch);
            self.canonical_record_entry_history(vec![(
                index_id.to_string(),
                branch,
                stored.to_vec(),
                after,
            )]);
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            self.msg = format!("已移动 {} 条条目", entries.len());
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
        }
    }

    /// A cut pasted from another index (or branch): a true
    /// move across lists. The order follows SS7.3 — the
    /// target commit lands first; only then is the source
    /// head rewritten without the moved entries. If the
    /// source rewrite fails after the target landed, the
    /// split is reported honestly and the cut state is NOT
    /// consumed.
    fn canonical_move_entries_across(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::PasteOutcome;
        // The source list key is "{index_id}#{branch}" (this
        // face's own ListId shape); anything else is not an
        // entry source this face can rewrite.
        let Some((source_index, source_branch)) = clip.source.key.rsplit_once('#') else {
            self.msg = "粘贴失败：剪切来源不是索引条目列表".to_string();
            return;
        };
        if clip.source.kind != crate::page_ref_state::WorkspaceKind::Index
            || source_index.is_empty()
        {
            self.msg = "粘贴失败：剪切来源不是索引条目列表".to_string();
            return;
        }
        let taken: Vec<(String, String)> =
            stored.iter().map(canonical_stored_entry_slot).collect();
        let candidates: Vec<(String, String)> = entries
            .iter()
            .map(|e| canonical_entry_slot(&e.module_id, &e.version_id, &e.policy_json))
            .collect();
        if canonical_first_slot_collision(&taken, &candidates).is_some() {
            self.msg = "粘贴失败：所剪条目与目标索引已有条目占用同一版本槽（同一模块的同一版本、或保持最新，各只能有一条）".to_string();
            return;
        }
        // Source verification by ID (SS6.2) against the
        // source head as it stands NOW.
        let source_head = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{source_index}/branches/{source_branch}"),
                None,
            )
            .ok();
        let source_stored = source_head
            .as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let source_ids: Vec<String> =
            source_stored.iter().map(canonical_entry_id).collect();
        if entries.iter().any(|e| !source_ids.contains(&e.entry_id)) {
            self.msg = "粘贴失败：所剪条目已不在来源索引中".to_string();
            return;
        }
        let moved: Vec<Value> = entries.iter().map(canonical_moved_entry_row).collect();
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &moved);
        if !self.canonical_commit_entries(index_id, rows, "粘贴条目（移动自其他索引）") {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            return;
        }
        // The target half has landed, so its history change is
        // already certain, whatever the source half does next
        // (line G9).
        let target_branch = self.index.canonical_branch.clone();
        let target_after = self.canonical_stored_entries_on(index_id, &target_branch);
        let mut changes = vec![(
            index_id.to_string(),
            target_branch,
            stored.to_vec(),
            target_after,
        )];
        // The target exists; now the source removal (SS7.3's
        // second half), through a branch-explicit commit that
        // does not depend on this face's current selection.
        let cut_ids: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        let source_rows: Vec<Value> = source_stored
            .iter()
            .filter(|e| !cut_ids.contains(&canonical_entry_id(e)))
            .map(canonical_commit_row)
            .collect();
        if self.canonical_commit_entries_on(
            source_index,
            source_branch,
            source_rows,
            "移出条目（移动到其他索引）",
        ) {
            // Both halves landed: ONE history entry carrying
            // both sets, so one undo restores both heads.
            let source_after = self.canonical_stored_entries_on(source_index, source_branch);
            changes.push((
                source_index.to_string(),
                source_branch.to_string(),
                source_stored,
                source_after,
            ));
            self.canonical_record_entry_history(changes);
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            self.msg = format!("已移动 {} 条条目到本索引", entries.len());
        } else {
            // The honest split (SS7.3): record only the half
            // that landed -- the target insert -- so undo can
            // still take it back out.
            self.canonical_record_entry_history(changes);
            self.msg = "条目已粘贴到本索引，但来源索引的移除失败——剪切状态已保留，请核对来源索引".to_string();
        }
    }

    /// A commit on an explicit branch, without this face's
    /// presentation-language response shaping: the commit
    /// content is identical (the language field only shapes
    /// the response's resolved read), so cross-index move
    /// bookkeeping can write a foreign head without touching
    /// the face's own branch/language state.
    pub(super) fn canonical_commit_entries_on(
        &mut self,
        index_id: &str,
        branch: &str,
        rows: Vec<Value>,
        message: &str,
    ) -> bool {
        let body = json!({ "message": message, "entries": rows });
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
            Some(body),
        ) {
            Ok(_) => true,
            Err(e) => {
                self.msg = format!("提交失败：{e}");
                false
            }
        }
    }
}
