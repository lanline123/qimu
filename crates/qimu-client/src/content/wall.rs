use super::*;

// 模块墙本体：导航/主区与 canonical 模块/版本工作区（线 Q）。
// 旧文件夹流墙面已整体退役（六阶段线 R2，裁定 D1）。

impl App {
    pub(crate) fn ct_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row with the new-folder button at its right
        // end (user ruling 2026-11-24, correcting the same-day
        // removal): the button moved here from the tree's 全部 row.
        self.sr_folder_header(ui, "content");
        let mut selected = self.content.folder_filter.clone();
        // 未分类 entry (user ruling 2026-12-02): the content
        // tree carries the sentinel row like the index tree —
        // it is the explicit "no folder" target for imports
        // (selected == Some(""), read as folder_id None by the
        // import entries; see act_import_ppt). The selection
        // changes create / import targets only; what renders
        // is governed by the filter anchor below, never by
        // the selection (folder flow ruling 2026-11-24, kept
        // as the dual-state default).
        let anchor = self.content.folder_anchor.clone();
        let gestures = self.folder_tree(ui, &mut selected, true, "content", anchor.as_deref());
        // The landing is the shared outlet's now (user
        // ruling 2026-12-05): from any depth a click returns
        // to the wall and scrolls to the folder's block —
        // the 2026-11-26 deep-page discipline is superseded.
        // content_wall takes the intent later in this same
        // frame (the sidebar renders before the body).
        self.tree_click_landing(TreeDomain::Content, &gestures, selected);
    }

    pub(crate) fn ct_main_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out: a frame's form state is rendered
        // alongside &mut self, which borrowing the stack would
        // forbid. A placeholder wall frame sits in the taken
        // frame's place meanwhile — it is never rendered; the
        // taken frame is what gets drawn.
        let depth = self.content.stack.depth();
        let mut frame = self
            .content
            .stack
            .replace_top(ContentFrame::Wall(WallState::default()));
        let closed = match &mut frame {
            ContentFrame::Unit(st) => {
                self.rendering_unit = Some(st.unit_id.clone());
                if let Some(light_pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    let modal_above = light_pos + 1 < self.overlays.len();
                    let light_unit = st.unit_id.clone();
                    // Keep the Unit frame back on the stack while light_ui
                    // runs so light_ui and binding callbacks can inspect it.
                    self.content.stack.replace_top(frame);
                    if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                        let next = ui
                            .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                            .inner;
                        if let Some(back) = next {
                            let at = light_pos.min(self.overlays.len());
                            self.overlays.insert(at, back);
                        }
                    }
                    self.rendering_unit = None;
                    let _ = light_unit;
                    if let Some(unit_id) = self.pending_unit_reload.take() {
                        self.reload_unit_detail(&unit_id);
                    }
                    return;
                }
                // #101 mount: the whole page rides the ONE
                // standard body frame (line WR) — sides 22,
                // top 20, bottom 14 from body_frame itself,
                // the same seat as #30 / #20. The title row
                // and the body below it both live inside this
                // frame; the hand-composed split that stood
                // here (sides zeroed at the mount, the title
                // row and the body each re-applying their own
                // 22px inside) is retired — one margin, one
                // source.
                body_frame().show(ui, |ui| {
                    self.unit_detail(ui, st);
                });
                self.rendering_unit = None;
                st.closed
            }
            ContentFrame::Wall(_) => {
                self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
                if self.content.cache_open {
                    // The cache view replaces the wall this
                    // frame, so a scroll intent registered from
                    // the sidebar has nowhere to land: drop it
                    // rather than letting it fire when the wall
                    // comes back (direction B: only the click
                    // made while the wall shows may scroll it).
                    self.content.scroll_intent = None;
                    body_frame().show(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| self.cache_path_ui(ui));
                    });
                } else {
                    self.module_workspace_ui(ui);
                }
                false
            }
        };
        if self.content.stack.depth() == depth {
            if closed {
                self.content.stack.pop();
            } else {
                self.content.stack.replace_top(frame);
            }
        }
        if let Some(unit_id) = self.pending_unit_reload.take() {
            self.reload_unit_detail(&unit_id);
        }
        // The whole-module delete confirm stands on this
        // face (line XT-6, gap G5): the bottom bar armed it,
        // the face renders and answers it.
        self.module_delete_confirm_ui(ui);
    }

    /// The whole-module delete confirmation (line XT-6, gap
    /// G5): the bottom bar's module targets arm
    /// `module_delete_confirm` (deck_bar/delete.rs) and this
    /// face renders the US standard confirm — one module is
    /// named with its version count, several are confirmed in
    /// one merged sentence (the XT plan's wording contract).
    /// Only the confirmed answer runs the module-bin route
    /// (line XT-1) per module; successes shed their selection
    /// and drop the bin face's memo so it re-reads.
    pub(crate) fn module_delete_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(pending) = self.content.module_delete_confirm.clone() else {
            return;
        };
        let (title, body) = if pending.len() == 1 {
            let (_, name, count) = &pending[0];
            let body = if *count > 0 {
                format!(
                    "{}「{}」{} {} {}",
                    tr("模块"),
                    name,
                    tr("及其全部"),
                    count,
                    tr("个版本将整体移入回收站，可随时恢复。")
                )
            } else {
                format!(
                    "{}「{}」{}",
                    tr("模块"),
                    name,
                    tr("将整体移入回收站，可随时恢复。")
                )
            };
            (tr("删除模块"), body)
        } else {
            let names = pending
                .iter()
                .map(|(_, n, _)| format!("「{n}」"))
                .collect::<Vec<_>>()
                .join("、");
            let total: usize = pending.iter().map(|(_, _, c)| c).sum();
            (
                tr("删除模块"),
                format!(
                    "{} {} {}（{}）{} {} {}",
                    tr("选中的"),
                    pending.len(),
                    tr("个模块"),
                    names,
                    tr("及其全部"),
                    total,
                    tr("个版本将整体移入回收站，可随时恢复。")
                ),
            )
        };
        use crate::modal_kit::{ConfirmOutcome, ModalSpec};
        let refs = match self.reference_snapshot() {
            Ok(refs) => refs,
            Err(e) => {
                self.content.module_delete_confirm = None;
                self.say(craft_i18n::fmt(tr("无法读取模块引用，已取消删除：{e}"), &[("e", &e)]));
                return;
            }
        };
        let affected = |ids: &std::collections::BTreeSet<String>| {
            pending.iter().any(|(id, _, _)| ids.contains(id))
        };
        let indexes: Vec<_> = refs.indexes.values().filter(|(_, ids)| affected(ids)).collect();
        let shows: Vec<_> = refs.shows.values().filter(|(_, ids)| affected(ids)).collect();
        let replaceable = pending.len() == 1 && refs.editable.contains(&pending[0].0);
        let mut outcome = ConfirmOutcome::Pending;
        let response = crate::modal_kit::show(ui.ctx(),
            ModalSpec::new(egui::Id::new("module_delete_confirm"), &title, ChromeIcon::Bell).width(530.0),
            |ui| {
                egui::ScrollArea::vertical().max_height(290.0).show(ui, |ui| {
                    ui.label(&body);
                    if !indexes.is_empty() || !shows.is_empty() {
                        ui.add_space(8.0);
                        ui.strong(craft_i18n::fmt(
                            tr("本地库中受影响的索引 {a} 个，演示 {b} 个"),
                            &[("a", &indexes.len().to_string()), ("b", &shows.len().to_string())]));
                        for (label, rows) in [("索引", &indexes), ("演示", &shows)] {
                            for (name, ids) in rows {
                                let modules = pending.iter().filter(|(id, _, _)| ids.contains(id))
                                    .map(|(_, name, _)| name.as_str()).collect::<Vec<_>>().join("、");
                                ui.label(format!("{} · {name}（{modules}）", tr(label)));
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(tr("保留原位置并标记缺失。放映前可选择跳过，恢复模块后引用自动生效。"));
                    }
                });
                if replaceable {
                    let mut enabled = self.content.replacement_choices.is_some();
                    if ui.checkbox(&mut enabled, tr("删除前替换工作分支中的引用")).changed() {
                        self.content.replacement = None;
                        if self.content.replacement_choices.is_some() {
                            self.content.replacement_choices = None;
                        } else if let Some(local) = &self.local {
                            let store = local.lock_timed("replacement_choices");
                            let choices = store.list_module_records().unwrap_or_default().into_iter()
                                .filter(|m| m.id != pending[0].0 && store.latest_active_formal_module_version(&m.id).ok().flatten().is_some())
                                .map(|m| (m.id, m.name)).collect();
                            self.content.replacement_choices = Some(choices);
                        }
                    }
                    if let Some(choices) = &self.content.replacement_choices {
                        let selected = &mut self.content.replacement;
                        let name = choices.iter().find(|(id, _)| selected.as_ref() == Some(id))
                            .map(|(_, name)| name.as_str()).unwrap_or_else(|| tr("请选择有正式版的模块"));
                        egui::ComboBox::from_id_salt("replacement_module").selected_text(name).show_ui(ui, |ui| {
                            for (id, name) in choices {
                                ui.selectable_value(selected, Some(id.clone()), name.as_str());
                            }
                        });
                        ui.small(tr("保留跟随策略，但不保留自定义页序（替换后按新模块原序）；同步更新与当前分支一致、仅由本人发布的本地最新演示。历史、审核版及组织演示需另行发布。恢复旧模块不会撤销替换。"));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr("取消")).clicked() { outcome = ConfirmOutcome::Cancelled; }
                    let replacing = replaceable && self.content.replacement_choices.is_some();
                    if ui.add_enabled(!replacing || self.content.replacement.is_some(),
                        egui::Button::new(if replacing { tr("替换引用并删除") } else { tr("移入回收站") })).clicked() {
                        outcome = ConfirmOutcome::Confirmed;
                    }
                });
            });
        if response.should_close() { outcome = ConfirmOutcome::Cancelled; }
        let mut replacement = None;
        if outcome != ConfirmOutcome::Pending {
            self.content.replacement_choices = None;
            replacement = self.content.replacement.take().filter(|_| replaceable);
        }
        match outcome {
            ConfirmOutcome::Pending => {}
            ConfirmOutcome::Cancelled | ConfirmOutcome::Alt => {
                self.content.module_delete_confirm = None;
            }
            ConfirmOutcome::Confirmed => {
                self.content.module_delete_confirm = None;
                let mut ok = 0usize;
                let mut ok_ids: Vec<String> = Vec::new();
                let mut failures: Vec<String> = Vec::new();
                for (id, name, _) in &pending {
                    let result = if let Some(target) = &replacement {
                        self.local.as_ref().ok_or_else(|| "本地库未打开".to_string()).and_then(|local| {
                            local.lock_timed("replace_module").replace_module_and_trash(id, target, &local.owner.id)
                        })
                    } else {
                        self.call_work("DELETE", &format!("/v1/modules/{id}"), None).map(|_| ())
                    };
                    match result {
                        Ok(_) => {
                            ok += 1;
                            ok_ids.push(id.clone());
                            self.content.module_multi.retain(|m| m != id);
                            if self.content.module_selected_id.as_deref()
                                == Some(id.as_str())
                            {
                                self.content.module_selected_id = None;
                            }
                        }
                        Err(e) => {
                            failures.push(format!("「{name}」：{e}"));
                        }
                    }
                }
                if ok > 0 {
                    // Line YS: the batch joins the application
                    // history as one record — its undo restores
                    // every module the confirm binned.
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::ModuleTrashed {
                            module_ids: ok_ids.clone(),
                        },
                    );
                    self.trash.loaded = false;
                    self.changed(Change::Trash);
                    self.changed(Change::LocalWork);
                    // 搜索页武装的同一确认（旧尾 T2）：已进
                    // 回收站的模块命中、及其页面命中一并摘除，
                    // 位置身份的选择随之清空（页命中删除的
                    // 同一收尾）；在 #30 武装时搜索命中若含
                    // 该模块同样失效，一并清是同一事实。
                    let before = self.workspace_controls.search_hits.len();
                    self.workspace_controls.search_hits.retain(|hit| {
                        !match &hit.target {
                            crate::workspace_controls::SearchTarget::Module(
                                id,
                            ) => ok_ids.contains(id),
                            crate::workspace_controls::SearchTarget::Page {
                                module_id,
                                ..
                            } => ok_ids.contains(module_id),
                            crate::workspace_controls::SearchTarget::Index(
                                _,
                            ) => false,
                        }
                    });
                    if self.workspace_controls.search_hits.len() != before {
                        self.workspace_controls.search_anchor = None;
                        self.workspace_controls.search_multi.clear();
                    }
                }
                let mut lines: Vec<String> = Vec::new();
                if replacement.is_some() && ok == 1 {
                    lines.push("已替换工作分支引用并将旧模块移入回收站，请检查仍需重新发布的演示".to_string());
                } else if pending.len() == 1 && ok == 1 {
                    lines.push(craft_i18n::fmt(
                        tr("「{name}」已整体移入回收站"),
                        &[("name", pending[0].1.as_str())],
                    ));
                } else if ok > 0 {
                    lines.push(craft_i18n::fmt(
                        tr("已整体移入回收站 {n} 个模块"),
                        &[("n", &ok.to_string())],
                    ));
                }
                if !failures.is_empty() {
                    lines.push(format!(
                        "{}：{}",
                        tr("未能删除"),
                        failures.join("；")
                    ));
                }
                if !lines.is_empty() {
                    self.say(lines.join("；"));
                }
            }
        }
    }

    /// The toolbar seats' target for one module selected on
    /// this workspace (line UB, gap G-U1): the module's
    /// in-use version — the very version the workspace's own
    /// list read resolves for the card face (the follow-latest
    /// resolution in the presentation language) — with the
    /// module's display name. A module with no formal version
    /// to follow falls back to the version its detail would
    /// show (the #31 face's own default derivation over the
    /// module detail read), so a draft-only module still
    /// names the version on show in its detail.
    pub(crate) fn canonical_module_seat_target(
        &self,
        module_id: &str,
    ) -> Option<(String, String)> {
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let row = modules.iter().find(|m| s(m, "id") == module_id)?;
        let name = s(row, "name");
        let resolved = row
            .get("latest_resolution")
            .map(|r| s(r, "version_id"))
            .unwrap_or_default();
        if !resolved.is_empty() {
            return Some((resolved, name));
        }
        let detail = self
            .call_work("GET", &format!("/v1/modules/{module_id}"), None)
            .ok()?;
        let versions: Vec<crate::content_detail::CanonicalVersion> = detail
            .get("versions")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(crate::content_detail::canonical_version_from)
                    .collect()
            })
            .unwrap_or_default();
        crate::content_detail::canonical_default_version(&versions)
            .map(|vid| (vid, name))
    }

    /// The bottom bar's seat targets over this workspace's
    /// selection (line WC): for each selected module, in
    /// selection order, the version its card face presents
    /// — the follow-latest resolution in the presentation
    /// language, else the draft cover — kept only when
    /// that version presents at least one page. One list
    /// read serves the whole selection, the same read the
    /// single-module seat target spends. Returns
    /// (module_id, version_id, display name, presented
    /// language) quadruples — the language is the cover
    /// group's own, the group the card face shows.
    pub(crate) fn canonical_wall_seat_targets(
        &self,
        ids: &[String],
    ) -> Vec<(String, String, String, String)> {
        if ids.is_empty() {
            return Vec::new();
        }
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let Some(row) = modules.iter().find(|m| s(m, "id") == *id) else {
                continue;
            };
            let cover = row
                .get("latest_resolution")
                .filter(|r| !s(r, "version_id").is_empty())
                .or_else(|| {
                    row.get("draft_cover")
                        .filter(|d| !s(d, "version_id").is_empty())
                });
            let Some(cover) = cover else { continue };
            let pages = cover
                .get("page_count")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if pages >= 1 {
                out.push((
                    id.clone(),
                    s(cover, "version_id"),
                    s(row, "name"),
                    s(cover, "language"),
                ));
            }
        }
        out
    }

    /// The one module's wall seat with the page count of
    /// the group it presents (line XT-5, gap G4): the same
    /// cover read canonical_wall_seat_targets spends — the
    /// follow-latest resolution in the presentation
    /// language, else the draft cover — but unfiltered, so
    /// the caller can gate on the count itself. The count
    /// is the cover's presented-group page count (the list
    /// read's own figure: the resolved language's group).
    /// Returns (version_id, display name, page count).
    pub(crate) fn canonical_module_seat_presentation(
        &self,
        module_id: &str,
    ) -> Option<(String, String, usize)> {
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let row = modules.iter().find(|m| s(m, "id") == module_id)?;
        let cover = row
            .get("latest_resolution")
            .filter(|r| !s(r, "version_id").is_empty())
            .or_else(|| {
                row.get("draft_cover")
                    .filter(|d| !s(d, "version_id").is_empty())
            })?;
        let pages = cover
            .get("page_count")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Some((s(cover, "version_id"), s(row, "name"), pages.max(0) as usize))
    }

    /// Arm the module-merge three-choice review (user
    /// ruling 2026-12-20): probe simple-bind eligibility
    /// and read the source detail for the counts, then
    /// stand the review — arming writes nothing.
    fn arm_module_merge_review(&mut self, source: &str, target: &str, target_name: &str) {
        let body = json!({ "source_module_id": source, "target_module_id": target });
        let probe = match self.call_work("POST", "/v1/modules/simple-bind-check", Some(body)) {
            Ok(v) => v.get("probe").cloned().unwrap_or(Value::Null),
            Err(e) => {
                self.msg = format!("模块合并探针失败：{e}");
                return;
            }
        };
        let reason = if probe.get("eligible").and_then(Value::as_bool) == Some(true) {
            None
        } else {
            let code = s(&probe, "blocked_code");
            Some(if code.is_empty() {
                "来源与目标不满足简单绑定条件".to_string()
            } else {
                format!("来源与目标不满足简单绑定条件（{code}）")
            })
        };
        let detail = match self.call_work("GET", &format!("/v1/modules/{source}"), None) {
            Ok(v) => v,
            Err(e) => {
                self.msg = e;
                return;
            }
        };
        let versions = detail
            .get("versions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let formal = versions.iter().filter(|v| s(v, "kind") == "formal").count();
        let label = format!(
            "{}（{} 个版本，{} 个正式版）",
            detail.get("module").map(|m| s(m, "name")).unwrap_or_default(),
            versions.len(),
            formal
        );
        self.content.merge_review = Some((
            source.to_string(),
            target.to_string(),
            label,
            target_name.to_string(),
            reason,
        ));
    }

    /// The module-merge three-choice review (user ruling
    /// 2026-12-20): combine into a new module keeping both
    /// sources, simple-bind the languages into the target's
    /// in-use version, or move every version in keeping
    /// its kind. Wording states the standing semantics
    /// (ruling 2026-12-20) — the source module dissolves,
    /// formal versions stay formal (a colliding number
    /// renumbers), and references keep their lock.
    /// Cancel and dismissal write nothing.
    fn show_merge_review(&mut self, ui: &mut egui::Ui) {
        let Some((source, target, from, to, reason)) = self.content.merge_review.clone()
        else {
            return;
        };
        let mut action = 0;
        let response =
            egui::Modal::new(egui::Id::new("module-merge-review")).show(ui.ctx(), |ui| {
                ui.set_max_width(420.0);
                ui.heading(tr("选择模块处理方式"));
                ui.label(format!("{from} → {to}"));
                if ui.button(tr("组合成新模块 · 保留两个来源")).clicked() {
                    action = 1;
                }
                ui.label(tr("每个模块取一个代表版本，共享原页面；两个来源模块都保留。"));
                ui.separator();
                ui.label(tr("以下操作会移除来源模块；迁入的正式版保留正式版身份（同号时顺延改号），引用保留锁定。"));
                if let Some(block) = &reason {
                    ui.label(format!("不能合并语言：{block}"));
                } else if ui.button(tr("合并语言到目标在用版本并迁入来源")).clicked() {
                    action = 2;
                }
                if ui.button(tr("迁入全部版本（保留正式版）")).clicked() {
                    action = 3;
                }
                if ui.button(tr("取消")).clicked() {
                    action = 4;
                }
            });
        if action == 0 && !response.should_close() {
            return;
        }
        self.content.merge_review = None;
        match action {
            1 => match self.call_work(
                "POST",
                "/v1/modules/combine",
                Some(json!({ "module_ids": [target, source] })),
            ) {
                Ok(_) => self.msg = "已组合为新模块，原模块保留".to_string(),
                Err(e) => self.msg = e,
            },
            2 => match self.call_work(
                "POST",
                "/v1/modules/merge-simple-bind",
                Some(json!({ "source_module_id": source, "target_module_id": target })),
            ) {
                Ok(_) => {
                    self.after_module_absorbed(&source);
                    self.msg = format!("已合并语言到 {to}，来源模块已移除");
                }
                Err(e) => self.msg = e,
            },
            3 => self.module_merge_into(&source, &target, &from, &to),
            _ => {}
        }
    }

    /// The plain module merge (the review's third choice):
    /// every source version moves into the target keeping
    /// its kind and the source module dissolves.
    fn module_merge_into(&mut self, source: &str, target: &str, from: &str, to: &str) {
        match self.call_work(
            "POST",
            "/v1/modules/merge",
            Some(json!({ "source_module_id": source, "target_module_id": target })),
        ) {
            Ok(_) => {
                self.after_module_absorbed(source);
                self.msg = format!("已将 {from} 迁入 {to}，来源模块已移除");
            }
            Err(e) => self.msg = format!("模块合并失败：{e}"),
        }
    }

    /// Selection hygiene after a source module dissolves:
    /// drop it from the anchor and the multi set.
    fn after_module_absorbed(&mut self, source: &str) {
        if self.content.module_selected_id.as_deref() == Some(source) {
            self.content.module_selected_id = None;
        }
        self.content.module_multi.retain(|id| id != source);
    }

    /// Re-file a module under another folder (line UF): the
    /// card drop onto a folder section and the card menu's
    /// move-to-folder land on the one canonical filing route —
    /// placement only, never a merge (move ≠ merge).
    pub(crate) fn module_move_to_folder(&mut self, module_id: &str, folder_id: &str) {
        match self.call_work("POST", &format!("/v1/modules/{module_id}/folder"), Some(json!({
            "folder_id": folder_id
        }))) {
            Ok(_) => self.msg = "模块已移动到文件夹".to_string(),
            Err(e) => self.msg = format!("移动模块失败：{e}"),
        }
    }

    /// Perform a #30 card drag's seat drop (line WK): the
    /// batch lands in `folder` (None = the folder-less root
    /// group) in front of `before` (None = the group's end).
    /// Dropping the batch in front of one of its own members,
    /// or exactly where it already sits, is a quiet no-op —
    /// the folder drag's caliber (the retired wall's
    /// card_drag_move, on the canonical routes). A drop
    /// inside the batch's own group is a pure reseat
    /// (POST /v1/modules/reseat); a drop into another group
    /// re-files each stray member first (the standing folder
    /// route — the core clears its seat on the way in) and
    /// reseats the batch at the seam there, so one drop does
    /// rehome + seat together.
    fn module_card_drop_move(
        &mut self,
        modules: &[Value],
        display_order: &[String],
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        let folder_of = |id: &str| -> String {
            modules
                .iter()
                .find(|m| s(m, "id") == id)
                .map(|m| s(m, "folder_id"))
                .unwrap_or_default()
        };
        let target = folder.clone().unwrap_or_default();
        // Already exactly there? Only a same-group drop can
        // be: simulate it on the display order and compare.
        if ids.iter().all(|id| folder_of(id) == target) {
            let mut next: Vec<String> = display_order
                .iter()
                .filter(|id| !ids.contains(id))
                .cloned()
                .collect();
            let at = match &before {
                Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
                None => {
                    // The target group's end in display order:
                    // just past its last remaining member.
                    let mut end = next.len();
                    for (idx, id) in next.iter().enumerate() {
                        if folder_of(id) == target {
                            end = idx + 1;
                        }
                    }
                    end
                }
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == display_order {
                return;
            }
        }
        let moved = ids.len();
        // Rehome the strays first (their seats clear
        // server-side), then reseat the batch at the seam in
        // its group.
        for id in &ids {
            if folder_of(id) != target {
                self.module_move_to_folder(id, &target);
            }
        }
        match self.call_work(
            "POST",
            "/v1/modules/reseat",
            Some(json!({ "ids": ids, "before_id": before })),
        ) {
            Ok(_) => self.msg = format!("已移动 {moved} 个模块"),
            Err(e) => self.msg = format!("移动失败：{e}"),
        }
    }

    /// Revise the language of a module's only page group
    /// (user ruling 2026-12-06 23:35): the card menu's
    /// 修订语言 lands on the one canonical route — the core
    /// renames the group in a single transaction and
    /// re-validates the one-version / one-group gate there,
    /// so the menu's payload gate is only the display half.
    fn module_revise_language(&mut self, version_id: &str, language: &str) {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{version_id}/revise-language"),
            Some(json!({ "language": language })),
        ) {
            Ok(_) => self.msg = format!("页面集语言已修订为「{language}」"),
            Err(e) => self.msg = format!("修订语言失败：{e}"),
        }
    }

    /// The #30 wall (line UF): the original wall's form —
    /// folder sections under the shared #30 group headers,
    /// the standard-card grid, covers through the canonical
    /// thumbnail channel — over the canonical module list
    /// read (the same read `canonical_module_seat_target`
    /// resolves from: each module's follow-latest
    /// presentation in the presentation language, line A2).
    /// Version management lives on the #31 detail face
    /// (user ruling 2026-12-06 22:47 — no side panel on
    /// this wall; the card open gesture drills into #31);
    /// the face's writes are all canonical module-model
    /// routes.
    ///
    /// Wall drops only reorder within the same folder.
    /// The card menu's 合并到 opens the merge review.
    /// Sidebar folder drops handle re-filing separately.
    /// The jump-to-this-wall pick sessions stay hosted by
    /// the canonical pick panels on the index face (their
    /// landings unchanged) — the wall restores the browsing
    /// gestures only (select, double-click drills to #31).
    fn module_workspace_ui(&mut self, ui: &mut egui::Ui) {
        self.show_merge_review(ui);
        // The list read carries each module's follow-latest card
        // presentation, resolved per language (line A2): the
        // requested language is the global content-language
        // preference (`pref_lang`, line L1) — the same first
        // choice the legacy wall's cover walk takes. Each row
        // also carries its folder_id (the core module record),
        // which is all the section partition needs (gap G-U4:
        // the read was never folder-blind; the old face never
        // grouped by it).
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        // The list read, cached on the library's change
        // stamp + requested language (perf batch
        // 2026-12-12): the enriched dispatch behind this
        // GET fans out to per-module queries in core, and
        // the wall paid it — plus the Value serialization
        // and deep clones — every frame. While stamp and
        // language stand, the cached list is the list; a
        // committed write anywhere moves the stamp and the
        // next frame re-reads once. A contended stamp
        // (background writer) serves the standing cache
        // for that frame; with no library open the read
        // answers empty exactly as before.
        let stamp = self.local_change_stamp();
        let mut read_ok = true;
        let modules = match (&self.content.module_wall_cache, stamp) {
            (Some((cached_stamp, cached_lang, modules)), Some(now))
                if *cached_stamp == now && *cached_lang == requested_language =>
            {
                modules.clone()
            }
            (Some((_, cached_lang, modules)), None)
                if self.local.is_some() && *cached_lang == requested_language =>
            {
                modules.clone()
            }
            _ => {
                // A failed read never enters the cache (the
                // #20 wall's discipline): the empty fallback
                // paints this frame, the next frame retries.
                let read = self.call_work(
                    "GET",
                    &format!("/v1/modules?language={requested_language}"),
                    None,
                );
                read_ok = read.is_ok();
                let modules = std::rc::Rc::new(
                    read.ok()
                        .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
                        .unwrap_or_default(),
                );
                if let (Some(stamp), true) = (stamp, read_ok) {
                    self.content.module_wall_cache = Some((
                        stamp,
                        requested_language.clone(),
                        modules.clone(),
                    ));
                }
                modules
            }
        };

        // The 页面排序 sort face (user ruling 2026-12-11):
        // while a session's draft order stands — build,
        // reselect, insert or replace alike — this wall
        // renders the thumbnail sort face instead of the
        // picking wall; the session underneath is
        // untouched until the sort face's own 确认 writes
        // the draft back.
        if self
            .build_index
            .as_ref()
            .is_some_and(|sess| sess.sort_draft.is_some())
            || self
                .insert_pick
                .as_ref()
                .is_some_and(|sess| sess.sort_draft.is_some())
        {
            self.pick_sort_body(ui, &modules);
            return;
        }

        // No filter banner on this wall (user ruling
        // 2026-12-06 19:12): the double-click filter and
        // its anchor stand exactly as they were, but the
        // standing "正在筛选" line and its clear button
        // (line UK, after DIAG-30-ONEFOLDER) are removed —
        // the filter carries no notice, and leaving it is
        // the sidebar's plain click, as before.

        // No head block on this wall (user ruling 2026-12-06
        // 18:07): the title-with-count, the name search, the
        // create-module form and the import button that the
        // shell swap (line UF) restored at the top are all
        // removed — the wall opens straight on its sections.
        // The core create/import capabilities stay; their
        // entries live elsewhere (module creation in the
        // empty-folder placeholder, import on the standing
        // funnels: file drop, Ctrl+V paste, the #20 box).
        // No back link at the head either: the home
        // deep-jump's return is the bottom bar's back button
        // (back convergence, user ruling 2026-12-06 17:50).

        // The build-an-index session's top bar (line XN-2):
        // while a session stands, this wall is its picking
        // face and the bar is the session's head — the name,
        // the landing folder, the picks in their order, and
        // the session's two exits. The skeleton
        // (index/build_session.rs) owns the state it binds;
        // this workspace only renders it.
        if self.build_index.is_some() {
            self.build_index_bar(ui, &modules);
        }
        // The insert-pick session's top bar (user ruling
        // 2026-12-11): while it stands, this wall is the
        // #20.1.1 insert's picking face — the picks in
        // their order and the session's two exits. The
        // skeleton (index/insert_session.rs) owns the
        // state it binds; this workspace only renders it.
        if self.insert_pick.is_some() {
            self.insert_pick_bar(ui, &modules);
        }

        // The folder sections (gap G-U4): the sidebar seats
        // land here — the one-shot scroll intent is taken now
        // and spent inside the scroll area, the filter anchor
        // admits its subtree, and the partition is this
        // frame's pure function of the list read and the
        // folder table (the #20 canonical list's discipline,
        // line DF3, carried to this wall).
        let wall_scroll = self.content.scroll_intent.take();
        let wall_anchor = self.content.folder_anchor.clone();
        let folder_set = wall_anchor
            .as_ref()
            .map(|anchor| crate::index_controls::folder_subtree(&self.folders, "content", anchor));
        // The toolbar search's landing on this wall (line
        // XW, user ruling 2026-12-07 09:21): the term the
        // toolbar run left in `module_search` narrows the
        // list by name / description before the partition —
        // the wall presents the matches in its own sections,
        // and an empty term (the search's exit) restores
        // the full wall. While a search stands, the empty
        // folders' placeholder sections do not render:
        // they are create/import entries, not matches.
        let searching = !self.content.module_search.trim().is_empty();
        // The sections partition, memoized on its full
        // input key (perf batch 2026-12-12) — the #20
        // wall's discipline carried to this wall. Without
        // a stamp the partition computes directly.
        let priority = self.lang_priority_codes();
        let sections_key = stamp.filter(|_| read_ok).map(|stamp| {
            (
                stamp,
                requested_language.clone(),
                self.folders_gen,
                wall_anchor.clone(),
                self.content.module_search.clone(),
                priority.clone(),
            )
        });
        let sections = match (&self.content.module_sections_cache, &sections_key) {
            (Some((cached_key, sections)), Some(key)) if cached_key == key => {
                sections.clone()
            }
            _ => {
                let shown_owned: Vec<Value>;
                let shown_modules: &[Value] = if searching {
                    // Query lowered once for the whole pass,
                    // fields borrowed (perf line P5).
                    let query =
                        crate::workspace_controls::wall_search_query(&self.content.module_search);
                    shown_owned = modules
                        .iter()
                        .filter(|m| {
                            crate::workspace_controls::wall_search_hit_lowered(
                                &query,
                                &[
                                    m.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                                    m.get("description")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or(""),
                                ],
                            )
                        })
                        .cloned()
                        .collect();
                    &shown_owned
                } else {
                    &modules
                };
                let sections = std::rc::Rc::new(module_wall_sections(
                    shown_modules,
                    &self.folders,
                    &priority,
                    folder_set.as_ref(),
                    !searching,
                ));
                if let Some(key) = sections_key {
                    self.content.module_sections_cache =
                        Some((key, sections.clone()));
                }
                sections
            }
        };
        let listed = sections.iter().map(|sec| sec.rows.len()).sum::<usize>();

        // Card intents, collected during the grid render and
        // spent after it (the canonical faces' discipline:
        // navigation and writes never run inside the scroll
        // render's closures).
        let mut acts: Vec<ModuleWallAct> = Vec::new();
        let mut display_order: Vec<String> = Vec::new();
        // The card drag's source, in the version drag's
        // homegrown posture: state on ContentState, set at
        // drag start (a later element in this same render
        // already sees it), spent by the drop checks below,
        // cleared once the pointer lifts.
        let mut drag_source = if self.build_index.is_some() || self.insert_pick.is_some() {
            // A build session suspends the card drag whole
            // (line XN-2): no source is taken up, so the
            // body's drag resolve never runs in a session.
            None
        } else {
            self.content.module_card_drag.clone()
        };
        // The drag's floating face + placeholder state,
        // taken out for the render exactly as the seat is
        // cloned above (it is not Clone-shaped state: the
        // shift animation rides inside). A session
        // suspends it with the drag; the store-back below
        // clears it whenever the drag does not survive
        // the frame, so its lifetime is the drag's.
        let mut drag_float = self.content.module_drag_float.take();
        if self.build_index.is_some() || self.insert_pick.is_some() {
            if let Some(float) = &mut drag_float {
                float.shift.clear();
            }
            drag_float = None;
        }
        // The seat's housekeeping (line B): a press that
        // moves off or lifts before the 0.25s rest cancels
        // without ever becoming a drag (a click, a scroll
        // start); an armed seat stands through the release
        // frame for the resolve.
        if let Some(drag) = &mut drag_source {
            if matches!(drag.seat.gate.update(ui.ctx()), LongPressStep::Cancel) {
                drag_source = None;
            }
        }
        // The arm frame seats the placeholder where the
        // dragged cards already stand (in front of the
        // first non-dragged card after the batch), so the
        // wall does not jump when the float lifts: the
        // dragged cards leave the display order and the
        // placeholder slots take their exact places. A
        // batch spanning folders (home None) never
        // placeholders — its wall landing does not exist
        // under the standing same-group rule.
        if let (Some(drag), Some(float)) = (&drag_source, &mut drag_float) {
            if drag.seat.armed()
                && matches!(float.placeholder, ModuleDragPlaceholder::Unset)
            {
                if let Some(home) = &float.home {
                    if let Some(sec) = sections
                        .iter()
                        .find(|sec| module_section_folder(sec) == *home)
                    {
                        let group: Vec<String> =
                            sec.rows.iter().map(|row| s(row, "id")).collect();
                        float.placeholder = ModuleDragPlaceholder::Shown(
                            drag_float_initial_before(&group, &drag.seat.ids),
                        );
                        float.seat_pos = ui.input(|i| {
                            i.pointer
                                .interact_pos()
                                .or_else(|| i.pointer.hover_pos())
                        });
                    }
                }
            }
        }
        let released = ui.input(|i| i.pointer.any_released());
        // The card context menu's data, precomputed here:
        // the menu renders inside nested closures, which
        // never reach back into self (the canonical faces'
        // discipline — render from locals, collect actions).
        // Memoized on (folders generation, language
        // priority) (perf P2): the chain labels are a pure
        // function of those two — the same trust the
        // sections cache above places in `folders_gen` —
        // and the priority is the one already derived for
        // the partition, not re-derived per folder.
        let folder_menu_hit = match &self.content.module_folder_menu_cache {
            Some((gen, prio, rows))
                if *gen == self.folders_gen && *prio == priority =>
            {
                Some(rows.clone())
            }
            _ => None,
        };
        let folder_menu = match folder_menu_hit {
            Some(rows) => rows,
            None => {
                let rows = std::rc::Rc::new(
                    self.folders
                        .iter()
                        .filter(|f| s(f, "scope") == "content")
                        .filter_map(|f| {
                            let fid = s(f, "id");
                            if fid.is_empty() {
                                None
                            } else {
                                Some((
                                    fid,
                                    crate::index_controls::folder_chain_label(
                                        &self.folders,
                                        f,
                                        &priority,
                                    ),
                                ))
                            }
                        })
                        .collect::<Vec<(String, String)>>(),
                );
                self.content.module_folder_menu_cache = Some((
                    self.folders_gen,
                    priority.clone(),
                    rows.clone(),
                ));
                rows
            }
        };
        // The 修订语言 menu's candidates (user ruling
        // 2026-12-06 23:35): the configured content
        // languages — the same universe the translate flow
        // picks its targets from — as (code, name) pairs.
        let lang_options = self.lang_options.clone();

        // No version panel on this wall (user ruling
        // 2026-12-06 22:47): version management lives on
        // the #31 detail face, reached by the card open
        // gesture — the wall is the pure card wall.
        let mut blank_clear = false;
        // The drag resolve's geometry (line WK): every card's
        // rect with its home folder, every section block's
        // rect, and the empty folders' placeholder rects —
        // rebuilt by the body render below and read by its
        // closing resolve, the folder tree's row-rects
        // discipline.
        let mut card_rects: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
        // The drag resolve's BASE geometry (drag-float
        // batch): every card's rect in the order it would
        // stand in without the placeholder shift — the
        // home group's cards mapped onto the grid slots
        // in original order, every other group as
        // rendered. The seat candidate resolves against
        // this, never against the shifted display rects,
        // so inserting the placeholder cannot move the
        // geometry the pointer is judged by (the
        // self-excitation loop: placeholder shifts cards,
        // shifted cards move the seat, the seat moves
        // the placeholder). Collected only while a drag
        // is armed; empty otherwise.
        let mut base_card_rects: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
        let mut block_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
        let mut empty_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
        let mut ctx = ModuleWallRenderCtx {
            stamp,
            requested_language: &requested_language,
            wall_scroll,
            wall_anchor: wall_anchor.as_deref(),
            listed,
            sections: &sections,
            folder_menu: &folder_menu,
            lang_options: &lang_options,
            released,
            drag_source: &mut drag_source,
            drag_float: &mut drag_float,
            display_order: &mut display_order,
            acts: &mut acts,
            blank_clear: &mut blank_clear,
            card_rects: &mut card_rects,
            base_card_rects: &mut base_card_rects,
            block_rects: &mut block_rects,
            empty_rects: &mut empty_rects,
        };
        self.module_wall_body(ui, &mut ctx);

        // The insertion-seam seat (S4 partitioned seat in
        // drag.rs): gap click locates, hover previews, the
        // located seam repaints from the shared target;
        // empty folders seat their append seam. Picking
        // sessions keep their click semantics whole, and
        // never while a card drag is armed. List identity:
        // ContentWall + folder id (bare prefix, the
        // standing #30 identity host_capture reads).
        if self.build_index.is_none()
            && self.insert_pick.is_none()
            && !matches!(&drag_source, Some(d) if d.seat.armed())
        {
            let cfg = PartitionedSeamConfig {
                kind: crate::page_ref_state::WorkspaceKind::ContentWall,
                key_prefix: String::new(),
                fallback: None,
            };
            if partitioned_seam_seat(
                ui,
                &card_rects,
                &block_rects,
                &empty_rects,
                &cfg,
                &mut self.page_ref.target,
            ) {
                acts.retain(|act| !matches!(act, ModuleWallAct::Select { .. }));
                clear_wall_selection(
                    ui,
                    &mut self.content.module_selected_id,
                    &mut self.content.module_multi,
                );
                blank_clear = false;
            }
        }

        // The drag state outlives the render only while the
        // drag does. The floating face / placeholder /
        // shift animation share that exact lifetime: a
        // release, a gate cancel, an Escape (the body
        // clears the seat) or a session all retire them
        // here, animation state cleared on the way out.
        let drag_alive = !released && drag_source.is_some();
        self.content.module_card_drag = if drag_alive { drag_source } else { None };
        self.content.module_drag_float = if drag_alive {
            drag_float
        } else {
            if let Some(float) = &mut drag_float {
                float.shift.clear();
            }
            None
        };

        // (In a build session a blank click clears nothing:
        // the picks are the session's own state, and the
        // standing selection this clear serves is neither
        // read nor written while the session stands — line
        // XN-2, XN plan §3.3.)
        if blank_clear
            && self.build_index.is_none()
            && self.insert_pick.is_none()
            && acts.is_empty()
            && self.overlays.is_empty()
            && self.content.module_pending_create.is_none()
            && self.content.module_rename.is_none()
        {
            clear_wall_selection(
                ui,
                &mut self.content.module_selected_id,
                &mut self.content.module_multi,
            );
            self.page_ref.target.clear();
        }

        // A wall module's display name, for the merge
        // receipt (line YK): the name the wall shows, the
        // id itself when the row carries none.
        let name_of = |id: &str| {
            modules
                .iter()
                .find(|m| s(m, "id") == id)
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_string())
        };

        // Spend the collected card intents.
        for act in acts {
            match act {
                ModuleWallAct::Select { id, ctrl, shift } => {
                    // Point-card tops seam, site-wide
                    // (user ruling 2026-12-15, overturning
                    // this wall's seam/selection
                    // coexistence): the clicked card
                    // becomes the activation target; the
                    // selection model below is untouched.
                    let folder = card_rects
                        .iter()
                        .find(|(cid, _, _)| cid == &id)
                        .and_then(|(_, f, _)| f.clone());
                    self.page_ref.target.activate_card(
                        crate::page_ref_state::ListId::module_wall(
                            folder.as_deref().unwrap_or_default(),
                        ),
                        id.clone(),
                    );
                    // The shared wall selection model
                    // (select.rs), the one every card wall
                    // spends: the hand-rolled branches here
                    // dropped the anchor on the first
                    // Ctrl+click after a plain click (the
                    // multi set was still empty, so toggling
                    // against it lost the plain-clicked
                    // card) and left a toggled-off anchor
                    // lit. apply_wall_select materializes
                    // the anchor and clears it when the set
                    // empties.
                    apply_wall_select(
                        &mut self.content.module_selected_id,
                        &mut self.content.module_multi,
                        &display_order,
                        &id,
                        wall_modifiers(ctrl, shift),
                    );
                }
                ModuleWallAct::Open(id) => {
                    // The drill lands on the #31 detail face
                    // (open_unit_detail's canonical frame);
                    // version management lives there — this
                    // wall keeps no panel state (user ruling
                    // 2026-12-06 22:47).
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::BuildToggle(id) => {
                    if let Some(session) = &mut self.build_index {
                        // A reselect module holding several
                        // single-page entries cannot toggle:
                        // its seed picks carry no entry
                        // identity, so the click would strip
                        // the whole group. The card names
                        // the state; the click names the
                        // way out.
                        if !session.toggle_module(&id) {
                            self.msg = tr("该模块含多条单页引用，重选页面中不可整组取消；如需移除，请回索引详情逐条删除").to_string();
                        }
                    }
                }
                ModuleWallAct::InsertToggle { id, ctrl, shift } => {
                    if let Some(session) = &mut self.insert_pick {
                        if session.replace.is_some() {
                            // The 模块更换 replacement's
                            // gestures (user ruling
                            // 2026-12-11): Ctrl/Shift+click
                            // multi-selects, a plain click
                            // single-selects — the wall's
                            // standing selection model on
                            // the picks.
                            session.wall_click(&id, ctrl, shift, &display_order);
                        } else {
                            session.toggle_module(&id);
                        }
                    }
                }
                ModuleWallAct::InsertDrill(id) => {
                    if let Some(session) = &mut self.insert_pick {
                        // 先入选再下钻，the build session's
                        // posture: a card drilled into
                        // before it was ever clicked gains
                        // the follow-latest pick at the
                        // drill's door; the #31 confirm is
                        // what re-pins it to the chosen
                        // version, and leaving #31
                        // unconfirmed keeps this pick
                        // exactly as it stands here.
                        if session.pick_for(&id).is_none() {
                            session.toggle_module(&id);
                        }
                        session.drill_module = Some(id.clone());
                    }
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::BuildDrill(id) => {
                    if let Some(session) = &mut self.build_index {
                        // 先入选再下钻 (XN plan §3.3): a card
                        // drilled into before it was ever
                        // clicked gains the follow-latest
                        // pick at the drill's door; the
                        // confirm in #31 is what re-pins it
                        // (line XN-3), and leaving #31
                        // unconfirmed keeps this pick exactly
                        // as it stands here.
                        if session.pick_for(&id).is_none() {
                            session.toggle_module(&id);
                        }
                        session.drill_module = Some(id.clone());
                    }
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::Rename(id, name, description) => {
                    self.content.module_rename = Some((id, name, description));
                }
                ModuleWallAct::MoveFolder(id, folder) => {
                    self.module_move_to_folder(&id, &folder);
                }
                ModuleWallAct::ReviseLanguage(version_id, language) => {
                    self.module_revise_language(&version_id, &language);
                }
                ModuleWallAct::DropSeat(ids, folder, before) => {
                    self.module_card_drop_move(
                        &modules,
                        &display_order,
                        ids,
                        folder,
                        before,
                    );
                }
                ModuleWallAct::EmptyNew(folder) => {
                    self.content.folder_filter = Some(folder.clone());
                    self.content.module_pending_create = Some(folder);
                }
                ModuleWallAct::EmptyImport(folder) => {
                    // The root bucket's key is a section pseudo
                    // key, not a folder id: map it back to the
                    // no-folder sentinel here, exactly as the
                    // EmptyNew create dialog below maps it, so
                    // the import funnel (which normalizes only
                    // the "" sentinel, 2026-12-02 caliber) never
                    // receives "__root__" as a pseudo folder id.
                    let folder = if folder == "__root__" {
                        String::new()
                    } else {
                        folder
                    };
                    self.act_import_ppt_into(Some(folder));
                }
                ModuleWallAct::ClipModules { id, cut } => {
                    // S3's shared seat (line S6 wiring):
                    // the effective selection registers as
                    // a Modules payload — copy is the whole
                    // module, cut moves it (user ruling
                    // 2026-12-15).
                    if !self.content.module_multi.contains(&id)
                        && self.content.module_selected_id.as_deref()
                            != Some(id.as_str())
                    {
                        self.content.module_selected_id = Some(id.clone());
                        self.content.module_multi.clear();
                    }
                    self.clip_register_selection(cut);
                }
                ModuleWallAct::PasteModule(_id) => {
                    // S3's dispatch: page payloads build
                    // one new module, module payloads copy
                    // whole / move, at the activated card
                    // (right-click selected it first).
                    if !self.clip_paste_internal() {
                        self.msg = "剪贴板内容不能粘贴到模块墙".to_string();
                    }
                }
                ModuleWallAct::DeleteModules(id) => {
                    // Arm the face's whole-module delete
                    // confirm over the effective selection
                    // — the bottom bar's arming, verbatim
                    // (name + version count per module).
                    let sel: Vec<String> =
                        if self.content.module_multi.contains(&id) {
                            self.content.module_multi.clone()
                        } else {
                            vec![id.clone()]
                        };
                    let armed: Vec<(String, String, usize)> = sel
                        .iter()
                        .map(|mid| {
                            let count = self
                                .call_work(
                                    "GET",
                                    &format!("/v1/modules/{mid}"),
                                    None,
                                )
                                .ok()
                                .and_then(|v| {
                                    v.get("versions")
                                        .and_then(Value::as_array)
                                        .map(|a| a.len())
                                })
                                .unwrap_or(0);
                            (mid.clone(), name_of(mid), count)
                        })
                        .collect();
                    self.invalidate_refs_cache();
                    self.content.replacement = None;
                    self.content.replacement_choices = None;
                    self.content.module_delete_confirm = Some(armed);
                }
                ModuleWallAct::MergeInto { source, target } => {
                    if source != target {
                        let target_name = name_of(&target);
                        self.arm_module_merge_review(&source, &target, &target_name);
                    }
                }
            }
        }

        // The empty-folder placeholder's create dialog: the
        // wall-top create form is gone (user ruling
        // 2026-12-06 18:07), so the placeholder's entry
        // takes the name here, in the rename dialog's
        // posture. The write is the removed form's own POST,
        // filed into the folder the placeholder stands for.
        if self.content.module_pending_create.is_some() {
            let mut confirm = false;
            let mut cancel = false;
            // Converge batch 3: the bare Window (no frame,
            // no title row of its own) is the standard
            // modal now; the footer's cancel, the header
            // close mark, backdrop and Esc all land on
            // the same cancel the old button produced.
            let dialog = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("module-create"),
                    "新建模块",
                    ChromeIcon::Bell,
                )
                .no_icon()
                .width(300.0),
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.content.module_new_name)
                            .hint_text("输入模块名称")
                            .desired_width(260.0),
                    );
                    confirm = crate::modal_kit::footer(ui, "创建模块", true);
                },
            );
            if dialog.should_close() && !confirm {
                cancel = true;
            }
            if confirm {
                let name = self.content.module_new_name.trim().to_string();
                if name.is_empty() {
                    self.msg = "请先填写模块名称".to_string();
                } else if let Some(folder) = self.content.module_pending_create.take() {
                    let folder_id = if folder == "__root__" {
                        String::new()
                    } else {
                        folder
                    };
                    match self.call_work(
                        "POST",
                        "/v1/modules",
                        Some(json!({
                            "name": name, "description": "",
                            "group_id": self.content.import_group,
                            "folder_id": folder_id.clone()
                        })),
                    ) {
                        Ok(v) => {
                            let id = v.get("module").map(|m| s(m, "id")).unwrap_or_default();
                            self.content.module_new_name.clear();
                            if !id.is_empty() {
                                // The paste landing's
                                // caliber, one card wide:
                                // the landed batch becomes
                                // the wall selection and
                                // tops the target, so the
                                // new card replaces any lit
                                // seam / stale multi instead
                                // of standing lit beside
                                // them.
                                self.content.module_multi.clear();
                                self.page_ref.target.activate_card(
                                    crate::page_ref_state::ListId::module_wall(
                                        &folder_id,
                                    ),
                                    id.clone(),
                                );
                                self.content.module_selected_id = Some(id);
                            }
                            self.msg = "模块已创建".to_string();
                        }
                        Err(e) => self.msg = format!("创建模块失败：{e}"),
                    }
                }
            } else if cancel {
                self.content.module_pending_create = None;
            }
        }

        // The card rename dialog: the write carries the full
        // (name, description) pair — the route treats an
        // absent field as empty, so the description rides
        // back verbatim.
        if self.content.module_rename.is_some() {
            let mut confirm = false;
            let mut cancel = false;
            // Converge batch 3: same standard-modal seat
            // as the create dialog above.
            let dialog = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("module-rename"),
                    "重命名模块",
                    ChromeIcon::Bell,
                )
                .no_icon()
                .width(300.0),
                |ui| {
                    if let Some((_, draft, _)) = &mut self.content.module_rename {
                        ui.add(egui::TextEdit::singleline(draft)
                            .hint_text("模块名称").desired_width(260.0));
                    }
                    confirm = crate::modal_kit::footer(ui, "确认", true);
                },
            );
            if dialog.should_close() && !confirm {
                cancel = true;
            }
            if confirm {
                if let Some((mid, name, description)) = self.content.module_rename.take() {
                    let name = name.trim().to_string();
                    if name.is_empty() {
                        self.msg = "模块名称不能为空".to_string();
                        self.content.module_rename = Some((mid, name, description));
                    } else {
                        match self.call_work("PUT", &format!("/v1/modules/{mid}"), Some(json!({
                            "name": name, "description": description
                        }))) {
                            Ok(_) => self.msg = "模块已重命名".to_string(),
                            Err(e) => self.msg = format!("重命名失败：{e}"),
                        }
                    }
                }
            } else if cancel {
                self.content.module_rename = None;
            }
        }
    }

    /// The build-an-index session's top bar (line XN-2,
    /// XN plan §3.3) is build_index_bar below; this is
    /// the insert-pick session's top bar (user ruling
    /// 2026-12-11): one row — the mode's title and
    /// gesture hint, then 页面排序 / the confirm under
    /// its own name （确认插入 at the seam, 确定 on the
    /// 模块更换 replacement) / 取消. The confirm lands
    /// the picks and returns to #20.1.1; 取消 returns
    /// with nothing written (the seam still located in
    /// insert mode). Modules already in the index stand
    /// greyed on the wall below. No chips row (user
    /// ruling 2026-12-11): pick order lives on the
    /// 页面排序 thumbnail face.
    fn insert_pick_bar(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        let _ = modules;
        let Some(session) = self.insert_pick.clone() else {
            return;
        };
        // The head row is the 标准确认栏 (std_confirm_bar,
        // user ruling 2026-12-11): the #31 drill header's
        // position and style carried to #30 — accent bar,
        // 页面排序 as the extra seat, then 取消, the
        // confirm rightmost under its own name. The bar's
        // head speaks the session's mode: the seam insert
        // and the entry card's 模块更换 replacement share
        // this face; only the title, the gesture hint and
        // the confirm's name differ. No chips row below:
        // order lives on the 页面排序 thumbnail face, and
        // each card's foot line names its own place and
        // strategy.
        let replacing = session.replace.is_some();
        let mut act = None;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                act = Some(std_confirm_bar(
                    ui,
                    tr(if replacing { "确定" } else { "确认插入" }),
                    true,
                    Some(tr("页面排序")),
                    |ui| {
                        ui.label(
                            egui::RichText::new(tr(if replacing {
                                "模块更换"
                            } else {
                                "选择页面插入"
                            }))
                            .size(13.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(tr(if replacing {
                                "Ctrl/Shift+单击多选替换模块，单击单选；双击进详情选具体版本；已在索引中的模块置灰不可选。确定后原条目删除、所选模块在其位置插入。"
                            } else {
                                "单击模块卡选中，再点一次取消；双击进详情选具体版本；已在索引中的模块置灰不可选。"
                            }))
                            .size(12.5)
                            .color(egui::Color32::from_white_alpha(200)),
                        );
                    },
                ));
            });
        let act = act.expect("the head bar drew");
        let confirm = act.confirm;
        let cancel = act.cancel;
        let open_sort = act.extra;
        if open_sort {
            if let Some(session) = &mut self.insert_pick {
                session.sort_draft = Some(session.picks.clone());
                session.sort_drag = None;
            }
        }
        if confirm {
            self.insert_pick_confirm();
        } else if cancel {
            self.insert_pick_cancel();
        }
    }

    fn build_index_bar(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        let _ = modules;
        let Some(session) = self.build_index.clone() else {
            return;
        };
        let priority = self.lang_priority_codes();
        let folder_options: Vec<(String, String)> =
            std::iter::once((String::new(), tr("未分类（根目录）").to_string()))
                .chain(self.folders.iter().filter_map(|f| {
                    if s(f, "scope") != "index" {
                        return None;
                    }
                    let fid = s(f, "id");
                    if fid.is_empty() {
                        None
                    } else {
                        Some((
                            fid,
                            crate::index_controls::folder_chain_label(&self.folders, f, &priority),
                        ))
                    }
                }))
                .collect();
        let current_folder_label = folder_options
            .iter()
            .find(|(fid, _)| *fid == session.folder)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| tr("未分类（根目录）").to_string());

        // The bar renders from the session snapshot and
        // collects its edits; they land on the session
        // after the draw, the finish last of all, so the
        // finish reads the name / folder / picks exactly
        // as the bar last showed them.
        let mut name_edit = session.name.clone();
        let mut folder_edit = session.folder.clone();
        // The head row is the 标准确认栏 (std_confirm_bar,
        // user ruling 2026-12-11): the #31 drill header's
        // position and style carried to #30 — accent bar,
        // 页面排序 as the extra seat, then 取消, the
        // confirm rightmost under its own name （确认 on
        // the reselect, 完成 on the plain build).
        let mut act = None;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                act = Some(std_confirm_bar(
                    ui,
                    tr(if session.reselect.is_some() {
                        "确认"
                    } else {
                        "完成"
                    }),
                    true,
                    Some(tr("页面排序")),
                    |ui| {
                    // The 重选页面 head (user rulings
                    // 2026-12-04 23:28 / 2026-12-11): the
                    // same bar, naming the index being
                    // re-picked instead of the new-index
                    // name/folder seats below.
                    if let Some(seed) = &session.reselect {
                        ui.label(
                            egui::RichText::new(tr("重选页面"))
                                .size(13.0)
                                .strong()
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(seed.index_name.clone())
                                .size(12.5)
                                .color(egui::Color32::from_white_alpha(200)),
                        );
                    } else {
                    ui.label(
                        egui::RichText::new(tr("新建索引"))
                            .size(13.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    if let Some(template) = &session.template {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("模板：{name}"),
                                &[("name", template.name.as_str())],
                            ))
                            .size(12.5)
                            .color(egui::Color32::from_white_alpha(200)),
                        );
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut name_edit)
                            .hint_text(tr("输入索引名称"))
                            .desired_width(220.0),
                    );
                    ui.label(
                        egui::RichText::new(tr("建在："))
                            .size(12.5)
                            .color(egui::Color32::WHITE),
                    );
                    egui::ComboBox::from_id_salt("build-index-folder")
                        .selected_text(current_folder_label)
                        .show_ui(ui, |ui| {
                            for (fid, label) in &folder_options {
                                ui.selectable_value(&mut folder_edit, fid.clone(), label.clone());
                            }
                        });
                    }
                    },
                ));
                // No chips row under the head (user
                // ruling 2026-12-11): the long numbered
                // pick string is retired on every session
                // head — order lives on the 页面排序
                // thumbnail face, and each card's foot
                // line names its own place and strategy.
            });
        let act = act.expect("the head bar drew");
        let finish = act.confirm;
        let cancel = act.cancel;
        let open_sort = act.extra;
        if let Some(session) = &mut self.build_index {
            if open_sort {
                session.sort_draft = Some(session.picks.clone());
                session.sort_drag = None;
            }
            if name_edit != session.name {
                session.name = name_edit;
            }
            if folder_edit != session.folder {
                session.folder = folder_edit;
            }
        }
        if finish {
            self.build_index_finish();
        } else if cancel {
            self.build_index_cancel();
        }
    }


    /// The pick sessions' sort fields — picks, draft
    /// order, drag seat — off whichever session carries
    /// a sort draft (build/reselect or insert/replace;
    /// the sessions are mutually exclusive, so at most
    /// one answers). The sort face writes only through
    /// these.
    fn pick_sort_fields(
        &mut self,
    ) -> Option<(
        &mut Vec<crate::index::CanonicalPick>,
        &mut Option<Vec<crate::index::CanonicalPick>>,
        &mut Option<usize>,
    )> {
        if let Some(sess) = &mut self.build_index {
            if sess.sort_draft.is_some() {
                return Some((&mut sess.picks, &mut sess.sort_draft, &mut sess.sort_drag));
            }
        }
        if let Some(sess) = &mut self.insert_pick {
            if sess.sort_draft.is_some() {
                return Some((&mut sess.picks, &mut sess.sort_draft, &mut sess.sort_drag));
            }
        }
        None
    }

    /// The 页面排序 sort face (user ruling 2026-12-11,
    /// opened first on the reselect head and carried to
    /// the build / insert / replace heads the same
    /// day): 页面排序 on a session head opens this face
    /// over the #30 session — the sequence thumbnails
    /// view's tile wall form (280 tiles through the
    /// standard page thumbnail, showroom_columns' grid)
    /// carrying one tile per pick in draft order,
    /// dragged on the shared drag-float seat
    /// (long-press, faded float, placeholder + shift). The top row is
    /// the #30 session head's form: 页面排序 named at
    /// the left, 确认 then 取消 at the right. 确认
    /// writes the draft back as the session's pick
    /// order and returns to the #30 picking wall; 取消
    /// (or Esc) discards the draft — the picks stand
    /// exactly as they were. Nothing here writes
    /// outside the session.
    fn pick_sort_body(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        // Whichever session carries the draft stands
        // under this face; the subtitle names it where
        // it has a name to show (the reselect's index,
        // the plain build's name draft).
        let (draft, sort_drag, subtitle) = if let Some(session) = self
            .build_index
            .as_ref()
            .filter(|sess| sess.sort_draft.is_some())
        {
            let subtitle = match &session.reselect {
                Some(seed) => Some(seed.index_name.clone()),
                None if !session.name.trim().is_empty() => Some(session.name.clone()),
                None => None,
            };
            (
                session.sort_draft.clone().unwrap_or_default(),
                session.sort_drag,
                subtitle,
            )
        } else if let Some(session) = self
            .insert_pick
            .as_ref()
            .filter(|sess| sess.sort_draft.is_some())
        {
            (
                session.sort_draft.clone().unwrap_or_default(),
                session.sort_drag,
                None,
            )
        } else {
            return;
        };
        // Tile data in draft order: name and cover version
        // off the wall's own list read (a fixed pick covers
        // with its pinned version), strategy wording the
        // retired chips row's own wording.
        let mut tiles: Vec<(String, String, String)> = Vec::new();
        for pick in &draft {
            let module = modules.iter().find(|m| s(m, "id") == pick.module_id);
            let name = module
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| pick.module_id.clone());
            let cover = match &pick.version_id {
                Some(version_id) => version_id.clone(),
                None => module
                    .and_then(|m| {
                        m.get("latest_resolution")
                            .filter(|v| v.is_object())
                            .map(|res| s(res, "version_id"))
                            .filter(|v| !v.is_empty())
                            .or_else(|| {
                                m.get("draft_cover")
                                    .filter(|v| v.is_object())
                                    .map(|dc| s(dc, "version_id"))
                            })
                    })
                    .unwrap_or_default(),
            };
            let strategy = match &pick.version_id {
                None => tr("保持最新").to_string(),
                Some(version_id) => {
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                        .ok();
                    let number = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default()
                        .iter()
                        .find(|v| s(v, "id") == *version_id)
                        .map(|v| s(v, "number"))
                        .filter(|n| !n.is_empty());
                    match number {
                        Some(n) => craft_i18n::fmt(tr("固定 v{n}"), &[("n", &n)]).to_string(),
                        None => tr("固定版").to_string(),
                    }
                }
            };
            tiles.push((name, cover, strategy));
        }
        // The top row is the 标准确认栏 (std_confirm_bar,
        // user ruling 2026-12-11), the #31 drill header's
        // position and style: 页面排序 named at the left
        // in white on the accent bar, 取消 then 确认 at
        // the right, confirm rightmost.
        let mut act = None;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                act = Some(std_confirm_bar(ui, tr("确认"), true, None, |ui| {
                    ui.label(
                        egui::RichText::new(tr("页面排序"))
                            .size(13.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    if let Some(subtitle) = &subtitle {
                        ui.label(
                            egui::RichText::new(subtitle.clone())
                                .size(12.5)
                                .color(egui::Color32::from_white_alpha(200)),
                        );
                    }
                    ui.label(
                        egui::RichText::new(tr("拖动缩略图调整顺序"))
                            .size(12.5)
                            .color(egui::Color32::from_white_alpha(200)),
                    );
                }));
            });
        let act = act.expect("the head bar drew");
        let confirm = act.confirm;
        let mut cancel = act.cancel;
        // The drag rides the shared drag-float seat
        // (user report 2026-12-23: this face still dragged
        // the old way — instant press, seam line, bare
        // thumbnail ghost, no placeholder, no shift).
        // Long-press gate (0.25s), the card itself faded
        // and floating (paint_drag_float), a placeholder
        // slot at the seat and the other tiles shifting
        // aside on DragShiftAnim — the #20/#30 walls'
        // exact form, wired through dragfloat_*, never
        // hand-rolled here. The press state rides temp
        // data; the session's sort_drag stays the armed
        // seat other code already reads.
        let press_key = egui::Id::new("pick-sort-press");
        let mut press = ui
            .data_mut(|d| {
                d.get_temp::<Option<(usize, LongPressGate, egui::Vec2, egui::Vec2)>>(press_key)
            })
            .flatten();
        if let Some((idx, gate, _, _)) = &mut press {
            if !gate.armed {
                match gate.update(ui.ctx()) {
                    LongPressStep::Arm => {
                        if let Some((_, _, drag)) = self.pick_sort_fields() {
                            *drag = Some(*idx);
                        }
                    }
                    LongPressStep::Cancel => press = None,
                    LongPressStep::Keep => {}
                }
            }
        }
        let ids: Vec<String> = draft.iter().map(|pick| pick.module_id.clone()).collect();
        let dragged_ids: Vec<String> = sort_drag
            .and_then(|idx| ids.get(idx).cloned())
            .into_iter()
            .collect();
        let display: Vec<Option<usize>> = if dragged_ids.is_empty() {
            (0..tiles.len()).map(Some).collect()
        } else {
            match dragfloat_begin(ui, "pick-sort-rects", "pick-sort-order", &ids, &dragged_ids, false)
            {
                Some(slots) => slots
                    .iter()
                    .map(|slot| {
                        slot.as_ref()
                            .map(|id| ids.iter().position(|r| r == id).unwrap_or(0))
                    })
                    .collect(),
                None => (0..tiles.len()).map(Some).collect(),
            }
        };
        let placeholder_active = display.iter().any(|slot| slot.is_none());
        let prev_heights: std::collections::HashMap<String, f32> =
            dragfloat_prev(ui, "pick-sort-rects")
                .rects
                .into_iter()
                .map(|(id, rect)| (id, rect.height()))
                .collect();
        let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut store_rects: Vec<(String, egui::Rect)> = Vec::new();
        // The sort wall counts its columns from the
        // viewport width measured outside its scroll area,
        // the picking wall's discipline (module_wall_body):
        // the content's own available_width can ratchet
        // wider than the screen and stop the wrap.
        let sort_w = (ui.available_width() - 40.0).max(1.0);
        let (cols, cell_w) = card_grid(sort_w);
        let tile_h = prev_heights
            .values()
            .next()
            .copied()
            .unwrap_or(cell_w * 9.0 / 16.0 + 24.0);
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("pick-sort-thumbs")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(sort_w);
                        if tiles.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("尚未选择模块"))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            return;
                        }
                        let total = display.len();
                        for row_start in (0..total).step_by(cols) {
                            let row_end = (row_start + cols).min(total);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                for slot_pos in row_start..row_end {
                                    let Some(idx) = display[slot_pos] else {
                                        let rect = dragfloat_placeholder_slot(
                                            ui,
                                            egui::vec2(cell_w, tile_h),
                                        );
                                        if let Some(from) = sort_drag {
                                            rects.push((from, rect));
                                            if let Some(id) = ids.get(from) {
                                                store_rects.push((id.clone(), rect));
                                            }
                                        }
                                        continue;
                                    };
                                    let (name, cover, strategy) = &tiles[idx];
                                    let page = ShowroomPage {
                                        version_id: cover.clone(),
                                        slot: 0,
                                        note: String::new(),
                                        lang: String::new(),
                                    };
                                    let caption = format!(
                                        "{}. {} \u{b7} {}",
                                        slot_pos + 1,
                                        name,
                                        strategy
                                    );
                                    let layout_rect = if placeholder_active {
                                        let this = &mut *self;
                                        let (layout, _) = dragfloat_slot(
                                            ui,
                                            egui::vec2(cell_w, tile_h),
                                            &ids[idx],
                                            |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_width(cell_w);
                                                    this.showroom_page_thumbnail(
                                                        ui, &page, cell_w, false, false, None,
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(caption.clone())
                                                            .size(11.0)
                                                            .color(palette_color(TEXT_FAINT)),
                                                    );
                                                });
                                            },
                                        );
                                        layout
                                    } else {
                                        let mut tile_rect = egui::Rect::NOTHING;
                                        ui.vertical(|ui| {
                                            ui.set_width(cell_w);
                                            let response = self.showroom_page_thumbnail(
                                                ui, &page, cell_w, false, false, None,
                                            );
                                            ui.label(
                                                egui::RichText::new(caption.clone())
                                                    .size(11.0)
                                                    .color(palette_color(TEXT_FAINT)),
                                            );
                                            tile_rect = response.rect.union(ui.min_rect());
                                        });
                                        tile_rect
                                    };
                                    rects.push((idx, layout_rect));
                                    store_rects.push((ids[idx].clone(), layout_rect));
                                }
                            });
                            if row_end < total {
                                ui.add_space(12.0);
                            }
                        }
                    });
            });
        dragfloat_store_rects(ui, "pick-sort-rects", store_rects);
        // A fresh press starts the long-press watch; the
        // drag arms only through the gate above.
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
            press = None;
        }
        if press.is_none()
            && sort_drag.is_none()
            && ui.input(|i| i.pointer.primary_pressed())
        {
            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                if let Some((idx, rect)) =
                    rects.iter().find(|(_, r)| r.contains(origin)).map(|(i, r)| (*i, *r))
                {
                    let now = ui.input(|i| i.time);
                    press = Some((
                        idx,
                        LongPressGate::start(now, origin),
                        origin - rect.min,
                        rect.size(),
                    ));
                }
            }
        }
        if let (Some(from), Some((_, gate, grab, size)), Some(pos)) =
            (sort_drag, press, pointer)
        {
            if gate.armed {
                if let Some((name, cover, strategy)) = tiles.get(from) {
                    // The tile itself floats (same ruling as
                    // #20.1.1: no face change while dragging):
                    // thumbnail + caption at the press size,
                    // faded, over the shared shadow — not a
                    // standard card.
                    let rect = drag_ghost_rect(pos, grab, size, ui.clip_rect());
                    let painter = ui.painter();
                    for (dy, alpha) in [(10.0, 0.10), (6.0, 0.12), (3.0, 0.14)] {
                        painter.rect_filled(
                            rect.translate(egui::vec2(0.0, dy)),
                            CARD_RADIUS as f32,
                            faded(egui::Color32::BLACK, alpha),
                        );
                    }
                    let page = ShowroomPage {
                        version_id: cover.clone(),
                        slot: 0,
                        note: String::new(),
                        lang: String::new(),
                    };
                    let caption = format!("{}. {} \u{b7} {}", from + 1, name, strategy);
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .id_salt("pick-sort-float"),
                        |ui| {
                            ui.set_opacity(DRAG_FLOAT_OPACITY);
                            ui.vertical(|ui| {
                                ui.set_width(size.x);
                                self.showroom_page_thumbnail(
                                    ui, &page, size.x, false, false, None,
                                );
                                ui.label(
                                    egui::RichText::new(caption)
                                        .size(11.0)
                                        .color(palette_color(TEXT_FAINT)),
                                );
                            });
                        },
                    );
                }
                if ui.input(|i| i.pointer.primary_released()) {
                    // The placeholder seat is the drop.
                    let target = match dragfloat_active_before_for(
                        ui,
                        "pick-sort-order",
                        &dragged_ids,
                    ) {
                        Some(before) => before
                            .as_ref()
                            .and_then(|id| ids.iter().position(|r| r == id))
                            .unwrap_or(ids.len()),
                        None => deck_drag_target(&rects, pos),
                    };
                    if let Some((_, draft_slot, drag)) = self.pick_sort_fields() {
                        *drag = None;
                        if let Some(draft) = draft_slot {
                            if from < draft.len() {
                                let pick = draft.remove(from);
                                let mut at = target;
                                if at > from {
                                    at -= 1;
                                }
                                let at = at.min(draft.len());
                                draft.insert(at, pick);
                            }
                        }
                    }
                    dragfloat_clear(ui, "pick-sort-order");
                    press = None;
                }
            }
        } else if !primary_down {
            press = None;
            if sort_drag.is_some() {
                if let Some((_, _, drag)) = self.pick_sort_fields() {
                    *drag = None;
                }
                dragfloat_clear(ui, "pick-sort-order");
            }
        }
        ui.data_mut(|d| d.insert_temp(press_key, press));
        if confirm || cancel {
            ui.data_mut(|d| {
                d.insert_temp::<Option<(usize, LongPressGate, egui::Vec2, egui::Vec2)>>(
                    press_key,
                    None,
                )
            });
            dragfloat_clear(ui, "pick-sort-order");
            dragfloat_clear(ui, "pick-sort-rects");
        }
        if confirm {
            if let Some((picks, draft_slot, drag)) = self.pick_sort_fields() {
                if let Some(draft) = draft_slot.take() {
                    *picks = draft;
                }
                *drag = None;
            }
        } else if cancel {
            if let Some((_, draft_slot, drag)) = self.pick_sort_fields() {
                *draft_slot = None;
                *drag = None;
            }
        }
    }

    /// A fixed pick's version number for the session
    /// badge, memoized on the change stamp (perf P2): a
    /// renumber is a committed write and moves the stamp,
    /// so a cached number can never outlive its numbering.
    /// Without a stamp the detail read runs as before.
    fn pick_version_number(
        &mut self,
        stamp: Option<(u64, i64)>,
        module_id: &str,
        version_id: &str,
    ) -> Option<String> {
        if let Some(stamp) = stamp {
            if !matches!(
                &self.content.module_pick_number_cache,
                Some((s, _)) if *s == stamp
            ) {
                self.content.module_pick_number_cache =
                    Some((stamp, std::collections::HashMap::new()));
            }
            let key = (module_id.to_string(), version_id.to_string());
            if let Some(hit) = self
                .content
                .module_pick_number_cache
                .as_ref()
                .and_then(|(_, map)| map.get(&key))
            {
                return hit.clone();
            }
            let number = self.read_version_number(module_id, version_id);
            if let Some((_, map)) = &mut self.content.module_pick_number_cache {
                map.insert(key, number.clone());
            }
            return number;
        }
        self.read_version_number(module_id, version_id)
    }

    fn read_version_number(
        &mut self,
        module_id: &str,
        version_id: &str,
    ) -> Option<String> {
        let detail = self
            .call_work("GET", &format!("/v1/modules/{module_id}"), None)
            .ok();
        detail
            .as_ref()
            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .find(|v| s(v, "id") == version_id)
            .map(|v| s(v, "number"))
            .filter(|n| !n.is_empty())
    }

    /// Render the #30 module wall's scrollable folder sections
    /// inside a uniform 20px frame, matching the #20 wall's
    /// vertical-flow discipline.
    fn module_wall_body(&mut self, ui: &mut egui::Ui, ctx: &mut ModuleWallRenderCtx<'_>) {
        let requested_language = self.pref_lang();
        let mut content_rects: Vec<egui::Rect> = Vec::new();
        // The build-an-index session branch (line XN-2,
        // user ruling 2026-12-07 03:32): while a session
        // stands, this wall is its picking face. The
        // exception's boundaries (XN plan §3.7): it lives
        // only while the session stands and only on this
        // wall; it changes only what a plain click means —
        // toggling the module's pick, never the standing
        // selection — while a double click still drills
        // into #31, now with the session's drill armed;
        // and the moment the session ends, every gesture
        // below is the standing one again, byte for byte.
        let in_session = self.build_index.is_some() || self.insert_pick.is_some();
        // The armed drag's snapshot for this render
        // (drag-float batch): the dragged set, its home
        // folder and the placeholder seat the previous
        // frame's resolve settled — the grid below
        // renders exactly that seat, and the resolve at
        // the body's foot only ever settles the NEXT
        // frame's seat (a release lands on the seat
        // shown, never on a same-frame recomputation).
        // Snapshotted owned because the card render
        // borrows the float state mutably for the shift
        // animation while it reads these.
        let drag_armed_ids: Option<Vec<String>> = ctx
            .drag_source
            .as_ref()
            .filter(|drag| drag.seat.armed())
            .map(|drag| drag.seat.ids.clone());
        let drag_home: Option<Option<String>> = if drag_armed_ids.is_some() {
            ctx.drag_float.as_ref().and_then(|float| float.home.clone())
        } else {
            None
        };
        let drag_shown_seat: Option<Option<String>> = if drag_armed_ids.is_some() {
            match ctx.drag_float.as_ref().map(|float| &float.placeholder) {
                Some(ModuleDragPlaceholder::Shown(before)) => Some(before.clone()),
                _ => None,
            }
        } else {
            None
        };
        // A placeholder slot stands at the pressed card's
        // height (the seat's size), so the yield keeps
        // the row rhythm the dragged card left.
        let placeholder_h = ctx
            .drag_source
            .as_ref()
            .map(|drag| drag.seat.size.y)
            .unwrap_or(0.0);
        // The wall's viewport width, measured OUTSIDE the
        // scroll area (user report 2026-12-11: entering
        // #30 through 重选页面, a folder's cards ran off
        // to the right in one row instead of wrapping to
        // the screen). Inside the vertical ScrollArea the
        // content Ui can be wider than the viewport — the
        // area expands to fit overflowing content — so a
        // column count read from the content's own
        // available_width feeds on itself: one overflowing
        // row widens the content, the next count admits
        // more columns, and the grid never wraps again.
        // The frame's 20px margins are the only inset (the
        // scroll bar floats, palette.rs), so the grid
        // counts from this width and the content's max
        // width is pinned to it; the standing wall and
        // every picking session share this one body, so
        // all of them wrap to the screen alike.
        let wall_w = (ui.available_width() - 40.0).max(1.0);
        // Counted from the viewport width measured outside
        // the scroll area (wall_w above), never the
        // content's own available_width — one count for
        // every section (perf P2 hoist; the count never
        // varied by section).
        let (columns, card_w) = card_grid(wall_w);
        // Row virtualization (perf P2): armed only under a
        // change stamp and with no context menu open (a
        // menu's card must stay real-built while it shows;
        // menu-open frames are input-paced, not scroll
        // frames). Session kind rides the key: the badge
        // line and the insert greyed line change card
        // heights between the wall's three postures.
        let session_kind = if self.build_index.is_some() {
            1
        } else if self.insert_pick.is_some() {
            2
        } else {
            0
        };
        let virt = self.content.module_card_heights.begin(
            ctx.stamp
                .map(|s| (s, card_w.to_bits(), session_kind, ctx.requested_language)),
        ) && !egui::Popup::is_any_open(ui.ctx());
        let perf_started = wall_perf_start();
        let mut rendered_cards = 0usize;
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("canonical-module-wall")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(wall_w);
                        if matches!(ctx.wall_scroll, Some(None)) {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                        }
                        // No empty-wall sentence: with no
                        // modules the wall shows only its
                        // sections and their placeholder cards
                        // (the create / import entries live on
                        // those cards) — the unfiltered empty
                        // sentence goes the way of the filtered
                        // one (user rulings 2026-12-06 19:12
                        // and 2026-12-07 08:53).
                        // The wall's own empty state (tail
                        // line T8, 2026-12-19): when no
                        // section stands at all — a name
                        // search with no match suppresses
                        // every empty section — the wall
                        // was bare with no create entry.
                        // The shared placeholder card stands
                        // here instead, its pair filed into
                        // the root bucket; a picking session
                        // keeps it inert, the empty-folder
                        // placeholder's own gate. Still no
                        // sentence.
                        if ctx.sections.is_empty() {
                            let (rect, want_new, want_import) =
                                empty_placeholder_card(
                                    ui,
                                    wall_w,
                                    tr("新建模块"),
                                    Some(tr("导入 PPT")),
                                );
                            content_rects.push(rect);
                            ctx.empty_rects.push((None, rect));
                            if want_new && !in_session {
                                ctx.acts.push(ModuleWallAct::EmptyNew(
                                    "__root__".to_string(),
                                ));
                            }
                            if want_import && !in_session {
                                ctx.acts.push(ModuleWallAct::EmptyImport(
                                    "__root__".to_string(),
                                ));
                            }
                        }
                        // The drag resolve's wall clip (line
                        // WK): the section blocks span it.
                        let wall_clip = ui.clip_rect();
                        for (at, sec) in ctx.sections.iter().enumerate() {
                            if at > 0 {
                                ui.add_space(8.0);
                            }
                            // The shared group header (user ruling
                            // 2026-12-05: every wall's group headers take
                            // the #30 form — the folder's ancestor-chain
                            // label, its note beside it, the full-width
                            // rule; no count rides along).
                            let sec_hdr = group_header(
                                ui,
                                if sec.key == "__root__" { tr("模块 · 根目录") } else { &sec.label },
                                sec.note.as_deref(),
                                sec.depth,
                                |_| {},
                            );
                            content_rects.push(sec_hdr);
                            // The section's drag geometry
                            // (line WK): its block spans from
                            // the header to the section's foot;
                            // its folder in the drag machine's
                            // shape (None = the folder-less
                            // root group).
                            let sec_top = sec_hdr.top();
                            let sec_folder: Option<String> = if sec.key == "__root__" {
                                None
                            } else {
                                Some(sec.key.clone())
                            };
                            if let Some(Some(want)) = &ctx.wall_scroll {
                                let hit = if want.is_empty() {
                                    sec.key == "__root__"
                                } else {
                                    sec.key == *want
                                };
                                if hit {
                                    ui.scroll_to_rect(sec_hdr, Some(egui::Align::TOP));
                                }
                            }
                            // (A dragged module card dropped on
                            // the section header re-files into
                            // this section's folder — the drag
                            // resolve at the end of this body
                            // reads it as the block's append
                            // seat, line WK.)
                            // An empty real folder's placeholder (the
                            // #30 form, as the #20 list paints it): a
                            // bordered frame under the group header with
                            // the two create entries for THIS folder.
                            // Shown on the standing grouped list and
                            // under a filter anchor alike (absorbed
                            // from PR #14, user ruling 2026-12-06
                            // 18:32); the root bucket shows it as
                            // well — the other pseudo sections never
                            // do (note None marks them).
                            if (sec.note.is_some() || sec.key == "__root__") && sec.rows.is_empty()
                            {
                                // The shared empty-placeholder card
                                // (widgets::empty_placeholder_card, line
                                // WR): the standard-card geometry and
                                // the measured create-entry pair are
                                // the helper's; this face keeps only
                                // its rect bookkeeping and its acts.
                                let (rect, want_new, want_import) = empty_placeholder_card(
                                    ui,
                                    wall_w,
                                    tr("新建模块"),
                                    Some(tr("导入 PPT")),
                                );
                                content_rects.push(rect);
                                ctx.empty_rects.push((sec_folder.clone(), rect));
                                // (In a build session the
                                // placeholder's create entries
                                // stand down with the rest of
                                // the wall's write gestures —
                                // line XN-2; the placeholder
                                // card itself still paints.)
                                if want_new && !in_session {
                                    ctx.acts.push(ModuleWallAct::EmptyNew(sec.key.clone()));
                                }
                                if want_import && !in_session {
                                    ctx.acts.push(ModuleWallAct::EmptyImport(sec.key.clone()));
                                }
                            }
                            // The section's display slots
                            // (drag-float batch): plain rows
                            // everywhere except the armed
                            // drag's home group while its
                            // placeholder seat shows — there
                            // the dragged cards leave the
                            // display order and one
                            // placeholder slot per dragged
                            // card stands at the seat, the
                            // rest yielding behind it
                            // (drag_placeholder_order, the
                            // shared seat's order). The slot
                            // count equals the group count,
                            // so the grid's rows and the
                            // sections below keep their
                            // geometry; display_order still
                            // records the group's ORIGINAL
                            // order whole (the drop's
                            // no-op simulation and the
                            // selection range read it), and
                            // the home slot rects are kept
                            // for the resolve's base
                            // geometry. A placeholder order
                            // that does not name this group
                            // exactly falls back to the
                            // plain rows — never a partial
                            // wall.
                            let is_drag_home = drag_armed_ids.is_some()
                                && drag_home.as_ref() == Some(&sec_folder);
                            let group_ids: Vec<String> = if is_drag_home {
                                sec.rows.iter().map(|row| s(row, "id")).collect()
                            } else {
                                Vec::new()
                            };
                            let mut placeholder_live = false;
                            let slots: Vec<Option<&Value>> = match (
                                is_drag_home,
                                &drag_shown_seat,
                                &drag_armed_ids,
                            ) {
                                (true, Some(before), Some(ids)) => {
                                    let order = drag_placeholder_order(
                                        &group_ids,
                                        ids,
                                        before.as_deref(),
                                    );
                                    let by_id: std::collections::HashMap<&str, &Value> =
                                        sec.rows
                                            .iter()
                                            .map(|row| {
                                                (
                                                    row.get("id")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or(""),
                                                    row,
                                                )
                                            })
                                            .collect();
                                    let named = order.iter().all(|slot| {
                                        slot.as_ref()
                                            .is_none_or(|id| by_id.contains_key(id.as_str()))
                                    });
                                    if named && order.len() == group_ids.len() {
                                        placeholder_live = true;
                                        ctx.display_order
                                            .extend(group_ids.iter().cloned());
                                        order
                                            .iter()
                                            .map(|slot| {
                                                slot.as_ref().and_then(|id| {
                                                    by_id.get(id.as_str()).copied()
                                                })
                                            })
                                            .collect()
                                    } else {
                                        sec.rows.iter().map(Some).collect()
                                    }
                                }
                                _ => sec.rows.iter().map(Some).collect(),
                            };
                            let mut home_slot_rects: Vec<egui::Rect> = Vec::new();
                            if !sec.rows.is_empty() {
                                // The standard-card grid (showroom_columns'
                                // streaming count at the 280 minimum, std_card
                                // bodies — the #20 wall's posture, line UC).
                                let prev_spacing = ui.spacing().item_spacing;
                                ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
                                for row in slots.chunks(columns) {
                                    // Row virtualization (perf
                                    // P2): a row wholly outside
                                    // the viewport + overscan,
                                    // with every card's height
                                    // measured under the
                                    // standing key, allocates
                                    // its measured height and
                                    // synthesizes the exact
                                    // card rects a real render
                                    // would leave — display
                                    // order, drag geometry and
                                    // blank-click content all
                                    // read identically; only
                                    // the painting and layout
                                    // of off-screen cards is
                                    // skipped. A row with any
                                    // unmeasured card renders
                                    // whole and records it.
                                    let row_top = ui.cursor().top();
                                    let skip_h = if virt {
                                        let mut h = 0.0f32;
                                        let mut measured = true;
                                        for slot in row {
                                            // A placeholder slot's
                                            // height is known by
                                            // construction (the
                                            // pressed card's), so
                                            // a virtualized row
                                            // carrying one skips
                                            // exactly like a
                                            // measured card row —
                                            // its slot rect is
                                            // synthesized below
                                            // and the base
                                            // geometry reads the
                                            // same either way.
                                            let slot_h = match slot {
                                                Some(module) => self
                                                    .content
                                                    .module_card_heights
                                                    .height(&s(module, "id")),
                                                None => Some(placeholder_h),
                                            };
                                            match slot_h {
                                                Some(ch) => h = h.max(ch),
                                                None => {
                                                    measured = false;
                                                    break;
                                                }
                                            }
                                        }
                                        if measured
                                            && wall_row_offscreen(ui, row_top, h)
                                        {
                                            Some(h)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };
                                    if let Some(row_h) = skip_h {
                                        let row_left = ui.cursor().left();
                                        ui.allocate_exact_size(
                                            egui::vec2(wall_w, row_h),
                                            egui::Sense::hover(),
                                        );
                                        for (col, slot) in
                                            row.iter().enumerate()
                                        {
                                            let ch = match slot {
                                                Some(module) => self
                                                    .content
                                                    .module_card_heights
                                                    .height(&s(module, "id"))
                                                    .unwrap_or(row_h),
                                                None => placeholder_h,
                                            };
                                            let rect =
                                                egui::Rect::from_min_size(
                                                    egui::pos2(
                                                        row_left
                                                            + col as f32
                                                                * (card_w + 12.0),
                                                        row_top,
                                                    ),
                                                    egui::vec2(card_w, ch),
                                                );
                                            content_rects.push(rect);
                                            if is_drag_home {
                                                home_slot_rects.push(rect);
                                            }
                                            if let Some(module) = slot {
                                                let id = s(module, "id");
                                                if !placeholder_live {
                                                    ctx.display_order
                                                        .push(id.clone());
                                                }
                                                let folder = {
                                                    let f =
                                                        s(module, "folder_id");
                                                    if f.is_empty() {
                                                        None
                                                    } else {
                                                        Some(f)
                                                    }
                                                };
                                                if drag_armed_ids.is_some()
                                                    && !is_drag_home
                                                {
                                                    ctx.base_card_rects.push((
                                                        id.clone(),
                                                        folder.clone(),
                                                        rect,
                                                    ));
                                                }
                                                ctx.card_rects
                                                    .push((id, folder, rect));
                                            }
                                        }
                                        continue;
                                    }
                                    let row_left = ui.cursor().left();
                                    ui.horizontal_top(|ui| {
                                        for (col, slot) in row.iter().enumerate() {
                                            // A placeholder slot:
                                            // the yielded space
                                            // itself, at the
                                            // pressed card's
                                            // height, painted by
                                            // the shared seat.
                                            // It takes no gesture
                                            // and no display-order
                                            // entry (the group's
                                            // original order was
                                            // recorded whole at
                                            // the section head).
                                            let Some(module) = slot else {
                                                let (rect, _) = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(
                                                            card_w,
                                                            placeholder_h,
                                                        ),
                                                        egui::Sense::hover(),
                                                    );
                                                paint_drag_placeholder(ui, rect);
                                                content_rects.push(rect);
                                                if is_drag_home {
                                                    home_slot_rects.push(rect);
                                                }
                                                continue;
                                            };
                                            let module = *module;
                                            let id = s(module, "id");
                                            if !placeholder_live {
                                                ctx.display_order.push(id.clone());
                                            }
                                            rendered_cards += 1;
                                            // In a build session the
                                            // card's selected face is
                                            // its pick state (line
                                            // XN-2): a picked card
                                            // wears the standard
                                            // selected stroke, an
                                            // unpicked one does not,
                                            // and the standing
                                            // selection is neither
                                            // read nor written here.
                                            let session_pick_pos = self
                                                .build_index
                                                .as_ref()
                                                .and_then(|sess| {
                                                    sess.picks
                                                        .iter()
                                                        .position(|p| p.module_id == id)
                                                })
                                                .or_else(|| {
                                                    self.insert_pick
                                                        .as_ref()
                                                        .and_then(|sess| {
                                                            sess.picks.iter().position(|p| {
                                                                p.module_id == id
                                                            })
                                                        })
                                                });
                                            // The insert session's
                                            // greyed set (user
                                            // ruling 2026-12-11):
                                            // a module already in
                                            // the index stands
                                            // dimmed with its
                                            // reason and takes no
                                            // click — this is an
                                            // insert of new
                                            // entries, never the
                                            // 重选页面 active echo.
                                            let insert_greyed = self
                                                .insert_pick
                                                .as_ref()
                                                .is_some_and(|sess| sess.is_taken(&id));
                                            // In the 模块更换
                                            // replacement the
                                            // replaced entry's own
                                            // module greys with its
                                            // own reason.
                                            let replace_current = self
                                                .insert_pick
                                                .as_ref()
                                                .and_then(|sess| sess.replace.as_ref())
                                                .is_some_and(|seed| seed.module_id == id);
                                            // A reselect module
                                            // holding several
                                            // single-page entries:
                                            // its picks carry no
                                            // entry identity, so
                                            // its toggle (and its
                                            // drill re-pin) is
                                            // disabled and the
                                            // card says why, in
                                            // the insert-greyed
                                            // label's seat.
                                            let reselect_single_pages = self
                                                .build_index
                                                .as_ref()
                                                .map(|sess| {
                                                    sess.reselect_single_page_count(&id)
                                                })
                                                .unwrap_or(0);
                                            let selected = match session_pick_pos {
                                                Some(_) => true,
                                                None if in_session => false,
                                                None => selection_contains(
                                                    &self.content.module_selected_id,
                                                    &self.content.module_multi,
                                                    &id,
                                                ),
                                            };
                                            let name = s(module, "name");
                                            let description = s(module, "description");
                                            // Card face (line A2 semantics):
                                            // the module's follow-latest
                                            // presentation, resolved per
                                            // language by the list read. A
                                            // fallback presentation wears the
                                            // shared fallback mark (ruling
                                            // 2026-12-06 00:19: one mark for
                                            // both fallback kinds).
                                            // Borrowed, not cloned
                                            // (perf P2): the face
                                            // reads fields only.
                                            let res = module
                                                .get("latest_resolution")
                                                .filter(|v| v.is_object());
                                            // The card's tag data rides
                                            // beside the summary (user
                                            // ruling 2026-12-06 23:08):
                                            // 语言 / 页数 / 草稿 left the
                                            // summary text line for the
                                            // standard card's merged tag
                                            // row; the summary keeps only
                                            // the version descriptor that
                                            // is none of the four tags.
                                            let (cover, summary, fell_back, tag_draft, tag_language, tag_pages) = if let Some(res) = res {
                                                let number = res
                                                    .get("number")
                                                    .and_then(Value::as_str)
                                                    .unwrap_or("—");
                                                let language = s(res, "language");
                                                let pages = res
                                                    .get("page_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                let fell = res
                                                    .get("fell_back")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                (
                                                    s(res, "version_id"),
                                                    // The summary names
                                                    // the presented
                                                    // version's standing:
                                                    // 在用 while the
                                                    // landing is the
                                                    // module's pinned
                                                    // in-use version
                                                    // (line YC), 最新正式版
                                                    // for the derived
                                                    // greatest number.
                                                    if res
                                                        .get("pinned")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        format!("{} v{number}", tr("在用"))
                                                    } else {
                                                        format!("{} v{number}", tr("最新正式版"))
                                                    },
                                                    fell,
                                                    false,
                                                    language,
                                                    Some(pages as i64),
                                                )
                                            } else if let Some(dc) = module
                                                .get("draft_cover")
                                                .filter(|v| v.is_object())
                                            {
                                                let language = s(dc, "language");
                                                let pages = dc
                                                    .get("page_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                let fell = dc
                                                    .get("fell_back")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                (
                                                    s(dc, "version_id"),
                                                    String::new(),
                                                    fell,
                                                    true,
                                                    language,
                                                    Some(pages as i64),
                                                )
                                            } else {
                                                let drafts = module
                                                    .get("draft_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                (
                                                    String::new(),
                                                    "暂无正式版".to_string(),
                                                    false,
                                                    drafts > 0,
                                                    String::new(),
                                                    None,
                                                )
                                            };
                                            let mut tags = CardTags {
                                                draft: tag_draft,
                                                version: summary,
                                                missing: !cover.is_empty() && (fell_back ||
                                                    language_falls_back(&tag_language, &requested_language)),
                                                empty: !cover.is_empty() && tag_pages == Some(0),
                                                language: tag_language,
                                                pages: tag_pages,
                                                ..Default::default()
                                            };
                                            // The #30 caliber (user ruling
                                            // 2026-12-06 23:08): the module
                                            // wall shows no 页数 and no
                                            // 草稿 tag; 语言 and 缺译
                                            // ride as usual.
                                            tags.show_draft = false;
                                            tags.show_pages = false;
                                            // The session pick badge
                                            // (line XN-2): a picked
                                            // card names its place in
                                            // the bar's order and its
                                            // strategy, so the wall
                                            // and the bar cannot tell
                                            // different stories. A
                                            // fixed pick's number
                                            // resolves off the module
                                            // detail read — the pick
                                            // panel's own source.
                                            let pick_badge = session_pick_pos.map(|pos| {
                                                let strategy = match self
                                                    .build_index
                                                    .as_ref()
                                                    .and_then(|sess| sess.pick_for(&id))
                                                    .or_else(|| {
                                                        self.insert_pick
                                                            .as_ref()
                                                            .and_then(|sess| {
                                                                sess.pick_for(&id)
                                                            })
                                                    })
                                                    .and_then(|pick| pick.version_id.clone())
                                                {
                                                    None => tr("保持最新").to_string(),
                                                    Some(version_id) => {
                                                        // Stamp-keyed
                                                        // memo (perf
                                                        // P2): the
                                                        // detail read
                                                        // ran per
                                                        // picked card
                                                        // per frame.
                                                        let number = self
                                                            .pick_version_number(
                                                                ctx.stamp,
                                                                &id,
                                                                &version_id,
                                                            );
                                                        match number {
                                                            Some(n) => craft_i18n::fmt(
                                                                tr("固定 v{n}"),
                                                                &[("n", &n)],
                                                            )
                                                            .to_string(),
                                                            None => tr("固定版").to_string(),
                                                        }
                                                    }
                                                };
                                                craft_i18n::fmt(
                                                    tr("已选 · 第 {n} 位 · {strategy}"),
                                                    &[
                                                        ("n", &(pos + 1).to_string()),
                                                        ("strategy", &strategy),
                                                    ],
                                                )
                                                .to_string()
                                            });
                                            let formal_count = module
                                                .get("formal_count")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0);
                                            let draft_count = module
                                                .get("draft_count")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0);
                                            let created = fmt_time(i(module, "created_ms"));
                                            // The card's layout
                                            // slot and, while a
                                            // drag is armed, its
                                            // yield-animation
                                            // offset (drag-float
                                            // batch): the shared
                                            // DragShiftAnim tracks
                                            // each card's layout
                                            // rect and answers the
                                            // decaying delta from
                                            // where it stood, so a
                                            // card the placeholder
                                            // pushes aside glides
                                            // (~150ms, the seat's
                                            // own timing) instead
                                            // of jumping. The card
                                            // paints in a child Ui
                                            // at layout+offset —
                                            // clip restored to the
                                            // wall's, so the glide
                                            // crosses neighbouring
                                            // slots freely — while
                                            // the parent allocates
                                            // the layout slot
                                            // itself: row geometry,
                                            // card_rects and the
                                            // base geometry all
                                            // read the unshifted
                                            // slot, never the
                                            // painted position.
                                            // Virtualized rows do
                                            // not call offset (they
                                            // paint nothing); a
                                            // card scrolling back
                                            // into view re-enters
                                            // through the seat's
                                            // own first-sight
                                            // handling.
                                            let layout_rect = egui::Rect::from_min_size(
                                                egui::pos2(
                                                    row_left
                                                        + col as f32
                                                            * (card_w + 12.0),
                                                    row_top,
                                                ),
                                                egui::vec2(
                                                    card_w,
                                                    self.content
                                                        .module_card_heights
                                                        .height(&id)
                                                        .unwrap_or(
                                                            card_height(card_w),
                                                        ),
                                                ),
                                            );
                                            let shift_offset =
                                                if drag_armed_ids.is_some() {
                                                    let now =
                                                        ui.input(|i| i.time);
                                                    ctx.drag_float
                                                        .as_mut()
                                                        .map(|float| {
                                                            float.shift.offset(
                                                                ui.ctx(),
                                                                &id,
                                                                layout_rect,
                                                                now,
                                                            )
                                                        })
                                                        .unwrap_or(egui::Vec2::ZERO)
                                                } else {
                                                    egui::Vec2::ZERO
                                                };
                                            if shift_offset != egui::Vec2::ZERO {
                                                ui.ctx().request_repaint();
                                            }
                                            let mut shifted_ui;
                                            let card_ui: &mut egui::Ui =
                                                if drag_armed_ids.is_some() {
                                                    shifted_ui = ui.new_child(
                                                        egui::UiBuilder::new()
                                                            .max_rect(
                                                                layout_rect
                                                                    .translate(
                                                                        shift_offset,
                                                                    ),
                                                            )
                                                            .layout(
                                                                egui::Layout::top_down(
                                                                    egui::Align::Min,
                                                                ),
                                                            ),
                                                    );
                                                    shifted_ui
                                                        .set_clip_rect(ui.clip_rect());
                                                    &mut shifted_ui
                                                } else {
                                                    &mut *ui
                                                };
                                            let resp = self.std_card(
                                                card_ui,
                                                StdCard {
                                                    width: card_w,
                                                    title: &name,
                                                    cover: &cover,
                                                    cover_page: 0,
                                                    cover_lang: None,
                                                    cover_presentation: None,
                                                    selected,
                                                    scope: None,
                                                    variant: if tag_draft { CardVariant::Draft } else { CardVariant::Normal },
                                                    cut: self.page_ref.clipboard.is_cut(crate::page_ref_state::ClipPayloadKind::Modules, &id),
                                                },
                                                |app, ui| {
                                                    if insert_greyed {
                                                        ui.label(
                                                            egui::RichText::new(tr(
                                                                if replace_current {
                                                                    "当前条目"
                                                                } else {
                                                                    "已在索引中"
                                                                },
                                                            ))
                                                            .size(11.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    }
                                                    if reselect_single_pages >= 2 {
                                                        ui.label(
                                                            egui::RichText::new(
                                                                craft_i18n::fmt(
                                                                    tr("含 {n} 条单页引用，重选时不可整组取消"),
                                                                    &[(
                                                                        "n",
                                                                        &reselect_single_pages
                                                                            .to_string(),
                                                                    )],
                                                                ),
                                                            )
                                                            .size(11.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    }
                                                    card_tag_row(ui, &tags, |ui| {
                                                        // The resolved version's
                                                        // review mark propagates
                                                        // up to the card (ruling
                                                        // 2026-12-04 22:38). The
                                                        // 缺译 mark rides the
                                                        // merged tags now (the
                                                        // tags' `missing` field).
                                                        app.paint_review_chip_for(ui, &cover);
                                                    });
                                                    std_list_card_meta(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{formal_count} 个正式版 · {draft_count} 份草稿 · {created}"
                                                            ))
                                                            .size(11.0)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    });
                                                    // The pick badge line
                                                    // stands at the card's
                                                    // foot, below the meta
                                                    // line (user ruling
                                                    // 2026-12-11, named on
                                                    // the 重选页面 session;
                                                    // the one shared line
                                                    // serves every picking
                                                    // session alike). In a
                                                    // session the line
                                                    // always holds its
                                                    // height: an unpicked
                                                    // card renders the
                                                    // same label empty, so
                                                    // toggling a pick never
                                                    // collapses or grows
                                                    // the card. Outside a
                                                    // session no line
                                                    // renders at all.
                                                    if in_session {
                                                        ui.label(
                                                            egui::RichText::new(
                                                                pick_badge
                                                                    .as_deref()
                                                                    .unwrap_or("\u{00a0}"),
                                                            )
                                                            .size(11.5)
                                                            .color(palette_color(ACCENT)),
                                                        );
                                                    }
                                                },
                                            );
                                            if insert_greyed {
                                                ui.painter().rect_filled(
                                                    resp.response.rect,
                                                    egui::CornerRadius::same(6),
                                                    egui::Color32::from_rgba_unmultiplied(
                                                        128, 128, 128, 90,
                                                    ),
                                                );
                                            }
                                            // The parent allocates
                                            // the layout slot the
                                            // child Ui painted
                                            // beside (armed-drag
                                            // frames only; the
                                            // standing render
                                            // allocated through
                                            // std_card itself).
                                            if drag_armed_ids.is_some() {
                                                ui.allocate_exact_size(
                                                    egui::vec2(
                                                        card_w,
                                                        resp.response
                                                            .rect
                                                            .height(),
                                                    ),
                                                    egui::Sense::hover(),
                                                );
                                            }
                                            // Geometry bookkeeping
                                            // reads the LAYOUT slot
                                            // (actual height, slot
                                            // position), never the
                                            // animation-shifted
                                            // painted rect.
                                            let layout_rect =
                                                egui::Rect::from_min_size(
                                                    layout_rect.min,
                                                    egui::vec2(
                                                        card_w,
                                                        resp.response
                                                            .rect
                                                            .height(),
                                                    ),
                                                );
                                            content_rects.push(layout_rect);
                                            if is_drag_home {
                                                home_slot_rects.push(layout_rect);
                                            }
                                            // Measured height for
                                            // row virtualization
                                            // (perf P2).
                                            self.content
                                                .module_card_heights
                                                .record(
                                                    &id,
                                                    resp.response.rect.height(),
                                                );
                                            // The drag resolve's card
                                            // geometry (line WK): the
                                            // card's rect with its
                                            // home folder, in display
                                            // order.
                                            let card_folder = {
                                                let f = s(module, "folder_id");
                                                if f.is_empty() {
                                                    None
                                                } else {
                                                    Some(f)
                                                }
                                            };
                                            if drag_armed_ids.is_some()
                                                && !is_drag_home
                                            {
                                                ctx.base_card_rects.push((
                                                    id.clone(),
                                                    card_folder.clone(),
                                                    layout_rect,
                                                ));
                                            }
                                            ctx.card_rects.push((
                                                id.clone(),
                                                card_folder,
                                                layout_rect,
                                            ));
                                            // The whole card senses click and
                                            // drag through the standard
                                            // card's gesture signals (user
                                            // ruling 2026-12-06 21:42, read
                                            // in the component — cards.rs
                                            // std_card_signals): a click
                                            // selects (the shared selection
                                            // model — plain moves the anchor
                                            // and clears the multi set,
                                            // Ctrl/⌘ toggles, Shift takes the
                                            // display-order range), a double
                                            // click drills into #31, and a
                                            // drag carries the module card
                                            // payload.
                                            let card_signals = std_card_signals(
                                                ui,
                                                resp.response.rect,
                                                ui.scope_id()
                                                    .with(("canonical-module-card", id.as_str())),
                                                if in_session {
                                                    // A picking card is
                                                    // click-only (line
                                                    // XN-2): the session
                                                    // suspends the card
                                                    // drag, so no drag
                                                    // can start here.
                                                    egui::Sense::click()
                                                } else {
                                                    egui::Sense::click_and_drag()
                                                },
                                            );
                                            let card_resp = &card_signals.response;
                                            // Right-click selects first
                                            // (line S6): an unselected
                                            // card takes the plain-click
                                            // selection before its menu
                                            // renders, so the segment
                                            // acts on this card; a card
                                            // inside the multi set keeps
                                            // the set.
                                            if !in_session
                                                && self.insert_pick.is_none()
                                                && !selected
                                                && card_resp.secondary_clicked()
                                            {
                                                ctx.acts.push(ModuleWallAct::Select {
                                                    id: id.clone(),
                                                    ctrl: false,
                                                    shift: false,
                                                });
                                            }
                                            if !in_session
                                                && ctx.drag_source.is_none()
                                            {
                                                // The drag's
                                                // initiation
                                                // (line B): a
                                                // fresh press
                                                // seats the
                                                // shared
                                                // long-press
                                                // watch -- the
                                                // dragged set in
                                                // display order
                                                // (the effective
                                                // selection when
                                                // the pressed
                                                // card belongs to
                                                // it, the pressed
                                                // card alone
                                                // otherwise).
                                                // The seat arms
                                                // after the
                                                // 0.25s rest; a
                                                // click or scroll
                                                // start cancels
                                                // it in the
                                                // housekeeping.
                                                if let Some((origin, now)) =
                                                    press_hit(ui, resp.response.rect)
                                                {
                                                    let ids: Vec<String> = if selected {
                                                        let wanted: Vec<String> =
                                                            effective_selection(
                                                                &self.content.module_selected_id,
                                                                &self.content.module_multi,
                                                            );
                                                        let mut ordered: Vec<String> =
                                                            Vec::new();
                                                        for sec in ctx.sections.iter() {
                                                            for row in sec.rows.iter() {
                                                                let rid = s(row, "id");
                                                                if wanted.contains(&rid) {
                                                                    ordered.push(rid);
                                                                }
                                                            }
                                                        }
                                                        if ordered.is_empty() {
                                                            vec![id.clone()]
                                                        } else {
                                                            ordered
                                                        }
                                                    } else {
                                                        vec![id.clone()]
                                                    };
                                                    // The floating face
                                                    // is captured at
                                                    // the press, from
                                                    // the pressed
                                                    // card's own face
                                                    // data (drag-float
                                                    // batch): name,
                                                    // the cover version
                                                    // the card presents
                                                    // (page 0, the
                                                    // standing cover
                                                    // resolution — this
                                                    // wall names no
                                                    // cover language or
                                                    // presentation),
                                                    // and the card's
                                                    // tag row as
                                                    // rendered. The
                                                    // home group stands
                                                    // only when every
                                                    // dragged card
                                                    // shares the pressed
                                                    // card's folder; a
                                                    // cross-folder batch
                                                    // gets no
                                                    // placeholder and no
                                                    // wall landing (the
                                                    // standing
                                                    // same-group rule),
                                                    // only the float
                                                    // and the sidebar
                                                    // tree.
                                                    let pressed_folder =
                                                        s(module, "folder_id");
                                                    let same_folder =
                                                        ids.iter().all(|mid| {
                                                            ctx.sections
                                                                .iter()
                                                                .flat_map(|sec| {
                                                                    sec.rows.iter()
                                                                })
                                                                .find(|row| {
                                                                    s(row, "id")
                                                                        == *mid
                                                                })
                                                                .is_some_and(|row| {
                                                                    s(row, "folder_id")
                                                                        == pressed_folder
                                                                })
                                                        });
                                                    *ctx.drag_float =
                                                        Some(ModuleDragFloat {
                                                            face: DragFloatFace {
                                                                title: name.clone(),
                                                                cover: cover.clone(),
                                                                cover_page: 0,
                                                                cover_lang: None,
                                                                cover_presentation:
                                                                    None,
                                                                tags: tags.clone(),
                                                                extra_tags: Vec::new(),
                                                            },
                                                            home: if same_folder {
                                                                Some(
                                                                    if pressed_folder
                                                                        .is_empty()
                                                                    {
                                                                        None
                                                                    } else {
                                                                        Some(
                                                                            pressed_folder,
                                                                        )
                                                                    },
                                                                )
                                                            } else {
                                                                None
                                                            },
                                                            placeholder:
                                                                ModuleDragPlaceholder::Unset,
                                                            seat_pos: None,
                                                            shift: DragShiftAnim::default(),
                                                        });
                                                    *ctx.drag_source =
                                                        Some(ModuleCardDrag {
                                                            seat: CardDragSeat::new(
                                                                ids,
                                                                name.clone(),
                                                                origin,
                                                                resp.response.rect,
                                                                now,
                                                            ),
                                                        });
                                                }
                                            }
                                            // Armed wash +
                                            // gesture ownership
                                            // (line B): a card
                                            // the armed seat
                                            // carries wears the
                                            // wash and takes no
                                            // open / select.
                                            let drag_armed = matches!(
                                                ctx.drag_source,
                                                Some(d) if d.seat.carries(&id)
                                            );
                                            if drag_armed {
                                                paint_armed_wash(
                                                    ui,
                                                    resp.response.rect,
                                                );
                                            }
                                            if self.insert_pick.is_some() {
                                                // The insert
                                                // session's gestures
                                                // (user ruling
                                                // 2026-12-11): a
                                                // greyed module
                                                // (already in the
                                                // index) takes no
                                                // click at all; a
                                                // plain click
                                                // toggles the
                                                // module's pick; a
                                                // double click
                                                // drills into #31
                                                // to choose its
                                                // concrete version
                                                // (the drill bar
                                                // there lands it).
                                                if insert_greyed {
                                                    // Inert.
                                                } else if card_signals.open {
                                                    ctx.acts.push(
                                                        ModuleWallAct::InsertDrill(
                                                            id.clone(),
                                                        ),
                                                    );
                                                } else if card_signals.select {
                                                    let (ctrl, shift) = ui.input(|i| {
                                                        (
                                                            i.modifiers.ctrl
                                                                || i.modifiers.command,
                                                            i.modifiers.shift,
                                                        )
                                                    });
                                                    ctx.acts.push(
                                                        ModuleWallAct::InsertToggle {
                                                            id: id.clone(),
                                                            ctrl,
                                                            shift,
                                                        },
                                                    );
                                                }
                                            } else if in_session {
                                                // The session's two
                                                // gestures (line XN-2,
                                                // XN plan §3.3): a
                                                // plain click toggles
                                                // the module's pick —
                                                // Ctrl/Shift are not
                                                // read, the toggle is
                                                // the whole meaning of
                                                // a session click —
                                                // and a double click
                                                // drills into #31 to
                                                // pin the version
                                                // (the drill line
                                                // XN-3's confirm bar
                                                // reads). OPEN is
                                                // consumed first, the
                                                // standing chain's
                                                // own order, so a
                                                // drill never lands
                                                // as a toggle.
                                                if card_signals.open {
                                                    ctx.acts.push(ModuleWallAct::BuildDrill(
                                                        id.clone(),
                                                    ));
                                                } else if card_signals.select {
                                                    ctx.acts.push(ModuleWallAct::BuildToggle(
                                                        id.clone(),
                                                    ));
                                                }
                                            } else if drag_armed {
                                                // The armed drag
                                                // owns the gesture.
                                            } else if card_signals.open {
                                                ctx.acts.push(ModuleWallAct::Open(id.clone()));
                                            } else if card_signals.select {
                                                let (ctrl, shift) = ui.input(|i| {
                                                    (
                                                        i.modifiers.ctrl || i.modifiers.command,
                                                        i.modifiers.shift,
                                                    )
                                                });
                                                ctx.acts.push(ModuleWallAct::Select {
                                                    id: id.clone(),
                                                    ctrl,
                                                    shift,
                                                });
                                            }
                                            // 菜单节点懒构建（perf P2）：节点
                                            // 树（含文件夹子菜单、语言标签、
                                            // 六能力/缝段）只在菜单真正要显示
                                            // 的帧构建——右键按下帧或菜单已
                                            // 打开时；其余帧每卡零构建。会话
                                            // 中菜单永不打开（XN plan §3.3，
                                            // 会话挂起卡菜单的写），同此门。
                                            if !in_session
                                                && (card_resp.secondary_clicked()
                                                    || card_resp.context_menu_opened())
                                            {
                                                // The 修订语言 gate rides
                                                // the list payload (user
                                                // ruling 2026-12-06
                                                // 23:35): Some only for a
                                                // one-version module whose
                                                // version wears exactly
                                                // one language page group,
                                                // naming the version and
                                                // the group's language.
                                                let revise_gate = module
                                                    .get("language_revision")
                                                    .filter(|v| v.is_object())
                                                    .map(|v| (s(v, "version_id"), s(v, "language")));
                                                // The menu as data (line
                                                // WS): pick ids — 0/1
                                                // the flat entries, 100
                                                // + row the folder
                                                // submenu (row 0 =
                                                // 未分类), 200 + row
                                                // the revise-language
                                                // submenu, 300.. the
                                                // merge block.
                                                let mut wall_nodes: Vec<CardMenuNode> =
                                                    Vec::new();
                                                wall_nodes.push(CardMenuNode::item(0, "打开详情"));
                                                wall_nodes.push(CardMenuNode::item(1, "重命名…"));
                                                let mut folder_nodes: Vec<CardMenuNode> =
                                                    vec![CardMenuNode::item(100, "未分类")];
                                                for (row, (_fid, label)) in
                                                    ctx.folder_menu.iter().enumerate()
                                                {
                                                    folder_nodes.push(CardMenuNode::item(
                                                        101 + row,
                                                        label,
                                                    ));
                                                }
                                                wall_nodes.push(CardMenuNode::submenu(
                                                    "移动到文件夹",
                                                    folder_nodes,
                                                ));
                                                    // 修订语言 (user ruling
                                                    // 2026-12-06 23:35):
                                                    // the whole page set's
                                                    // language, offered only
                                                    // where the gate stands
                                                    // open — a module with
                                                    // several versions, or
                                                    // a version with several
                                                    // page sets, shows the
                                                    // item greyed, never
                                                    // armed. The current
                                                    // language stands
                                                    // disabled in the list:
                                                    // picking it would be a
                                                    // no-op anyway. The
                                                    // current language
                                                    // always stands in the
                                                    // list, even when the
                                                    // configured list does
                                                    // not carry it.
                                                    let mut lang_labels: Vec<String> =
                                                        Vec::new();
                                                    match &revise_gate {
                                                        Some((_version_id, current)) => {
                                                            // The items wear language
                                                            // NAMES through the one
                                                            // helper, never codes
                                                            // (user ruling 2026-12-07
                                                            // 13:24, on the 01:16
                                                            // names-not-codes rule):
                                                            // the pair's stored name
                                                            // is not the painted
                                                            // text — the helper is.
                                                            lang_labels = ctx
                                                                .lang_options
                                                                .iter()
                                                                .map(|(code, _)| lang_display_name(code))
                                                                .collect();
                                                            if !ctx
                                                                .lang_options
                                                                .iter()
                                                                .any(|(code, _)| code == current)
                                                            {
                                                                lang_labels.push(lang_display_name(current));
                                                            }
                                                            let mut lang_nodes: Vec<CardMenuNode> =
                                                                Vec::new();
                                                            for (row, label) in
                                                                lang_labels.iter().enumerate()
                                                            {
                                                                let selected = ctx.lang_options.get(row)
                                                                    .map_or(true, |(code, _)| code == current);
                                                                lang_nodes.push(CardMenuNode::choice(
                                                                    200 + row, label, selected, false,
                                                                ));
                                                            }
                                                            wall_nodes.push(CardMenuNode::submenu(
                                                                "修订语言",
                                                                lang_nodes,
                                                            ));
                                                        }
                                                        None => {
                                                            wall_nodes.push(CardMenuNode::item_enabled(
                                                                200,
                                                                "修订语言",
                                                                false,
                                                            ));
                                                        }
                                                    }
                                                    wall_nodes.push(CardMenuNode::Separator);
                                                    // The six-ability segment
                                                    // (line S6, base 400):
                                                    // copy/cut register the
                                                    // selection's seat
                                                    // versions (the bottom
                                                    // bar's payload), paste
                                                    // lands a page payload
                                                    // as one new module
                                                    // (whole group, user
                                                    // ruling 2026-12-15),
                                                    // delete arms the same
                                                    // confirm the bottom
                                                    // bar arms.
                                                    // The merge block
                                                    // (base 600): 合并到
                                                    // another module arms
                                                    // the three-choice
                                                    // review (user ruling
                                                    // 2026-12-20).
                                                    let merge_targets: Vec<(String, String)> = ctx
                                                        .sections
                                                        .iter()
                                                        .flat_map(|sec| sec.rows.iter())
                                                        .map(|row| (s(row, "id"), s(row, "name")))
                                                        .filter(|(mid, _)| mid != &id)
                                                        .collect();
                                                    if !merge_targets.is_empty() {
                                                        let merge_nodes: Vec<CardMenuNode> =
                                                            merge_targets
                                                                .iter()
                                                                .enumerate()
                                                                .map(|(row, (_, label))| {
                                                                    CardMenuNode::item(
                                                                        600 + row,
                                                                        label,
                                                                    )
                                                                })
                                                                .collect();
                                                        wall_nodes.push(CardMenuNode::submenu(
                                                            "合并到",
                                                            merge_nodes,
                                                        ));
                                                    }
                                                    wall_nodes.extend(six_ability_nodes(
                                                        400,
                                                        SixAbility::new(
                                                            Some(true),
                                                            Some(true),
                                                            Some(
                                                                self.clip_paste_compatible(
                                                                    crate::page_ref_state::PasteFace::ModuleWall,
                                                                ),
                                                            ),
                                                            Some(true),
                                                        ),
                                                    ));
                                                    // S4's seam segment
                                                    // (batch-2 line A
                                                    // wiring), base 500.
                                                    wall_nodes.extend(seam_menu_nodes(
                                                        500,
                                                        self.clip_paste_compatible(
                                                            crate::page_ref_state::PasteFace::ModuleWall,
                                                        ),
                                                    ));
                                                    match card_context_menu(
                                                        &card_resp,
                                                        160.0,
                                                        &wall_nodes,
                                                    ) {
                                                        Some(0) => {
                                                            ctx.acts.push(ModuleWallAct::Open(id.clone()));
                                                        }
                                                        Some(1) => {
                                                            ctx.acts.push(ModuleWallAct::Rename(
                                                                id.clone(),
                                                                name.clone(),
                                                                description.clone(),
                                                            ));
                                                        }
                                                        Some(n) if (100..200).contains(&n) => {
                                                            let target = if n == 100 {
                                                                String::new()
                                                            } else {
                                                                ctx.folder_menu[n - 101].0.clone()
                                                            };
                                                            ctx.acts.push(ModuleWallAct::MoveFolder(
                                                                id.clone(),
                                                                target,
                                                            ));
                                                        }
                                                        Some(n) if (200..300).contains(&n) => {
                                                            if let Some((version_id, _current)) =
                                                                &revise_gate
                                                            {
                                                                let code =
                                                                    ctx.lang_options[n - 200].0.clone();
                                                                ctx.acts.push(
                                                                    ModuleWallAct::ReviseLanguage(
                                                                        version_id.clone(),
                                                                        code,
                                                                    ),
                                                                );
                                                            }
                                                        }
                                                        Some(n) if n >= 600 => {
                                                            let targets: Vec<String> = ctx
                                                                .sections
                                                                .iter()
                                                                .flat_map(|sec| sec.rows.iter())
                                                                .map(|row| s(row, "id"))
                                                                .filter(|mid| mid != &id)
                                                                .collect();
                                                            if let Some(target) =
                                                                targets.get(n - 600)
                                                            {
                                                                ctx.acts.push(
                                                                    ModuleWallAct::MergeInto {
                                                                        source: id.clone(),
                                                                        target: target.clone(),
                                                                    },
                                                                );
                                                            }
                                                        }
                                                        Some(n) if n == 400 + SIX_COPY => {
                                                            ctx.acts.push(ModuleWallAct::ClipModules {
                                                                id: id.clone(),
                                                                cut: false,
                                                            });
                                                        }
                                                        Some(n) if n == 400 + SIX_CUT => {
                                                            ctx.acts.push(ModuleWallAct::ClipModules {
                                                                id: id.clone(),
                                                                cut: true,
                                                            });
                                                        }
                                                        Some(n) if n == 400 + SIX_PASTE => {
                                                            ctx.acts.push(ModuleWallAct::PasteModule(
                                                                id.clone(),
                                                            ));
                                                        }
                                                        Some(n) if n == 400 + SIX_DELETE => {
                                                            ctx.acts.push(ModuleWallAct::DeleteModules(
                                                                id.clone(),
                                                            ));
                                                        }
                                                        Some(n @ (500 | 501)) => {
                                                            // Locate the seam
                                                            // before this card
                                                            // in its folder
                                                            // partition; the
                                                            // paste pick then
                                                            // lands there
                                                            // through the
                                                            // standing act.
                                                            let folder =
                                                                s(module, "folder_id");
                                                            let group_ids: Vec<String> =
                                                                ctx.sections
                                                                    .iter()
                                                                    .find(|sec| {
                                                                        sec.rows
                                                                            .iter()
                                                                            .any(|row| {
                                                                                s(row, "id")
                                                                                    == *id
                                                                            })
                                                                    })
                                                                    .map(|sec| {
                                                                        sec.rows
                                                                            .iter()
                                                                            .map(|row| {
                                                                                s(row, "id")
                                                                            })
                                                                            .collect()
                                                                    })
                                                                    .unwrap_or_default();
                                                            locate_seam_before(
                                                                &mut self.page_ref.target,
                                                                crate::page_ref_state::ListId::module_wall(
                                                                    &folder,
                                                                ),
                                                                &group_ids,
                                                                id.as_str(),
                                                            );
                                                            clear_wall_selection(
                                                                ui,
                                                                &mut self.content.module_selected_id,
                                                                &mut self.content.module_multi,
                                                            );
                                                            if seam_menu_pick(
                                                                Some(n),
                                                                500,
                                                            ) == Some(
                                                                SeamMenuPick::Paste,
                                                            ) {
                                                                ctx.acts.push(
                                                                    ModuleWallAct::PasteModule(
                                                                        id.clone(),
                                                                    ),
                                                                );
                                                            }
                                                        }
                                                        _ => {}
                                                    }
                                            }
                                        }
                                    });
                                }
                                ui.spacing_mut().item_spacing = prev_spacing;
                            }
                            // The home group's base
                            // geometry (drag-float batch):
                            // the group's cards in ORIGINAL
                            // order mapped onto this frame's
                            // grid slots in slot order — the
                            // geometry the seat candidate is
                            // judged by, unchanged by where
                            // the placeholder currently
                            // stands. A card's own measured
                            // height rides its base rect
                            // when known; the slot's height
                            // stands in otherwise. Pushed
                            // at the section's own place in
                            // the wall order, before the
                            // next section's cards.
                            if is_drag_home {
                                for (id, slot_rect) in group_ids
                                    .iter()
                                    .zip(home_slot_rects.iter())
                                {
                                    let h = self
                                        .content
                                        .module_card_heights
                                        .height(id)
                                        .unwrap_or_else(|| slot_rect.height());
                                    ctx.base_card_rects.push((
                                        id.clone(),
                                        sec_folder.clone(),
                                        egui::Rect::from_min_size(
                                            slot_rect.min,
                                            egui::vec2(card_w, h),
                                        ),
                                    ));
                                }
                            }
                            ui.add_space(4.0);
                            // The section's block rect for
                            // the drag resolve (line WK):
                            // header top to the section's
                            // foot, spanning the wall clip.
                            ctx.block_rects.push((
                                sec_folder,
                                egui::Rect::from_min_max(
                                    egui::pos2(wall_clip.left(), sec_top),
                                    egui::pos2(wall_clip.right(), ui.cursor().top()),
                                ),
                            ));
                        }
                        if blank_click_clear(ui, &content_rects) {
                            *ctx.blank_clear = true;
                        }
                    });
            });
        // A drop on the wall only picks an ordering seat
        // inside the dragged batch's home group.
        if let Some(drag) = ctx.drag_source.clone().filter(|d| d.seat.armed()) {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                // Escape cancels whole: seat, placeholder
                // and animation retire together and the
                // next render stands the cards back in
                // their original places (nothing was ever
                // written — the placeholder is display
                // order only).
                *ctx.drag_source = None;
                if let Some(float) = ctx.drag_float.as_mut() {
                    float.shift.clear();
                }
                *ctx.drag_float = None;
            } else {
                if !ctx.released {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        ModuleFolderDrag {
                            ids: drag.seat.ids.clone(),
                        },
                    );
                }
                let pos = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                });
                // The #20 wall's posture (user ruling
                // 2026-12-21: #20's drag style is the
                // correct one): the float and the
                // placeholder live inside the content
                // column only. Once the pointer enters
                // the fixed sidebar, the folder tree's
                // dashed onto frame is the sole feedback
                // — the float must not follow over it,
                // the placeholder withdraws (the dragged
                // cards stand back in place, washed),
                // and a release over a non-target
                // sidebar row must not reseat on the
                // wall. The payload above stays set, so
                // the tree still consumes a folder drop.
                let clip = ui.clip_rect();
                match pos.filter(|pos| clip.contains(*pos)) {
                    None => {
                        // Sidebar / off-wall / no pointer:
                        // withdraw immediately, no
                        // hysteresis — the clip boundary
                        // does not move when the
                        // placeholder does, so this edge
                        // cannot oscillate.
                        if let Some(float) = ctx.drag_float.as_mut() {
                            float.placeholder = ModuleDragPlaceholder::Withdrawn;
                            float.seat_pos = None;
                        }
                    }
                    Some(pos) => {
                        // The seat candidate, by the
                        // standing semantics
                        // (drag_seam_target + the
                        // same-group filter: a landing
                        // outside the batch's folder is
                        // no landing) but judged on the
                        // BASE geometry — the cards'
                        // unshifted slots — never on the
                        // placeholder-shifted display
                        // rects. Inserting the
                        // placeholder therefore cannot
                        // move the geometry the pointer
                        // is judged by; the one feedback
                        // path left (row heights and
                        // section feet shifting under a
                        // stationary pointer) is damped
                        // by the hysteresis in
                        // drag_float_next_placeholder.
                        let home_group: Vec<String> = ctx
                            .drag_float
                            .as_ref()
                            .and_then(|float| float.home.clone())
                            .and_then(|home| {
                                ctx.sections
                                    .iter()
                                    .find(|sec| module_section_folder(sec) == home)
                                    .map(|sec| {
                                        sec.rows
                                            .iter()
                                            .map(|row| s(row, "id"))
                                            .collect()
                                    })
                            })
                            .unwrap_or_default();
                        let candidate = drag_seam_target(
                            ctx.base_card_rects,
                            ctx.block_rects,
                            pos,
                            None,
                        )
                        .filter(|(folder, _)| {
                            drag.seat.ids.iter().all(|id| {
                                ctx.sections
                                    .iter()
                                    .flat_map(|section| &section.rows)
                                    .find(|row| s(row, "id") == *id)
                                    .is_some_and(|row| {
                                        s(row, "folder_id")
                                            == folder.as_deref().unwrap_or("")
                                    })
                            })
                        })
                        .map(|(folder, before)| {
                            (
                                folder,
                                drag_float_normalize_before(
                                    &home_group,
                                    &drag.seat.ids,
                                    before,
                                ),
                            )
                        });
                        if ctx.released {
                            // Land exactly where the
                            // placeholder stands this
                            // frame, provided the pointer
                            // still stands on a home
                            // landing (a release over
                            // another group drops nothing,
                            // as before). The candidate
                            // is only the fallback for a
                            // same-frame jump back into
                            // the group, where no
                            // placeholder was shown yet —
                            // the standing drop, unchanged.
                            let shown = match ctx
                                .drag_float
                                .as_ref()
                                .map(|float| &float.placeholder)
                            {
                                Some(ModuleDragPlaceholder::Shown(before)) => {
                                    Some(before.clone())
                                }
                                _ => None,
                            };
                            if let Some((folder, before)) = candidate {
                                let before = shown.unwrap_or(before);
                                ctx.acts.push(ModuleWallAct::DropSeat(
                                    drag.seat.ids.clone(),
                                    folder,
                                    before,
                                ));
                            }
                        } else if let Some(float) = ctx.drag_float.as_mut() {
                            // Settle NEXT frame's seat.
                            // The placeholder is the seat
                            // feedback now; the seam line
                            // retires on this wall (one
                            // indicator, and the line's
                            // shifted geometry could only
                            // disagree with the slots).
                            let (placeholder, seat_pos) =
                                drag_float_next_placeholder(
                                    &float.placeholder,
                                    float.seat_pos,
                                    candidate.map(|(_, before)| before),
                                    pos,
                                );
                            float.placeholder = placeholder;
                            float.seat_pos = seat_pos;
                        }
                        // The float, painted last so it
                        // rides over the wall: the pressed
                        // card itself, translucent (user
                        // ruling 2026-12-21), wearing the
                        // pressed card's size and grip,
                        // clamped to the content column
                        // like the #20 wall's (never the
                        // screen: over the sidebar the
                        // onto frame stands alone). The
                        // empty-box ghost stands only as
                        // the no-face fallback, which the
                        // press capture makes unreachable
                        // in the standing flow.
                        let ghost = drag_ghost_rect(
                            pos,
                            drag.seat.grab,
                            drag.seat.size,
                            clip,
                        );
                        match ctx.drag_float.as_ref() {
                            Some(float) => {
                                self.paint_drag_float(
                                    ui,
                                    ghost,
                                    &float.face,
                                    drag.seat.ids.len(),
                                );
                            }
                            None => {
                                paint_drag_ghost(
                                    ui,
                                    ghost,
                                    &drag.seat.title,
                                    drag.seat.ids.len(),
                                );
                            }
                        }
                    }
                }
            }
        }
        wall_perf_log("#30", ctx.listed, rendered_cards, perf_started);
    }
}


