use super::*;

// 模块墙本体：导航/主区、缝几何与 content_wall 渲染、卡片拖拽解析。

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
                        if self.pick.is_some() || self.version_swap.is_some() {
                            page_side_frame().show(ui, |ui| self.pick_bar(ui));
                        }
                        // The bind session (user ruling
                        // 2026-12-03) renders the frame's own
                        // detail under the floating bar — the
                        // retired pick face that used to cover
                        // the frame is gone; the detail's bind
                        // mode lives in its faces (the version
                        // cards' double-click dive, the
                        // thumbnails face's page picks).
                        self.unit_detail(ui, st);
                    });
                self.rendering_unit = None;
                st.closed
            }
            ContentFrame::Wall(w) => {
                self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
                if self.content.cache_open && self.pick.is_none() {
                    // The cache view replaces the wall this
                    // frame, so a scroll intent registered from
                    // the sidebar has nowhere to land: drop it
                    // rather than letting it fire when the wall
                    // comes back (direction B: only the click
                    // made while the wall shows may scroll it).
                    self.content.scroll_intent = None;
                    self.content_cache_body(ui);
                } else {
                    self.content_wall(ui, w);
                }
                false
            }
        };
        if self.content.stack.depth() == depth {
            if closed {
                if !self.return_from_index_maintenance() {
                    self.content.stack.pop();
                }
            } else {
                self.content.stack.replace_top(frame);
            }
        }
        if let Some(unit_id) = self.pending_unit_reload.take() {
            self.reload_unit_detail(&unit_id);
        }
        if let Some(unit_id) = self.content.bind_host_restore.take() {
            // The bind session's deferred host restore (user
            // ruling 2026-12-03): the wall entry popped the
            // unit frame the #105 light was floating over;
            // reopen it now that the rendered frame is back
            // in place, so the restored light has its unit
            // host again. Only a settled session leaves this
            // behind (the flag is written by the settle
            // itself, after the pick is taken).
            if self.pick.is_none() {
                self.open_unit_detail(&unit_id);
            }
        }
    }

    /// The maintenance wall (root frame body): the block card
    /// grid (plus the deep-jump back link when arriving from Home).
    /// Whether `p` is blank wall background: inside the scroll
    /// viewport but on no card, folder header row or
    /// empty-folder placeholder of the current frame. Gaps
    /// between cards, the tail of a card row and the space
    /// below the last block are background; everything the
    /// flow built as content is not.
    pub(crate) fn wall_blank_hit(w: &WallState, viewport: egui::Rect, p: egui::Pos2) -> bool {
        viewport.contains(p)
            && !w.card_rects.iter().any(|(_, _, r)| r.contains(p))
            && !w.header_rects.iter().any(|r| r.contains(p))
            && !w.empty_rects.iter().any(|(_, r)| r.contains(p))
    }

    /// The wall's clickable seam bands for this frame (paste
    /// plan §2.2), from the frame's card geometry: for every
    /// card the gap band at its left edge (seat = in front of
    /// that card); the trailing band after each row's last
    /// card (seat = the next row's first card of the same
    /// folder, else the folder group's end); and the band
    /// between two rows of one folder (seat = the lower row's
    /// first card). An empty folder's placeholder stands in as
    /// the folder's lone card (user ruling 2026-12-02): a band
    /// on each of its sides, both seating at the group's end —
    /// the only seat an empty folder has. Bands live inside
    /// the gaps only — they never overlap a card rect — and
    /// the blank-click hit test yields them.
    pub(crate) fn wall_seam_bands(
        w: &WallState,
    ) -> Vec<(egui::Rect, Option<String>, Option<String>)> {
        let mut bands = Vec::new();
        let rects = &w.card_rects;
        let mut row_start = 0;
        while row_start < rects.len() {
            let mut row_end = row_start + 1;
            while row_end < rects.len()
                && (rects[row_end].2.top() - rects[row_start].2.top()).abs()
                    <= 1.0
                && rects[row_end].1 == rects[row_start].1
            {
                row_end += 1;
            }
            let folder = rects[row_start].1.clone();
            // The row's inter-card gap (for the edge bands);
            // the flow's own spacing when the row holds one
            // card.
            let gap = if row_end - row_start > 1 {
                rects[row_start + 1].2.left() - rects[row_start].2.right()
            } else {
                12.0
            };
            for i in row_start..row_end {
                let r = rects[i].2;
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(r.left() - gap, r.top()),
                        egui::pos2(r.left(), r.bottom()),
                    ),
                    folder.clone(),
                    Some(rects[i].0.clone()),
                ));
            }
            // Trailing band after the row's last card.
            let last = rects[row_end - 1].2;
            let seat = if row_end < rects.len()
                && rects[row_end].1 == folder
            {
                Some(rects[row_end].0.clone())
            } else {
                None
            };
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(last.right(), last.top()),
                    egui::pos2(last.right() + gap, last.bottom()),
                ),
                folder.clone(),
                seat,
            ));
            // Horizontal band between this row and the next
            // (same folder only — between folder blocks the
            // header owns the space).
            if row_end < rects.len() && rects[row_end].1 == folder {
                let lower = rects[row_end].2;
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(rects[row_start].2.left() - gap, last.bottom()),
                        egui::pos2(last.right() + gap, lower.top()),
                    ),
                    folder.clone(),
                    Some(rects[row_end].0.clone()),
                ));
            }
            row_start = row_end;
        }
        // Empty folders hold no cards, so the loop above gives
        // them no bands; their placeholder's two side bands
        // (the lone-card gap, the same 12pt the single-card
        // rows above fall back to) seat at the folder group's
        // end. The pinned seam paints the placeholder's own
        // frame for that seat (paint_wall_seam's no-cards
        // branch) — the feedback an append drop already paints.
        for (folder, r) in &w.empty_rects {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top()),
                    egui::pos2(r.left(), r.bottom()),
                ),
                folder.clone(),
                None,
            ));
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.right(), r.top()),
                    egui::pos2(r.right() + 12.0, r.bottom()),
                ),
                folder.clone(),
                None,
            ));
        }
        bands
    }

    /// The seam band under `p`, as its (folder, before) seat.
    pub(crate) fn wall_seam_at(
        bands: &[(egui::Rect, Option<String>, Option<String>)],
        p: egui::Pos2,
    ) -> Option<(Option<String>, Option<String>)> {
        bands
            .iter()
            .find(|(r, _, _)| r.contains(p))
            .map(|(_, f, b)| (f.clone(), b.clone()))
    }

    /// Paint one wall seam in the drag seam's own geometry
    /// (card_drag_resolve's paint, shared with the click-pin):
    /// a 2pt line in the gap in front of the seat card; after
    /// the folder's last card for an end seat — under the row
    /// when the row is full; the empty placeholder's frame
    /// when the folder holds no cards.
    pub(crate) fn paint_wall_seam(
        ui: &mut egui::Ui,
        w: &WallState,
        clip: egui::Rect,
        folder: &Option<String>,
        before: &Option<String>,
        stroke: egui::Stroke,
    ) {
        match before {
            Some(bid) => {
                if let Some((_, _, r)) =
                    w.card_rects.iter().find(|(id, _, _)| id == bid)
                {
                    let x = (r.left() - 6.0).max(clip.left() + 1.0);
                    ui.painter().line_segment(
                        [
                            egui::pos2(x, r.top() + 2.0),
                            egui::pos2(x, r.bottom() - 2.0),
                        ],
                        stroke,
                    );
                }
            }
            None => {
                let last_in = w
                    .card_rects
                    .iter()
                    .filter(|(_, f, _)| f == folder)
                    .last();
                if let Some((_, _, r)) = last_in {
                    if r.right() + 12.0 < clip.right() {
                        let x = r.right() + 6.0;
                        ui.painter().line_segment(
                            [
                                egui::pos2(x, r.top() + 2.0),
                                egui::pos2(x, r.bottom() - 2.0),
                            ],
                            stroke,
                        );
                    } else {
                        let y = r.bottom() + 6.0;
                        ui.painter().line_segment(
                            [
                                egui::pos2(clip.left() + 4.0, y),
                                egui::pos2(clip.right() - 4.0, y),
                            ],
                            stroke,
                        );
                    }
                } else if let Some((_, r)) =
                    w.empty_rects.iter().find(|(f, _)| f == folder)
                {
                    ui.painter().rect_stroke(
                        *r,
                        6.0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }

    /// PR11 canonical #30/#31 workspace — since the phase-4
    /// switch (line Q) the #30 wall's default face. The legacy
    /// wall remains available behind the back action while the
    /// new module/page-group migration proceeds. All writes use
    /// canonical module-model routes.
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
            if text_action(ui, "‹ 返回原模块墙", palette_color(ACCENT_DEEP), 13.0) {
                self.content.module_workspace = false;
                self.content.module_selected_id = None;
                self.content.module_merge_source = None;
                self.content.module_merge_module_source = None;
            }
            ui.add_space(12.0);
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

    pub(crate) fn content_wall(&mut self, ui: &mut egui::Ui, w: &mut WallState) {
        // The canonical workspace is the wall's default face
        // (line Q), but a pick or version-swap session always
        // renders the legacy wall it was built on — those
        // sessions switch with line E, never under the user's
        // feet mid-session.
        if self.content.module_workspace && self.pick.is_none() && self.version_swap.is_none() {
            self.module_workspace_ui(ui);
            return;
        }
        // Card drag long-press gate (user ruling 2026-11-25):
        // the folder tree's gate in the same shape — a press on
        // a card arms only after it has rested
        // LONG_PRESS_SECS within
        // FOLDER_PRESS_MOVE_TOLERANCE; until then the card is a
        // plain click target and the wall scrolls exactly as
        // before. The press itself is created in flow_unit_card;
        // the drop is resolved after the render
        // (card_drag_resolve), when every card rect is known.
        enum CardPressStep {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut self.card_press {
            None => CardPressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => CardPressStep::Keep,
                LongPressStep::Cancel => CardPressStep::Cancel,
                LongPressStep::Arm => CardPressStep::Arm,
            },
        };
        match step {
            CardPressStep::Cancel => self.card_press = None,
            CardPressStep::Arm => {
                if let Some(press) = &self.card_press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        CardDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            CardPressStep::Keep => {}
        }
        if let Some(press) = &self.card_press {
            if press.gate.armed {
                // Keep the payload warm every frame, the way
                // dnd_drag_source does for its own drags.
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    CardDrag {
                        ids: press.ids.clone(),
                    },
                );
            }
        }
        // Escape aborts a drag at the plugin level (the payload
        // is cleared at pass start): mirror that in the press
        // state so the ghost disappears too.
        if matches!(&self.card_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<CardDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.card_press = None;
        }
        // This page's mount narrows the shared frame's right
        // margin to 12 (user ruling 2026-11-30): the other 10 of
        // the page's 22px right line is the wall scroll area's
        // right reserve (see the ScrollArea below), which parks
        // the floating scroll bar inside the gap instead of over
        // the last column. body_frame() itself — and every other
        // page's 22 — is untouched.
        body_frame()
            .inner_margin(egui::Margin {
                left: PAGE_PAD_L as i8,
                right: 12,
                top: 20,
                bottom: 14,
            })
            .show(ui, |ui| {
            if self.pick.is_some() || self.version_swap.is_some() {
                // The pick bar is frame content, not scroll
                // content: hand the reserve back so the bar
                // keeps the page's 22px right line unchanged.
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 10,
                        top: 0,
                        bottom: 0,
                    })
                    .show(ui, |ui| self.pick_bar(ui));
            }
            if matches!(self.pick, Some(PickState::Bind { .. }))
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                // The bind session's Esc on the wall (user
                // ruling 2026-12-03): cancel back to the
                // stashed #105 light. The app-level back key
                // stands down for the session
                // (esc_interaction_active), so the wall
                // consumes the key in its own render pass —
                // the retired pick face's discipline, kept.
                // Everything below is the wall's own render,
                // unchanged: the session only re-reads the
                // card clicks (flow_unit_card's bind arm).
                self.cancel_bind_pick();
                return;
            }
            // The toolbar row renders ONLY when it has content —
            // the home deep-jump's back link (user ruling
            // 2026-11-30: an always-rendered but empty row still
            // eats 19px of solid canvas above the wall and reads
            // as part of the top cover layer; the showroom wall
            // and the index overview already guard the row this
            // way). No search box, no import actions and no
            // import-group picker on the wall (user ruling
            // 2026-11-24): the wall is the block grid only.
            // Imports stay on the home / sidebar entries
            // (act_import_ppt is wired there).
            if self.pick.is_none() {
                ui.horizontal(|ui| {
                    if text_action(ui, "模块/版本新基座", palette_color(ACCENT_DEEP), 13.0) {
                        self.content.module_workspace = true;
                        self.content.module_selected_id = None;
                        self.content.module_merge_source = None;
                        self.content.module_merge_module_source = None;
                    }
                    if self.deep_source == Some(Page::Home)
                        && text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0)
                    {
                        self.deep_source = None;
                        self.page = Page::Home;
                    }
                });
            } // pick.is_none() toolbar block
            // No spacer under the toolbar row (top-height
            // unification, user ruling 2026-11-28): the first
            // folder head follows the frame's 20pt top directly,
            // the prototype's mod-band position.
            if let Some(hits) = w.search_hits.clone() {
                ui.label(egui::RichText::new("搜索结果").strong());
                if let Some(arr) = hits.get("hits").and_then(|h| h.as_array()) {
                    for h in arr {
                        let u = h.get("unit").cloned().unwrap_or(json!({}));
                        let v = h.get("version").cloned().unwrap_or(json!({}));
                        if ui
                            .button(format!("{} · v{}", s(&u, "name"), s(&v, "semver")))
                            .clicked()
                        {
                            self.open_unit_detail(&s(&u, "id"));
                        }
                    }
                }
                ui.add_space(8.0);
            }
            let my_name = self
                .user
                .as_ref()
                .map(|u| s(u, "display_name"))
                .unwrap_or_default();
            // The scroll viewport, stashed from inside the
            // closure for the blank-click hit test after the
            // render (NOTHING until the closure first runs).
            let mut wall_viewport = egui::Rect::NOTHING;
            egui::ScrollArea::vertical()
                .id_salt("content-wall")
                // Right reserve (user ruling 2026-11-30): the
                // floating scroll bar allocates no layout width
                // (ScrollStyle::floating_allocated_width is 0) and
                // paints over the content's right edge — 4pt at
                // rest, up to the 10pt bar_width over the bar
                // area — so the last column's visible right gap
                // grew past the page's 22 whenever the bar
                // showed. This 10pt right content margin parks
                // the bar in the gap: the grid's right edge now
                // sits at 12 (frame, at this page's mount) + 10
                // (this reserve) = 22 from the content column's
                // right edge, bar or no bar.
                .content_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    // Card grid (prototype .grid): fluid columns,
                    // 12px gaps. Column rule = the #211 standard
                    // (user ruling 2026-11-30: the #6 and #7 card
                    // widths take #211 as the standard):
                    // showroom_columns with a 280 minimum decides
                    // the count and the floored equal-stretch
                    // width. That width is a painted footprint --
                    // a #211 tile allocates it exactly, stroke
                    // inside the allocation -- while a wall card's
                    // frame claims its content width plus the
                    // 2x1.5 stroke ring (the index overview's
                    // back-out), so the content width backs the
                    // ring out and the painted card lands on the
                    // #211 width.
                    let (columns, grid_w) = showroom_columns(ui, 280.0);
                    let per_row = columns as f32;
                    let card_w = (grid_w - 3.0).max(3.0);
                    let cover_h = card_w * 9.0 / 16.0;
                    let card_h = cover_h + CARD_BODY_H;
                    // Folder flow (user ruling 2026-11-24): the wall
                    // does NOT filter to the sidebar's folder any
                    // more. Every folder renders as one continuous
                    // block — header row (folder name + its note in
                    // small type), a rule under the header, then the
                    // folder's cards — in depth-first tree order;
                    // a folder with no blocks keeps a one-card-high
                    // placeholder so its section still shows.
                    // Folder-less blocks close the flow as one
                    // group under the shared 「未分类」 header
                    // (the tree's sentinel is a filing bucket
                    // alongside the folders — user ruling
                    // 2026-12-05). The
                    // sidebar selection only scrolls the matching
                    // block into view; it stays the create / import
                    // target folder, never a display filter.
                    // Dual-state addendum (user ruling
                    // 2026-12-04): a double-clicked anchor DOES
                    // narrow the flow — to the anchor's subtree,
                    // every subtree folder still rendering its
                    // own block (empty ones their placeholder),
                    // fully expanded, in the same DFS order; the
                    // tail group closes the flow only outside
                    // the filter, except when the anchor is the
                    // 未分类 sentinel, whose filter is the tail
                    // group alone.
                    // Scope isolation (user ruling 2026-11-25): the
                    // flow shows the content board's own folders
                    // only — the same set as the page's left
                    // sidebar tree (scope "content"). Other boards'
                    // folders (showroom plaza, index, …) never
                    // render as blocks here.
                    // Derived wall structure (perf line P1):
                    // the folder flow's grouping — the
                    // content-scope folders in tree order, their
                    // depths, each folder's unit rows, the
                    // folder-less tail — is precomputed once per
                    // data generation and cached on the App
                    // (wall_cache, keyed by folders_gen /
                    // units_gen). A steady-state frame takes the
                    // cached structure out, reads it verbatim and
                    // hands it back at the end of this closure,
                    // instead of cloning both full lists and
                    // re-grouping them folder × unit on every
                    // frame. The cache is taken (not borrowed)
                    // because the folder loop below calls &mut
                    // self renderers; it is restored under the
                    // generation key it was taken with, so a
                    // mid-frame data landing (which moves a
                    // generation) simply misses the key next
                    // frame and rebuilds.
                    let wall_gens = (self.folders_gen, self.units_gen);
                    let derived = match self.wall_cache.take() {
                        Some((gf, gu, d)) if (gf, gu) == wall_gens => d,
                        _ => WallDerived::build(&self.folders, &self.units),
                    };
                    let ordered = &derived.folders;
                    // The filter anchor's subtree set (see the
                    // folder-flow note above): None renders the
                    // full flow; Some("") — the 未分类 anchor —
                    // is the empty set, so no folder block
                    // passes and the tail gate below carries
                    // the whole filter.
                    let anchor_set: Option<std::collections::HashSet<String>> =
                        match self.content.folder_anchor.as_deref() {
                            None => None,
                            Some("") => Some(std::collections::HashSet::new()),
                            Some(a) => Some(self.folder_subtree_set("content", a)),
                        };
                    let show_tail = !matches!(
                        self.content.folder_anchor.as_deref(),
                        Some(a) if !a.is_empty()
                    );
                    // A paste scroll target whose block has
                    // left the wall before its row ever
                    // rendered (the paste undone, the block
                    // deleted) retires here; a live target
                    // survives until its row builds below.
                    let scroll_target_alive =
                        w.scroll_to_unit.as_ref().map(|target| {
                            self.units.iter().any(|it| {
                                it.get("unit").map(|u| s(u, "id")).unwrap_or_default()
                                    == *target
                            })
                        });
                    if scroll_target_alive == Some(false) {
                        w.scroll_to_unit = None;
                    }
                    // Scroll positioning is event-driven: take
                    // the one-shot intent a sidebar folder click
                    // registered (the unified landing, user
                    // ruling 2026-12-05 — a deep-page click
                    // registers it in the same gesture that
                    // pops back to this wall), and act on it
                    // exactly once. Every other change of
                    // `folder_filter` — drill-down returns,
                    // page re-entry resets, deep-jump presets,
                    // folder-delete drains — reaches this render
                    // with no intent pending and leaves the
                    // scroll position exactly where the user
                    // left it.
                    let scroll_intent = self.content.scroll_intent.take();
                    if matches!(scroll_intent, Some(None)) {
                        ui.scroll_to_cursor(Some(egui::Align::TOP));
                    }
                    // Folder-flow virtualization (2026-11-25): once
                    // the wall holds FLOW_VIRTUALIZE_MIN blocks or
                    // more, a folder header or a card row whose rect
                    // misses the visible band (the scroll viewport,
                    // widened by one screenful above and below) is
                    // replaced by an equal-height spacer instead of
                    // built widgets. Positions, the total content
                    // height and the scrollbar are unchanged: every
                    // spacer advances the cursor by exactly the
                    // amount the real widgets would have (see
                    // FlowMetrics for where the heights come from,
                    // and flow_grid_virtual for the row geometry).
                    // Anything not yet measured builds for real, so
                    // the first frames render exactly like the
                    // un-virtualized wall; below the threshold the
                    // wall takes the original path verbatim.
                    let virt = self.units.len() >= FLOW_VIRTUALIZE_MIN;
                    let clip = ui.clip_rect();
                    wall_viewport = clip;
                    let band = egui::Rect::from_min_max(
                        egui::pos2(clip.min.x, clip.min.y - clip.height()),
                        egui::pos2(clip.max.x, clip.max.y + clip.height()),
                    );
                    if (w.flow_metrics_ppp - ui.ctx().pixels_per_point()).abs() > 0.001 {
                        w.flow_metrics = FlowMetrics::default();
                        w.flow_metrics_ppp = ui.ctx().pixels_per_point();
                    }
                    // This frame's card geometry for the card
                    // drag's drop resolution — filled by the
                    // folder loop below, read after the render.
                    w.card_rects.clear();
                    w.block_rects.clear();
                    w.empty_rects.clear();
                    w.empty_btn_rects.clear();
                    w.header_rects.clear();
                    let per_row_n = (per_row as usize).max(1);
                    let mut first_block = true;
                    for (fi, f) in ordered.iter().enumerate() {
                        let fid = s(f, "id");
                        if let Some(set) = &anchor_set {
                            if !set.contains(&fid) {
                                continue;
                            }
                        }
                        let depth = derived.depths[fi];
                        let items = &derived.groups[fi];
                        if !first_block {
                            ui.add_space(14.0);
                        }
                        first_block = false;
                        // The block's drop region for the card
                        // drag starts at its header (registered
                        // after the block's grid, below).
                        let block_top = ui.cursor().min.y;
                        let is_anchor = matches!(
                            &scroll_intent,
                            Some(Some(want)) if want == &fid
                        );
                        let editing_this =
                            matches!(&w.flow_edit, Some(e) if e.folder_id == fid);
                        // On the virtualized path a header fully
                        // outside the band becomes one spacer
                        // allocation whose advance equals the
                        // header's measured advance (a single
                        // allocation advances by its height plus
                        // the layout's trailing item spacing,
                        // hence the −12). The scroll-anchor target
                        // and the folder under edit always build
                        // for real: the anchor needs the header's
                        // rect, and the editor must not be dropped.
                        let header_spacer = if virt && !is_anchor && !editing_this {
                            let top = ui.cursor().min.y;
                            w.flow_metrics.header_adv_for(&fid, depth).filter(|adv| {
                                !band.intersects(egui::Rect::from_min_size(
                                    egui::pos2(band.min.x, top),
                                    egui::vec2(band.width(), *adv),
                                ))
                            })
                        } else {
                            None
                        };
                        if let Some(adv) = header_spacer {
                            ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), (adv - 12.0).max(0.0)),
                                egui::Sense::hover(),
                            );
                        } else {
                            let y0 = ui.cursor().min.y;
                            self.flow_folder_header(ui, w, f, depth, is_anchor);
                            // The header row is content for
                            // the blank-click hit test (a press
                            // on it must never read as a
                            // background click).
                            w.header_rects.push(egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, y0),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ));
                            if !editing_this {
                                let adv = ui.cursor().min.y - y0;
                                w.flow_metrics.record_header(&fid, depth, adv);
                            }
                        }
                        if items.is_empty() {
                            // Empty folder: a one-card-high frame
                            // where its cards would be (the
                            // content_add_card placeholder's frame),
                            // carrying the two import entries (user
                            // ruling 2026-11-25): 导入 PPT opens the
                            // picker and files the deck into THIS
                            // folder (act_import_ppt_into), and 智能
                            // 分块导入 renders in the greyed
                            // placeholder form until the AI proposer
                            // lands. The buttons live inside the
                            // frame's allocation; the flow's geometry
                            // (and FlowMetrics, which never measured
                            // this frame) keys off that allocation
                            // alone — which is why the cursor is
                            // re-asserted past the frame right after
                            // the button scope below (see there). The
                            // placeholder shows exactly while the
                            // folder holds no unit rows: lazy-open
                            // wrapper units are unit rows, so it
                            // disappears the moment an import starts
                            // landing, and returns if the folder is
                            // emptied again.
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(card_w, card_h),
                                egui::Sense::hover(),
                            );
                            w.empty_rects.push((Some(fid.clone()), rect));
                            // A selected placeholder wears the
                            // wall cards' selection caliber
                            // (accent at 1.5): the frame is
                            // hand-painted over a fixed
                            // allocation, so the wider stroke
                            // moves nothing — color and weight
                            // only, never geometry.
                            let ph_stroke = if w.empty_selected.as_deref()
                                == Some(fid.as_str())
                            {
                                egui::Stroke::new(1.5, palette_color(ACCENT))
                            } else {
                                egui::Stroke::new(
                                    1.0,
                                    palette_color(CARD_BORDER),
                                )
                            };
                            ui.painter().rect_stroke(
                                rect,
                                6.0,
                                ph_stroke,
                                egui::StrokeKind::Middle,
                            );
                            let mut do_import = false;
                            // The import button's rect, handed
                            // out of the button scope below (the
                            // do_import pattern) for the
                            // placeholder-select press shield.
                            let mut import_btn_rect: Option<egui::Rect> = None;
                            // The placeholder's import button
                            // takes the same right-click as the
                            // toolbar's (user ruling 2026-12-01):
                            // 导入为{语言} for the one folder this
                            // placeholder stands in.
                            let mut import_lang: Option<String> = None;
                            let lang_options = self.mark_lang_options();
                            ui.scope_builder(
                                egui::UiBuilder::new().max_rect(rect),
                                |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add_space((rect.height() - 28.0) / 2.0);
                                        // The smart-import button
                                        // is hand-painted (the
                                        // placeholder doctrine of
                                        // tool_slot_placeholder /
                                        // deckbar_placeholder: a
                                        // disabled widget swallows
                                        // its hover text), so both
                                        // widths are measured up
                                        // front to centre the pair.
                                        let smart_label = tr("智能分块导入");
                                        let smart_galley = ui.painter().layout_no_wrap(
                                            smart_label.to_string(),
                                            egui::FontId::proportional(12.5),
                                            palette_color(TEXT_WEAK).gamma_multiply(0.5),
                                        );
                                        let smart_w = smart_galley.size().x + 24.0;
                                        let import_label = tr("导入 PPT");
                                        let import_galley = ui.painter().layout_no_wrap(
                                            import_label.to_string(),
                                            egui::FontId::proportional(12.5),
                                            egui::Color32::WHITE,
                                        );
                                        let import_w = import_galley.size().x + 32.0;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let w = ui.available_width();
                                            ui.add_space(
                                                (w - import_w - 8.0 - smart_w).max(0.0)
                                                    / 2.0,
                                            );
                                            // The primary form,
                                            // identical to
                                            // btn_primary's
                                            // construction (accent
                                            // fill, white 12.5 label,
                                            // radius 6, 28 high) at
                                            // the measured width.
                                            let import_resp = ui.add_sized(
                                                [import_w, 28.0],
                                                egui::Button::new(
                                                    egui::RichText::new(import_label)
                                                        .size(12.5)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(ACCENT)
                                                .corner_radius(6),
                                            );
                                            // The button's own rect,
                                            // handed out through the
                                            // local (the wall state
                                            // is shadowed by the row
                                            // width in this closure):
                                            // a press here belongs
                                            // to the button, never to
                                            // the placeholder-select
                                            // press in the epilogue.
                                            import_btn_rect =
                                                Some(import_resp.rect);
                                            if import_resp.clicked() {
                                                do_import = true;
                                            }
                                            import_resp.context_menu(|ui| {
                                                ui.set_min_width(140.0);
                                                for (code, label) in &lang_options {
                                                    if ui
                                                        .button(format!(
                                                            "导入为{label}"
                                                        ))
                                                        .clicked()
                                                    {
                                                        import_lang =
                                                            Some(code.clone());
                                                        ui.close();
                                                    }
                                                }
                                            });
                                            ui.add_space(8.0);
                                            let (srect, sresp) = ui.allocate_exact_size(
                                                egui::vec2(smart_w, 28.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                srect,
                                                6.0,
                                                palette_color(BTN_BG).gamma_multiply(0.5),
                                            );
                                            let spos =
                                                srect.center() - smart_galley.size() / 2.0;
                                            ui.painter().galley(
                                                spos,
                                                smart_galley,
                                                palette_color(TEXT_WEAK).gamma_multiply(0.5),
                                            );
                                            sresp.on_hover_text(tr(
                                                "智能分块导入（AI 即将上线）",
                                            ));
                                        });
                                    });
                                },
                            );
                            if let Some(br) = import_btn_rect {
                                w.empty_btn_rects.push(br);
                            }
                            // The button scope above must not size
                            // this block: scope_builder closes by
                            // advancing the parent cursor past the
                            // child Ui's min_rect, and the placer's
                            // advance ASSIGNS the cursor
                            // (Layout::advance_after_rects), so the
                            // centred button row — whose min_rect is
                            // only about half the frame — pulls the
                            // cursor back up into the frame just
                            // allocated, and the next folder's header
                            // renders inside the placeholder (the
                            // collapsed-placeholder bug, user report
                            // 2026-11-25). Re-assert the frame's own
                            // advance so the placeholder occupies
                            // exactly one card height in the flow, on
                            // the plain and virtualized paths alike
                            // (this branch always builds for real).
                            ui.advance_cursor_after_rect(rect);
                            if let Some(code) = import_lang {
                                self.act_import_ppt_into_lang(
                                    Some(fid.clone()),
                                    Some(code),
                                );
                            } else if do_import {
                                self.act_import_ppt_into(Some(fid.clone()));
                            }
                        } else if virt {
                            self.flow_grid_virtual(
                                ui,
                                w,
                                items,
                                card_w,
                                card_h,
                                cover_h,
                                per_row_n,
                                Some(&fid),
                                &my_name,
                                band,
                                is_anchor,
                            );
                        } else {
                            self.flow_grid_plain(
                                ui,
                                w,
                                items,
                                card_w,
                                card_h,
                                per_row_n,
                                Some(&fid),
                                &my_name,
                            );
                        }
                        w.block_rects.push((
                            Some(fid.clone()),
                            egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, block_top),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ),
                        ));
                        ui.add_space(12.0);
                    }
                    // Folder-less blocks (and blocks whose folder
                    // no longer exists — or whose folder id names
                    // another board's folder, which this flow never
                    // renders as a block): one card group closing
                    // the flow under the shared 「未分类」 group
                    // header — the tree carries the sentinel as a
                    // filing bucket alongside the real folders,
                    // and the tail group heads itself the same way
                    // (user ruling 2026-12-05). Units live only on
                    // this board, so a block filed under a foreign
                    // folder has no other home surface; it joins
                    // this group instead of vanishing (orphan
                    // check 2026-11-30).
                    let root_items = &derived.root;
                    if show_tail && !root_items.is_empty() {
                        if !first_block {
                            ui.add_space(14.0);
                        }
                        let root_top = ui.cursor().min.y;
                        // The tail's header always builds for
                        // real (a single header, no metrics
                        // entry): a sidebar click on the
                        // 未分类 sentinel registers the scroll
                        // intent naming it, and the wall lands
                        // on the header like a folder block's.
                        let tail_anchor = matches!(
                            &scroll_intent,
                            Some(Some(want)) if want.is_empty()
                        );
                        let y0 = ui.cursor().min.y;
                        let tail_hdr = group_header(
                            ui,
                            &tr("未分类"),
                            None,
                            0,
                            |_| {},
                        );
                        // The header row is content for the
                        // blank-click hit test, like a folder
                        // block's header.
                        w.header_rects.push(egui::Rect::from_min_max(
                            egui::pos2(clip.min.x, y0),
                            egui::pos2(clip.max.x, ui.cursor().min.y),
                        ));
                        if tail_anchor {
                            ui.scroll_to_rect(tail_hdr, Some(egui::Align::TOP));
                        }
                        if virt {
                            self.flow_grid_virtual(
                                ui,
                                w,
                                root_items,
                                card_w,
                                card_h,
                                cover_h,
                                per_row_n,
                                None,
                                &my_name,
                                band,
                                false,
                            );
                        } else {
                            self.flow_grid_plain(
                                ui,
                                w,
                                root_items,
                                card_w,
                                card_h,
                                per_row_n,
                                None,
                                &my_name,
                            );
                        }
                        w.block_rects.push((
                            None,
                            egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, root_top),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ),
                        ));
                    }
                    // Hand the derived structure back under the
                    // generation key it was taken with (see the
                    // take at the top of this closure).
                    self.wall_cache = Some((wall_gens.0, wall_gens.1, derived));
                });
            // Card drag: resolve the drop against this frame's
            // card geometry and paint the seam / ghost (see the
            // gate at the top of this function). A drop on a
            // sidebar folder has already been consumed by the
            // folder tree, which renders before this panel and
            // cleared the press.
            self.card_drag_resolve(ui, w);
            // Click-to-pin seam: the drag's seam, pinned by a
            // clean click in a card gap. The bands come from
            // this frame's card geometry; the blank-click
            // handling below yields them (its hit test
            // subtracts the bands). The pin and the selection
            // are mutually exclusive (user ruling 2026-12-02):
            // a landed pin clears the card selection and the
            // placeholder anchor, a card click retires the
            // pin, and a blank click anywhere else retires
            // both together. A press that travels is a
            // scroll: no pin, exactly the blank click's rule.
            // Pick mode, an open dialog and an arming drag
            // all stand the seam down — the drag's own seam
            // takes over the gesture, and Esc retires the pin
            // (the app-level back key stands down for it:
            // esc_interaction_active).
            let seam_bands = Self::wall_seam_bands(w);
            let drag_armed =
                matches!(&self.card_press, Some(p) if p.gate.armed);
            if drag_armed {
                w.pinned_seam = None;
                w.seam_press = None;
            }
            let seam_live = self.pick.is_none()
                && !self.delete_key_dialog_open()
                && !drag_armed;
            if seam_live
                && w.pinned_seam.is_some()
                && ui.ctx().memory(|m| m.focused().is_none())
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                w.pinned_seam = None;
                w.seam_press = None;
            }
            if seam_live {
                let (sm_pressed, sm_released, sm_pos) = ui.input(|i| {
                    (
                        i.pointer.primary_pressed(),
                        i.pointer.primary_released(),
                        i.pointer.interact_pos(),
                    )
                });
                if sm_pressed {
                    w.seam_press = sm_pos.and_then(|p| {
                        Self::wall_seam_at(&seam_bands, p)
                            .map(|(f, b)| (p, f, b))
                    });
                }
                if sm_released {
                    if let Some((origin, f, b)) = w.seam_press.take() {
                        let still = sm_pos.is_some_and(|p| {
                            p.distance(origin) <= BLANK_CLICK_TRAVEL
                                && Self::wall_seam_at(&seam_bands, p)
                                    .is_some_and(|(f2, b2)| f2 == f && b2 == b)
                        });
                        if still {
                            // The pin takes the wall's one
                            // activation (user ruling
                            // 2026-12-02): the card selection
                            // and the placeholder anchor clear
                            // as the pin lands.
                            w.selected = None;
                            w.multi.clear();
                            w.empty_selected = None;
                            w.pinned_seam = Some((f, b));
                        }
                    }
                }
                // Hover affordance: the seam in the band under
                // the pointer, weak — the drag seam's line in
                // its inactive state.
                if let Some(p) = sm_pos {
                    if let Some((f, b)) = Self::wall_seam_at(&seam_bands, p) {
                        if w.pinned_seam.as_ref() != Some(&(f.clone(), b.clone())) {
                            Self::paint_wall_seam(
                                ui,
                                w,
                                wall_viewport,
                                &f,
                                &b,
                                egui::Stroke::new(
                                    2.0,
                                    palette_color(TEXT_WEAK),
                                ),
                            );
                        }
                    }
                }
            } else {
                w.seam_press = None;
            }
            // The pinned seam paints in the drag seam's own
            // geometry, accent-strong.
            if let Some((f, b)) = w.pinned_seam.clone() {
                Self::paint_wall_seam(
                    ui,
                    w,
                    wall_viewport,
                    &f,
                    &b,
                    egui::Stroke::new(2.0, palette_color(ACCENT)),
                );
            }
            // Pin validation: a seat whose before-card no
            // longer exists (deleted / dissolved) retires
            // rather than pasting into a stale seat. The unit
            // list is the test, not the frame's rects — a
            // scrolled-out card keeps its pin.
            if let Some((_, Some(b))) = &w.pinned_seam {
                let alive = self.units.iter().any(|it| {
                    it.get("unit")
                        .and_then(|u| u.get("id"))
                        .and_then(|v| v.as_str())
                        == Some(b.as_str())
                });
                if !alive {
                    w.pinned_seam = None;
                }
            }
            // Blank-background click clears the selection (user
            // ruling 2026-11-26): a primary press inside the
            // viewport that lands on background is remembered in
            // `w.blank_press`; a release within
            // BLANK_CLICK_TRAVEL of it, still on background,
            // drops the anchor and the multi-selection together,
            // and the deck bar's count and greying follow on
            // their own (they read these two fields every frame —
            // no refresh path is involved). A press that travels
            // is a scroll, not a click; a press that starts or
            // ends on content belongs to that content — a card
            // press never records a candidate, so a drag's
            // release over background cannot clear the set it is
            // moving. Pick mode and open dialogs shield the
            // selection, the same shield the keyboard shortcuts
            // use (`delete_key_dialog_open`). One pick is the
            // exception (user ruling 2026-12-02): the create
            // pick's selection lives in the pick state, not in
            // the wall's fields, and its blank click clears
            // THAT selection — the shared wall model's blank
            // rule applied to the pick's own set; the wall's
            // own selection underneath is never the pick's to
            // touch.
            let (bg_pressed, bg_released, bg_pos) = ui.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.pointer.primary_released(),
                    i.pointer.interact_pos(),
                )
            });
            if bg_pressed {
                // Seam bands are not background: a press in a
                // gap belongs to the seam machine above, never
                // to the blank click (paste plan §2.2).
                let hit = bg_pos.is_some_and(|p| {
                    Self::wall_blank_hit(w, wall_viewport, p)
                        && Self::wall_seam_at(&seam_bands, p).is_none()
                });
                let blank_live = self.pick.is_none()
                    || matches!(self.pick, Some(PickState::CreateIndex { .. }));
                w.blank_press = if hit && blank_live && !self.delete_key_dialog_open() {
                    bg_pos
                } else {
                    None
                };
            }
            if bg_released {
                if let Some(origin) = w.blank_press.take() {
                    let on_blank = bg_pos.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && Self::wall_blank_hit(w, wall_viewport, p)
                            && Self::wall_seam_at(&seam_bands, p).is_none()
                    });
                    if on_blank && !self.delete_key_dialog_open() {
                        if let Some(PickState::CreateIndex {
                            anchor,
                            selected,
                            versions,
                            ..
                        }) = &mut self.pick
                        {
                            *anchor = None;
                            selected.clear();
                            versions.clear();
                        } else if self.pick.is_none() {
                            w.selected = None;
                            w.multi.clear();
                            w.empty_selected = None;
                            w.pinned_seam = None;
                        }
                    }
                }
            }
            // Empty-placeholder click selects the placeholder
            // (user ruling 2026-12-02): the blank click's
            // press/release discipline transplanted onto the
            // placeholder's rect — a primary press on the
            // placeholder (off its import button: the button's
            // click stays the button's) is remembered in
            // `w.empty_press`; a release within
            // BLANK_CLICK_TRAVEL, still on the same placeholder,
            // makes it the wall's selection anchor: the card
            // anchor and the multi set clear and the seam pin
            // retires, exactly what a plain card click does
            // to a stale anchor. Pick mode
            // and open dialogs shield it — the blank click's own
            // shield. A press that travels is a scroll; a
            // release elsewhere consumes it silently. The seam
            // bands beside the placeholder are a separate
            // gesture (the seam machine above owns them), and a
            // press on the placeholder itself is never blank
            // background (wall_blank_hit subtracts it), so the
            // three click machines cannot steal each other's
            // gestures.
            if bg_pressed {
                w.empty_press =
                    if self.pick.is_none() && !self.delete_key_dialog_open() {
                        bg_pos.and_then(|p| {
                            w.empty_rects
                                .iter()
                                .find(|(_, r)| {
                                    r.contains(p)
                                        && !w.empty_btn_rects
                                            .iter()
                                            .any(|b| b.contains(p))
                                })
                                .and_then(|(f, _)| {
                                    f.clone().map(|fid| (p, fid))
                                })
                        })
                    } else {
                        None
                    };
            }
            if bg_released {
                if let Some((origin, fid)) = w.empty_press.take() {
                    let on_same = bg_pos.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && w.empty_rects.iter().any(|(f, r)| {
                                f.as_deref() == Some(fid.as_str())
                                    && r.contains(p)
                            })
                    });
                    if on_same
                        && self.pick.is_none()
                        && !self.delete_key_dialog_open()
                    {
                        w.selected = None;
                        w.multi.clear();
                        w.pinned_seam = None;
                        w.empty_selected = Some(fid);
                    }
                }
            }
            // Placeholder-anchor validation: the anchor retires
            // when its folder fills up (the placeholder is gone)
            // or the folder itself vanishes. This frame's
            // empty_rects are the test — the empty branch always
            // builds for real, so a live empty folder always has
            // a rect here.
            if let Some(fid) = &w.empty_selected {
                if !w.empty_rects
                    .iter()
                    .any(|(f, _)| f.as_deref() == Some(fid.as_str()))
                {
                    w.empty_selected = None;
                }
            }
            // The press watch ends with the gesture.
            if !ui.input(|i| i.pointer.primary_down()) {
                self.card_press = None;
            }
        });
    }

    /// The page count of a unit's latest version, from the wall
    /// payload (None when the unit is unknown or has no latest
    /// version). The card drag reads it for the merge gate:
    /// source and target must each hold at least one page.
    pub(crate) fn unit_page_count(&self, uid: &str) -> Option<i64> {
        let item = self.units.iter().find(|it| {
            it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                == Some(uid)
        })?;
        let latest = item.get("renditions")?.as_array()?.first()?.get("latest")?;
        if !latest.is_object() {
            return None;
        }
        Some(i(latest, "page_count"))
    }

    /// The card drag's drop resolution, run after the wall's
    /// render with this frame's card geometry — the folder
    /// tree's post-loop shape. While the drag is armed it paints
    /// the insertion seam (or the merge target's dashed frame)
    /// and the ghost; on release it performs the drop. Sidebar
    /// drops are consumed by the folder tree, which renders
    /// before the wall, so a release over the sidebar never
    /// reaches this code with a live press.
    pub(crate) fn card_drag_resolve(&mut self, ui: &mut egui::Ui, w: &mut WallState) {
        let Some(press) = self.card_press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        let Some(pos) = pos else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        // The drop target under the pointer: Seam(home folder,
        // seat) — a seat of Some(id) inserts in front of that
        // card, None appends to the folder's group — or a merge
        // target card. The seam half of the resolution is the
        // shared drag machine (drag::drag_seam_target — the
        // index overview's drag calls the same function); the
        // merge target is this wall's own and is checked first,
        // against the hovered card.
        enum Drop {
            Seam(Option<String>, Option<String>),
            Merge(String),
        }
        let mut target: Option<Drop> = None;
        if let Some((hid, hrect)) = w
            .card_rects
            .iter()
            .find(|(_, _, r)| r.contains(pos))
            .map(|(id, _, r)| (id.clone(), *r))
        {
            // Merge eligibility (user ruling 2026-11-25,
            // widened 2026-12-02): a lone, fully split source
            // of ANY page count dropped on a different, fully
            // split target — the whole card becomes a new
            // draft of the target, so the old single-page
            // limit no longer applies. Anything else — a
            // multi-select drag, an unsplit side — falls
            // through to the plain seam, so a mistaken merge
            // can never happen. The hit geometry is unchanged:
            // the card's centre is the merge, the gaps are
            // the seam.
            let merge_ok = press.ids.len() == 1
                && press.ids[0] != hid
                && self.unit_page_count(&press.ids[0]).is_some_and(|n| n >= 1)
                && !self.lazy_unit_page.contains_key(&hid)
                && self.unit_page_count(&hid).is_some_and(|n| n >= 1);
            let centre = egui::Rect::from_center_size(hrect.center(), hrect.size() * 0.5);
            if merge_ok && centre.contains(pos) {
                // ONTO feedback: the folder tree's dashed frame.
                let r = hrect.shrink(0.5);
                let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ];
                for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                    ui.painter().add(shape);
                }
                target = Some(Drop::Merge(hid));
            }
        }
        if target.is_none() {
            target = drag_seam_target(&w.card_rects, &w.block_rects, pos, None)
                .map(|(folder, before)| Drop::Seam(folder, before));
        }
        // Seam feedback, in the folder drag's language: a 2pt
        // accent line in the gap at the seat (the shared
        // drag::paint_drag_seam).
        if let Some(Drop::Seam(folder, before)) = &target {
            paint_drag_seam(
                ui.painter(),
                &w.card_rects,
                &w.empty_rects,
                clip,
                folder,
                before,
            );
        }
        // The ghost, painted last so it floats over the wall —
        // the folder ghost's language: transparent, accent
        // outline and text only, wearing the pressed card's
        // size and grip, clamped into the wall. A multi-card
        // drag says how many cards are travelling.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if ui.input(|i| i.pointer.any_released()) {
            match target {
                Some(Drop::Merge(tid)) => {
                    let src = press.ids[0].clone();
                    // No confirmation (user ruling
                    // 2026-12-05 17:55; 甲案 wording
                    // 2026-12-05 19:09): the drop runs on
                    // release, branched by the eligibility
                    // probe — an eligible pair runs the
                    // simple-bind combo at once; every other
                    // pair runs the plain merge, and the
                    // status line then says plainly that no
                    // simple bind happened and which
                    // condition failed. A failed probe lands
                    // on the plain merge too, with the check
                    // failure noted. The probe is read-only;
                    // the combo re-checks inside its own
                    // transaction.
                    let probe = self.call_work(
                        "POST",
                        &format!("/v1/units/{tid}/simple-bind-check"),
                        Some(json!({ "source_id": src })),
                    );
                    match probe {
                        Ok(value) if merge_drop_uses_simple_bind(Some(&value)) => {
                            self.card_drag_simple_bind(&src, &tid, w);
                        }
                        Ok(value) => {
                            if self.card_drag_merge(&src, &tid, w) {
                                self.msg = merge_drop_merge_notice(Some(&value));
                            }
                        }
                        Err(_) => {
                            if self.card_drag_merge(&src, &tid, w) {
                                self.msg = merge_drop_merge_notice(None);
                            }
                        }
                    }
                }
                Some(Drop::Seam(folder, before)) => {
                    self.card_drag_move(press.ids.clone(), folder, before);
                }
                None => {}
            }
        }
    }

}

