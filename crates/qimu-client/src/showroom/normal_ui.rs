//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// The 普通视图 page (#216; prototype deckNormalHtml):
    /// a left rail of page thumbnails (150 wide by default,
    /// its splitter drags between 110 and the stage's
    /// reserve), one large page, and below it that page's
    /// script in the standard notes box. The rail tiles are
    /// the wall's own tile renderer, so the page draws
    /// exactly like the rest of the deck chain — one
    /// deliberate exception: the stage image is the
    /// full-resolution stage render (stage_ui, the #406
    /// rule), not the rail's thumbnail cache (user report
    /// 2026-11-30: the large image was the thumbnail,
    /// upscaled).
    ///
    /// Editable (user real-device reports 2026-11-30, the
    /// page used to be read-only): the rail tiles carry the
    /// #211 wall's long-press drag, reordering this frame's
    /// working order (folded into the deck on close); the
    /// notes box is the #406 form — no title, double-click
    /// to edit, focus loss saves in place — and its top edge
    /// is a drag divider setting its height. The page has
    /// no header: the title row that headed it (the last
    /// remnant of the header whose page count and in-page
    /// view segctl were removed 2026-11-30 as duplicates
    /// of the bottom bar's five views) is itself removed
    /// (user ruling 2026-12-07) — the content starts at
    /// the top.
    pub(crate) fn showroom_normal(&mut self, ui: &mut egui::Ui, st: &mut SrNormalState) {
        if st.pages.is_empty() {
            ui.label(
                egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        st.selected_page = st.selected_page.min(st.pages.len() - 1);
        // Paging keys are inert while a widget wants the
        // keyboard (the notes editor below — the single-page
        // preview's gate), so typing arrows never flips the
        // page under an edit. A flip that does happen first
        // commits an open note editor, the same commit its
        // focus loss performs.
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|input| input.key_pressed(egui::Key::ArrowLeft)) {
                if st.note_edit.is_some() {
                    self.commit_normal_note(st);
                }
                st.selected_page = st.selected_page.saturating_sub(1);
            }
            if ui.input(|input| input.key_pressed(egui::Key::ArrowRight)) {
                if st.note_edit.is_some() {
                    self.commit_normal_note(st);
                }
                st.selected_page = (st.selected_page + 1).min(st.pages.len() - 1);
            }
        }
        // No title row on this page (user ruling
        // 2026-12-07): the std_title row that headed the
        // content frame for every host form of this view
        // (deck / index / sequence) is removed — the body
        // starts at the shared body top margin directly,
        // no band left behind, and the double-click rename
        // that rode the row goes with it (renaming lives
        // on the host faces' own title rows and menus).
        // The body's trailing item_spacing stays zeroed,
        // the discipline the removed B segment composed
        // under.
        ui.spacing_mut().item_spacing.y = 0.0;
        let sel = st.selected_page;
        let body_h = ui.available_height();
        let total_w = ui.available_width();
        let max_rail = (total_w - 360.0).max(140.0);
        let mut goto: Option<usize> = None;
        let mut dbl: Option<usize> = None;
        ui.horizontal_top(|ui| {
            // Rail: the deck's page tiles in a column. The
            // tiles carry the #211 wall's drag (the block
            // after the tiles): a long press arms a page drag
            // through the shared gate, the drop reorders this
            // frame's working order, and closing the page
            // folds it into the deck frame's working order —
            // the wall's semantics in one column (user
            // report 2026-11-30: the rail could not be
            // edited at all).
            let rail_w = st.rail_w.clamp(110.0, max_rail);
            ui.allocate_ui_with_layout(
                egui::vec2(rail_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("showroom-normal-rail")
                        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let tile_w = rail_w - 14.0;
                            // An unlanded canonical demo's
                            // rail tiles paint through the
                            // presentation channel at the
                            // view's language (the deck
                            // host's switch target, else the
                            // preference); the flattened page
                            // is the tile's own position —
                            // the rail order is the pinned
                            // sequence, or the working order
                            // whose tiles keep their
                            // identity's first occurrence.
                            let pres_item = (matches!(st.src, NormalSrc::Deck)
                                && showroom_is_canon(&st.item)
                                && !self.showroom_is_local(&s(&st.item, "id")))
                            .then(|| s(&st.item, "id"));
                            let pres_lang = st
                                .view_lang
                                .clone()
                                .unwrap_or_else(|| self.pref_lang());
                            let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                            for (index, page) in st.pages.iter().enumerate() {
                                // Caption a notch larger and set
                                // further under the thumbnail
                                // (user ruling 2026-12-12): the
                                // rail's item spacing is zeroed,
                                // so the caption used to sit
                                // flush against the tile at
                                // 11px; it now reads 12.5px with
                                // a 4px gap above it.
                                let presentation = pres_item.as_deref().map(|id| {
                                    let flat = st
                                        .pages
                                        .iter()
                                        .position(|p| {
                                            p.version_id == page.version_id
                                                && p.slot == page.slot
                                        })
                                        .unwrap_or(index);
                                    (id, flat, pres_lang.as_str())
                                });
                                let response = self.page_tile_captioned(
                                    ui,
                                    page,
                                    tile_w,
                                    index == sel,
                                    false,
                                    index + 1,
                                    12.5,
                                    4.0,
                                    presentation,
                                );
                                rects.push((index, response.rect));
                                if response.clicked() && st.page_drag.is_none() {
                                    goto = Some(index);
                                    if response.double_clicked() {
                                        dbl = Some(index);
                                    }
                                }
                                ui.add_space(8.0);
                            }
                            // The wall's press/drag resolution
                            // against the collected tile rects,
                            // from raw pointer input (the
                            // sidebar folder drag's pattern):
                            // while a drag is armed, tile clicks
                            // are suppressed — the release
                            // belongs to the drop. A
                            // language-switched view's order is
                            // locked (langviews line): the whole
                            // resolution stands down, the press
                            // never arms.
                            let pointer = ui.input(|i| i.pointer.interact_pos());
                            let primary_down = ui.input(|i| i.pointer.primary_down());
                            let primary_released =
                                ui.input(|i| i.pointer.primary_released());
                            let now = ui.input(|i| i.time);
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                            if let Some(pos) = pointer.filter(|_| !st.order_locked) {
                                if primary_down && st.page_drag.is_none() {
                                    if st.page_press.is_none()
                                        && ui.input(|i| i.pointer.primary_pressed())
                                    {
                                        if let Some(origin) =
                                            ui.input(|i| i.pointer.press_origin())
                                        {
                                            if let Some((idx, rect)) = rects
                                                .iter()
                                                .find(|(_, r)| r.contains(origin))
                                            {
                                                st.page_press = Some(PagePress {
                                                    slot: *idx,
                                                    title: self
                                                        .canon_item_presentation(&st.item)
                                                        .map(|pres| {
                                                            canon_presentation_rows(&pres).1
                                                        })
                                                        .and_then(|titles| {
                                                            titles.get(*idx).cloned()
                                                        })
                                                        .unwrap_or_default(),
                                                    gate: LongPressGate::start(now, origin),
                                                    grab: origin - rect.min,
                                                    size: rect.size(),
                                                });
                                            }
                                        }
                                    }
                                    let mut cancel = false;
                                    let mut arm = None;
                                    if let Some(press) = &mut st.page_press {
                                        match press.gate.update(ui.ctx()) {
                                            LongPressStep::Keep => {}
                                            LongPressStep::Cancel => cancel = true,
                                            LongPressStep::Arm => arm = Some(press.slot),
                                        }
                                    }
                                    if cancel {
                                        st.page_press = None;
                                    }
                                    if let Some(slot) = arm {
                                        // An open note editor
                                        // commits before the
                                        // order moves under it
                                        // (its page index is
                                        // positional).
                                        if st.note_edit.is_some() {
                                            self.commit_normal_note(st);
                                        }
                                        st.page_drag = Some(slot);
                                    }
                                }
                                if let Some(from) = st.page_drag {
                                    let target = deck_drag_target(&rects, pos);
                                    let painter = ui.painter();
                                    // Insertion seam across the
                                    // rail at the target tile's
                                    // top (or the last tile's
                                    // bottom) — the wall's seam,
                                    // horizontal for the column.
                                    if let Some((_, r)) = rects.get(target) {
                                        painter.hline(
                                            r.x_range(),
                                            r.top() - 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    } else if let Some((_, r)) = rects.last() {
                                        painter.hline(
                                            r.x_range(),
                                            r.bottom() + 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    }
                                    // The dragged tile floats
                                    // with the pointer (the
                                    // wall's ghost).
                                    if let Some(page) = st.pages.get(from) {
                                        let ghost = egui::Rect::from_min_size(
                                            pos - egui::vec2(tile_w / 2.0, 10.0),
                                            egui::vec2(tile_w, tile_w * 9.0 / 16.0),
                                        );
                                        if let Some(tex) =
                                            self.thumb_lang(
                                                &page.version_id,
                                                page.slot,
                                                (!page.lang.is_empty())
                                                    .then_some(page.lang.as_str()),
                                            )
                                        {
                                            painter.image(
                                                tex.id(),
                                                ghost,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                egui::Color32::from_rgba_unmultiplied(
                                                    255, 255, 255, 205,
                                                ),
                                            );
                                        } else {
                                            painter.rect_filled(
                                                ghost,
                                                0.0,
                                                palette_color(HOVER_BG),
                                            );
                                        }
                                        painter.rect_stroke(
                                            ghost,
                                            0.0,
                                            egui::Stroke::new(1.5, ACCENT),
                                            egui::StrokeKind::Middle,
                                        );
                                    }
                                }
                                if primary_released {
                                    if let Some(from) = st.page_drag.take() {
                                        let target = deck_drag_target(&rects, pos);
                                        self.normal_view_move(st, from, target);
                                    }
                                    st.page_press = None;
                                }
                            } else if !primary_down {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                        });
                },
            );
            // Splitter: drag to resize the rail (the
            // prototype's dn-split; the width folds back to
            // the deck on close).
            let (split_rect, split_resp) = ui.allocate_exact_size(
                egui::vec2(7.0, body_h),
                egui::Sense::click_and_drag(),
            );
            ui.painter().vline(
                split_rect.center().x,
                split_rect.y_range(),
                egui::Stroke::new(1.0, palette_color(SEPARATOR)),
            );
            if split_resp.dragged() {
                st.rail_w = (st.rail_w + split_resp.drag_delta().x).clamp(110.0, max_rail);
            }
            if split_resp.hovered() || split_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Stage: the current page large; below it a drag
            // divider and the page's notes box (the page-count
            // label that used to sit under the image is
            // removed — user ruling 2026-11-30).
            ui.vertical(|ui| {
                let (vid, slot, note, lang) = {
                    let page = &st.pages[sel];
                    (
                        page.version_id.clone(),
                        page.slot,
                        page.note.clone(),
                        page.lang.clone(),
                    )
                };
                let stage_w = ui.available_width();
                let notes_max = (body_h - 200.0).max(72.0);
                // The floor is 0, not 72 (user ruling
                // 2026-11-30, pull the line down to hide): a
                // stored 0 is the hidden state and must stay
                // hidden, not resurrect at 72.
                let notes_h = st.notes_h.clamp(0.0, notes_max);
                let img_h = (body_h - notes_h - 7.0).max(120.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(stage_w, img_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("showroom-normal-stage")
                            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                // The stage is a large view: the
                                // full-resolution stage render
                                // (stage_ui), not the thumbnail
                                // cache. The size is the shared
                                // height-driven fit (stage_fit):
                                // the page fills the stage
                                // height; only a stage too
                                // narrow for that falls back to
                                // width-driven, and the leftover
                                // height is split evenly above
                                // and below the page.
                                let size = stage_fit(stage_w, img_h, STAGE_ASPECT);
                                if size.y < img_h {
                                    ui.add_space((img_h - size.y) / 2.0);
                                }
                                self.stage_ui_lang(
                                    ui,
                                    &vid,
                                    slot,
                                    size,
                                    (!lang.is_empty()).then_some(lang.as_str()),
                                );
                            });
                    },
                );
                // Notes divider: drag to resize the notes box
                // — the rail splitter's gesture turned
                // horizontal; the height is remembered on the
                // deck frame like the rail width.
                let (nrect, nresp) = ui.allocate_exact_size(
                    egui::vec2(stage_w, 7.0),
                    egui::Sense::click_and_drag(),
                );
                ui.painter().hline(
                    nrect.x_range(),
                    nrect.center().y,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                if nresp.dragged() {
                    let was_hidden = st.notes_h == 0.0;
                    st.notes_h =
                        (st.notes_h - nresp.drag_delta().y).clamp(0.0, notes_max);
                    if !was_hidden && st.notes_h == 0.0 && st.note_edit.is_some() {
                        // The drag just hid the box under its
                        // open editor: resolve the edit first,
                        // by the focus-loss discipline — commit
                        // in place; on failure the buffer stays
                        // in state and reopens with the box.
                        // Uncommitted text is never swallowed.
                        self.commit_normal_note(st);
                    }
                }
                if nresp.drag_stopped() && st.notes_h > 0.0 && st.notes_h < 36.0 {
                    // Snap shut (same ruling): a pull that ends
                    // under 36 folds the box away instead of
                    // stranding a sliver of it. From 0 the drag
                    // above accumulates from the stored value,
                    // so pulling the strip up reopens the box
                    // live — never a dead gesture.
                    if st.note_edit.is_some() {
                        self.commit_normal_note(st);
                    }
                    st.notes_h = 0.0;
                }
                if nresp.hovered() || nresp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                // The notes box: the site-standard note box
                // (the #406 form — HOVER_BG fill, radius 6,
                // 14/12 margins, NO title; radius pulled back
                // from 12 into the site scale 0/2/4/6, user
                // ruling 2026-11-30; form ruling same day for
                // this page): the note as weak
                // text, a double-click anywhere in the box
                // opens the editor, focus loss commits in
                // place through the full scripts array (never
                // a version bump), Esc cancels. A page whose
                // version the save base does not cover stays
                // read-only, and the hover says why.
                // A canonical row's save base is its page
                // entity ref, not a scripts array (line VY):
                // either base makes the box editable.
                let editable =
                    st.canon_notes.contains_key(&(vid.clone(), slot));
                let editing = st.note_edit.is_some() && st.note_edit_page == sel;
                let mut commit = false;
                let mut cancel = false;
                let mut open_editor = false;
                // Hidden (notes_h == 0): the box is not drawn
                // at all — only the divider strip above stays,
                // as the handle that pulls it back open.
                if notes_h > 0.0 {
                    ui.allocate_ui_with_layout(
                        egui::vec2(stage_w, notes_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            let frame = egui::Frame::NONE
                                .fill(palette_color(HOVER_BG))
                                .corner_radius(6)
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 14,
                                    top: 12,
                                    bottom: 12,
                                })
                                .show(ui, |ui| {
                                    ui.set_min_width((stage_w - 28.0).max(120.0));
                                    ui.set_min_height((notes_h - 24.0).max(0.0));
                                    if editing {
                                        let resp = ui.add(
                                            egui::TextEdit::multiline(
                                                st.note_edit
                                                    .as_mut()
                                                    .expect("note editor open"),
                                            )
                                            .desired_width((stage_w - 28.0).max(120.0))
                                            .desired_rows(
                                                (((notes_h - 32.0) / 18.0).floor() as usize)
                                                    .clamp(2, 12),
                                            ),
                                        );
                                        if st.note_edit_focus {
                                            resp.request_focus();
                                            st.note_edit_focus = false;
                                        }
                                        // Esc cancels the edit (the
                                        // site-wide edit-surface
                                        // rule, #406 / #212): the
                                        // buffer drops, the focus
                                        // surrender below must not
                                        // turn into a save.
                                        if resp.has_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                        {
                                            cancel = true;
                                            resp.surrender_focus();
                                        }
                                        if resp.lost_focus() && !cancel {
                                            commit = true;
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(if note.is_empty() {
                                                    "这一页暂无备注。"
                                                } else {
                                                    &note
                                                })
                                                .size(13.5)
                                                .color(palette_color(TEXT_WEAK)),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                            if !editing {
                                // Whole-box hit layer (the #406
                                // discipline): padding and blank
                                // space are live too, not just the
                                // text's layout rect.
                                let box_resp = ui.interact(
                                    frame.response.rect,
                                    ui.scope_id().with(("note_box_216", &vid, slot)),
                                    if editable {
                                        egui::Sense::click()
                                    } else {
                                        egui::Sense::hover()
                                    },
                                );
                                if editable {
                                    if box_resp.double_clicked() {
                                        open_editor = true;
                                    }
                                    let _ = box_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("双击编辑备注");
                                } else {
                                    let _ = box_resp
                                        .on_hover_text("此版本讲稿数据不完整，备注只读。");
                                }
                            }
                        },
                    );
                }
                if cancel {
                    st.note_edit = None;
                } else if commit {
                    self.commit_normal_note(st);
                } else if open_editor {
                    st.note_edit = Some(note.clone());
                    st.note_edit_page = sel;
                    st.note_edit_focus = true;
                }
            });
        });
        if let Some(index) = goto {
            if st.note_edit.is_some() && st.note_edit_page != index {
                self.commit_normal_note(st);
            }
            st.selected_page = index;
        }
        if let Some(index) = dbl {
            self.open_normal_light(st, index);
        }
    }
}