// ---------------------------------------------------------------------------
// The #30 wall's folder sections (line UF): the #20 canonical
// list's partition discipline (line DF3) carried to module
// rows — the header label / note / depth come from the shared
// index_controls helpers, so the two walls cannot drift apart
// on the header's field caliber.
// ---------------------------------------------------------------------------

struct ModuleWallRenderCtx<'a> {
    /// The library change stamp this frame read under
    /// (perf P2): keys the card-height cache and the
    /// pick-badge number cache; None disables both.
    stamp: Option<(u64, i64)>,
    requested_language: &'a str,
    wall_scroll: Option<Option<String>>,
    wall_anchor: Option<&'a str>,
    listed: usize,
    sections: &'a [ModuleSection],
    folder_menu: &'a [(String, String)],
    lang_options: &'a [(String, String)],
    released: bool,
    drag_source: &'a mut Option<ModuleCardDrag>,
    /// The drag's floating face / placeholder seat /
    /// shift animation (drag-float batch), beside the
    /// seat with the same lifetime.
    drag_float: &'a mut Option<ModuleDragFloat>,
    display_order: &'a mut Vec<String>,
    acts: &'a mut Vec<ModuleWallAct>,
    blank_clear: &'a mut bool,
    card_rects: &'a mut Vec<(String, Option<String>, egui::Rect)>,
    /// Base (unshifted) card geometry for the drag
    /// resolve's seat candidate — see the workspace's
    /// declaration. Armed-drag frames only.
    base_card_rects: &'a mut Vec<(String, Option<String>, egui::Rect)>,
    block_rects: &'a mut Vec<(Option<String>, egui::Rect)>,
    empty_rects: &'a mut Vec<(Option<String>, egui::Rect)>,
}