/// Whether a merge drop runs the 「简单绑定」 combo
/// (user ruling 2026-12-05 17:55): the eligibility
/// probe's response names an info block exactly when
/// the pair fits the combo's three conditions. A
/// failed probe (None) or one naming no pair branches
/// to the plain merge.
pub(crate) fn merge_drop_uses_simple_bind(probe: Option<&Value>) -> bool {
    probe
        .and_then(|v| v.get("info"))
        .is_some_and(|i| !i.is_null())
}

/// The status line after a merge drop fell back to the
/// plain merge （甲案， user ruling 2026-12-05 19:09):
/// the merge DID happen — what did not happen is the
/// simple bind, and the line says so, with the specific
/// condition that failed. The probe response carries
/// the core's reason; a response without one (an older
/// route) falls back to the full rule, and a failed
/// probe (None) names the check failure instead.
fn merge_drop_merge_notice(probe: Option<&Value>) -> String {
    if let Some(reason) = probe
        .and_then(|v| v.get("reason"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return craft_i18n::fmt(
            tr("已按普通合并处理，未简单绑定：{reason}"),
            &[("reason", tr(reason))],
        );
    }
    if probe.is_none() {
        return tr("简单绑定资格检查失败，已按普通合并处理，未简单绑定").to_string();
    }
    tr("已按普通合并处理，未简单绑定：简单绑定条件不满足（源模块需有唯一正式版本，目标模块需只有一个正式版本号，目标版本集不能已有源语言成员）")
        .to_string()
}

#[cfg(test)]
mod merge_drop_branch_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn eligible_probe_runs_the_simple_bind_combo() {
        let resp = json!({
            "eligible": true,
            "info": { "number": "1.0.0" }
        });
        assert!(merge_drop_uses_simple_bind(Some(&resp)));
    }

    #[test]
    fn ineligible_probe_falls_back_to_the_plain_merge_with_the_reason() {
        let resp = json!({
            "eligible": false,
            "info": null,
            "reason": "源模块正式版本不唯一"
        });
        assert!(!merge_drop_uses_simple_bind(Some(&resp)));
        let notice = merge_drop_merge_notice(Some(&resp));
        assert!(notice.contains("已按普通合并处理"));
        assert!(notice.contains("未简单绑定"));
        assert!(notice.contains("源模块正式版本不唯一"));
    }

    #[test]
    fn failed_probe_falls_back_to_the_plain_merge_with_the_failure_noted() {
        assert!(!merge_drop_uses_simple_bind(None));
        let notice = merge_drop_merge_notice(None);
        assert!(notice.contains("资格检查失败"));
        assert!(notice.contains("已按普通合并处理"));
    }
}
