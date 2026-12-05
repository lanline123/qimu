use super::*;

// 流式网格：普通/虚拟化网格、文件夹头与就地编辑字段。

impl App {
    /// The folder-flow card grid on the plain (below-threshold)
    /// path: rows of `per_row` cards chunked by hand and built
    /// with plain `ui.horizontal` — the exact row geometry
    /// `flow_grid_virtual` spacers for, so the wall looks the
    /// same on both sides of FLOW_VIRTUALIZE_MIN. Do NOT
    /// "simplify" this back to `ui.horizontal_wrapped`: a wall
    /// card is an `egui::Frame`, and a Frame allocates in its
    /// parent by exact rect (`Frame::end` →
    /// `Ui::allocate_rect`), which never passes through the
    /// placer's wrap check (`Layout::next_frame`) — in a
    /// wrapping layout the cards march right in a single row
    /// past the clip edge and the overflow is unreachable (the
    /// 2026-11-25 33-card folder: one visible row of ~6,
    /// deleting the front cards surfaced the next ones).
    /// Size-first widgets (buttons, labels) wrap fine; Frame
    /// cards never do, so every card grid in this client chunks
    /// its rows itself (see also `showroom_cards` and
    /// `index_overview`).
    pub(crate) fn flow_grid_plain(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        items: &[Value],
        card_w: f32,
        card_h: f32,
        per_row: usize,
        folder: Option<&str>,
        my_name: &str,
    ) {
        for row in items.chunks(per_row.max(1)) {
            ui.horizontal(|ui| {
                for item in row {
                    self.flow_unit_card(ui, w, item, card_w, card_h, folder, my_name);
                }
            });
        }
    }

