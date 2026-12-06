use super::*;

// #101 正文：缩略图墙、绑定条与嵌入块。

impl App {
    pub(crate) fn unit_101_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // Canonical face (phase-4 line D): a frame holding a
        // canonical snapshot renders it and never reaches the
        // old-model body below.
        if st.canonical.is_some() {
            let mut acts: Vec<CanonicalAct> = Vec::new();
            let mut ref_acts: Vec<CanonicalRefAct> = Vec::new();
            self.unit_canonical_body(ui, st, &mut acts, &mut ref_acts);
            let unit_id = st.unit_id.clone();
            for act in acts {
                self.run_canonical_act(&unit_id, st, act);
            }
            // Page-reference wiring actions (line W) run in
            // their own runner: they never close the face's
            // dialogs the way the act runner does.
            for act in ref_acts {
                self.run_canonical_ref_act(&unit_id, st, act);
            }
            return;
        }
        let rows = rendition_rows(&st.detail);
        let Some(first) = rows.first() else {
            return;
        };
        if st
            .selected_rendition
            .as_ref()
            .is_none_or(|id| rows.iter().all(|r| &r.rendition_id != id))
        {
            // Entry default (language priority, user ruling
            // 2026-12-02): land on the highest-priority
            // language this block has — the global list
            // walked in order — not blindly the lead row.
            // This branch only runs when no valid pick is
            // recorded, so a line the user switched to while
            // inside is never overridden; the resolution is
            // the default, the manual pick is the exception.
            // The owned set and the landing are read off the
            // VERSIONS' own languages (per-version model,
            // user ruling 2026-12-03): the hit language lands
            // on the row holding its group representative
            // (use-marked first, else latest published), or
            // any row holding that language when no row has a
            // representative for it.
            let owned: Vec<String> = rows
                .iter()
                .flat_map(|r| {
                    r.working
                        .iter()
                        .chain(r.versions.iter())
                        .map(|v| version_own_lang(v, &r.lang))
                        .collect::<Vec<_>>()
                })
                .collect();
            let resolved = resolve_priority_lang(&self.lang_priority_codes(), &owned)
                .and_then(|code| {
                    rows.iter()
                        .find(|r| row_lang_group_rep(r, &code).is_some())
                        .or_else(|| rows.iter().find(|r| row_has_lang(r, &code)))
                });
            st.selected_rendition = Some(resolved.unwrap_or(first).rendition_id.clone());
            // A re-landing supersedes any earlier switch
            // landing on this frame.
            st.wall_lang_pin = None;
        }
        let selected_id = st.selected_rendition.clone().unwrap_or_default();
        let Some(row) = rows.iter().find(|r| r.rendition_id == selected_id) else {
            return;
        };
        let shown_version = row_shown_version_pinned(
            row,
            wall_lang_pin_of(st),
            &self.lang_priority_codes(),
        );
        let Some(shown_version) = shown_version else {
            return;
        };
        // The shown version's OWN language (per-version
        // model, user ruling 2026-12-03); the row's birth
        // language stands in while the stamp is empty.
        let shown = UnitVersion {
            rendition_id: row.rendition_id.clone(),
            form: row.form.clone(),
            lang: version_own_lang(&shown_version, &row.lang),
            version: shown_version,
        };
        let mut acts: Vec<DetailAct> = Vec::new();
        // No top space of this body's own (user ruling
        // 2026-12-01): the header-to-first-section gap is the
        // std_title B segment (5 + 15) composed once at the end
        // of unit_header_ui. The former add_space(20) here
        // (.dsec margin-top 20, DIFFERENCES 差 25) stacked on
        // top of the framed box's own composite.
        self.unit_thumbs_ui(ui, st, &rows, &shown, &mut acts);
        self.unit_history_ui(ui, st, &mut acts);
        let unit_id = st.unit_id.clone();
        for act in acts {
            self.run_detail_act(&unit_id, act);
        }
    }

    fn unit_thumbs_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        rows: &[RendRow],
        shown: &UnitVersion,
        acts: &mut Vec<DetailAct>,
    ) {
        let version_id = s(&shown.version, "id");
        let page_count = i(&shown.version, "page_count").max(0) as usize;
        // Version tag for every card of the wall (user
        // ruling 2026-12-01): the shown version's number in
        // the version line's bigver chip form, worn at the
        // head of the card's tag row — now that the wall
        // follows the in-use version rather than always the
        // newest, the card itself says which version its
        // pages belong to. Accent-filled while the shown
        // version IS the in-use one (the bigver chip's own
        // accent rule); the working draft wears the working
        // card's label, unfilled.
        let shown_semver = s(&shown.version, "semver");
        let shown_tag_label = if shown_semver.is_empty() {
            tr("未定号").to_string()
        } else {
            format!("v{shown_semver}")
        };
        let order_codes = self.lang_priority_codes();
        let shown_tag_accent = rows
            .iter()
            .find(|r| r.rendition_id == shown.rendition_id)
            .and_then(|r| row_using_version(r, &order_codes))
            .is_some_and(|v| s(&v, "id") == version_id);
        ui.horizontal(|ui| {
            // Section title (16px strong, plain line box): the
            // title-to-grid distance is carried by the explicit
            // add_space(10) after this row — the settings
            // section_title construction. A RichText line_height
            // does NOT create that distance: the egui layouter
            // centers the glyphs in the taller line box, so half
            // the gain lands above the text (the failed
            // 2026-12-01 line-height attempt).
            ui.label(egui::RichText::new("页面缩略图").strong().size(16.0));
            // Language-group switch: the prototype's segctl
            // form, right-aligned on the section title row.
            // Since the language-per-version ruling
            // (2026-12-03, design decision 2) the switch
            // lists LANGUAGE GROUPS (form × version
            // language), not rendition containers — a
            // rendition can host versions of several
            // languages now. Only shown when the block has
            // several groups. Segment labels carry the
            // language name only (user ruling 2026-12-03:
            // no form prefix). Picking a group lands
            // selected_rendition on the row of the group's
            // representative version (the in-use version
            // where one is marked, else the latest
            // published, else the group's first version) AND
            // pins the wall to that version
            // (wall_lang_pin): the rendition write alone
            // changed nothing the wall shows when both
            // groups live in the same row, because the
            // shown derivation never looked at the picked
            // language (the switch read as dead, user
            // report 2026-12-03). The other internal state
            // keys (draft slots, use marks) are unchanged.
            let seg_groups: Vec<(String, String, String, String, String)> = {
                // (form, lang code) -> (label, rep rendition
                // id, rep version id, rep is the row's
                // in-use version)
                let mut acc: Vec<(String, String, String, String, String, bool)> = Vec::new();
                for r in rows {
                    let own_of = |v: &Value| -> String {
                        let own = s(v, "lang");
                        if own.is_empty() {
                            r.lang.clone()
                        } else {
                            own
                        }
                    };
                    let mut langs: Vec<String> = Vec::new();
                    if let Some(w) = &r.working {
                        let l = own_of(w);
                        if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                            langs.push(l);
                        }
                    }
                    for v in &r.versions {
                        let l = own_of(v);
                        if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                            langs.push(l);
                        }
                    }
                    let using = row_using_version(r, &order_codes);
                    for lang in langs {
                        let code = lang_code_of(&lang);
                        let in_group = |v: &Value| lang_code_of(&own_of(v)) == code;
                        let using_rep = using.as_ref().filter(|u| in_group(u));
                        let rep = using_rep
                            .map(|u| (true, s(u, "id")))
                            .or_else(|| {
                                r.versions
                                    .iter()
                                    .find(|v| s(v, "status") == "normal" && in_group(v))
                                    .map(|v| (false, s(v, "id")))
                            })
                            .or_else(|| {
                                r.versions
                                    .iter()
                                    .find(|v| in_group(v))
                                    .map(|v| (false, s(v, "id")))
                            })
                            .or_else(|| {
                                r.working
                                    .as_ref()
                                    .filter(|w| in_group(w))
                                    .map(|w| (false, s(w, "id")))
                            });
                        let Some((is_using, rep_vid)) = rep else {
                            continue;
                        };
                        match acc.iter_mut().find(|(f, c, _, _, _, _)| {
                            f == &r.form && c == &code
                        }) {
                            Some(slot) => {
                                if is_using && !slot.5 {
                                    slot.2 = lang.clone();
                                    slot.3 = r.rendition_id.clone();
                                    slot.4 = rep_vid;
                                    slot.5 = true;
                                }
                            }
                            None => acc.push((
                                r.form.clone(),
                                code,
                                lang,
                                r.rendition_id.clone(),
                                rep_vid,
                                is_using,
                            )),
                        }
                    }
                }
                acc.into_iter()
                    .map(|(form, code, label, rid, rep_vid, _)| (label, rid, form, code, rep_vid))
                    .collect()
            };
            if seg_groups.len() > 1 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let labels: Vec<String> =
                        seg_groups.iter().map(|(l, _, _, _, _)| l.clone()).collect();
                    let shown_row = rows
                        .iter()
                        .find(|r| r.rendition_id == shown.rendition_id);
                    let shown_lang = {
                        let own = s(&shown.version, "lang");
                        if own.is_empty() {
                            shown_row.map(|r| r.lang.clone()).unwrap_or_default()
                        } else {
                            own
                        }
                    };
                    let shown_form = shown_row.map(|r| r.form.clone()).unwrap_or_default();
                    let shown_code = lang_code_of(&shown_lang);
                    let active = seg_groups
                        .iter()
                        .position(|(_, _, f, c, _)| f == &shown_form && c == &shown_code)
                        .unwrap_or(0);
                    let label_refs: Vec<&str> = labels.iter().map(|l| l.as_str()).collect();
                    if let Some(next) = segmented(ui, &label_refs, active, SegStyle::Soft) {
                        // One pick, two effects: the landing
                        // below is this frame's temporary
                        // language switch, and the same pick
                        // writes the global content-language
                        // preference (line L1: a single-value
                        // write — the 2026-12-04 promotion's
                        // list reorder is retired).
                        self.set_content_language_preference(&seg_groups[next].3.clone());
                        st.selected_rendition = Some(seg_groups[next].1.clone());
                        // Pin the wall to the group's
                        // representative version, or the
                        // switch changes nothing the wall
                        // shows (see the construction note).
                        st.wall_lang_pin = Some(seg_groups[next].4.clone());
                        st.selected_version = None;
                        st.selected_working_card = false;
                        st.selected_page = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                        st.wp_press = None;
                        st.wp_drag = None;
                        // The switch kills the version and
                        // page lights with their functional
                        // fields.
                        st.visual_sel = None;
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.thumb_cell_h.clear();
                        st.hist_card_h.clear();
                    }
                });
            }
        });
        // Section gap under the title row: the standard
        // section construction — the ambient item spacing (5)
        // plus this add_space(10), the same 15 the settings
        // section_title leaves under its title. The
        // item-spacing zeroing for the first row's junction
        // below is unchanged; this space rides on top of it
        // via the cursor.
        ui.add_space(10.0);
        // Wall page drag (user ruling 2026-11-25 21:22): EVERY
        // shown version's wall is draggable — drafts and the
        // working draft reorder in place, a published version's
        // drop lands in the unnumbered working draft through
        // the governed core entry. Only id-less pages (stock
        // that never entity-ized) cannot be addressed, so the
        // drag stays off there. The per-slot rects are collected
        // during the wall's draw and resolved afterwards, the
        // N4 showroom wall's pattern.
        let draggable = page_count >= 2
            && shown
                .version
                .get("pages")
                .and_then(Value::as_array)
                .is_some_and(|pages| {
                    pages.len() == page_count
                        && pages.iter().all(|p| !s(p, "id").is_empty())
                });
        let mut thumb_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut cell_rects: Vec<(usize, egui::Rect)> = Vec::new();
        // T1 (visual pass 2026-11-26): the prototype has NO
        // hint line above the wall — the section title is
        // followed directly by the thumb grid (renderDetail
        // @2597 concatenation). The draft/working drag hint
        // that stood here is removed; the drag itself is
        // unchanged (seam + ghost still teach it in motion).
        // Width standard (user ruling 2026-11-30): this
        // wall's thumbnails follow #6 — the shared
        // showroom_columns rule at the 280 minimum — instead
        // of the prototype grid's own minmax(230px, 1fr)
        // math, so at the same window width a #101 thumb
        // cell is exactly a #6 card wide. The -4 below
        // stays: it is this cell's own frame back-out, not
        // a width rule.
        let (cols, cell_w) = showroom_columns(ui, 280.0);
        let inner_w = (cell_w - 4.0).max(120.0);
        if (inner_w - st.thumb_cell_w).abs() > 0.5 {
            st.thumb_cell_h.clear();
            st.thumb_cell_w = inner_w;
        }
        // The first row is placed with item_spacing.y = 0 (see
        // the title-row comment above); the saved value is
        // restored as soon as the first row is placed, so the
        // junctions between rows keep their normal spacing.
        let saved_spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        for row_start in (0..page_count).step_by(cols) {
            let row_end = (row_start + cols).min(page_count);
            let row_target = (row_start..row_end)
                .filter_map(|slot| st.thumb_cell_h.get(&slot))
                .fold(0.0f32, |a, &h| a.max(h));
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for slot in row_start..row_end {
                    let own_natural = st.thumb_cell_h.get(&slot).copied().unwrap_or(0.0);
                    let pad = (row_target - own_natural).max(0.0);
                    let frame_resp = egui::Frame::NONE
                        .fill(palette_color(PANEL_BG))
                        // Outer .thumb-frame turns accent when selected;
                        // thumb_response_art_framed paints no inner
                        // outline in any state (its hover stroke read
                        // as an unwanted extra border, user report
                        // 2026-11-30), so this frame's stroke is the
                        // only border the tile ever wears.
                        .stroke(egui::Stroke::new(
                            1.5,
                            if matches!(&st.visual_sel, Some(UnitVisualSel::Page(s)) if *s == slot)
                                || unit_page_is_selected(st, slot)
                            {
                                ACCENT
                            } else {
                                palette_color(LINE_34)
                            },
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(0))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(inner_w);
                                let response = self.thumb_response_art_framed(
                                    ui,
                                    &version_id,
                                    slot,
                                    inner_w,
                                    &format!("{} / {}", slot + 1, page_count),
                                    &page_title(&shown.version, slot),
                                );
                                thumb_rects.push((slot, response.rect));
                                // While a page drag is armed the
                                // release belongs to the drop, not
                                // to the click (N4's rule).
                                if response.clicked() && st.page_drag.is_none() {
                                    let mods = ui.input(|i| i.modifiers);
                                    unit_page_note_click(st, slot, mods.ctrl, mods.shift);
                                    st.selected_page = Some(slot);
                                    st.visual_sel = Some(UnitVisualSel::Page(slot));
                                    // Cross-face single
                                    // activation (user ruling
                                    // 2026-12-02): a page-face
                                    // selection that leaves no
                                    // multi-selection standing
                                    // (page_sel empty after the
                                    // click) retires the
                                    // version face's selection
                                    // and both seam pins
                                    // (seam/selection mutual
                                    // exclusion: a card click
                                    // releases the seams, the
                                    // #30 discipline).
                                    if st.page_sel.is_empty() {
                                        st.selected_version = None;
                                        st.selected_working_card = false;
                                        st.pinned_seam = None;
                                        st.seam_press = None;
                                        st.vh_pinned_seam = None;
                                        st.vh_seam_press = None;
                                    }
                                }
                                if response.double_clicked() && st.page_drag.is_none() {
                                    self.open_light(st, &shown.version, slot);
                                }
                                // Right-click language marking
                                // (user rulings 2026-12-01 and
                                // 2026-12-03): a
                                // secondary click on an
                                // unselected tile
                                // single-selects it first
                                // (Explorer discipline, same
                                // as the #30 wall); the menu
                                // marks the whole effective
                                // page selection — the full
                                // set relabels the shown
                                // VERSION, a subset
                                // migrates (run_detail_act
                                // decides by the pick's size).
                                if response.secondary_clicked()
                                    && !unit_page_is_selected(st, slot)
                                {
                                    unit_page_note_click(st, slot, false, false);
                                    st.selected_page = Some(slot);
                                    st.visual_sel =
                                        Some(UnitVisualSel::Page(slot));
                                    // Cross-face single
                                    // activation (user ruling
                                    // 2026-12-02): the
                                    // converge is a plain
                                    // single select (the note
                                    // above cleared the set),
                                    // so the version face's
                                    // selection retires with
                                    // it, and both seam pins
                                    // retire with the click
                                    // (seam/selection mutual
                                    // exclusion).
                                    st.selected_version = None;
                                    st.selected_working_card = false;
                                    st.pinned_seam = None;
                                    st.seam_press = None;
                                    st.vh_pinned_seam = None;
                                    st.vh_seam_press = None;
                                }
                                let mark_options = self.mark_lang_options();
                                let mark_targets =
                                    unit_page_targets(st, page_count);
                                response.context_menu(|ui| {
                                    // Cut / copy / delete
                                    // (user supplement
                                    // 2026-12-02): the
                                    // bottom-bar page
                                    // arms on the card
                                    // menu — the acts
                                    // run the very
                                    // machines the bar
                                    // buttons call, on
                                    // the effective
                                    // page selection.
                                    if ui.button("剪切").clicked() {
                                        acts.push(DetailAct::CutPages {
                                            version_id: version_id.clone(),
                                            slots: mark_targets.clone(),
                                        });
                                        ui.close();
                                    }
                                    if ui.button("复制").clicked() {
                                        acts.push(DetailAct::CopyPages {
                                            version_id: version_id.clone(),
                                            slots: mark_targets.clone(),
                                        });
                                        ui.close();
                                    }
                                    if ui.button("删除").clicked() {
                                        acts.push(DetailAct::DeletePages {
                                            version_id: version_id.clone(),
                                            slots: mark_targets.clone(),
                                        });
                                        ui.close();
                                    }
                                    ui.separator();
                                    ui.menu_button("标记语言", |ui| {
                                        ui.set_min_width(140.0);
                                        for (code, label) in &mark_options {
                                            // The highlight and
                                            // the act's from-language
                                            // read the SHOWN
                                            // VERSION's own
                                            // language (per-version
                                            // model, user ruling
                                            // 2026-12-03) — shown.lang
                                            // already carries it,
                                            // normalized to a code
                                            // here; an unset
                                            // language is Chinese
                                            // by the standing
                                            // default.
                                            let shown_code = {
                                                let c = lang_code_of(&shown.lang);
                                                if c.is_empty() {
                                                    "zh".to_string()
                                                } else {
                                                    c
                                                }
                                            };
                                            let current = shown_code == *code;
                                            if ui
                                                .add_enabled(
                                                    !current,
                                                    swap_lang_row(
                                                        label.clone(),
                                                        current,
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                let pages = shown
                                                    .version
                                                    .get("pages")
                                                    .and_then(Value::as_array)
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let page_ids: Vec<String> =
                                                    mark_targets
                                                        .iter()
                                                        .filter_map(|&t| {
                                                            pages
                                                                .get(t)
                                                                .map(|p| s(p, "id"))
                                                        })
                                                        .collect();
                                                let all_page_ids: Vec<String> =
                                                    pages
                                                        .iter()
                                                        .map(|p| s(p, "id"))
                                                        .collect();
                                                if !page_ids.is_empty() {
                                                    acts.push(
                                                        DetailAct::MarkLangPages {
                                                            version_id: s(
                                                                &shown.version,
                                                                "id",
                                                            ),
                                                            rendition_id: shown
                                                                .rendition_id
                                                                .clone(),
                                                            page_ids,
                                                            all_page_ids,
                                                            cur_lang: shown_code
                                                                .clone(),
                                                            lang: code.clone(),
                                                        },
                                                    );
                                                }
                                                ui.close();
                                            }
                                        }
                                    });
                                });
                                // .tb: 8 top / 10 sides / 10 bottom.
                                // Wrap chips cleanly within inner_w - 20.
                                let tb_w = (inner_w - 20.0).max(20.0);
                                ui.add_space(8.0);
                                egui::Frame::NONE
                                    .inner_margin(egui::Margin::symmetric(10, 0))
                                    .show(ui, |ui| {
                                        ui.set_width(tb_w);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                                            // Tag-height unification
                                            // (user ruling 2026-12-02):
                                            // the bind bar's Button-form
                                            // chips are floored by the
                                            // theme at interact_size.y
                                            // (28 app-wide), taller
                                            // than the version chip's
                                            // VH_TAG_H beside them — pin
                                            // this row's floor to
                                            // VH_TAG_H (height only:
                                            // text, colours, radius and
                                            // widths are untouched).
                                            // VH_TAG_H is the #30 chip
                                            // height (20) since the
                                            // 2026-12-03 tag-style
                                            // alignment, so the pin
                                            // follows the row down.
                                            ui.spacing_mut().interact_size.y = VH_TAG_H;
                                            self.bigver_chip(
                                                ui,
                                                &shown_tag_label,
                                                shown_tag_accent,
                                            );
                                            // Language labels (user
                                            // ruling 2026-12-01, set
                                            // rule 2026-12-02): the
                                            // shown line's own
                                            // language first, then
                                            // one label per language
                                            // actually BOUND to this
                                            // page (bound_langs_of
                                            // over the frame's
                                            // binding rows — a
                                            // language with no page
                                            // bound in it wears no
                                            // label, and unbinding
                                            // takes the label away).
                                            // Plain display chips —
                                            // chip() takes no
                                            // clicks, so the labels
                                            // show the marking /
                                            // binding result and
                                            // never act. They are
                                            // the #30 wall cards'
                                            // own chip() in its gray
                                            // pair (tag-style
                                            // alignment 2026-12-03),
                                            // standing at the same
                                            // 20px as the bigver chip
                                            // beside them.
                                            chip(
                                                ui,
                                                &self.lang_list_name(&shown.lang),
                                                palette_color(CHIP_GRAY_FG),
                                                CHIP_GRAY_BG,
                                            );
                                            let mut bound_here = bound_langs_of(
                                                &[],
                                                &st.detail,
                                                &self.units,
                                                &version_id,
                                                Some(slot as i64),
                                            );
                                            sort_langs_by_priority(
                                                &mut bound_here,
                                                &self.lang_priority_codes(),
                                            );
                                            for lang in bound_here {
                                                chip(
                                                    ui,
                                                    &self.lang_list_name(&lang),
                                                    palette_color(CHIP_GRAY_FG),
                                                    CHIP_GRAY_BG,
                                                );
                                            }
                                        });
                                        let desc = page_desc(&shown.version, slot);
                                        if !desc.is_empty() {
                                            ui.add_space(4.0);
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(desc)
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                ui.add_space(10.0 + pad);
                            });
                        });
                    st.thumb_cell_h
                        .insert(slot, frame_resp.response.rect.height() - pad);
                    cell_rects.push((slot, frame_resp.response.rect));
                    if self.pending_cut_covers(&version_id, &page_id_at(&shown.version, slot)) {
                        // Deferred cut (phase 2): a page
                        // standing in the pending cut wears
                        // a ghost wash over the whole cell —
                        // the version wall's wash vocabulary,
                        // never a border change (the tile's
                        // 1.5px frame rule stands untouched).
                        let bg = palette_color(PANEL_BG);
                        ui.painter().rect_filled(
                            frame_resp.response.rect,
                            6.0,
                            egui::Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 150),
                        );
                    }
                    if st.page_drag == Some(slot) {
                        // Drag source wash (the #30 wall's
                        // "picked up" feedback, the content
                        // wall's own values verbatim): while
                        // this page is the drag, its home cell
                        // wears the app background at gamma
                        // 0.55, so the slot reads as vacated
                        // while the ghost travels — never a
                        // border change.
                        ui.painter().rect_filled(
                            frame_resp.response.rect,
                            6.0,
                            palette_color(APP_BG).gamma_multiply(0.55),
                        );
                    }
                }
            });
            if row_start == 0 {
                ui.spacing_mut().item_spacing.y = saved_spacing_y;
            }
            ui.add_space(12.0);
        }
        // Idempotent restore: also covers page_count == 0,
        // where the loop never ran.
        ui.spacing_mut().item_spacing.y = saved_spacing_y;
        // Page drag resolution (the N4 showroom wall's
        // raw-pointer pattern): the press is tracked against the
        // THUMB rects — a press on the bind bar below a thumb
        // never arms a drag — the shared long-press gate arms
        // it (2026-11-30 convergence ruling; this wall was
        // movement-armed before), the seam paints at the target
        // CELL, the shared drag ghost floats with the
        // pointer, and the drop persists through the governed
        // DetailAct. Escape cancels.
        if draggable {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let primary_down = ui.input(|i| i.pointer.primary_down());
            let primary_released = ui.input(|i| i.pointer.primary_released());
            let now = ui.input(|i| i.time);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                st.page_press = None;
                st.page_drag = None;
            }
            if let Some(pos) = pointer {
                if primary_down && st.page_drag.is_none() {
                    if st.page_press.is_none()
                        && ui.input(|i| i.pointer.primary_pressed())
                    {
                        if let Some(origin) =
                            ui.input(|i| i.pointer.press_origin())
                        {
                            if let Some((idx, rect)) =
                                thumb_rects.iter().find(|(_, r)| r.contains(origin))
                            {
                                st.page_press = Some(PagePress {
                                    slot: *idx,
                                    title: page_title(&shown.version, *idx),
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
                        st.page_drag = Some(slot);
                        // The folder-tree landing rides along
                        // from the arm (user ruling 2026-12-02):
                        // the payload names the page by entity,
                        // so the tree can offer its folder rows
                        // as drop targets while the drag is out
                        // of the wall — the CardDrag division of
                        // labour, one payload type per drag.
                        egui::DragAndDrop::set_payload(
                            ui.ctx(),
                            PageFolderDrag {
                                unit_id: st.unit_id.clone(),
                                version_id: version_id.clone(),
                                page_id: page_id_at(&shown.version, slot),
                                slot,
                            },
                        );
                    }
                }
                if let Some(from) = st.page_drag {
                    // Keep the folder-drop payload warm every
                    // frame, the way the content wall keeps
                    // CardDrag warm.
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        PageFolderDrag {
                            unit_id: st.unit_id.clone(),
                            version_id: version_id.clone(),
                            page_id: page_id_at(&shown.version, from),
                            slot: from,
                        },
                    );
                    // A drag that has left the detail body —
                    // the pointer over the sidebar — belongs to
                    // the folder tree: no insertion seam paints
                    // here (the tree's dashed frame is the
                    // affordance there), and the release below
                    // cancels instead of reordering when the
                    // tree did not consume the drop.
                    let over_body = ui.clip_rect().contains(pos);
                    let target = deck_drag_target(&cell_rects, pos);
                    // Version-face drop target under the
                    // pointer (user supplement 2026-12-02):
                    // resolved against the history face's
                    // previous-frame card rects. While one
                    // is lit the wall's own seam stands
                    // down — the release belongs to the
                    // version face, not to a reorder.
                    let vh_drop = vh_drop_at(st, rows, &shown.rendition_id, pos);
                    let painter = ui.painter();
                    // Insertion seam at the target cell: the
                    // shared seam painting (drag.rs's
                    // paint_seam_line_before / _after — the
                    // #30 wall's seam language, 2pt palette
                    // accent, ends inset 2), not a wall-local
                    // line. The target computation above
                    // (deck_drag_target) is unchanged; only
                    // the inks converged.
                    if over_body && vh_drop.is_none() {
                        let clip = ui.clip_rect();
                        if let Some((_, r)) = cell_rects.get(target) {
                            paint_seam_line_before(&painter, *r, clip);
                        } else if let Some((_, r)) = cell_rects.last() {
                            paint_seam_line_after(&painter, *r, clip);
                        }
                    }
                    // The dragged page floats with the pointer:
                    // the shared drag ghost (drag_ghost_rect +
                    // paint_drag_ghost — the #30 wall's own
                    // form: the pressed card's real size and
                    // grip, its title, no count line, this drag
                    // always carrying the one pressed page).
                    // Two local differences from #30 stand,
                    // both forced by this wall's layout: the
                    // ghost paints on the Foreground layer, not
                    // the body's painter — the body painter is
                    // clipped to the detail area and sits under
                    // the fixed sidebar in paint order, so a
                    // drag carried over the sidebar lost its
                    // ghost there (user report 2026-12-02; the
                    // #30 wall's ghost survives the same trip
                    // because its resolve runs after the
                    // sidebar) — and the clamp is the window,
                    // not the body clip, for the same reason:
                    // the ghost must stay whole over the
                    // sidebar. The seam above stays on the body
                    // painter — it only ever shows over the
                    // body.
                    let ghost_painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("page_drag_ghost"),
                    ));
                    if let Some(press) = &st.page_press {
                        let ghost = drag_ghost_rect(
                            pos,
                            press.grab,
                            press.size,
                            ghost_painter.clip_rect(),
                        );
                        paint_drag_ghost_on(&ghost_painter, ghost, &press.title, 1);
                    }
                    // The version-face target's highlight,
                    // on the ghost's own Foreground layer
                    // and over the same previous-frame
                    // rects the release resolves against,
                    // so the card / seam framed here is the
                    // one that receives the drop: the
                    // folder drop's dashed frame over a
                    // card, the seam face's own line at a
                    // seam band (left of its card, right of
                    // the last at the tail seat).
                    if let Some(drop) = &vh_drop {
                        match drop {
                            VhDrop::Card { rect, .. } => {
                                let r = rect.shrink(0.5);
                                let stroke = egui::Stroke::new(1.0, ACCENT);
                                let corners = [
                                    r.left_top(),
                                    r.right_top(),
                                    r.right_bottom(),
                                    r.left_bottom(),
                                    r.left_top(),
                                ];
                                for shape in egui::Shape::dashed_line(
                                    &corners, stroke, 5.0, 4.0,
                                ) {
                                    ghost_painter.add(shape);
                                }
                            }
                            VhDrop::Seam { tail, rect, .. } => {
                                let x = if *tail {
                                    rect.right() + 6.0
                                } else {
                                    rect.left() - 6.0
                                };
                                ghost_painter.line_segment(
                                    [
                                        egui::pos2(x, rect.top()),
                                        egui::pos2(x, rect.bottom()),
                                    ],
                                    egui::Stroke::new(2.5, ACCENT),
                                );
                            }
                        }
                    }
                }
                if primary_released {
                    if let Some(from) = st.page_drag.take() {
                        // Version-face drop (user supplement
                        // 2026-12-02): a release over a
                        // version card or a version seam band
                        // — the same previous-frame
                        // resolution the drag painted — is a
                        // move into the version face, never a
                        // wall reorder.
                        let vh_drop = vh_drop_at(st, rows, &shown.rendition_id, pos);
                        if let Some(drop) = vh_drop {
                            match drop {
                                VhDrop::Card {
                                    version_id: target_version_id,
                                    ..
                                } => {
                                    acts.push(DetailAct::PageDropOnVersion {
                                        version_id: version_id.clone(),
                                        page_id: page_id_at(&shown.version, from),
                                        slot: from,
                                        target_version_id,
                                    });
                                }
                                VhDrop::Seam { seat, .. } => {
                                    acts.push(DetailAct::PageDropOnSeam {
                                        version_id: version_id.clone(),
                                        page_id: page_id_at(&shown.version, from),
                                        slot: from,
                                        rendition_id: shown.rendition_id.clone(),
                                        seat,
                                    });
                                }
                            }
                        } else {
                            // A release outside the detail body
                            // that the folder tree did not consume
                            // (a consumed drop clears page_drag on
                            // the frame itself, so this take comes
                            // back empty) missed every folder: the
                            // gesture cancels. Targeting the drag's
                            // own slot makes the reorder computation
                            // below a no-op, so nothing is pushed.
                            let target = if ui.clip_rect().contains(pos) {
                                deck_drag_target(&cell_rects, pos)
                            } else {
                                from
                            };
                            // Move semantics mirror deck_move_page:
                            // the seam indexes the pre-move sequence.
                            let mut order: Vec<usize> = (0..page_count).collect();
                            if from < order.len() {
                                let moved = order.remove(from);
                                let mut at = target;
                                if at > from {
                                    at -= 1;
                                }
                                at = at.min(order.len());
                                order.insert(at, moved);
                                if order.iter().enumerate().any(|(n, o)| n != *o) {
                                    let pages = shown
                                        .version
                                        .get("pages")
                                        .and_then(Value::as_array)
                                        .cloned()
                                        .unwrap_or_default();
                                    let page_ids: Vec<String> = order
                                        .iter()
                                        .map(|&old| {
                                            pages.get(old).map(|p| s(p, "id")).unwrap_or_default()
                                        })
                                        .collect();
                                    // The pre-drag sequence, for the
                                    // undo entry the run side records.
                                    let old_page_ids: Vec<String> = pages
                                        .iter()
                                        .map(|p| s(p, "id"))
                                        .collect();
                                    st.selected_page = Some(at);
                                    st.visual_sel = Some(UnitVisualSel::Page(at));
                                    // The drop renumbers the slots
                                    // behind it: the page
                                    // multi-selection clears with
                                    // the commit (the entry wall's
                                    // discipline).
                                    st.page_anchor = None;
                                    st.page_sel.clear();
                                    // Cross-face single activation
                                    // (user ruling 2026-12-02): the
                                    // drop commits a fresh single
                                    // page selection, so the version
                                    // face's selection retires.
                                    st.selected_version = None;
                                    st.selected_working_card = false;
                                    // Seam/selection mutual
                                    // exclusion: the version seam
                                    // pin retires with the commit
                                    // (the page pin already
                                    // retired when the drag
                                    // armed).
                                    st.vh_pinned_seam = None;
                                    st.vh_seam_press = None;
                                    acts.push(DetailAct::ReorderPages {
                                        version_id: version_id.clone(),
                                        page_ids,
                                        old_page_ids,
                                    });
                                }
                            }
                        }
                    }
                    st.page_press = None;
                }
            } else if !primary_down {
                st.page_press = None;
                st.page_drag = None;
            }
        }
        // Click-to-pin seam (paste plan §2.2): the page wall's
        // gaps take a clean click the way the content wall's
        // do — the bands are this frame's cell gaps (the grid's
        // own 12px spacing), the seat an insertion index in
        // the shown sequence. Esc retires the pin (the
        // app-level back key stands down for it:
        // esc_interaction_active) — deliberately NOT gated by
        // `draggable`, whose Esc above only serves the drag;
        // an arming page drag retires the pin too, the drag's
        // own seam taking over the gesture.
        if let Some(seat) = st.pinned_seam {
            if seat > page_count {
                st.pinned_seam = None;
            }
        }
        if ui.ctx().memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            st.pinned_seam = None;
            st.seam_press = None;
        }
        if st.page_drag.is_some() {
            st.pinned_seam = None;
            st.seam_press = None;
        }
        let mut bands: Vec<(egui::Rect, usize)> = Vec::new();
        for (slot, r) in &cell_rects {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top()),
                    egui::pos2(r.left(), r.bottom()),
                ),
                *slot,
            ));
        }
        if let Some((_, r)) = cell_rects.last() {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.right(), r.top()),
                    egui::pos2(r.right() + 12.0, r.bottom()),
                ),
                page_count,
            ));
        }
        let seam_at = |p: egui::Pos2| {
            bands
                .iter()
                .find(|(r, _)| r.contains(p))
                .map(|(_, seat)| *seat)
        };
        let paint_seat = |ui: &egui::Ui, seat: usize, stroke: egui::Stroke| {
            let painter = ui.painter();
            if let Some((_, r)) = cell_rects.get(seat) {
                let x = r.left() - 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            } else if let Some((_, r)) = cell_rects.last() {
                let x = r.right() + 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            }
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if ui.input(|i| i.pointer.primary_pressed()) {
            st.seam_press =
                pointer.and_then(|p| seam_at(p).map(|seat| (p, seat)));
        }
        if ui.input(|i| i.pointer.primary_released()) {
            if let Some((origin, seat)) = st.seam_press.take() {
                let still = pointer.is_some_and(|p| {
                    p.distance(origin) <= BLANK_CLICK_TRAVEL
                        && seam_at(p) == Some(seat)
                });
                if still {
                    st.pinned_seam = Some(seat);
                    // One paste pin per detail page
                    // (2026-12-02): this pin releases the
                    // version wall's seam pin.
                    st.vh_pinned_seam = None;
                    st.vh_seam_press = None;
                    // Cross-face single activation (user
                    // ruling 2026-12-02): the pin is a
                    // page-face activation — it also
                    // retires the version face's
                    // selection AND the page face's
                    // own selection (seam/selection
                    // mutual exclusion: a pin clears
                    // every selection), unless a page
                    // multi-selection stands (exempt).
                    if st.page_sel.is_empty() {
                        st.selected_version = None;
                        st.selected_working_card = false;
                        st.selected_page = None;
                        st.page_anchor = None;
                    }
                }
            }
        }
        if let Some(p) = pointer {
            if let Some(seat) = seam_at(p) {
                if st.pinned_seam != Some(seat) {
                    paint_seat(
                        ui,
                        seat,
                        egui::Stroke::new(2.0, palette_color(TEXT_WEAK)),
                    );
                }
            }
        }
        if let Some(seat) = st.pinned_seam {
            paint_seat(ui, seat, egui::Stroke::new(2.5, ACCENT));
        }
    }

}