/// One folder section of the module wall: the modules filed
/// under one content folder (or the folder-less bucket).
pub(crate) type ModuleSection = crate::index_controls::FolderSection;

/// Card intents collected during the wall's grid render and
/// spent after it (navigation and writes never run inside
/// the scroll render's closures).
enum ModuleWallAct {
    Select { id: String, ctrl: bool, shift: bool },
    Open(String),
    /// A build-session card click (line XN-2): toggle the
    /// module's pick in the standing session.
    BuildToggle(String),
    /// An insert-session card click (user ruling
    /// 2026-12-11): toggle the module's pick in the
    /// standing insert-pick session.
    InsertToggle {
        id: String,
        ctrl: bool,
        shift: bool,
    },
    /// An insert-session double click: pick the module
    /// first if it stands unpicked, arm the #31 drill
    /// on it, and open the detail — the version choice
    /// is the drill's confirm.
    InsertDrill(String),
    /// A build-session double click (line XN-2): pick the
    /// module first if it stands unpicked, arm the #31
    /// drill on it, and open the detail — the pin itself
    /// is the drill's confirm (line XN-3).
    BuildDrill(String),
    Rename(String, String, String),
    MoveFolder(String, String),
    ReviseLanguage(String, String),
    /// A card drag's seat drop (line WK): the dragged batch,
    /// its landing group (None = the folder-less root group)
    /// and the seat it lands in front of (None = the group's
    /// end) — spent by module_card_drop_move.
    DropSeat(Vec<String>, Option<String>, Option<String>),
    EmptyNew(String),
    EmptyImport(String),
    /// The six-ability segment's copy/cut (line S6):
    /// register the effective selection's seat versions
    /// in the app clipboard — the bottom bar's payload.
    ClipModules { id: String, cut: bool },
    /// The segment's paste: a page payload lands as one
    /// new module (whole group) at this card's folder.
    PasteModule(String),
    /// The segment's delete: arm the whole-module
    /// delete confirm over the effective selection.
    DeleteModules(String),
    /// Only the card menu's 合并到 command opens the merge review.
    MergeInto { source: String, target: String },
}

