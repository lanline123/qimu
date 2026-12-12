//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(in crate::index) fn canonical_apply_actions(&mut self, actions: Vec<CanonicalAction>, indexes: &[Value], _modules: &[Value]) {
        for action in actions {
            match action {
                CanonicalAction::SelectIndex(id) => {
                    if self.index.canonical_selected_id.as_deref() != Some(id.as_str()) {
                        self.index.canonical_wall_selected_id = Some(id.clone());
                        self.index.canonical_selected_id = Some(id);
                        // An opened index starts its
                        // workspace on main (line YT): the
                        // branch is a per-workspace session
                        // entered deliberately from the
                        // drill header, and the standing
                        // branch may not even exist on the
                        // index just opened.
                        self.index.canonical_branch = "main".to_string();
                        self.index.canonical_branch_create = None;
                        self.page_ref.target.leave_workspace();
                        self.index.canonical_history = None;
                        self.index.canonical_pins_open = false;
                        self.index.canonical_submissions_open = false;
                        self.index.canonical_exports_open = false;
                        self.index.canonical_lineage_open = false;
                        self.index.canonical_merge = None;
                        self.index.canonical_compare = None;
                        self.index.canonical_compare_picks.clear();
                        self.index.canonical_pick_open = false;
                        self.change_version = None;
                    }
                }
                CanonicalAction::WallSelectIndex(id) => {
                    // The wall selection alone (user ruling
                    // 2026-12-06 21:42): no open, no session
                    // clearing — the drill opens on the
                    // card's double click (SelectIndex) only.
                    self.index.canonical_wall_selected_id = Some(id);
                }
                CanonicalAction::OpenWorkFace => {
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenHistoryList => {
                    self.index.canonical_history = Some(String::new());
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenPinsFace => {
                    self.index.canonical_pins_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenSubmissionsFace => {
                    self.index.canonical_submissions_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenExportsFace => {
                    self.index.canonical_exports_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenLineageFace => {
                    self.index.canonical_lineage_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenMergeFace => {
                    self.open_canonical_merge_face();
                }
                CanonicalAction::MergePickSource(source) => {
                    if let Some(merge) = &mut self.index.canonical_merge {
                        merge.source_branch = source;
                        merge.plan = None;
                        merge.resolutions.clear();
                    }
                }
                CanonicalAction::MergeResolve { entry_id, choice } => {
                    if let Some(merge) = &mut self.index.canonical_merge {
                        merge.resolutions.insert(entry_id, choice);
                    }
                }
                CanonicalAction::MergeExecute => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let Some(merge) = self.index.canonical_merge.clone() else { continue };
                    if merge.source_branch.is_empty() {
                        continue;
                    }
                    let resolutions: Vec<Value> = merge
                        .resolutions
                        .iter()
                        .map(|(entry_id, choice)| {
                            json!({ "entry_id": entry_id, "choice": choice })
                        })
                        .collect();
                    let target = self.index.canonical_branch.clone();
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/branches/merge"),
                        Some(json!({
                            "target_branch": target,
                            "source_branch": merge.source_branch,
                            "resolutions": resolutions,
                        })),
                    ) {
                        Ok(v) => {
                            let outcome = v.get("outcome").cloned().unwrap_or(Value::Null);
                            if outcome.get("up_to_date").and_then(Value::as_bool) == Some(true) {
                                self.msg = format!(
                                    "合并完成：来源分支「{}」的内容已与「{}」一致，没有产生新提交",
                                    merge.source_branch, target
                                );
                            } else {
                                self.msg = format!(
                                    "已合并：来源分支「{}」并入「{}」，生成新提交",
                                    merge.source_branch, target
                                );
                            }
                            self.index.canonical_merge = None;
                        }
                        Err(e) => {
                            self.msg = format!("合并失败：{e}");
                        }
                    }
                }
                CanonicalAction::RePickEntry => {
                    // The header's 重选页面 (user rulings
                    // 2026-12-04 23:28 / 2026-12-11): the
                    // GLOBAL re-pick — straight to the #30
                    // wall in the pick-session posture,
                    // every entry module seeded active in
                    // entry order. Plain clicks toggle,
                    // a double click drills into #31 to
                    // choose that module's version (the
                    // session drill bar), the top bar
                    // carries the order （调整顺序） and the
                    // confirm makes the entry set exactly
                    // the final picks. An empty index opens
                    // the session too (the button is always
                    // enabled); a standing build session is
                    // never silently overwritten.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    if self.build_index.is_some() {
                        self.msg = "已有选页会话进行中，请先完成或取消它".to_string();
                        continue;
                    }
                    let (stored, _resolved) = self.canonical_head_entries(&index_id);
                    let index_name = indexes
                        .iter()
                        .find(|ix| s(ix, "id") == index_id)
                        .map(|ix| s(ix, "name"))
                        .unwrap_or_default();
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                    self.change_version = None;
                    self.insert_pick = None;
                    self.index.canonical_pick_open = false;
                    self.index.canonical_pick_selection.clear();
                    self.build_index = Some(BuildIndexSession {
                        picks: canonical_reselect_seed_picks(&stored),
                        name: String::new(),
                        folder: String::new(),
                        drill_module: None,
                        template: None,
                        reselect: Some(CanonicalReselectSeed {
                            index_id,
                            index_name,
                            branch: self.index.canonical_branch.clone(),
                            entries: stored,
                        }),
                        cancel_returns_to_index: true,
                        sort_draft: None,
                        sort_drag: None,
                    });
                    self.navigate_to(Page::Content);
                }
                CanonicalAction::OpenIndexManage { index_id, kind } => {
                    // Snapshot the index's stored fields from
                    // the list this frame already read; the
                    // dialog edits the snapshot and a confirm
                    // writes the whole record back (line DF4).
                    let Some(record) = indexes.iter().find(|ix| s(ix, "id") == index_id) else { continue };
                    self.index.canonical_index_manage = Some(CanonicalIndexManage {
                        index_id,
                        kind,
                        name: s(record, "name"),
                        folder_id: s(record, "folder_id"),
                        note: s(record, "note"),
                    });
                }
                CanonicalAction::ConfirmIndexManage => {
                    let Some(manage) = self.index.canonical_index_manage.take() else { continue };
                    let body = canonical_index_update_body(&manage.name, &manage.folder_id, &manage.note);
                    match self.call_work("PUT", &format!("/v1/module-indexes/{}", manage.index_id), Some(body)) {
                        Ok(_) => {
                            self.msg = if manage.kind == CanonicalIndexManageKind::Note {
                                "备注已保存".to_string()
                            } else {
                                "索引已更新".to_string()
                            };
                        }
                        Err(e) => {
                            self.msg = format!("保存失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::ReseatIndexes(order) => {
                    // The wall drag's landing (line WJ): the
                    // group order the resolve computed goes
                    // whole through the reseat route; the
                    // wall re-reads the list (and its seats)
                    // on the next frame like every write on
                    // this face.
                    let body = json!({ "index_ids": order });
                    match self.call_work("POST", "/v1/module-indexes/reorder", Some(body)) {
                        Ok(_) => self.msg = "已重排索引".to_string(),
                        Err(e) => self.msg = format!("重排失败：{e}"),
                    }
                }
                CanonicalAction::MoveIndexToFolder(folder_id) => {
                    let Some(mut manage) = self.index.canonical_index_manage.take() else { continue };
                    manage.folder_id = folder_id;
                    let body = canonical_index_update_body(&manage.name, &manage.folder_id, &manage.note);
                    match self.call_work("PUT", &format!("/v1/module-indexes/{}", manage.index_id), Some(body)) {
                        Ok(_) => self.msg = "索引已移动".to_string(),
                        Err(e) => {
                            self.msg = format!("移动失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::ConfirmDeleteIndex => {
                    let Some(manage) = self.index.canonical_index_manage.take() else { continue };
                    match self.call_work("DELETE", &format!("/v1/module-indexes/{}", manage.index_id), None) {
                        Ok(_) => {
                            if self.index.canonical_wall_selected_id.as_deref() == Some(manage.index_id.as_str()) {
                                self.index.canonical_wall_selected_id = None;
                            }
                            if self.index.canonical_selected_id.as_deref() == Some(manage.index_id.as_str()) {
                                self.index.canonical_selected_id = None;
                                self.index.canonical_branch = "main".to_string();
                                self.index.canonical_branch_create = None;
                                self.index.canonical_history = None;
                                self.index.canonical_pins_open = false;
                                self.index.canonical_submissions_open = false;
                                self.index.canonical_exports_open = false;
                                self.index.canonical_lineage_open = false;
                                self.index.canonical_pick_open = false;
                                self.index.canonical_pick_selection.clear();
                                        self.change_version = None;
                                self.page_ref.target.leave_workspace();
                            }
                            self.msg = "索引已删除".to_string();
                        }
                        Err(e) => {
                            self.msg = format!("删除失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::CancelIndexManage => {
                    self.index.canonical_index_manage = None;
                }
                CanonicalAction::SwitchBranch(name) => {
                    // The header branch menu's pick (line
                    // YT): entering the branch ends the old
                    // branch's sessions (the IndexState
                    // helper carries that clearing) and the
                    // activation target leaves with them —
                    // its rows name the old branch's entries.
                    if self.index.canonical_branch != name {
                        self.index.canonical_enter_branch(name);
                        self.page_ref.target.leave_workspace();
                    }
                }
                CanonicalAction::OpenBranchCreate { existing } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    self.index.canonical_branch_create = Some(CanonicalBranchCreate {
                        index_id,
                        from_branch: self.index.canonical_branch.clone(),
                        name: String::new(),
                        existing,
                    });
                }
                CanonicalAction::ConfirmBranchCreate => {
                    let Some(dialog) = self.index.canonical_branch_create.take() else { continue };
                    let name = dialog.name.trim().to_string();
                    if name.is_empty() {
                        self.msg = "分支名称不能为空".to_string();
                        self.index.canonical_branch_create = Some(dialog);
                        continue;
                    }
                    if dialog.existing.iter().any(|n| n == &name) {
                        self.msg = format!("分支「{name}」已存在");
                        self.index.canonical_branch_create = Some(dialog);
                        continue;
                    }
                    let body = canonical_branch_create_body(&name, &dialog.from_branch);
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{}/branches", dialog.index_id),
                        Some(body),
                    ) {
                        Ok(_) => {
                            // A created branch is entered at
                            // once: it forks the branch the
                            // user was looking at, so the
                            // face shows the same rows — now
                            // standing on the new branch, and
                            // the next commit lands there.
                            self.index.canonical_enter_branch(name.clone());
                            self.page_ref.target.leave_workspace();
                            self.msg = format!("已创建分支「{name}」");
                        }
                        Err(e) => {
                            self.msg = format!("创建分支失败：{e}");
                            self.index.canonical_branch_create = Some(dialog);
                        }
                    }
                }
                CanonicalAction::CancelBranchCreate => {
                    self.index.canonical_branch_create = None;
                }
                CanonicalAction::ActivateSeam { before, after } => {
                    let anchor = crate::page_ref_state::SeamAnchor {
                        list: self.canonical_list_id(),
                        before,
                        after,
                    };
                    self.page_ref.target.activate_seam(anchor);
                }
                CanonicalAction::ActivateCard(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                }
                CanonicalAction::ClearTarget => {
                    self.page_ref.target.clear();
                }
                CanonicalAction::TogglePolicy(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, resolved) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let pairs = canonical_pair_entries(&stored, &resolved);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[i] = canonical_toggled_entry(&pairs[i].0, &pairs[i].1);
                    if self.canonical_commit_entries(&index_id, rows, "切换条目策略") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::MoveEntry(i, up) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() || (up && i == 0) || (!up && i + 1 >= stored.len()) {
                        continue;
                    }
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    if up {
                        rows.swap(i, i - 1);
                    } else {
                        rows.swap(i, i + 1);
                    }
                    if self.canonical_commit_entries(&index_id, rows, "调整条目顺序") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::MoveEntryTo(from, to) => {
                    // The entry drag's landing (line WJ):
                    // the same full-order commit + history
                    // record as MoveEntry, at drag distance —
                    // `to` is the insertion seam in pre-move
                    // coordinates, so past the origin it
                    // steps back one once the row is out.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if from >= stored.len() || to > stored.len() || to == from || to == from + 1 {
                        continue;
                    }
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    let row = rows.remove(from);
                    let at = if to > from { to - 1 } else { to };
                    rows.insert(at, row);
                    if self.canonical_commit_entries(&index_id, rows, "调整条目顺序") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::DeleteEntry(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let removed_id = canonical_entry_id(&stored[i]);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows.remove(i);
                    if self.canonical_commit_entries(&index_id, rows, "删除条目") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        let list = self.canonical_list_id();
                        self.page_ref.target.reference_deleted(&list, &removed_id);
                    }
                }
                CanonicalAction::OpenReplace(entry_id) => {
                    // The entry card's 「模块更换」 button
                    // (user ruling 2026-12-11): straight to
                    // the #30 wall in the multi-select
                    // replacement session — Ctrl/Shift+click
                    // picks the modules that replace this
                    // entry, 确定 / 取消 in the top bar —
                    // instead of the in-face single-select
                    // panel this arm used to raise. The
                    // session's lifecycle is
                    // index/insert_session.rs.
                    self.replace_pick_open(entry_id);
                }
                CanonicalAction::OpenVersion(entry_id) => {
                    // 「更换版本」直达该模块 #31 带确认页头
                    // (user rulings 2026-12-04 23:20 /
                    // 2026-12-11): the seat opens the
                    // change-version session and lands on
                    // the module's version wall — the same
                    // selection-session page as the drills
                    // just discussed, 确认更换 / 取消 in the
                    // top bar — instead of the in-face
                    // version panel this arm used to raise.
                    // The session's lifecycle is
                    // index/change_version_session.rs.
                    self.change_version_open(entry_id);
                }
                CanonicalAction::OpenPick => {
                    // 「从页面库选择并插入」直达 #30 选页
                    // (user ruling 2026-12-11): the seat
                    // opens the insert-pick session and
                    // lands on the module wall — modules
                    // already in the index greyed and
                    // unselectable there — instead of the
                    // in-face insert panel this arm used
                    // to raise. The session's lifecycle is
                    // index/insert_session.rs.
                    self.insert_pick_open();
                }
                CanonicalAction::ConfirmPick => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let list_id = self.canonical_list_id();
                    let anchor = match self.page_ref.target.current() {
                        crate::page_ref_state::ActivationTarget::Seam(anchor) if anchor.list == list_id => anchor.clone(),
                        _ => {
                            self.msg = "插入失败：没有激活的插入缝".to_string();
                            continue;
                        }
                    };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let entry_ids: Vec<String> = stored.iter().map(canonical_entry_id).collect();
                    let at = match anchor.resolve_for_copy(&entry_ids) {
                        crate::page_ref_state::AnchorResolution::Exact(at)
                        | crate::page_ref_state::AnchorResolution::Degraded(at) => at,
                        crate::page_ref_state::AnchorResolution::Invalid => {
                            // Both anchors gone: fail, keep the
                            // target and the picker (SS3.4/SS3.5).
                            self.msg = "插入失败：锚点已失效，请重新选择位置".to_string();
                            continue;
                        }
                    };
                    // Every pick names its own version slot
                    // (rulings 2026-12-06 02:15/02:19 +
                    // 03:26): a pick is skipped when a stored
                    // entry — or an earlier pick of this same
                    // confirmation — already holds that slot.
                    // The panel greys held slots out up front;
                    // this pass re-derives the same keys, and
                    // the core commit re-checks authoritatively
                    // (no second duplicate logic anywhere).
                    let taken: Vec<(String, String)> = stored
                        .iter()
                        .map(canonical_stored_entry_slot)
                        .collect();
                    let mut claimed: Vec<(String, String)> = Vec::new();
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    let mut inserted = 0usize;
                    let mut skipped: Vec<String> = Vec::new();
                    for pick in self.index.canonical_pick_selection.clone() {
                        let slot = canonical_pick_slot(&pick.module_id, pick.version_id.as_deref());
                        if taken.contains(&slot) || claimed.contains(&slot) {
                            skipped.push(pick.module_id.clone());
                            continue;
                        }
                        let detail = self
                            .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                            .ok();
                        let versions = detail
                            .as_ref()
                            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                            .unwrap_or_default();
                        // The version the pick lands on: its
                        // pinned formal, or the module's latest
                        // formal for a follow-latest pick.
                        let anchor = match &pick.version_id {
                            Some(version_id) => Some(version_id.clone()),
                            None => canonical_latest_formal(&versions),
                        };
                        let Some(anchor) = anchor else {
                            skipped.push(pick.module_id.clone());
                            continue;
                        };
                        // The landing language is the target
                        // version's ACTUAL display language: the
                        // global preference resolved through the
                        // base-language chain by the pages read
                        // (spec SS6; line L2 / audit G-11) —
                        // never the version's storage-order first
                        // group. Only when the preference chain
                        // resolves to no group at all does the
                        // first group remain, as the creation
                        // record of an otherwise unpresentable
                        // version.
                        let mut language = self.canonical_resolved_landing_language(&anchor);
                        if language.is_empty() {
                            language = self
                                .call_work("GET", &format!("/v1/module-versions/{anchor}"), None)
                                .ok()
                                .and_then(|v| {
                                    v.get("languages")
                                        .and_then(Value::as_array)
                                        .and_then(|ls| ls.first())
                                        .map(|l| s(l, "language"))
                                })
                                .unwrap_or_default();
                        }
                        if language.is_empty() {
                            skipped.push(pick.module_id.clone());
                            continue;
                        }
                        let Some(entry) =
                            canonical_pick_entry(&versions, pick.version_id.as_deref(), &language)
                        else {
                            skipped.push(pick.module_id.clone());
                            continue;
                        };
                        rows.insert(at + inserted, entry);
                        claimed.push(slot);
                        inserted += 1;
                    }
                    if inserted == 0 {
                        self.msg = "没有可插入的内容（所选版本槽已存在或暂无正式版）".to_string();
                        continue;
                    }
                    if self.canonical_commit_entries(&index_id, rows, "插入条目") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        // A successful insert consumes the
                        // insertion position (spec SS3.5).
                        self.index.canonical_pick_open = false;
                        self.index.canonical_pick_selection.clear();
                        self.page_ref.target.insert_succeeded();
                        if !skipped.is_empty() {
                            self.msg = format!("已插入 {inserted} 条，跳过 {} 条", skipped.len());
                        }
                    }
                }
                CanonicalAction::ImportPptAtSeam => {
                    // Line ZA, the composition's first half:
                    // capture the seam this strip stands on
                    // and the open index as a ticket, then
                    // start the standing import funnel in
                    // exactly the form the index side's own
                    // picker entry runs it (folder-less
                    // modules, the deck's own plan, per-page
                    // off — the #20 caliber of
                    // act_import_ppt_for_index / the #20
                    // wall drop). The import's terminal beat
                    // reads the ticket and runs the standing
                    // insertion; nothing here imports or
                    // inserts by itself.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else {
                        continue;
                    };
                    let anchor = match self.page_ref.target.current() {
                        crate::page_ref_state::ActivationTarget::Seam(anchor)
                            if anchor.list == self.canonical_list_id() =>
                        {
                            anchor.clone()
                        }
                        _ => {
                            self.msg = "插入失败：没有激活的插入缝".to_string();
                            continue;
                        }
                    };
                    if !self.need_identity_local("导入 PPT") {
                        continue;
                    }
                    if self.importing.is_some() {
                        self.msg = "正在导入，请稍候…".to_string();
                        continue;
                    }
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("PowerPoint", &["pptx"])
                        .pick_file()
                    else {
                        continue;
                    };
                    self.index.canonical_import_insert =
                        Some(CanonicalImportInsert { index_id, anchor });
                    self.import_ppt_path_scoped(path, None, None, None, false);
                    // A synchronous start failure (an
                    // unreadable file, no local library)
                    // never reaches a terminal beat: the
                    // funnel already said so, and the ticket
                    // must not outlive the import it names.
                    if self.importing.is_none()
                        && self.module_import_plan_prompt.is_none()
                        && self.module_dup_prompt.is_none()
                    {
                        self.index.canonical_import_insert = None;
                    }
                }
                CanonicalAction::ChangeVersion { entry_id, version_id } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else { continue };
                    let module_id = canonical_entry_module_id(&stored[pos]);
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                        .ok();
                    let versions = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let Some(latest) = canonical_latest_formal(&versions) else { continue };
                    // The landing rule: the latest formal follows
                    // latest; anything older pins (fixed-purity:
                    // the picker only offers formals).
                    let policy = if version_id == latest {
                        "{\"mode\":\"latest\"}"
                    } else {
                        "{\"mode\":\"locked\"}"
                    };
                    let mut row = canonical_commit_row(&stored[pos]);
                    row["version_id"] = json!(version_id);
                    row["policy_json"] = json!(policy);
                    row["entry_json"] = json!(canonical_patch_payload_version(&s(&stored[pos], "entry_json"), &version_id));
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[pos] = row;
                    if self.canonical_commit_entries(&index_id, rows, "更换条目版本") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        // A landed change spends the
                        // change-version session standing
                        // on #31 (its confirm reads the
                        // absence as the success signal);
                        // the quick strip's own clicks carry
                        // no session and clear nothing.
                        self.change_version = None;
                    }
                }
                CanonicalAction::OpenHistory(commit_id) => {
                    self.index.canonical_history = Some(commit_id);
                    self.index.canonical_compare = None;
                }
                CanonicalAction::ToggleComparePick(commit_id) => {
                    let picks = &mut self.index.canonical_compare_picks;
                    if let Some(pos) = picks.iter().position(|pick| pick == &commit_id) {
                        picks.remove(pos);
                    } else {
                        // Two picks at most: a third pick
                        // retires the earliest one.
                        if picks.len() >= 2 {
                            picks.remove(0);
                        }
                        picks.push(commit_id);
                    }
                }
                CanonicalAction::OpenCompare => {
                    if self.index.canonical_compare_picks.len() == 2 {
                        let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                        let branch = self.index.canonical_branch.clone();
                        // The pair ordered by commit time:
                        // the older commit is the comparison's
                        // base, whichever was picked first. A
                        // failed list read falls back to pick
                        // order rather than blocking the face.
                        let commits = self
                            .call_work(
                                "GET",
                                &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                                None,
                            )
                            .ok()
                            .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
                            .unwrap_or_default();
                        let stamp = |id: &str| {
                            commits
                                .iter()
                                .find(|commit| s(commit, "id") == id)
                                .and_then(|commit| commit.get("created_ms").and_then(Value::as_i64))
                                .unwrap_or(i64::MAX)
                        };
                        let first = self.index.canonical_compare_picks[0].clone();
                        let second = self.index.canonical_compare_picks[1].clone();
                        self.index.canonical_compare = Some(if stamp(&first) <= stamp(&second) {
                            (first, second)
                        } else {
                            (second, first)
                        });
                    }
                }
                CanonicalAction::CloseCompare => {
                    self.index.canonical_compare = None;
                }
                CanonicalAction::PublishPins(commit_id) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/pins"),
                        Some(json!({ "commit_id": commit_id })),
                    ) {
                        Ok(_) => self.msg = "已发布到钉板".to_string(),
                        Err(e) => self.msg = format!("发布失败：{e}"),
                    }
                }
                CanonicalAction::ClearPins => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work("DELETE", &format!("/v1/module-indexes/{index_id}/pins"), None) {
                        Ok(_) => self.msg = "钉板已清除".to_string(),
                        Err(e) => self.msg = format!("清除钉板失败：{e}"),
                    }
                }
                CanonicalAction::ConfirmSubmission => {
                    let Some(submission) = self.index.canonical_submission.take() else { continue };
                    // The review gates stand at the send, in
                    // review.rs's posture: they speak through
                    // msg and the dialog reopens with the
                    // choices intact — nothing is half-sent.
                    if !self.require_org_online("投稿") || !self.need_identity("投稿") {
                        self.index.canonical_submission = Some(submission);
                        continue;
                    }
                    // Build the package from the local library
                    // through the LocalStore seat, by target
                    // (line YH): an index/presentation target
                    // rides XM0's index packager (every
                    // language group of every resolved
                    // version, frozen at the dialog's commit
                    // choice); a module/version target rides
                    // the module packager — one version,
                    // whole, the single entry frozen on it.
                    let package = self.local.as_ref().map(|l| match &submission.target {
                        CanonicalSubmissionTarget::Index {
                            index_id,
                            commit_id,
                        } => l.build_module_index_submission_package(
                            index_id,
                            commit_id.as_deref(),
                        ),
                        CanonicalSubmissionTarget::Module { module_id } => {
                            l.build_module_submission_package(module_id, None)
                        }
                        CanonicalSubmissionTarget::Version {
                            module_id,
                            version_id,
                        } => l.build_module_submission_package(
                            module_id,
                            Some(version_id.as_str()),
                        ),
                    });
                    let (manifest, files) = match package {
                        Some(Ok(p)) => p,
                        Some(Err(e)) => {
                            self.msg = format!("投稿组包失败：{e}");
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                        None => {
                            self.msg = "投稿失败：本地库未打开".to_string();
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                    };
                    let manifest = match serde_json::to_value(&manifest) {
                        Ok(v) => v,
                        Err(e) => {
                            self.msg = format!("投稿组包失败：{e}");
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                    };
                    let files = canonical_submission_files(&files);
                    let body = canonical_submission_body(&submission, &manifest, &files);
                    // The send is a remote call, deliberately
                    // NOT call_work: local_dispatch holds no
                    // submissions arm (verified at build time
                    // — the path names no local route and is
                    // no claimed write), so the package goes
                    // straight to the server's submission door.
                    match self.call("POST", "/v1/submissions", Some(body)) {
                        Ok(v) => {
                            // The answer's state names the gate
                            // the package entered: it waits at
                            // its scope's gate, and the message
                            // says which — the submitter must
                            // never read a queued package as
                            // landed.
                            self.msg = match s(&v, "state").as_str() {
                                "pending_dept" => "已投稿，等待部门审核".to_string(),
                                "pending_admin" => {
                                    "已投稿，等待管理员审核".to_string()
                                }
                                _ => "已投稿".to_string(),
                            };
                        }
                        Err(e) => {
                            // The dialog reopens with the choices
                            // intact (the management dialog's
                            // failure discipline): the failure
                            // speaks, nothing is half-submitted.
                            // A standing pending package for the
                            // same index is the server's own
                            // refusal and surfaces verbatim.
                            self.msg = format!("投稿失败：{e}");
                            self.index.canonical_submission = Some(submission);
                        }
                    }
                }
                CanonicalAction::CancelSubmission => {
                    self.index.canonical_submission = None;
                }
                CanonicalAction::Paste => {
                    self.canonical_service_paste();
                }
                CanonicalAction::CopyEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                    self.canonical_service_copy();
                }
                CanonicalAction::CutEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                    self.canonical_service_cut();
                }
            }
        }
    }
}
