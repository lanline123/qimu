use super::*;

impl App {
    /// One merge view's display line (line YU): module
    /// name, the entry's strategy and pinned number, and
    /// its language — the facts a ruling is made from. A
    /// null view (the side does not hold the entry) reads
    /// as deleted.
    fn canonical_merge_view_line(
        &mut self,
        view: &Value,
        module_names: &std::collections::HashMap<String, String>,
    ) -> String {
        if view.is_null() {
            return "（已删除）".to_string();
        }
        let module_id = s(view, "module_id");
        let name = module_names
            .get(&module_id)
            .cloned()
            .unwrap_or(module_id);
        let version_id = s(view, "version_id");
        let number = self
            .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
            .ok()
            .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
            .unwrap_or_default();
        let strategy = if entry_policy_is_latest(&s(view, "policy_json")) {
            "保持最新".to_string()
        } else if number.is_empty() {
            "固定版本".to_string()
        } else {
            format!("固定 {number}")
        };
        format!("{name} · {strategy} · {}", s(view, "language"))
    }

    /// The branch-merge face (line YU): merge another
    /// branch of this index into the working branch at
    /// entry granularity. The face is a thin shell over
    /// core's three-way plan — pick the source branch, see
    /// what settles automatically, rule on every conflict
    /// （听当前分支 / 听来源分支 / 都不要）, then land the
    /// merge as ONE commit through the merge door, which
    /// re-plans inside its own transaction: what executes
    /// is never this stale preview, and a head that moved
    /// since surfaces as a refusal, not a wrong landing.
    pub(super) fn canonical_merge_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        // 本地库操作恒显（身份模型 2026-12-20）：
        // 分支合并面不随身份/角色收起；判读单源
        // role_visibility，此处保留同一读法。
        if !self.shows_advanced(AdvancedEntry::BranchMerge) {
            self.index.canonical_merge = None;
            return;
        }
        let target_branch = self.index.canonical_branch.clone();
        ui.label(panel_title_text(format!("合并分支到「{target_branch}」")));
        let Some(branches) = self.canonical_detail_rows(
            ui, &format!("/v1/module-indexes/{index_id}/branches"),
            "branches", "分支列表读取失败",
        ) else { return };
        let others: Vec<String> = branches
            .iter()
            .filter_map(|b| b.get(0).and_then(Value::as_str).map(str::to_string))
            .filter(|name| name != &target_branch)
            .collect();
        // Load the standing pick's plan once; a failed load
        // is remembered as a failed plan, not retried per
        // frame.
        let needs_plan = self.index.canonical_merge.as_ref().is_some_and(|m| {
            m.plan.is_none() && !m.source_branch.is_empty()
        });
        if needs_plan {
            let source = self
                .index
                .canonical_merge
                .as_ref()
                .map(|m| m.source_branch.clone())
                .unwrap_or_default();
            let plan = self
                .call_work(
                    "POST",
                    &format!("/v1/module-indexes/{index_id}/branches/merge-plan"),
                    Some(json!({
                        "target_branch": target_branch,
                        "source_branch": source,
                    })),
                )
                .ok()
                .and_then(|v| v.get("plan").cloned())
                .unwrap_or_else(|| json!({ "load_failed": true }));
            if let Some(merge) = &mut self.index.canonical_merge {
                merge.plan = Some(plan);
            }
        }
        let state = self.index.canonical_merge.clone().unwrap_or(CanonicalIndexMerge {
            source_branch: String::new(),
            plan: None,
            resolutions: std::collections::HashMap::new(),
        });
        egui::ScrollArea::vertical()
            .id_salt("canonical-merge")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if others.is_empty() {
                    empty_note(ui, "这个索引还没有其他分支。新建分支并在上面改动后，可以回到这里把改动合并进当前分支。");
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(title_note_text("来源分支：".to_string()));
                    for name in &others {
                        if canonical_pill_button(ui, name, state.source_branch == *name) {
                            actions.push(CanonicalAction::MergePickSource(name.clone()));
                        }
                    }
                });
                ui.add_space(8.0);
                if state.source_branch.is_empty() {
                    empty_note(ui, "先选一个来源分支，下方会列出能自动合并的条目和需要你裁决的冲突。");
                    return;
                }
                let Some(plan) = &state.plan else {
                    ui.label(title_note_text("正在读取合并预览…".to_string()));
                    return;
                };
                if plan.get("load_failed").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "合并预览读取失败，稍后再试。");
                    return;
                }
                if plan.get("up_to_date").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "来源分支的改动已经都在当前分支里了，没有需要合并的内容。");
                    return;
                }
                let auto_count = plan
                    .get("auto_entries")
                    .and_then(Value::as_array)
                    .map_or(0, |list| list.len());
                let conflicts = plan
                    .get("conflicts")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                ui.label(title_note_text(format!(
                    "可自动合并 {auto_count} 条 · 冲突 {} 条",
                    conflicts.len()
                )));
                ui.add_space(8.0);
                for conflict in &conflicts {
                    let kind = s(conflict, "kind");
                    let kind_label = match kind.as_str() {
                        "ModifiedBoth" => "两边都改了这一条",
                        "DeletedVsModified" => "一边删了这一条、一边改了它",
                        "OrderBoth" => "两边把这一条挪到了不同位置",
                        "SlotCollision" => "两条新条目占了同一个版本位",
                        _ => "冲突",
                    };
                    ui.label(egui::RichText::new(kind_label).strong());
                    let entry_id = s(conflict, "entry_id");
                    let target_view = conflict.get("target").cloned().unwrap_or(Value::Null);
                    let source_view = conflict.get("source").cloned().unwrap_or(Value::Null);
                    ui.label(title_note_text(format!(
                        "当前分支：{}",
                        self.canonical_merge_view_line(&target_view, module_names)
                    )));
                    ui.label(title_note_text(format!(
                        "来源分支：{}",
                        self.canonical_merge_view_line(&source_view, module_names)
                    )));
                    let ruled = state.resolutions.get(&entry_id).cloned();
                    ui.horizontal(|ui| {
                        for (choice, label) in [
                            ("target", "听当前分支"),
                            ("source", "听来源分支"),
                            ("drop", "都不要"),
                        ] {
                            if canonical_pill_button(
                                ui,
                                label,
                                ruled.as_deref() == Some(choice),
                            ) {
                                actions.push(CanonicalAction::MergeResolve {
                                    entry_id: entry_id.clone(),
                                    choice: choice.to_string(),
                                });
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
                let unruled = conflicts
                    .iter()
                    .filter(|c| !state.resolutions.contains_key(&s(c, "entry_id")))
                    .count();
                ui.horizontal(|ui| {
                    if btn_default_enabled(ui, unruled == 0, "执行合并").clicked() {
                        actions.push(CanonicalAction::MergeExecute);
                    }
                    if unruled > 0 {
                        ui.label(title_note_text(format!("还有 {unruled} 条冲突未裁决")));
                    }
                    // Line YZ: no in-face back button here
                    // (ruling 2026-12-06 17:50 — the page-level
                    // back lives only on the bottom fixed bar;
                    // the merge face leaves through the header's
                    // 索引详情 pill, like every other face).
                });
            });
    }
}