/// Group canonical modules into folder sections for the
/// wall: the folder-less bucket first (the sidebar tree's
/// 未分类 seat — user ruling 2026-12-12), then the folder
/// tree; a dangling-folder bucket sits after every known
/// folder. An admitted real folder with no module under
/// it still heads a section — empty folders show their
/// group header (user ruling 2026-12-05, the #30 caliber) —
/// when `admit_empty` stands (the wall passes it standing).
/// Within a section, seated modules present by seat ahead of
/// the unseated in list order (line WK — the module record's
/// `seat`, numbered per folder group by the core's
/// reseat_modules; the sort is stable, so the unseated keep
/// the list read's creation order).
fn module_wall_sections(
    modules: &[Value],
    folders: &[Value],
    priority: &[String],
    visible: Option<&std::collections::HashSet<String>>,
    admit_empty: bool,
) -> Vec<ModuleSection> {
    let admitted: Vec<Value>;
    let rows: &[Value] = match visible {
        Some(set) => {
            admitted = modules
                .iter()
                .filter(|item| set.contains(&s(item, "folder_id")))
                .cloned()
                .collect();
            &admitted
        }
        None => modules,
    };
    crate::index_controls::folder_sections(
        rows,
        crate::index_controls::scope_section_heads(folders, "content", priority, visible),
        &crate::index_controls::FolderSectionSpec {
            root_key: "__root__",
            root_label: "根目录",
            admit_empty,
            admit_root: true,
            dangling: crate::index_controls::DanglingFolders::Separate,
        },
        |item| s(item, "folder_id"),
        |folder_id| {
            let label = match folders.iter().find(|f| s(f, "id") == folder_id) {
                Some(f) => crate::index_controls::folder_chain_label(folders, f, priority),
                None => "未分类".to_string(),
            };
            let (note, depth) =
                crate::index_controls::section_header_extras(folders, folder_id);
            (label, note, depth)
        },
        |rows| {
            // The seat order within the group (line WK):
            // seated first by seat, the unseated behind in
            // list order.
            rows.sort_by_key(|m| {
                let seat = m.get("seat").and_then(Value::as_i64).unwrap_or(0);
                (seat == 0, seat)
            });
        },
    )
}

