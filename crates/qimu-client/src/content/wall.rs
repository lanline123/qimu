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
                // #101 mount (user ruling 2026-11-30): only the
                // vertical page padding comes from the body
                // frame, sides zeroed. The title box's horizontal
                // 22px is its own style definition, applied by
                // the title box itself (UNIT_HEADER_SIDE_INSET);
                // the pick bar rides the page side inset — two
                // 22px lines, numerically equal, independently
                // sourced.
                body_frame()
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 20,
                        bottom: 14,
                    })
                    .show(ui, |ui| {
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
                    self.content_cache_body(ui);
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

    /// PR11 canonical #30/#31 workspace — since the phase-4
    /// switch (line Q) the #30 wall's only face (the legacy
    /// folder-flow wall retired wholesale in phase 6, line R2,
    /// ruling D1). All writes use canonical module-model
    /// routes.
    fn module_workspace_ui(&mut self, ui: &mut egui::Ui) {
        // The list read carries each module's follow-latest card
        // presentation, resolved per language (line A2): the
        // requested language is the global content-language
        // preference (`pref_lang`, line L1) — the same first
        // choice the legacy wall's cover walk takes.
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self.call_work("GET", &format!("/v1/modules?language={requested_language}"), None)
            .ok().and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();

        ui.horizontal(|ui| {
            // The home deep-jump's back link (the showroom
            // plaza's pattern): shown only when this face was
            // arrived at from Home.
            if self.deep_source == Some(Page::Home)
                && text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0)
            {
                self.deep_source = None;
                self.page = Page::Home;
            }
            if self.deep_source == Some(Page::Home) {
                ui.add_space(12.0);
            }
            ui.heading("模块与版本（新基座）");
        });
        ui.separator();

        let mut create_module = false;
        ui.horizontal(|ui| {
            ui.label("新模块");
            ui.add(egui::TextEdit::singleline(&mut self.content.module_new_name)
                .hint_text("输入模块名称").desired_width(260.0));
            create_module = ui.button("创建模块").clicked();
        });
        if create_module {
            let name = self.content.module_new_name.trim().to_string();
            if name.is_empty() {
                self.msg = "请先填写模块名称".to_string();
            } else {
                match self.call_work("POST", "/v1/modules", Some(json!({
                    "name": name, "description": "",
                    "group_id": self.content.import_group,
                    "folder_id": self.content.folder_filter.clone().unwrap_or_default()
                }))) {
                    Ok(v) => {
                        let id = v.get("module").map(|m| s(m, "id")).unwrap_or_default();
                        self.content.module_new_name.clear();
                        if !id.is_empty() { self.content.module_selected_id = Some(id); }
                        self.msg = "模块已创建".to_string();
                    }
                    Err(e) => self.msg = format!("创建模块失败：{e}"),
                }
            }
        }

        ui.add_space(8.0);
        ui.columns(2, |cols| {
            cols[0].set_min_width(260.0);
            cols[0].heading(format!("模块列表（{}）", modules.len()));
            if let Some(source) = self.content.module_merge_module_source.clone() {
                let source_name = modules.iter().find(|m| s(m, "id") == source)
                    .map(|m| s(m, "name")).filter(|n| !n.is_empty())
                    .unwrap_or(source);
                cols[0].horizontal(|ui| {
                    ui.label(format!("模块合并来源：{source_name}（点目标模块的「合并到此模块」完成合并）"));
                    if ui.small_button("取消").clicked() { self.content.module_merge_module_source = None; }
                });
            }
            egui::ScrollArea::vertical().id_salt("canonical-module-list").show(&mut cols[0], |ui| {
                for module in &modules {
                    let id = s(module, "id");
                    let selected = self.content.module_selected_id.as_deref() == Some(id.as_str());
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        let label = if selected {
                            egui::RichText::new(s(module, "name")).strong().color(palette_color(ACCENT_DEEP))
                        } else { egui::RichText::new(s(module, "name")) };
                        if ui.selectable_label(selected, label).clicked() {
                            self.content.module_selected_id = Some(id.clone());
                            self.content.module_merge_source = None;
                        }
                        // Card face (line Q): the module's
                        // follow-latest presentation, resolved
                        // per language by the list read (line A2
                        // semantics). A fallback presentation
                        // wears the shared fallback mark (ruling
                        // 2026-12-06 00:19: one mark for both
                        // fallback kinds).
                        let res = module.get("latest_resolution").cloned().unwrap_or(Value::Null);
                        if res.is_object() {
                            let number = res.get("number").and_then(Value::as_str).unwrap_or("—");
                            let language = s(&res, "language");
                            let pages = res.get("page_count").and_then(Value::as_u64).unwrap_or(0);
                            let fell_back = res.get("fell_back").and_then(Value::as_bool).unwrap_or(false);
                            ui.label(if fell_back {
                                format!("最新正式版 v{number} · {language} · {pages} 页（缺译）")
                            } else {
                                format!("最新正式版 v{number} · {language} · {pages} 页")
                            });
                        } else {
                            let drafts = module.get("draft_count").and_then(Value::as_u64).unwrap_or(0);
                            ui.label(if drafts > 0 {
                                format!("暂无正式版 · 草稿 {drafts}")
                            } else {
                                "暂无正式版".to_string()
                            });
                        }
                        // Module-level merge (line M route): the
                        // source module's versions all transfer
                        // into the target as drafts and the source
                        // dissolves. No renumber prompt — a module
                        // merge never asks (ruling 2026-12-05
                        // 23:52).
                        ui.horizontal(|ui| {
                            if self.content.module_merge_module_source.as_deref() == Some(id.as_str()) {
                                ui.label("待合并来源");
                            } else if self.content.module_merge_module_source.is_some() {
                                if ui.small_button("合并到此模块").clicked() {
                                    let source = self.content.module_merge_module_source.clone().unwrap_or_default();
                                    match self.call_work("POST", "/v1/modules/merge", Some(json!({
                                        "source_module_id": source, "target_module_id": id
                                    }))) {
                                        Ok(v) => {
                                            let outcome = v.get("outcome").cloned().unwrap_or(Value::Null);
                                            let moved = outcome.get("transferred_version_ids")
                                                .and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                            let demoted = outcome.get("demoted_formal_count")
                                                .and_then(Value::as_u64).unwrap_or(0);
                                            if self.content.module_selected_id.as_deref() == Some(source.as_str()) {
                                                self.content.module_selected_id = Some(id.clone());
                                            }
                                            self.content.module_merge_module_source = None;
                                            self.msg = format!("模块已合并：{moved} 个版本过户为草稿（{demoted} 个正式版脱号），来源模块已消解");
                                        }
                                        Err(e) => self.msg = format!("模块合并失败：{e}"),
                                    }
                                }
                            } else if modules.len() > 1 && ui.small_button("设为合并来源").clicked() {
                                self.content.module_merge_module_source = Some(id.clone());
                            }
                        });
                    });
                }
            });

            cols[1].heading("版本管理");
            if let Some(module_id) = self.content.module_selected_id.clone() {
                if let Some(detail) = self.call_work("GET", &format!("/v1/modules/{module_id}"), None).ok() {
                    let module = detail.get("module").cloned().unwrap_or(Value::Null);
                    let versions = detail.get("versions").and_then(Value::as_array).cloned().unwrap_or_default();
                    cols[1].label(egui::RichText::new(s(&module, "name")).strong().size(17.0));
                    cols[1].horizontal(|ui| {
                        if ui.button("＋ 新建草稿").clicked() {
                            match self.call_work("POST", &format!("/v1/modules/{module_id}/versions"), Some(json!({"kind":"draft"}))) {
                                Ok(_) => self.msg = "已创建独立草稿".to_string(),
                                Err(e) => self.msg = format!("创建草稿失败：{e}"),
                            }
                        }
                        if ui.button("导入 PPT（新建草稿）").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("PowerPoint", &["pptx"])
                                .pick_file()
                            {
                                self.import_module_ppt_path(path, module_id.clone());
                            }
                        }
                    });
                    if let Some(source) = self.content.module_merge_source.clone() {
                        cols[1].horizontal(|ui| {
                            ui.label(format!("合并来源：{}（选择目标版本完成合并）", source));
                            if ui.small_button("取消").clicked() { self.content.module_merge_source = None; }
                        });
                    }
                    egui::ScrollArea::vertical().id_salt("canonical-version-list").show(&mut cols[1], |ui| {
                        for (index, version) in versions.iter().enumerate() {
                            let version_id = s(version, "id");
                            let kind = s(version, "kind");
                            let number = version.get("number").and_then(Value::as_str).unwrap_or("草稿");
                            let card_response = egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let drag_handle = ui.add(
                                        egui::Label::new("⠿").sense(egui::Sense::drag())
                                    );
                                    if drag_handle.drag_started() || drag_handle.dragged() {
                                        self.content.module_drag_payload = Some((module_id.clone(), version_id.clone()));
                                    }
                                    if let Some((source_module, source_version)) = self.content.module_drag_payload.clone() {
                                        if ui.input(|i| i.pointer.primary_down()) {
                                            egui::DragAndDrop::set_payload(ui.ctx(), ModuleVersionDrag {
                                                module_id: source_module,
                                                version_id: source_version,
                                            });
                                        }
                                    }
                                    ui.label(egui::RichText::new(if kind == "draft" { "草稿" } else { number }).strong());
                                    ui.label(format!("位置 {}", index + 1));
                                    if kind == "draft" && ui.button("正式化").clicked() {
                                        self.content.module_pending_formalize = Some(version_id.clone());
                                    }
                                    if kind == "draft" && ui.small_button("删除草稿").clicked() {
                                        match self.call_work("DELETE", &format!("/v1/module-versions/{version_id}"), None) {
                                            Ok(_) => self.msg = "草稿已删除".to_string(),
                                            Err(e) => self.msg = format!("删除草稿失败：{e}"),
                                        }
                                    }
                                    if index > 0 && ui.small_button("↑").clicked() {
                                        let mut ids = versions.iter().map(|v| s(v, "id")).collect::<Vec<_>>();
                                        ids.swap(index, index - 1);
                                        if kind == "formal" {
                                            self.content.module_pending_move = Some((module_id.clone(), version_id.clone(), ids));
                                        } else {
                                            match self.call_work("POST", &format!("/v1/modules/{module_id}/versions/reorder"), Some(json!({
                                                "moved_version_id": version_id, "ordered_version_ids": ids
                                            }))) {
                                                Ok(_) => self.msg = "草稿顺序已调整".to_string(),
                                                Err(e) => self.msg = format!("移动草稿失败：{e}"),
                                            }
                                        }
                                    }
                                    if index + 1 < versions.len() && ui.small_button("↓").clicked() {
                                        let mut ids = versions.iter().map(|v| s(v, "id")).collect::<Vec<_>>();
                                        ids.swap(index, index + 1);
                                        if kind == "formal" {
                                            self.content.module_pending_move = Some((module_id.clone(), version_id.clone(), ids));
                                        } else {
                                            match self.call_work("POST", &format!("/v1/modules/{module_id}/versions/reorder"), Some(json!({
                                                "moved_version_id": version_id, "ordered_version_ids": ids
                                            }))) {
                                                Ok(_) => self.msg = "草稿顺序已调整".to_string(),
                                                Err(e) => self.msg = format!("移动草稿失败：{e}"),
                                            }
                                        }
                                    }
                                    if self.content.module_merge_source.as_deref() == Some(version_id.as_str()) {
                                        ui.label("待合并来源");
                                    } else if self.content.module_merge_source.is_some() {
                                        if ui.small_button("合并到此版本").clicked() {
                                            let source = self.content.module_merge_source.clone().unwrap_or_default();
                                            match self.call_work("POST", "/v1/module-versions/merge", Some(json!({
                                                "subject_version_id": version_id, "consumed_version_ids": [source]
                                            }))) {
                                                Ok(_) => {
                                                    self.content.module_merge_source = None;
                                                    self.msg = "版本已合并；目标版本身份与版本号保留".to_string();
                                                }
                                                Err(e) => self.msg = format!("合并失败：{e}"),
                                            }
                                        }
                                    } else if versions.len() > 1 && ui.small_button("设为合并来源").clicked() {
                                        self.content.module_merge_source = Some(version_id.clone());
                                    }
                                });
                                if let Ok(languages) = self.call_work("GET", &format!("/v1/module-versions/{version_id}/languages"), None) {
                                    let names = languages.get("languages").and_then(Value::as_array).map(|a|
                                        a.iter().map(|l| s(l, "language")).collect::<Vec<_>>().join("、")
                                    ).unwrap_or_default();
                                    ui.label(if names.is_empty() { "语言页面组：尚未创建".to_string() } else { format!("语言页面组：{names}") });
                                }
                                ui.label(egui::RichText::new(format!("ID：{version_id}")).small().weak());
                            });
                            let drop_target = ui.interact(
                                card_response.response.rect,
                                ui.id().with(("canonical-version-drop", version_id.as_str())),
                                egui::Sense::hover(),
                            );
                            if drop_target.hovered() && ui.input(|i| i.pointer.any_released()) {
                                if let Some((source_module, source_version)) = self.content.module_drag_payload.take() {
                                    if source_module == module_id && source_version != version_id {
                                        match self.call_work("POST", "/v1/module-versions/merge", Some(json!({
                                            "subject_version_id": version_id,
                                            "consumed_version_ids": [source_version]
                                        }))) {
                                            Ok(_) => {
                                                self.content.module_merge_source = None;
                                                self.msg = "拖拽合并完成：目标版本保留身份与版本号".to_string();
                                            }
                                            Err(e) => self.msg = format!("拖拽合并失败：{e}"),
                                        }
                                    }
                                }
                            }
                        }
                    });
                    if cols[1].input(|i| i.pointer.any_released()) {
                        self.content.module_drag_payload = None;
                    }
                } else {
                    cols[1].label("读取模块版本失败，请重试");
                }
            } else {
                cols[1].label("从左侧选择一个模块，查看和管理它的独立版本");
            }
        });

        // Formalization and formal-version moves are explicit
        // decisions, never implicit defaults. Draft reordering and
        // version merging do not open this prompt.
        if let Some(version_id) = self.content.module_pending_formalize.clone() {
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("草稿正式化")
                .collapsible(false).resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label("请选择本次正式化的版本增量");
                    egui::ComboBox::from_id_salt("formalize-increment-dialog")
                        .selected_text(match self.content.module_increment.as_str() {
                            "minor" => "大版本（Minor）", "major" => "新主版本（Major）",
                            _ => "小版本（Patch）",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.content.module_increment, "patch".to_string(), "小版本（Patch）");
                            ui.selectable_value(&mut self.content.module_increment, "minor".to_string(), "大版本（Minor）");
                            ui.selectable_value(&mut self.content.module_increment, "major".to_string(), "新主版本（Major）");
                        });
                    ui.horizontal(|ui| {
                        confirm = ui.button("确认正式化").clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                match self.call_work("POST", &format!("/v1/module-versions/{version_id}/formalize"), Some(json!({
                    "increment": self.content.module_increment
                }))) {
                    Ok(_) => self.msg = "草稿已正式化，版本 ID 保持不变".to_string(),
                    Err(e) => self.msg = format!("正式化失败：{e}"),
                }
                self.content.module_pending_formalize = None;
            } else if cancel {
                self.content.module_pending_formalize = None;
            }
        }

        if let Some((module_id, moved_id, ordered_ids)) = self.content.module_pending_move.clone() {
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("移动正式版本")
                .collapsible(false).resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label("移动正式版本会生成新版本号，请选择增量");
                    egui::ComboBox::from_id_salt("move-increment-dialog")
                        .selected_text(match self.content.module_increment.as_str() {
                            "minor" => "大版本（Minor）", "major" => "新主版本（Major）",
                            _ => "小版本（Patch）",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.content.module_increment, "patch".to_string(), "小版本（Patch）");
                            ui.selectable_value(&mut self.content.module_increment, "minor".to_string(), "大版本（Minor）");
                            ui.selectable_value(&mut self.content.module_increment, "major".to_string(), "新主版本（Major）");
                        });
                    ui.horizontal(|ui| {
                        confirm = ui.button("确认移动").clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                match self.call_work("POST", &format!("/v1/modules/{module_id}/versions/reorder"), Some(json!({
                    "moved_version_id": moved_id,
                    "ordered_version_ids": ordered_ids,
                    "increment": self.content.module_increment
                }))) {
                    Ok(_) => self.msg = "正式版本已移动并生成新版本号；版本 ID 保持不变".to_string(),
                    Err(e) => self.msg = format!("移动版本失败：{e}"),
                }
                self.content.module_pending_move = None;
            } else if cancel {
                self.content.module_pending_move = None;
            }
        }
    }
}
