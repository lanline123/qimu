//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// Apply the actions one draw collected. The match only
    /// dispatches: each arm body lives in its own
    /// `canonical_action_*` handler below (converge batch 5,
    /// mechanical extraction — arm bodies verbatim, a
    /// loop-level `continue` becoming the handler's `return`).
    pub(in crate::index) fn canonical_apply_actions(&mut self, actions: Vec<CanonicalAction>, indexes: &[Value], _modules: &[Value]) {
        for action in actions {
            match action {
                CanonicalAction::SelectIndex(id) => self.canonical_action_select_index(id),
                CanonicalAction::WallSelectIndex { id, mods, order } => {
                    self.canonical_action_wall_select_index(id, mods, order)
                }
                CanonicalAction::OpenWorkFace => self.navigate_index_page(IndexPage::Details),
                CanonicalAction::OpenHistoryList => self.navigate_index_page(IndexPage::History),
                CanonicalAction::OpenPinsFace => self.open_history_pins(),
                CanonicalAction::OpenSubmissionsFace => self.navigate_index_page(IndexPage::Submissions),
                CanonicalAction::OpenExportsFace => self.navigate_index_page(IndexPage::Exports),
                CanonicalAction::OpenLineageFace => self.navigate_index_page(IndexPage::Lineage),
                CanonicalAction::OpenMergeFace => self.canonical_action_open_merge_face(),
                CanonicalAction::MergePickSource(source) => self.canonical_action_merge_pick_source(source),
                CanonicalAction::MergeResolve { entry_id, choice } => self.canonical_action_merge_resolve(entry_id, choice),
                CanonicalAction::MergeExecute => self.canonical_action_merge_execute(),
                CanonicalAction::RePickEntry => self.canonical_action_re_pick_entry(indexes),
                CanonicalAction::OpenIndexManage { index_id, kind } => self.canonical_action_open_index_manage(index_id, kind, indexes),
                CanonicalAction::ConfirmIndexManage => self.canonical_action_confirm_index_manage(),
                CanonicalAction::ReseatIndexes(order) => self.canonical_action_reseat_indexes(order),
                CanonicalAction::MoveIndexToFolder(folder_id) => self.canonical_action_move_index_to_folder(folder_id),
                CanonicalAction::ConfirmDeleteIndex => self.canonical_action_confirm_delete_index(),
                CanonicalAction::CancelIndexManage => self.canonical_action_cancel_index_manage(),
                CanonicalAction::SwitchBranch(name) => self.canonical_action_switch_branch(name),
                CanonicalAction::ForkCommit { commit, existing } => {
                    self.canonical_action_open_branch_create(existing);
                    if let Some(dialog) = &mut self.index.canonical_branch_create {
                        dialog.from_commit = Some(commit);
                    }
                }
                CanonicalAction::OpenBranchCreate { existing } => self.canonical_action_open_branch_create(existing),
                CanonicalAction::ConfirmBranchCreate => self.canonical_action_confirm_branch_create(),
                CanonicalAction::CancelBranchCreate => self.canonical_action_cancel_branch_create(),
                CanonicalAction::ActivateCard(entry_id) => self.canonical_action_activate_card(entry_id),
                CanonicalAction::ClearTarget => self.canonical_action_clear_target(),
                CanonicalAction::TogglePolicy(i) => self.canonical_action_toggle_policy(i),
                CanonicalAction::MoveEntry(i, up) => self.canonical_action_move_entry(i, up),
                CanonicalAction::MoveEntriesTo(positions, to) => self.canonical_action_move_entries_to(positions, to),
                CanonicalAction::SelectPage { entry_id, version_id, slot } => {
                    self.select_index_page(&entry_id, &version_id, slot);
                }
                CanonicalAction::SetPageOrder { entry_id, version_id, order } => {
                    self.set_index_page_order(&entry_id, &version_id, order);
                }
                CanonicalAction::DeleteEntry(i) => self.canonical_action_delete_entry(i),
                CanonicalAction::OpenReplace(entry_id) => self.canonical_action_open_replace(entry_id),
                CanonicalAction::OpenVersion(entry_id) => self.canonical_action_open_version(entry_id),
                CanonicalAction::OpenPick => self.canonical_action_open_pick(),
                CanonicalAction::ConfirmPick => self.canonical_action_confirm_pick(),
                CanonicalAction::ImportPptAtSeam => self.canonical_action_import_ppt_at_seam(),
                CanonicalAction::ChangeVersion { entry_id, version_id } => self.canonical_action_change_version(entry_id, version_id),
                CanonicalAction::OpenHistory(commit_id) => self.canonical_action_open_history(commit_id),
                CanonicalAction::ToggleComparePick(commit_id) => self.canonical_action_toggle_compare_pick(commit_id),
                CanonicalAction::OpenCompare => self.canonical_action_open_compare(),
                CanonicalAction::CloseCompare => self.canonical_action_close_compare(),
                CanonicalAction::PublishPins(commit_id) => self.canonical_action_publish_pins(commit_id, None),
                CanonicalAction::PublishPinsWithStrategy { commit_id, strategy } => {
                    self.canonical_action_publish_pins(commit_id, Some(strategy));
                }
                CanonicalAction::ClearPins => self.canonical_action_clear_pins(),
                CanonicalAction::ConfirmSubmission => self.canonical_action_confirm_submission(),
                CanonicalAction::CancelSubmission => self.canonical_action_cancel_submission(),
                CanonicalAction::Paste => self.canonical_action_paste(),
                CanonicalAction::CopyEntry(entry_id) => self.canonical_action_copy_entry(entry_id),
                CanonicalAction::CutEntry(entry_id) => self.canonical_action_cut_entry(entry_id),
            }
        }
    }

    // --- Face navigation and the branch-merge face ---

    pub(crate) fn canonical_action_select_index(&mut self, id: String) {
        if let Some(name) = self.index.canonical_index_names.get(&id).cloned() {
            self.note_recent("index", &id, &name, "");
        }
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
            self.index.canonical_enter_branch("main".to_string());
            self.canonical_leave_entry_wall();
            self.change_version = None;
        }
    }

    fn canonical_action_wall_select_index(
        &mut self,
        id: String,
        mods: egui::Modifiers,
        order: Vec<String>,
    ) {
        // The wall selection alone (user ruling
        // 2026-12-06 21:42): no open, no session
        // clearing — the drill opens on the
        // card's double click (SelectIndex) only.
        // The click itself runs the shared wall model
        // (select.rs): plain single-selects, Ctrl
        // toggles, Shift ranges over the display
        // order — the anchor field above is the
        // model's anchor, canonical_wall_multi its
        // set (user report 2026-12-15).
        apply_wall_select(
            &mut self.index.canonical_wall_selected_id,
            &mut self.index.canonical_wall_multi,
            &order,
            &id,
            mods,
        );
    }

    pub(super) fn canonical_leave_entry_wall(&mut self) {
        // Audit B11: leaving the wall cancels an in-flight
        // insert pick — say so instead of dropping it silently.
        if self.index.canonical_pick_open {
            self.msg = "已取消插入选页".to_string();
        }
        self.page_ref.target.leave_workspace();
        self.index.canonical_entry_anchor = None;
        self.index.canonical_entry_multi.clear();
        self.index.canonical_entry_press = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
    }

    pub(crate) fn canonical_entry_wall_active(&self) -> bool {
        self.index.page == IndexPage::Details && self.index.canonical_merge.is_none()
    }

    pub(crate) fn open_history_pins(&mut self) {
        self.navigate_index_page(IndexPage::History);
        self.index.history_pins = true;
    }

    pub(crate) fn navigate_index_page(&mut self, page: IndexPage) {
        if page != IndexPage::Details {
            self.canonical_leave_entry_wall();
        }
        self.index.route_to(page);
    }

    fn canonical_action_open_merge_face(&mut self) {
        self.open_canonical_merge_face();
    }

    fn canonical_action_merge_pick_source(&mut self, source: String) {
        if let Some(merge) = &mut self.index.canonical_merge {
            merge.source_branch = source;
            merge.plan = None;
            merge.resolutions.clear();
        }
    }

    fn canonical_action_merge_resolve(&mut self, entry_id: String, choice: String) {
        if let Some(merge) = &mut self.index.canonical_merge {
            merge.resolutions.insert(entry_id, choice);
        }
    }

    fn canonical_action_merge_execute(&mut self) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let Some(merge) = self.index.canonical_merge.clone() else { return };
        if merge.source_branch.is_empty() {
            return;
        }
        // Conflict choices are only valid for the heads shown in the preview.
        let fresh = match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/merge-plan"),
            Some(json!({
                "target_branch": self.index.canonical_branch,
                "source_branch": merge.source_branch,
            })),
        ) {
            Ok(v) if v["plan"].is_object() => v["plan"].clone(),
            Ok(_) => {
                self.msg = "无法读取合并预览，请重新选择来源分支".to_string();
                return;
            }
            Err(e) => {
                self.msg = format!("无法确认分支状态，未执行合并：{e}");
                return;
            }
        };
        if merge.plan.as_ref() != Some(&fresh) {
            if let Some(current) = &mut self.index.canonical_merge {
                current.plan = Some(fresh);
                current.resolutions.clear();
            }
            self.msg = "分支内容已变更，已更新预览，请重新确认合并".to_string();
            return;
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
                "expected_heads": [fresh["target_head"], fresh["source_head"]],
            })),
        ) {
            Ok(v) if !v["outcome"].is_object() => {
                self.msg = "合并结果未确认：服务器未返回合并结果，请刷新后核对".to_string();
            }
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

    // --- Index management, branches and the re-pick seat ---

    fn canonical_action_re_pick_entry(&mut self, indexes: &[Value]) {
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
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        if self.build_index.is_some() {
            self.msg = "已有选页会话进行中，请先完成或取消它".to_string();
            return;
        }
        let stored = match self.canonical_read_head(&index_id) {
            Ok((stored, _)) => stored,
            Err(e) => {
                self.msg = format!("无法读取当前条目，未开始重选：{e}");
                return;
            }
        };
        let index_name = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|ix| s(ix, "name"))
            .unwrap_or_default();
        self.navigate_index_page(IndexPage::Details);
        self.canonical_leave_entry_wall();
        self.change_version = None;
        self.insert_pick = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
        self.build_index = Some(BuildIndexSession {
            pending_shell: None,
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

    fn canonical_action_open_index_manage(&mut self, index_id: String, kind: CanonicalIndexManageKind, indexes: &[Value]) {
        // Snapshot the index's stored fields from
        // the list this frame already read; the
        // dialog edits the snapshot and a confirm
        // writes the whole record back (line DF4).
        let Some(record) = indexes.iter().find(|ix| s(ix, "id") == index_id) else { return };
        self.index.canonical_index_manage = Some(CanonicalIndexManage {
            index_id,
            kind,
            name: s(record, "name"),
            folder_id: s(record, "folder_id"),
            note: s(record, "note"),
            delete_ids: Vec::new(),
        });
    }

    fn canonical_action_confirm_index_manage(&mut self) {
        let Some(manage) = self.index.canonical_index_manage.take() else { return };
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

    fn canonical_action_reseat_indexes(&mut self, order: Vec<String>) {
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

    fn canonical_action_move_index_to_folder(&mut self, folder_id: String) {
        let Some(mut manage) = self.index.canonical_index_manage.take() else { return };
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

    fn canonical_action_confirm_delete_index(&mut self) {
        let Some(manage) = self.index.canonical_index_manage.take() else { return };
        let ids = if manage.delete_ids.is_empty() {
            vec![manage.index_id.clone()]
        } else {
            manage.delete_ids.clone()
        };
        let mut failures: Vec<String> = Vec::new();
        let mut deleted: Vec<String> = Vec::new();
        for id in &ids {
            match self.call_work("DELETE", &format!("/v1/module-indexes/{id}"), None) {
                Ok(_) => deleted.push(id.clone()),
                Err(e) => failures.push(e),
            }
        }
        if !deleted.is_empty() {
            // Soft delete (ruling 2026-12-21): the index
            // lands in the bin's 索引 folder — mark the bin
            // stale so its next entry re-reads, partial
            // failures included (the deleted ones landed).
            self.trash.loaded = false;
            self.changed(Change::Trash);
            // 搜索页武装的同一确认（旧尾 T2）：已删索引的
            // 搜索命中摘除、位置选择清空（部分失败时已删
            // 的同样失效，故不挂在全成功分支下）；在 #20
            // 武装时命中含该索引亦同一事实。
            let before = self.workspace_controls.search_hits.len();
            self.workspace_controls.search_hits.retain(|hit| {
                !matches!(
                    &hit.target,
                    crate::workspace_controls::SearchTarget::Index(id)
                        if deleted.contains(id)
                )
            });
            if self.workspace_controls.search_hits.len() != before {
                self.workspace_controls.search_anchor = None;
                self.workspace_controls.search_multi.clear();
            }
        }
        if failures.is_empty() {
            {
                if self.index.canonical_wall_selected_id.as_ref().is_some_and(|x| deleted.contains(x)) {
                    self.index.canonical_wall_selected_id = None;
                }
                self.index
                    .canonical_wall_multi
                    .retain(|x| !deleted.contains(x));
                if self.index.canonical_selected_id.as_ref().is_some_and(|x| deleted.contains(x)) {
                    self.index.canonical_selected_id = None;
                    self.index.canonical_branch = "main".to_string();
                    self.index.canonical_branch_create = None;
                    self.index.route_to(crate::index::IndexPage::Details);
                    self.index.canonical_pick_open = false;
                    self.index.canonical_pick_selection.clear();
                            self.change_version = None;
                    self.page_ref.target.leave_workspace();
                }
                self.msg = if deleted.len() > 1 {
                    format!("已移入回收站 {} 个索引", deleted.len())
                } else {
                    "索引已移入回收站".to_string()
                };
            }
        } else {
            self.msg = format!("删除失败：{}", failures.join("；"));
            if deleted.is_empty() {
                self.index.canonical_index_manage = Some(manage);
            }
        }
    }

    fn canonical_action_cancel_index_manage(&mut self) {
        self.index.canonical_index_manage = None;
    }

    fn canonical_action_switch_branch(&mut self, name: String) {
        // The header branch menu's pick (line
        // YT): entering the branch ends the old
        // branch's sessions (the IndexState
        // helper carries that clearing) and the
        // activation target leaves with them —
        // its rows name the old branch's entries.
        if self.index.canonical_branch != name {
            let page = self.index.page;
            self.index.canonical_enter_branch(name);
            self.index.route_to(page);
            self.canonical_leave_entry_wall();
        }
    }

    fn canonical_action_open_branch_create(&mut self, existing: Vec<String>) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        self.index.canonical_branch_create = Some(CanonicalBranchCreate {
            index_id,
            from_branch: self.index.canonical_branch.clone(),
            from_commit: None,
            name: String::new(),
            existing,
        });
    }

    fn canonical_action_confirm_branch_create(&mut self) {
        let Some(dialog) = self.index.canonical_branch_create.take() else { return };
        let name = dialog.name.trim().to_string();
        if name.is_empty() {
            self.msg = "分支名称不能为空".to_string();
            self.index.canonical_branch_create = Some(dialog);
            return;
        }
        // Branch names ride as a single raw URL path segment
        // (audit B8): %, spaces, & and friends would make the
        // branch unreadable after creation.
        if !canonical_branch_name_valid(&name) {
            self.msg = "分支名称不能包含空格、%、&、/、?、#、+、= 或控制字符".to_string();
            self.index.canonical_branch_create = Some(dialog);
            return;
        }
        if dialog.existing.iter().any(|n| n == &name) {
            self.msg = format!("分支「{name}」已存在");
            self.index.canonical_branch_create = Some(dialog);
            return;
        }
        let body = match &dialog.from_commit {
            Some(commit) => json!({"name":name,"from_commit":commit}),
            None => canonical_branch_create_body(&name, &dialog.from_branch),
        };
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{}/branches", dialog.index_id),
            Some(body),
        ) {
            Ok(v) if !canonical_response_ok_flag(&v) => {
                self.msg = "创建分支结果未确认：服务器未确认，请刷新后核对".to_string();
                self.index.canonical_branch_create = Some(dialog);
            }
            Ok(_) => {
                // A created branch is entered at
                // once: it forks the branch the
                // user was looking at, so the
                // face shows the same rows — now
                // standing on the new branch, and
                // the next commit lands there.
                let page = self.index.page;
                self.index.canonical_enter_branch(name.clone());
                self.index.route_to(page);
                self.canonical_leave_entry_wall();
                self.msg = format!("已创建分支「{name}」");
            }
            Err(e) => {
                self.msg = format!("创建分支失败：{e}");
                self.index.canonical_branch_create = Some(dialog);
            }
        }
    }

    fn canonical_action_cancel_branch_create(&mut self) {
        self.index.canonical_branch_create = None;
    }

    // --- Entry cards: target, policy, order, replace, insert ---

    fn canonical_action_activate_card(&mut self, entry_id: String) {
        let list = self.canonical_list_id();
        self.page_ref.target.activate_card(list, entry_id);
    }

    fn canonical_action_clear_target(&mut self) {
        self.index.canonical_entry_anchor = None;
        self.index.canonical_entry_multi.clear();
        self.page_ref.target.clear();
    }

    fn canonical_action_toggle_policy(&mut self, i: usize) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let (stored, resolved) = self.canonical_head_entries(&index_id);
        if i >= stored.len() {
            return;
        }
        // Handler guard (the card already greys the toggle
        // out): a single-page entry is locked to its source
        // version by construction, so releasing it to
        // follow-latest can only fail at the core commit.
        // Refuse here, in words, with nothing written.
        if qimu_core::module_model::entry_single_page(&s(&stored[i], "entry_json")).is_some() {
            self.say(tr("单页引用已锁定来源版本，请先恢复整组引用"));
            return;
        }
        let pairs = canonical_pair_entries(&stored, &resolved);
        let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        rows[i] = canonical_toggled_entry(&pairs[i].0, &pairs[i].1);
        // Releasing to follow-latest must PRESENT the
        // newest formal version (user report 2026-12-24:
        // clicking 保持最新 left the thumbnail and the
        // quick strip's current frame on the old version).
        // Follow-latest resolution stands behind the
        // module's in-use pin and the presentation
        // language, so a pin on an older version — or a
        // newest formal carrying no group in the
        // presentation language — resolves straight back
        // to the old version and the click looks dead.
        // Mirror ChangeVersion's landing rule (2026-12-22,
        // same symptom): when latest would not present
        // the newest formal, lock onto it instead and say
        // why, so cover, tiles and current frame move to
        // the newest version in the same commit.
        let mut blocked_note: Option<String> = None;
        if !entry_policy_is_latest(&s(&stored[i], "policy_json")) {
            let module_id = canonical_entry_module_id(&stored[i]);
            let detail = self
                .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            if let Some(latest) = canonical_latest_formal(&versions) {
                let pinned = detail
                    .as_ref()
                    .and_then(|d| d.get("module"))
                    .and_then(|m| m.get("pinned_in_use_version_id"))
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string);
                let pin_blocks = pinned.as_deref().is_some_and(|p| p != latest);
                let lang = self.pref_lang();
                let lang_blocks = !lang.is_empty() && {
                    let pages = self
                        .call_work(
                            "GET",
                            &format!("/v1/module-versions/{latest}/pages?language={lang}"),
                            None,
                        )
                        .ok();
                    pages
                        .as_ref()
                        .map(|p| s(p, "language"))
                        .is_some_and(|landed| {
                            !landed.is_empty()
                                && landed.to_ascii_lowercase() != lang.to_ascii_lowercase()
                        })
                };
                // Locking onto the newest formal needs its
                // fixed slot free; a sibling already pinning
                // it would refuse the whole commit, so keep
                // follow-latest then (the sibling already
                // presents that version on this index).
                let sibling_pins_latest = stored.iter().enumerate().any(|(j, e)| {
                    j != i
                        && canonical_entry_module_id(e) == module_id
                        && !entry_policy_is_latest(&s(e, "policy_json"))
                        && s(e, "version_id") == latest
                });
                if (pin_blocks || lang_blocks) && !sibling_pins_latest {
                    let latest_number = versions
                        .iter()
                        .find(|v| s(v, "id") == latest)
                        .map(|v| s(v, "number"))
                        .unwrap_or_default();
                    rows[i]["version_id"] = json!(latest);
                    rows[i]["policy_json"] = json!("{\"mode\":\"locked\"}");
                    let mut payload: Value = serde_json::from_str(
                        &canonical_patch_payload_version(
                            &s(&rows[i], "entry_json"),
                            &latest,
                        ),
                    )
                    .unwrap_or_else(|_| json!({}));
                    if let Some(obj) = payload.as_object_mut() {
                        obj.remove("page_order");
                    }
                    rows[i]["entry_json"] = json!(payload.to_string());
                    blocked_note = Some(if pin_blocks {
                        format!(
                            "已切换到最新版 v{latest_number} 并锁定：模块在用版本钉在旧版，保持最新会被钉版挡住；到模块版本管理取消在用钉版后可再点保持最新"
                        )
                    } else {
                        format!(
                            "已切换到最新版 v{latest_number} 并锁定：最新版没有当前语言组，保持最新会落回旧版"
                        )
                    });
                }
            }
        }
        if self.canonical_commit_entries(&index_id, rows, "切换条目策略") {
            if let Some(note) = blocked_note {
                self.say(&note);
            }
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

    fn canonical_action_move_entry(&mut self, i: usize, up: bool) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let (stored, _) = self.canonical_head_entries(&index_id);
        if i >= stored.len() || (up && i == 0) || (!up && i + 1 >= stored.len()) {
            return;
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

    /// The entry batch drag's landing (tail line A): the
    /// dragged positions reseat as one block in front of
    /// seam `to` (pre-move coordinates), through the same
    /// full-order commit + history record as MoveEntry.
    /// A drop that lands the batch back on its standing
    /// order stays silent.
    fn canonical_action_move_entries_to(&mut self, positions: Vec<usize>, to: usize) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let (stored, _) = self.canonical_head_entries(&index_id);
        if positions.is_empty()
            || to > stored.len()
            || positions.iter().any(|p| *p >= stored.len())
        {
            return;
        }
        // The shared batch reseat (drag.rs) over entry
        // ids: the batch keeps display order and lands as
        // one block in front of the seam's entry (None =
        // the list end); a no-change landing is None.
        let order: Vec<String> = stored.iter().map(canonical_entry_id).collect();
        let batch: Vec<String> =
            positions.iter().map(|p| order[*p].clone()).collect();
        let before = order.get(to).map(String::as_str);
        let Some(new_order) = batch_reseat_order(&order, &batch, before) else {
            return;
        };
        let next: Vec<Value> = new_order
            .iter()
            .map(|id| {
                let at = order.iter().position(|x| x == id).unwrap_or(0);
                canonical_commit_row(&stored[at])
            })
            .collect();
        if self.canonical_commit_entries(&index_id, next, "调整条目顺序") {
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

    fn select_index_page(&mut self, entry_id: &str, version_id: &str, slot: Option<usize>) {
        let Some(index) = self.index.canonical_selected_id.clone() else { return };
        let (stored, resolved) = self.canonical_head_entries(&index);
        let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else { return };
        let Some(current) = resolved.iter().find(|e| canonical_entry_id(e) == entry_id
            && s(e, "version_id") == version_id) else {
            self.say("来源版本已变化，请刷新后重试");
            return;
        };
        let lang = s(current, "language");
        let mut rows: Vec<_> = stored.iter().map(canonical_commit_row).collect();
        let mut payload = canonical_entry_payload(&stored[pos]);
        let Some(obj) = payload.as_object_mut() else { return };
        obj.remove("page_order");
        let label = if let Some(slot) = slot {
            let response = match self.call_work("GET",
                &format!("/v1/module-versions/{version_id}/pages?language={lang}"), None) {
                Ok(value) => value,
                Err(err) => { self.say(err); return; }
            };
            let (actual, _, pages) = crate::content_detail::canonical_pages_from(&response);
            let Some(page) = pages.get(slot).filter(|_| actual == lang) else {
                self.say("找不到来源页面，请刷新后重试");
                return;
            };
            obj.insert("single_page".into(), json!({
                "page_id": page.id, "reference_id": page.reference_id,
                "group_id": page.group_id, "slot": slot,
            }));
            "仅引用此页"
        } else {
            obj.remove("single_page");
            "恢复整组引用"
        };
        rows[pos]["version_id"] = json!(version_id);
        rows[pos]["language"] = json!(lang);
        // The locked spelling every other canonical writer
        // uses; "fixed" was this seat's own dialect.
        rows[pos]["policy_json"] = json!(r#"{"mode":"locked"}"#);
        rows[pos]["entry_json"] = json!(payload.to_string());
        // Target-slot pre-check, in words: narrowing to a
        // page another single-page entry already references,
        // or restoring the whole group while a fixed entry
        // of this version stands, would only fail at the
        // core commit with its raw slot error. Key the
        // candidate row by the stored construction (the
        // payload's module ID backfilled for the read, as
        // the clipboard candidate does) and refuse before
        // anything is written. The entry itself never
        // blocks its own move.
        let mut candidate = rows[pos].clone();
        let mut candidate_payload = canonical_entry_payload(&candidate);
        if candidate_payload
            .get("module_id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.is_empty())
        {
            if let Some(object) = candidate_payload.as_object_mut() {
                object.insert(
                    "module_id".to_string(),
                    json!(canonical_entry_module_id(&stored[pos])),
                );
                candidate["entry_json"] = json!(candidate_payload.to_string());
            }
        }
        let target = canonical_stored_entry_slot(&candidate);
        let held_by_sibling = stored
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != pos)
            .any(|(_, entry)| canonical_stored_entry_slot(entry) == target);
        if held_by_sibling {
            if slot.is_some() {
                self.say(tr("这一页已被本索引的另一条单页引用占用，未做修改"));
            } else {
                self.say(tr("该版本的整组引用已在本索引中，未做修改"));
            }
            return;
        }
        if self.canonical_commit_entries(&index, rows, label) {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(&index, &branch);
            self.canonical_record_entry_history(vec![(index, branch, stored, after)]);
            self.say(format!("已{label}，来源模块保持不变"));
        }
    }

    fn set_index_page_order(&mut self, entry_id: &str, version_id: &str, order: Vec<usize>) {
        let Some(index) = self.index.canonical_selected_id.clone() else { return };
        let (stored, resolved) = self.canonical_head_entries(&index);
        let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else {
            self.say("索引条目已变化，请重新打开后再调整页序");
            return;
        };
        if !resolved.iter().any(|e| canonical_entry_id(e) == entry_id && s(e, "version_id") == version_id) {
            self.say("模块版本已变化，请重新调整页序");
            return;
        }
        // Handler guard (the card hides the order seats on
        // a single-page entry): a whole-group page order on
        // a single-page reference can only fail at the core
        // commit. Refuse here, in words, nothing written.
        if qimu_core::module_model::entry_single_page(&s(&stored[pos], "entry_json")).is_some() {
            self.say(tr("单页引用不能设置整组页序，请先恢复整组引用"));
            return;
        }
        let mut rows: Vec<_> = stored.iter().map(canonical_commit_row).collect();
        let mut payload = canonical_entry_payload(&stored[pos]);
        let Some(obj) = payload.as_object_mut() else { return };
        if order.iter().copied().eq(0..order.len()) {
            obj.remove("page_order");
        } else {
            obj.insert("page_order".into(), json!(order));
        }
        rows[pos]["entry_json"] = json!(payload.to_string());
        if self.canonical_commit_entries(&index, rows, "调整索引内页序") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(&index, &branch);
            self.canonical_record_entry_history(vec![(index, branch, stored, after)]);
            self.say("已保存当前索引的页序，原模块未改动");
        }
    }

    pub(in crate::index) fn canonical_action_delete_entry(&mut self, i: usize) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let (stored, _) = self.canonical_head_entries(&index_id);
        if i >= stored.len() {
            return;
        }
        // The whole multi-selection goes in one commit
        // when the acted-on card belongs to it (tail line
        // A); a card outside the selection deletes alone.
        let removed_ids =
            self.canonical_entry_batch_ids(&canonical_entry_id(&stored[i]), &stored);
        let rows: Vec<Value> = stored
            .iter()
            .filter(|e| !removed_ids.contains(&canonical_entry_id(e)))
            .map(canonical_commit_row)
            .collect();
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
            for removed_id in &removed_ids {
                self.page_ref.target.reference_deleted(&list, removed_id);
            }
            selection_remove(
                &mut self.index.canonical_entry_anchor,
                &mut self.index.canonical_entry_multi,
                &removed_ids,
            );
        }
    }

    fn canonical_action_open_replace(&mut self, entry_id: String) {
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

    fn canonical_action_open_version(&mut self, entry_id: String) {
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

    fn canonical_action_open_pick(&mut self) {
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

    fn canonical_action_confirm_pick(&mut self) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let list_id = self.canonical_list_id();
        let anchor = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Seam(anchor) if anchor.list == list_id => anchor.clone(),
            _ => {
                self.msg = "插入失败：没有激活的插入缝".to_string();
                return;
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
                return;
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
            return;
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

    fn canonical_action_import_ppt_at_seam(&mut self) {
        // Line ZA, the composition's first half:
        // capture the seam this strip stands on
        // and the open index as a ticket, then
        // start the standing import funnel in
        // exactly the form the index side's own
        // picker entry runs it (folder-less
        // modules, per-page with complete version
        // reuse, as in
        // act_import_ppt_for_index / the #20
        // wall drop). The import's terminal beat
        // reads the ticket and runs the standing
        // insertion; nothing here imports or
        // inserts by itself.
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return;
        };
        let anchor = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Seam(anchor)
                if anchor.list == self.canonical_list_id() =>
            {
                anchor.clone()
            }
            _ => {
                self.msg = "插入失败：没有激活的插入缝".to_string();
                return;
            }
        };
        if !self.need_identity_local("导入 PPT") {
            return;
        }
        if self.importing.is_some() {
            self.msg = "正在导入，请稍候…".to_string();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PowerPoint", &["pptx"])
            .pick_file()
        else {
            return;
        };
        self.index.canonical_import_insert =
            Some(CanonicalImportInsert { index_id, anchor });
        self.import_ppt_path_scoped(path, None, None, None);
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

    fn canonical_action_change_version(&mut self, entry_id: String, version_id: String) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            self.msg = "更换版本失败：当前没有打开的索引".to_string();
            return;
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else {
            self.msg = "更换版本失败：条目已不在当前索引中".to_string();
            return;
        };
        // Handler guard (the card disables its version
        // seats on a single-page entry; the change-version
        // session confirm lands here too): the single-page
        // reference names a page of its source version, so
        // moving the entry to another version would strand
        // it. Refuse here, in words, nothing written — a
        // standing session stays unspent and can cancel.
        if qimu_core::module_model::entry_single_page(&s(&stored[pos], "entry_json")).is_some() {
            self.say(tr("单页引用已锁定来源版本，如需更换版本请先恢复整组引用"));
            return;
        }
        let module_id = canonical_entry_module_id(&stored[pos]);
        let detail = self
            .call_work("GET", &format!("/v1/modules/{module_id}"), None)
            .ok();
        let versions = detail
            .as_ref()
            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let Some(latest) = canonical_latest_formal(&versions) else {
            self.msg = "更换版本失败：该模块没有正式版".to_string();
            return;
        };
        // The landing rule: the latest formal follows
        // latest; anything older pins (fixed-purity:
        // the picker only offers formals). But an
        // explicit pick must PRESENT the picked version
        // (user report 2026-12-22: picking the newest
        // formal on #31 confirmed and returned, yet the
        // entry still showed the old version): follow-
        // latest resolution stands behind the module's
        // in-use pin and the presentation language, so
        // converting the pick to latest let a pin on an
        // older version — or a newest formal carrying no
        // group in the presentation language — resolve
        // straight back to the old version. When latest
        // would not present the pick, the pick locks.
        let pinned = detail
            .as_ref()
            .and_then(|d| d.get("module"))
            .and_then(|m| m.get("pinned_in_use_version_id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let pin_blocks = pinned.as_deref().is_some_and(|p| p != version_id);
        let lang = self.pref_lang();
        let lang_blocks = version_id == latest && !lang.is_empty() && {
            let pages = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}/pages?language={lang}"),
                    None,
                )
                .ok();
            pages
                .as_ref()
                .map(|p| s(p, "language"))
                .is_some_and(|landed| {
                    !landed.is_empty()
                        && landed.to_ascii_lowercase() != lang.to_ascii_lowercase()
                })
        };
        let policy = if version_id == latest && !pin_blocks && !lang_blocks {
            "{\"mode\":\"latest\"}"
        } else {
            "{\"mode\":\"locked\"}"
        };
        let mut row = canonical_commit_row(&stored[pos]);
        row["version_id"] = json!(version_id);
        row["policy_json"] = json!(policy);
        // The custom page order names the OLD version's
        // language group; carrying it onto the new
        // version can fail core validation (length
        // mismatch) and refuse the whole change.
        let mut payload: Value = serde_json::from_str(&canonical_patch_payload_version(
            &s(&stored[pos], "entry_json"),
            &version_id,
        ))
        .unwrap_or_else(|_| json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("page_order");
        }
        row["entry_json"] = json!(payload.to_string());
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

    // --- History, pins, submission and the clipboard seats ---

    fn canonical_action_open_history(&mut self, commit_id: String) {
        self.navigate_index_page(IndexPage::History);
        self.index.history_commit = commit_id;
        self.index.canonical_compare = None;
    }

    fn canonical_action_toggle_compare_pick(&mut self, commit_id: String) {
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

    fn canonical_action_open_compare(&mut self) {
        if self.index.canonical_compare_picks.len() == 2 {
            let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
            // The graph includes both merge parents, newest first. Its row
            // order breaks ties for commits made in the same millisecond.
            let graph = match self.call_work(
                "GET", &format!("/v1/module-indexes/{index_id}/commit-graph"), None,
            ) {
                Ok(graph) => graph,
                Err(e) => {
                    self.msg = format!("无法读取提交顺序：{e}");
                    return;
                }
            };
            let first = self.index.canonical_compare_picks[0].clone();
            let second = self.index.canonical_compare_picks[1].clone();
            let position = |id: &str| {
                graph["commits"].as_array()?.iter().position(|c| c["id"].as_str() == Some(id))
            };
            let (Some(a), Some(b)) = (position(&first), position(&second)) else {
                self.msg = "找不到所选提交，请重新选择".to_string();
                return;
            };
            self.index.canonical_compare = Some(if a > b {
                (first, second)
            } else {
                (second, first)
            });
        }
    }

    fn canonical_action_close_compare(&mut self) {
        self.index.canonical_compare = None;
    }

    fn canonical_action_publish_pins(&mut self, commit_id: String, strategy: Option<String>) {
        // Default tier is 始终最新 (ruling 2026-12-20): a
        // publish that names no strategy publishes as latest
        // explicitly instead of leaving the stored policy to
        // decide silently (audit B4).
        let strategy = strategy.unwrap_or_else(|| "latest".to_string());
        let body = json!({ "commit_id": commit_id, "publish_strategy": strategy });
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/pins"),
            Some(body),
        ) {
            Ok(v) if canonical_publish_response_ok(&v, &commit_id, Some(&strategy)) => {
                self.msg = "已发布到钉板".to_string();
            }
            Ok(_) => {
                self.msg = "发布结果未确认：服务器未返回钉板信息，请刷新后核对".to_string();
            }
            Err(e) => self.msg = format!("发布失败：{e}"),
        }
    }

    fn canonical_action_clear_pins(&mut self) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        match self.call_work("DELETE", &format!("/v1/module-indexes/{index_id}/pins"), None) {
            Ok(v) if canonical_response_ok_flag(&v) => self.msg = "钉板已清除".to_string(),
            Ok(_) => self.msg = "清除结果未确认：服务器未确认，请刷新后核对".to_string(),
            Err(e) => self.msg = format!("清除钉板失败：{e}"),
        }
    }

    fn canonical_action_confirm_submission(&mut self) {
        let Some(submission) = self.index.canonical_submission.take() else { return };
        // Index road = 发布到组织 (review, then an admin
        // shelves it); module/version road = 提交新版本.
        // Every message below follows that split (B10).
        let is_index = matches!(
            submission.target,
            CanonicalSubmissionTarget::Index { .. }
        );
        let verb = if is_index { "发布" } else { "提交" };
        // A failed publish-source read blocks confirmation
        // (audit B5): the dialog shows the error and the
        // default source was never silently changed.
        if is_index && !self.index.submission_source_error.is_empty() {
            self.msg = format!(
                "发布来源读取不完整：{}。请取消后重试。",
                self.index.submission_source_error
            );
            self.index.canonical_submission = Some(submission);
            return;
        }
        // The review gates stand at the send, in
        // review.rs's posture: they speak through
        // msg and the dialog reopens with the
        // choices intact — nothing is half-sent.
        let gate = if is_index { "发布到组织" } else { "提交新版本" };
        if !self.require_org_online(gate) || !self.need_identity(gate) {
            self.index.canonical_submission = Some(submission);
            return;
        }
        // The title is the one required word (line T7):
        // refuse a blank one here, before packaging, with
        // the dialog left standing — never a package the
        // review queues cannot name.
        if !canonical_submission_title_ok(&submission.title) {
            self.msg = format!("{verb}失败：请填写{verb}标题");
            self.index.canonical_submission = Some(submission);
            return;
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
            CanonicalSubmissionTarget::Module { module_id } => l
                .build_module_submission_package_language(
                    module_id,
                    None,
                    Some(submission.page_set_language.as_str())
                        .filter(|s| !s.is_empty()),
                ),
            CanonicalSubmissionTarget::Version {
                module_id,
                version_id,
            } => l.build_module_submission_package_language(
                module_id,
                Some(version_id.as_str()),
                Some(submission.page_set_language.as_str())
                    .filter(|s| !s.is_empty()),
            ),
        });
        let (manifest, files) = match package {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                self.msg = format!("{verb}组包失败：{e}");
                self.index.canonical_submission = Some(submission);
                return;
            }
            None => {
                self.msg = format!("{verb}失败：本地库未打开");
                self.index.canonical_submission = Some(submission);
                return;
            }
        };
        // The comparison baseline is the published pin
        // board's frozen manifest on THIS machine — not
        // the last organization submission (audit B4).
        // Missing and read-failed are stated in the
        // summary, never silently omitted.
        let (baseline, baseline_note) = match &submission.target {
            CanonicalSubmissionTarget::Index { index_id, .. } => {
                match self.local.as_ref().map(|local| {
                    local
                        .lock_timed("submission_baseline")
                        .read_module_index_frozen_manifest(index_id)
                }) {
                    Some(Ok(Some(manifest))) => (Some(manifest), None),
                    Some(Ok(None)) => (
                        None,
                        Some(
                            "对比已发布钉板：无对比基线（本机尚无钉板冻结清单，未做增删改对比）"
                                .to_string(),
                        ),
                    ),
                    Some(Err(e)) => (
                        None,
                        Some(format!(
                            "对比已发布钉板：冻结清单读取失败，未能对比（{e}）"
                        )),
                    ),
                    None => (
                        None,
                        Some(
                            "对比已发布钉板：本地库未打开，未能对比".to_string(),
                        ),
                    ),
                }
            }
            _ => (None, None),
        };
        let check = match submission_preflight(
            &manifest,
            baseline.as_ref(),
            baseline_note.as_deref(),
        ) {
            Ok(summary) => summary,
            Err(reason) => {
                self.msg = format!("{verb}前检查失败：{reason}");
                self.index.submission_preview = None;
                self.index.submission_check.clear();
                self.index.canonical_submission = Some(submission);
                return;
            }
        };
        // Kept typed for the pending cache conversion
        // recorded at send time (line C).
        let typed_manifest = manifest.clone();
        let manifest = match serde_json::to_value(&manifest) {
            Ok(v) => v,
            Err(e) => {
                self.msg = format!("{verb}组包失败：{e}");
                self.index.canonical_submission = Some(submission);
                return;
            }
        };
        // Rebuild at confirmation so changed content always requires a fresh preview.
        if self.index.submission_preview.as_ref() != Some(&manifest)
            || self.index.submission_check != check {
            self.index.submission_check = check;
            self.index.submission_preview = Some(manifest);
            self.index.canonical_submission = Some(submission);
            self.msg = format!("请核对本次实际{verb}内容，含所有语言组和备注");
            return;
        }
        self.index.submission_preview = None;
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
                self.index.submission_ledger = None;
                self.index.submission_check.clear();
                self.index.submission_sources.clear();
                self.index.submission_source_error.clear();
                // Pending cache conversion (line C): the
                // server now holds this package under its
                // submission id; when the my-submissions
                // sweep later reports it landed, the local
                // versions it carried convert into read-only
                // cache of the landed server versions.
                // Best-effort — the submission already
                // committed server-side.
                if let Some(local) = &self.local {
                    let _ = local
                        .record_org_cache_pending(&s(&v, "id"), &typed_manifest);
                }
                // The answer's state names the gate
                // the package entered: it waits at
                // its scope's gate, and the message
                // says which — the submitter must
                // never read a queued package as
                // landed.
                self.msg = match (is_index, s(&v, "state").as_str()) {
                    (true, "pending_dept") => {
                        "已提交审核，等待部门审核；审核通过后由管理员上架".to_string()
                    }
                    (true, "pending_admin") => {
                        "已提交审核，等待管理员审核；审核通过后由管理员上架".to_string()
                    }
                    (true, _) => "已提交审核".to_string(),
                    (false, "pending_dept") => {
                        "已提交新版本，等待部门审核".to_string()
                    }
                    (false, "pending_admin") => {
                        "已提交新版本，等待管理员审核".to_string()
                    }
                    (false, _) => "已提交新版本".to_string(),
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
                self.msg = format!("{verb}失败：{e}");
                self.index.canonical_submission = Some(submission);
            }
        }
    }

    fn canonical_action_cancel_submission(&mut self) {
        self.index.submission_preview = None;
        self.index.submission_check.clear();
        self.index.submission_sources.clear();
        self.index.submission_source_error.clear();
        self.index.canonical_submission = None;
    }

    fn canonical_action_paste(&mut self) {
        self.canonical_service_paste();
    }

    fn canonical_action_copy_entry(&mut self, entry_id: String) {
        let list = self.canonical_list_id();
        self.page_ref.target.activate_card(list, entry_id);
        self.canonical_service_copy();
    }

    fn canonical_action_cut_entry(&mut self, entry_id: String) {
        let list = self.canonical_list_id();
        self.page_ref.target.activate_card(list, entry_id);
        self.canonical_service_cut();
    }
}

// Count displayed occurrences, including repeated entries. The package also
// carries translations, but they are not extra slides in this presentation.
fn submission_preflight(
    manifest: &qimu_core::store::CanonSubmissionManifest,
    baseline: Option<&qimu_core::frozen_manifest::FrozenManifest>,
    baseline_note: Option<&str>,
) -> Result<String, String> {
    use std::collections::{BTreeSet, HashMap};
    let mut previous = HashMap::<(String, String), Vec<(String, String)>>::new();
    if let Some(old) = baseline {
        for page in &old.pages {
            // Language codes compare case-insensitively
            // (zh-CN vs zh-cn is one language, audit B7).
            previous
                .entry((page.page_id.clone(), page.language.to_ascii_lowercase()))
                .or_default()
                .push((page.content_hash.clone(), page.notes_hash.clone()));
        }
    }
    // Display languages, deduplicated case-insensitively,
    // first-seen spelling kept.
    let mut languages: Vec<&str> = Vec::new();
    for group in manifest.versions.iter().flat_map(|v| v.groups.iter()) {
        if !languages
            .iter()
            .any(|lang| lang.eq_ignore_ascii_case(&group.language))
        {
            languages.push(group.language.as_str());
        }
    }
    let mut total = 0usize;
    let mut added = 0usize;
    let mut changed = 0usize;
    let mut notes = 0usize;
    let mut missing = BTreeSet::new();
    for (pos, row) in manifest.commit.entries.iter().enumerate() {
        let entry = &row.entry;
        let version = manifest.versions.iter().find(|v| v.id == entry.version_id)
            .ok_or_else(|| format!("第 {} 项引用的版本不存在", pos + 1))?;
        let group = version.groups.iter().find(|g| g.language.eq_ignore_ascii_case(&entry.language))
            .filter(|g| !g.pages.is_empty())
            .ok_or_else(|| format!("第 {} 项缺少 {} 页面", pos + 1, entry.language))?;
        for lang in &languages {
            if !version
                .groups
                .iter()
                .any(|g| g.language.eq_ignore_ascii_case(lang) && !g.pages.is_empty())
            {
                missing.insert(format!("第 {} 项缺 {}", pos + 1, lang));
            }
        }
        for page in &group.pages {
            if page.content_hash.is_empty() || page.fingerprint.is_empty() {
                return Err(format!("第 {} 项有页面缺少内容或指纹", pos + 1));
            }
            total += 1;
            if !page.notes_text.trim().is_empty() { notes += 1; }
            let key = (
                page.source_page_id.clone(),
                group.language.to_ascii_lowercase(),
            );
            match previous.get_mut(&key).and_then(|rows| rows.pop()) {
                Some((hash, script)) => {
                    if hash != page.content_hash || script != qimu_core::frozen_manifest::notes_hash(&page.notes_text) {
                        changed += 1;
                    }
                }
                None => added += 1,
            }
        }
    }
    if total == 0 { return Err("演示没有可用页面".into()); }
    let langs = languages.join("、");
    let mut summary = format!("共 {total} 页 · 语言 {langs} · 含备注 {notes} 页");
    if baseline.is_some() {
        let removed: usize = previous.values().map(Vec::len).sum();
        summary.push_str(&format!(
            "\n对比已发布钉板（本机冻结清单）：新增 {added} 页 · 删除 {removed} 页 · 修改 {changed} 页"
        ));
    } else if let Some(note) = baseline_note {
        summary.push_str(&format!("\n{note}"));
    }
    if !missing.is_empty() {
        summary.push_str(&format!("\n译文不全：{}", missing.into_iter().collect::<Vec<_>>().join("，")));
    }
    Ok(summary)
}

#[cfg(test)]
mod submission_preflight_tests {
    use super::submission_preflight;
    use qimu_core::frozen_manifest::{FrozenManifest, FrozenManifestPage};
    use qimu_core::store::{
        CanonSubmissionCommit, CanonSubmissionEntry, CanonSubmissionGroup,
        CanonSubmissionManifest, CanonSubmissionPage, CanonSubmissionVersion,
    };

    fn page(id: &str, notes: &str) -> CanonSubmissionPage {
        CanonSubmissionPage {
            source_page_id: id.to_string(),
            fingerprint: format!("fp-{id}"),
            content_hash: format!("hash-{id}"),
            notes_text: notes.to_string(),
        }
    }

    fn version(
        id: &str,
        groups: Vec<(&str, Vec<CanonSubmissionPage>)>,
    ) -> CanonSubmissionVersion {
        CanonSubmissionVersion {
            id: id.to_string(),
            module_id: format!("m-{id}"),
            number: "1.0.0".to_string(),
            created_ms: 0,
            groups: groups
                .into_iter()
                .map(|(language, pages)| CanonSubmissionGroup {
                    language: language.to_string(),
                    pages,
                })
                .collect(),
        }
    }

    fn manifest(
        entries: Vec<(&str, &str)>,
        versions: Vec<CanonSubmissionVersion>,
    ) -> CanonSubmissionManifest {
        CanonSubmissionManifest {
            format: 2,
            index_name: "演示".to_string(),
            commit: CanonSubmissionCommit {
                branch: "main".to_string(),
                message: String::new(),
                entries: entries
                    .into_iter()
                    .map(|(version_id, language)| CanonSubmissionEntry {
                        entry: qimu_core::module_model::ModuleIndexEntry {
                            version_id: version_id.to_string(),
                            language: language.to_string(),
                            policy_json: String::new(),
                            entry_json: String::new(),
                        },
                    })
                    .collect(),
            },
            modules: Vec::new(),
            versions,
        }
    }

    #[test]
    fn language_case_difference_is_not_missing_translation() {
        // Entry presents zh-CN, the version's group is
        // spelled zh-cn, and en stands beside it: no
        // 译文不全 may be reported (audit B7).
        let m = manifest(
            vec![("v1", "zh-CN")],
            vec![version(
                "v1",
                vec![
                    ("zh-cn", vec![page("p1", "讲稿"), page("p2", "")]),
                    ("en", vec![page("p3", "")]),
                ],
            )],
        );
        let summary = submission_preflight(
            &m,
            None,
            Some("对比已发布钉板：无对比基线（本机尚无钉板冻结清单，未做增删改对比）"),
        )
        .unwrap();
        assert!(summary.contains("共 2 页"), "{summary}");
        assert!(summary.contains("含备注 1 页"), "{summary}");
        assert!(!summary.contains("译文不全"), "{summary}");
        assert!(summary.contains("无对比基线"), "{summary}");
    }

    #[test]
    fn zero_pages_is_a_hard_failure() {
        let m = manifest(vec![], vec![version("v1", vec![("zh", vec![page("p1", "")])])]);
        let err = submission_preflight(&m, None, None).unwrap_err();
        assert!(err.contains("没有可用页面"), "{err}");
        // An entry whose language group is empty also fails.
        let m = manifest(
            vec![("v1", "zh")],
            vec![version("v1", vec![("zh", vec![])])],
        );
        assert!(submission_preflight(&m, None, None).is_err());
    }

    #[test]
    fn repeated_entries_count_each_occurrence() {
        let m = manifest(
            vec![("v1", "zh"), ("v1", "zh")],
            vec![version(
                "v1",
                vec![("zh", vec![page("p1", "讲稿"), page("p2", "")])],
            )],
        );
        let summary = submission_preflight(&m, None, None).unwrap();
        assert!(summary.contains("共 4 页"), "{summary}");
        assert!(summary.contains("含备注 2 页"), "{summary}");
    }

    #[test]
    fn truly_missing_language_is_still_reported() {
        // Union semantics unchanged pending a ruling: each
        // entry is checked against every language in the
        // package, case-insensitively.
        let m = manifest(
            vec![("v1", "zh"), ("v2", "en")],
            vec![
                version("v1", vec![("zh", vec![page("p1", "")])]),
                version("v2", vec![("en", vec![page("p2", "")])]),
            ],
        );
        let summary = submission_preflight(&m, None, None).unwrap();
        assert!(summary.contains("译文不全"), "{summary}");
        assert!(summary.contains("第 1 项缺 en"), "{summary}");
        assert!(summary.contains("第 2 项缺 zh"), "{summary}");
    }

    #[test]
    fn baseline_comparison_names_the_published_board() {
        let m = manifest(
            vec![("v1", "zh-cn")],
            vec![version("v1", vec![("zh-cn", vec![page("p1", "")])])],
        );
        let baseline = FrozenManifest {
            index_id: "idx-1".to_string(),
            index_name: "演示".to_string(),
            commit_id: Some("c1".to_string()),
            requested_language: None,
            created_ms: 0,
            entries: Vec::new(),
            pages: vec![FrozenManifestPage {
                sequence: 0,
                entry_position: 0,
                page_position: 0,
                page_id: "p1".to_string(),
                reference_id: String::new(),
                // Case differs from the package group; the
                // page is the same page, not added+removed.
                language: "ZH-CN".to_string(),
                title: String::new(),
                description: String::new(),
                fingerprint: "fp-p1".to_string(),
                content_hash: "hash-p1".to_string(),
                notes_hash: qimu_core::frozen_manifest::notes_hash(""),
            }],
        };
        let summary = submission_preflight(&m, Some(&baseline), None).unwrap();
        assert!(
            summary.contains("对比已发布钉板（本机冻结清单）：新增 0 页 · 删除 0 页 · 修改 0 页"),
            "{summary}"
        );
        assert!(!summary.contains("上次本机发布"), "{summary}");
    }

    #[test]
    fn baseline_read_failure_is_stated_not_silent() {
        let m = manifest(
            vec![("v1", "zh")],
            vec![version("v1", vec![("zh", vec![page("p1", "")])])],
        );
        let summary = submission_preflight(
            &m,
            None,
            Some("对比已发布钉板：冻结清单读取失败，未能对比（boom）"),
        )
        .unwrap();
        assert!(summary.contains("读取失败，未能对比（boom）"), "{summary}");
    }
}