// ---------------------------------------------------------------------------
// The #30 drag-float seat helpers (drag-float batch 2026-12-21):
// pure seat arithmetic for the placeholder, kept out of the
// render so the anti-oscillation rule is testable on its own.
// ---------------------------------------------------------------------------

/// A section's folder in the drag machine's shape (None =
/// the folder-less root group) — the one reading the
/// section render, the arm-frame seat and the resolve
/// share.
fn module_section_folder(sec: &ModuleSection) -> Option<String> {
    if sec.key == "__root__" {
        None
    } else {
        Some(sec.key.clone())
    }
}

/// The placeholder seat the arm frame shows: in front of
/// the first non-dragged card at or after the batch's
/// first card, so the placeholder slots stand exactly
/// where a contiguous batch stood and the wall does not
/// jump when the float lifts. A batch ending the group
/// seats at the group's end (None).
fn drag_float_initial_before(group: &[String], dragged: &[String]) -> Option<String> {
    group
        .iter()
        .skip_while(|id| !dragged.contains(id))
        .find(|id| !dragged.contains(id))
        .cloned()
}

/// Normalize a seam candidate's `before` for the
/// placeholder: a seat in front of one of the dragged
/// cards themselves is the seat in front of the next
/// non-dragged card after it (the batch landing back
/// where it stands), never a placeholder order the
/// shared seat would have to guess at. Every other
/// candidate passes through untouched.
fn drag_float_normalize_before(
    group: &[String],
    dragged: &[String],
    before: Option<String>,
) -> Option<String> {
    match before {
        Some(b) if dragged.contains(&b) => group
            .iter()
            .skip_while(|id| *id != &b)
            .find(|id| !dragged.contains(id))
            .cloned(),
        other => other,
    }
}