    /// The folder-flow card grid on the virtualized path: the
    /// same rows `flow_grid_plain` forms — fluid columns
    /// of `card_w` with 12pt gaps, a row's height the tallest
    /// card in it, cards centred within their row (`ui.horizontal`
    /// is the row's own layout) — but a
    /// row whose rect misses `band` is one equal-height spacer
    /// allocation instead of built cards. A spacer row advances
    /// the cursor by its height plus the layout's trailing item
    /// spacing, exactly the advance of the real row widget, so
    /// rows below it land at the same positions either way. Row
    /// heights come from the measured per-variant card heights
    /// (FlowMetrics); a row holding an unmeasured variant builds
    /// for real, as does every row of the scroll-anchor target
    /// block (`force_real`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flow_grid_virtual(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        items: &[Value],
        card_w: f32,
        card_h: f32,
        cover_h: f32,
        per_row: usize,
        folder: Option<&str>,
        my_name: &str,
        band: egui::Rect,
        force_real: bool,
    ) {
        let insert = matches!(self.pick, Some(PickState::Insert { .. }));
        let order_codes = self.lang_priority_codes();
        for row in items.chunks(per_row) {
            let row_h: Option<f32> = if force_real {
                None
            } else {
                let mut acc = 0.0f32;
                let mut measured = true;
                for item in row {
                    match w
                        .flow_metrics
                        .card_h(insert, flow_item_has_version(item, &order_codes), cover_h)
                    {
                        Some(h) => acc = acc.max(h),
                        None => {
                            measured = false;
                            break;
                        }
                    }
                }
                if measured {
                    Some(acc)
                } else {
                    None
                }
            };
            let top = ui.cursor().min.y;
            let spacer = match row_h {
                Some(h)
                    if !band.intersects(egui::Rect::from_min_size(
                        egui::pos2(band.min.x, top),
                        egui::vec2(band.width(), h),
                    )) =>
                {
                    Some(h)
                }
                _ => None,
            };
            if let Some(h) = spacer {
                // The paste scroll target can sit in a spacer
                // row: the row's rect is exact even though its
                // cards are not built, so scroll to the row
                // and retire the target — the next frame
                // builds the row for real inside the band.
                if let Some(target) = w.scroll_to_unit.clone() {
                    let hit = row.iter().any(|it| {
                        s(&it.get("unit").cloned().unwrap_or(json!({})), "id")
                            == target
                    });
                    if hit {
                        w.scroll_to_unit = None;
                        ui.scroll_to_rect(
                            egui::Rect::from_min_size(
                                egui::pos2(band.min.x, top),
                                egui::vec2(band.width(), h),
                            ),
                            Some(egui::Align::TOP),
                        );
                    }
                }
                ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), h),
                    egui::Sense::hover(),
                );
            } else {
                ui.horizontal(|ui| {
                    for item in row {
                        self.flow_unit_card(ui, w, item, card_w, card_h, folder, my_name);
                    }
                });
            }
        }
    }

    /// The header display name of a folder: its ancestor
    /// chain joined with "/" (a top-level folder shows its
    /// bare name) — the hierarchy reads in the header text
    /// itself now that the shared header drawing is flat
    /// at every depth (user ruling 2026-12-05).
    fn folder_chain_name(&self, f: &Value) -> String {
        let mut names = vec![self.obj_name(f, "name", None)];
        let mut parent = s(f, "parent_id");
        for _ in 0..self.folders.len() {
            if parent.is_empty() {
                break;
            }
            let Some(next) = self.folders.iter().find(|x| s(x, "id") == parent) else {
                break;
            };
            names.push(self.obj_name(next, "name", None));
            parent = s(next, "parent_id");
        }
        names.reverse();
        names.join("/")
    }

    /// One folder block header in the content wall's folder flow:
    /// the folder's ancestor-chain name on the left (strong;
    /// the hierarchy reads in the name itself — the shared
    /// header drawing is flat at every depth) with the
    /// folder's note in small type beside it, and a solid
    /// rule underneath. The texts are
    /// display-only: the in-place editor a header double-click
    /// used to open was retired by the dual-state tree ruling
    /// (user ruling 2026-12-04 — a double-click names the
    /// filter anchor now, and renaming lives on the tree
    /// rows' right-click menu); the FlowEdit state, field and
    /// commit path stay in place below, unreached. `scroll_here`
    /// positions this block at the top of the wall (sidebar
    /// selection).
    pub(crate) fn flow_folder_header(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        f: &Value,
        depth: usize,
        scroll_here: bool,
    ) {
        let fid = s(f, "id");
        let name = self.obj_name(f, "name", None);
        let note = s(f, "note");
        let name_size = match depth {
            0 => 15.0,
            1 => 13.5,
            _ => 12.5,
        };
        let editing_name = matches!(
            &w.flow_edit,
            Some(e) if e.folder_id == fid && e.field == FlowField::Name
        );
        let editing_note = matches!(
            &w.flow_edit,
            Some(e) if e.folder_id == fid && e.field == FlowField::Note
        );
        if !editing_name && !editing_note {
            // The display path draws through the shared
            // group header (user ruling 2026-12-05: every
            // wall's group headers take this one's form),
            // headed by the folder's ancestor chain (see
            // folder_chain_name). The in-place editor path
            // below is unreached (see the doc comment
            // above) and keeps its own drawing — and the
            // bare name, which is what an editor would edit.
            let chain = self.folder_chain_name(f);
            let rect = group_header(ui, &chain, Some(&note), depth, |_| {});
            if scroll_here {
                ui.scroll_to_rect(rect, Some(egui::Align::TOP));
            }
            return;
        }
        let row = ui.horizontal(|ui| {
            if depth > 0 {
                ui.add_space(depth as f32 * 16.0);
            }
            if editing_name {
                self.flow_edit_field(ui, w, name_size);
            } else {
                // Display only (dual-state tree, user ruling
                // 2026-12-04): a header double-click no longer
                // opens the in-place name editor.
                let _ = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&name)
                            .strong()
                            .size(name_size)
                            .color(palette_color(TEXT_MAIN)),
                    )
                    .sense(egui::Sense::click()),
                );
            }
            ui.add_space(4.0);
            if editing_note {
                self.flow_edit_field(ui, w, 12.0);
            } else if note.is_empty() {
                // An empty note shows a faint hint inside the
                // control (a control placeholder, not a wall
                // empty-state text — the distinction the
                // 2026-11-24 empty-text ruling keeps). It is
                // display-only now, like the name (see above).
                let _ = ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr("添加备注"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK).gamma_multiply(0.55)),
                    )
                    .sense(egui::Sense::click()),
                );
            } else {
                let _ = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&note)
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    )
                    .sense(egui::Sense::click()),
                );
            }
        });
        if scroll_here {
            ui.scroll_to_rect(row.response.rect, Some(egui::Align::TOP));
        }
        ui.add_space(6.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, palette_color(SEPARATOR));
    }

    /// The in-place text field of a folder-flow header edit.
    /// Losing focus commits (Enter surrenders focus, so it
    /// commits too — the unit-detail header editor's contract);
    /// Esc cancels. Sizing follows the display state, like
    /// idx_edit_field's (2026-11-30 fix): the caller passes
    /// the display font size (folder name by depth / note 12),
    /// the width is measured from the current text, and the
    /// height is the 28px row height — the old caller-fixed
    /// 240/300×26 box in the default Body font shrank depth-0
    /// names from 15px to 13.5 and clipped long names.
    /// The index backbar's in-place editor (name / note),
    /// mirroring flow_edit_field's contract exactly: LEFT_CENTER
    /// galley alignment, focus requested once, Esc cancels,
    /// focus loss (incl. Enter) commits. Returns (commit,
    /// cancel); the caller commits after the frame closes so
    /// the state borrow is free. Sizing follows the display
    /// state (2026-11-30 fix): per-kind font (name 17 / note
    /// 12.5 — TextEdit has no weight channel, so the name's
    /// strong face is a declared approximation while editing),
    /// content-measured width, and the bar's 28px row height;
    /// the old fixed 240×26 Body-font box shrank the text it
    /// was editing and clipped anything wider than 240.
    pub(crate) fn idx_edit_field(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
    ) -> (bool, bool) {
        let mut commit = false;
        let mut cancel = false;
        if let Some((kind, text)) = &mut st.idx_edit {
            let font = egui::FontId::new(
                match *kind {
                    IdxEditKind::Name => 13.5,
                    IdxEditKind::Note => 12.5,
                },
                egui::FontFamily::Proportional,
            );
            // Content-measured width (chip()'s layout_no_wrap
            // measure) + the TextEdit's chrome and cursor
            // allowance, clamped to [160, available minus the
            // right tab cluster's reserve], re-measured every
            // frame so the field grows with the text but never
            // eats the tabs / repick button.
            let measured = ui
                .painter()
                .layout_no_wrap(text.clone(), font.clone(), palette_color(TEXT_MAIN))
                .size()
                .x;
            let cap = (ui.available_width() - IDX_BAR_CLUSTER_RESERVE).max(160.0);
            let width = (measured + 28.0).clamp(160.0, cap);
            let resp = ui.add_sized(
                [width, 28.0],
                egui::TextEdit::singleline(text)
                    .font(font)
                    .align(egui::Align2::LEFT_CENTER),
            );
            if st.idx_edit_focus {
                resp.request_focus();
                st.idx_edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            } else if resp.lost_focus() {
                commit = true;
            }
        }
        (commit, cancel)
    }

    /// Commit a backbar edit: the name goes through the rename
    /// endpoint, the note through the note endpoint (core store
    /// on the local dispatch and the server alike — the
    /// endpoints were added with this feature, mirroring the
    /// folder pair). An emptied name is refused; an emptied
    /// note simply clears the note. Returns true when the edit
    /// landed and the detail should reload.
    pub(crate) fn idx_edit_commit(&mut self, st: &mut IndexDetailState) -> bool {
        let Some((kind, text)) = st.idx_edit.take() else {
            return false;
        };
        let id = st.index_id.clone();
        match kind {
            IdxEditKind::Name => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.msg = "索引名不能为空".into();
                    return false;
                }
                match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{id}/rename"),
                    Some(json!({ "name": name, "lang": st.view_lang })),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        true
                    }
                    Err(e) => {
                        self.msg = format!("重命名失败：{e}");
                        false
                    }
                }
            }
            IdxEditKind::Note => {
                let note = text.trim().to_string();
                match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{id}/note"),
                    Some(json!({ "note": note })),
                ) {
                    Ok(_) => {
                        self.msg = "已保存备注".into();
                        true
                    }
                    Err(e) => {
                        self.msg = format!("备注保存失败：{e}");
                        false
                    }
                }
            }
        }
    }

    pub(crate) fn flow_edit_field(&mut self, ui: &mut egui::Ui, w: &mut WallState, font_size: f32) {
        let mut commit = false;
        let mut cancel = false;
        if let Some(edit) = &mut w.flow_edit {
            // LEFT_CENTER align (the folder_edit_row fix's rule:
            // the builder align outranks every other placement
            // input) — without it the single-line galley anchors
            // to the top of the box and the text rides high.
            let font = egui::FontId::new(font_size, egui::FontFamily::Proportional);
            let measured = ui
                .painter()
                .layout_no_wrap(edit.text.clone(), font.clone(), palette_color(TEXT_MAIN))
                .size()
                .x;
            let width = (measured + 28.0).clamp(160.0, ui.available_width().max(160.0));
            let resp = ui.add_sized(
                [width, 28.0],
                egui::TextEdit::singleline(&mut edit.text)
                    .font(font)
                    .align(egui::Align2::LEFT_CENTER),
            );
            if w.flow_edit_focus {
                resp.request_focus();
                w.flow_edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            } else if resp.lost_focus() {
                commit = true;
            }
        }
        if commit {
            self.flow_edit_commit(w);
        }
        if cancel {
            w.flow_edit = None;
        }
    }

    /// Commit a folder-flow header edit: the name goes through
    /// the rename endpoint, the note through the note endpoint —
    /// both served by the core store on the local dispatch and
    /// the server alike. An emptied name is refused (folder names
    /// are never blank); an emptied note simply clears the note.
    pub(crate) fn flow_edit_commit(&mut self, w: &mut WallState) {
        if !self.need_identity_local("编辑文件夹") {
            return;
        }
        let Some(edit) = w.flow_edit.take() else {
            return;
        };
        // Undo (Ctrl+Z): the pre-image is the folder's current
        // name / note in the loaded folder list.
        let old_folder = self
            .folders
            .iter()
            .find(|f| s(f, "id") == edit.folder_id)
            .cloned()
            .unwrap_or(json!({}));
        match edit.field {
            FlowField::Name => {
                let name = edit.text.trim().to_string();
                if name.is_empty() {
                    self.msg = "文件夹名不能为空".into();
                    return;
                }
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{}/rename", edit.folder_id),
                    Some(json!({ "name": name, "lang": self.lang_priority_codes().first().cloned() })),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        let old = s(&old_folder, "name");
                        if !old.is_empty() {
                            self.push_undo(
                                format!("重命名文件夹「{old}」"),
                                UndoAction::FolderRenamed {
                                    id: edit.folder_id.clone(),
                                    old_name: old,
                                },
                            );
                        }
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("重命名失败：{e}"),
                }
            }
            FlowField::Note => {
                let note = edit.text.trim().to_string();
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{}/note", edit.folder_id),
                    Some(json!({ "note": note })),
                ) {
                    Ok(_) => {
                        self.msg = "已保存备注".into();
                        self.push_undo(
                            "修改文件夹备注".to_string(),
                            UndoAction::FolderNote {
                                id: edit.folder_id.clone(),
                                old_note: s(&old_folder, "note"),
                            },
                        );
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("备注保存失败：{e}"),
                }
            }
        }
    }

}