/// How far the pointer must travel from the position a
/// placeholder state was established at before a
/// different candidate replaces it. The seat candidate
/// already resolves on base (unshifted) geometry, so
/// the placeholder cannot move its own judgement
/// geometry; what remains is second-order feedback —
/// placeholder insertion regroups rows, row heights
/// and section feet shift by a few points, and a
/// pointer resting on that boundary could flip the
/// candidate back and forth frame to frame. The
/// hysteresis makes a geometry-only flip inert: the
/// state changes only once the pointer itself has
/// moved this far, and a release inside the dead zone
/// lands on the seat shown.
const DRAG_FLOAT_HYSTERESIS: f32 = 8.0;

/// Settle the next placeholder state from this frame's
/// candidate: `candidate` is Some(before) on a home
/// landing, None where the pointer stands on no home
/// landing inside the content column (another group).
/// Returns the state and its hysteresis anchor. While
/// the candidate agrees with the shown seat the anchor
/// follows the pointer; while it disagrees the anchor
/// stands where the state was established, so the
/// travel that accepts the new state is measured from
/// the boundary crossing, not accumulated drift.
fn drag_float_next_placeholder(
    current: &ModuleDragPlaceholder,
    seat_pos: Option<egui::Pos2>,
    candidate: Option<Option<String>>,
    pos: egui::Pos2,
) -> (ModuleDragPlaceholder, Option<egui::Pos2>) {
    let held = seat_pos.is_some_and(|anchor| pos.distance(anchor) < DRAG_FLOAT_HYSTERESIS);
    match candidate {
        Some(before) => match current {
            ModuleDragPlaceholder::Shown(shown) if *shown == before => {
                (ModuleDragPlaceholder::Shown(before), Some(pos))
            }
            ModuleDragPlaceholder::Shown(_) | ModuleDragPlaceholder::Withdrawn
                if held =>
            {
                (current.clone(), seat_pos)
            }
            _ => (ModuleDragPlaceholder::Shown(before), Some(pos)),
        },
        None => match current {
            ModuleDragPlaceholder::Shown(_) if held => (current.clone(), seat_pos),
            ModuleDragPlaceholder::Withdrawn => {
                (ModuleDragPlaceholder::Withdrawn, seat_pos)
            }
            _ => (ModuleDragPlaceholder::Withdrawn, Some(pos)),
        },
    }
}

#[cfg(test)]
mod drag_float_tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn initial_seat_stands_where_the_batch_stood() {
        let group = ids(&["a", "b", "c", "d"]);
        assert_eq!(
            drag_float_initial_before(&group, &ids(&["b"])),
            Some("c".to_string())
        );
        assert_eq!(
            drag_float_initial_before(&group, &ids(&["b", "c"])),
            Some("d".to_string())
        );
        assert_eq!(drag_float_initial_before(&group, &ids(&["d"])), None);
        assert_eq!(drag_float_initial_before(&group, &group), None);
    }

    #[test]
    fn seat_in_front_of_a_dragged_card_normalizes_forward() {
        let group = ids(&["a", "b", "c", "d"]);
        assert_eq!(
            drag_float_normalize_before(&group, &ids(&["b", "c"]), Some("b".into())),
            Some("d".to_string())
        );
        assert_eq!(
            drag_float_normalize_before(&group, &ids(&["c", "d"]), Some("d".into())),
            None
        );
        assert_eq!(
            drag_float_normalize_before(&group, &ids(&["b"]), Some("d".into())),
            Some("d".to_string())
        );
        assert_eq!(
            drag_float_normalize_before(&group, &ids(&["b"]), None),
            None
        );
    }

    #[test]
    fn geometry_flip_under_a_resting_pointer_is_inert() {
        // Seat established at x=100; the candidate flips
        // (row-height feedback) while the pointer rests
        // within the dead zone: the shown seat stands.
        let shown = ModuleDragPlaceholder::Shown(Some("c".into()));
        let anchor = Some(egui::pos2(100.0, 50.0));
        let (next, next_anchor) = drag_float_next_placeholder(
            &shown,
            anchor,
            Some(Some("d".into())),
            egui::pos2(104.0, 50.0),
        );
        assert_eq!(next, shown);
        assert_eq!(next_anchor, anchor);
        // The pointer itself travels past the dead zone:
        // the new seat is accepted and re-anchored.
        let (next, next_anchor) = drag_float_next_placeholder(
            &shown,
            anchor,
            Some(Some("d".into())),
            egui::pos2(112.0, 50.0),
        );
        assert_eq!(next, ModuleDragPlaceholder::Shown(Some("d".into())));
        assert_eq!(next_anchor, Some(egui::pos2(112.0, 50.0)));
    }

    #[test]
    fn withdraw_and_reshow_share_the_dead_zone() {
        let shown = ModuleDragPlaceholder::Shown(Some("c".into()));
        let anchor = Some(egui::pos2(100.0, 50.0));
        // Drifting onto the neighbouring group inside
        // the dead zone does not withdraw the seat.
        let (next, _) =
            drag_float_next_placeholder(&shown, anchor, None, egui::pos2(105.0, 50.0));
        assert_eq!(next, shown);
        // Travelling there withdraws and anchors there.
        let (next, next_anchor) =
            drag_float_next_placeholder(&shown, anchor, None, egui::pos2(120.0, 50.0));
        assert_eq!(next, ModuleDragPlaceholder::Withdrawn);
        assert_eq!(next_anchor, Some(egui::pos2(120.0, 50.0)));
        // Bouncing straight back at the boundary does
        // not re-show until the pointer travels again.
        let (next, _) = drag_float_next_placeholder(
            &ModuleDragPlaceholder::Withdrawn,
            next_anchor,
            Some(Some("c".into())),
            egui::pos2(118.0, 50.0),
        );
        assert_eq!(next, ModuleDragPlaceholder::Withdrawn);
        let (next, _) = drag_float_next_placeholder(
            &ModuleDragPlaceholder::Withdrawn,
            next_anchor,
            Some(Some("c".into())),
            egui::pos2(108.0, 50.0),
        );
        assert_eq!(next, ModuleDragPlaceholder::Shown(Some("c".into())));
    }
}
