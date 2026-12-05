//! #105 主渲染：light_ui 本体（左舞台/右栏语言模块/备注栏/尾声结算）与编辑器入口。

use super::*;

impl App {
    /// Re-derive a deck-context light's page sequence from
    /// the deck frame's CURRENT display pages (view
    /// projection, user ruling 2026-12-04). The light is a
    /// pager over the deck's sequence: when the host deck
    /// switches language — or its pages otherwise change —
    /// under an open light, the sequence follows on the
    /// next frame instead of paging a frozen copy. The
    /// current page re-anchors by identity, falling back
    /// to the nearest valid page; an open note editor
    /// whose page is leaving commits first through
    /// save_light_note (the standing path). A page payload
    /// the item cannot cover keeps the payload the light
    /// already holds for that version, the builder's own
    /// fallback discipline. Unit / Plain lights are NOT
    /// projected: their sequences derive from the light's
    /// own working document, whose language machinery the
    /// light itself owns (its stage switch rebuilds the
    /// sequence), and no host frame changes it while the
    /// light stands.
    pub(crate) fn refresh_light_projection(&mut self, light: &mut LightState) {
        let LightCtx::Deck { item } = &light.ctx else {
            return;
        };
        let item_id = s(item, "id");
        let (display, values) = match self.showroom.stack.top() {
            SrFrame::Deck(d) if s(&d.item, "id") == item_id => {
                (deck_display_pages(d), version_value_map(&d.item))
            }
            _ => return,
        };
        let cur_id = light
            .cur_page()
            .map(|p| (s(&p.version, "id"), p.slot));
        if let Some(id) = &cur_id {
            let survives = display
                .iter()
                .any(|p| p.version_id == id.0 && p.slot == id.1);
            if !survives && light.note_edit.is_some() {
                self.save_light_note(light);
            }
        }
        let new_pages: Vec<LightPage> = display
            .iter()
            .map(|p| {
                let version = values
                    .get(&p.version_id)
                    .cloned()
                    .or_else(|| {
                        light
                            .pages
                            .iter()
                            .find(|lp| s(&lp.version, "id") == p.version_id)
                            .map(|lp| lp.version.clone())
                    })
                    .unwrap_or_else(|| json!({ "id": p.version_id }));
                LightPage {
                    version,
                    slot: p.slot,
                    note: p.note.clone(),
                }
            })
            .collect();
        let same = new_pages.len() == light.pages.len()
            && new_pages.iter().zip(light.pages.iter()).all(|(a, b)| {
                s(&a.version, "id") == s(&b.version, "id") && a.slot == b.slot
            });
        if same {
            // Same sequence: only the notes can have moved.
            for (np, op) in new_pages.into_iter().zip(light.pages.iter_mut()) {
                op.note = np.note;
            }
            return;
        }
        let new_index = match &cur_id {
            Some(id) => new_pages
                .iter()
                .position(|p| s(&p.version, "id") == id.0 && p.slot == id.1)
                .unwrap_or_else(|| light.index.min(new_pages.len().saturating_sub(1))),
            None => light.index.min(new_pages.len().saturating_sub(1)),
        };
        light.pages = new_pages;
        if light.pages.is_empty() {
            light.index = 0;
            return;
        }
        light.sync_to(new_index);
    }

    pub(crate) fn light_ui(&mut self, ui: &mut egui::Ui, mut light: LightState) -> Option<Overlay> {
        // View projection (user ruling 2026-12-04): a
        // deck-context light's sequence re-derives from the
        // deck frame's current display pages before
        // anything renders.
        self.refresh_light_projection(&mut light);
        let mut request = None;
        let mut unbind = None;
        // A set unbind settled by the rail drag resolve
        // (version-set model): the member version dragged
        // to the rail-foot zone leaves its set by number;
        // the epilogue runs the version-level unbind.
        let mut unbind_version: Option<String> = None;
        // A member-list reorder settled by the rail drag
        // resolve: (member version, from index, insertion
        // index); the epilogue resolves the version's page
        // ids and persists the permuted order as the
        // version's own page order.
        let mut rail_reorder: Option<(String, usize, usize)> = None;
        // The language-module card clicked this frame
        // (target version + slot), recorded by the render
        // pass and applied to the light's module selection
        // in the epilogue, beside the bind it may ride with.
        let mut select_card: Option<(String, i64)> = None;
        // The module whose "+" button was double-clicked
        // this frame (language code + display name); the
        // epilogue jumps to the #30 wall bind pick for
        // exactly that language.
        let mut bind_jump: Option<(String, String)> = None;
        // The module whose deferred "+" single click came
        // due this frame — set by the pending-commit
        // governor in the epilogue, never by the render
        // pass; the epilogue jumps to the #31 bind pick.
        let mut bind31_jump: Option<(String, String)> = None;
        // A module's "+" was clicked this frame, in either
        // form: the pending-commit governor stands down —
        // the render pass has already written the pending
        // item's new state.
        let mut plus_touched = false;
        // The module whose switch button was clicked this
        // frame (language code); the epilogue swaps the
        // stage to that language's version.
        let mut set_main: Option<String> = None;
        // The module whose split-out button was clicked
        // this frame (language code + display name); the
        // epilogue runs the split and pushes the composite
        // undo entry.
        let mut split_out: Option<(String, String)> = None;
        // A drag-bind drop on the stage / own module: applied
        // directly in the epilogue, WITHOUT the move-bind
        // confirm the click path keeps (drag-bind design §六,
        // D8 — the drag's hover copy already promised the
        // outcome, and Ctrl+Z is the way back).
        let mut drag_request: Option<PageBindingRequest> = None;
        // A language name chosen in the add-language panel.
        let mut add_lang: Option<String> = None;
        // Drag geometry collected while rendering: the stage
        // rect (the primary drop target), each module's rect
        // (secondary targets / invalid dimming), each card's
        // rect (the bound source's dim-out), and the sidebar
        // column's (left, width, body bottom) for the unbind
        // zone the resolve pass paints at the rail's foot.
        let mut stage_rect = egui::Rect::NOTHING;
        let mut module_rects: Vec<(String, egui::Rect)> = Vec::new();
        let mut card_hits: Vec<BindCardHit> = Vec::new();
        // Cross-source binding maintenance (user ruling
        // 2026-12-02): the cross section's group geometry
        // and card hits for the rail drag resolve pass, and
        // its deferred cut / paste actions for the epilogue.
        let mut cross_groups: Vec<(String, egui::Rect)> = Vec::new();
        let mut cross_hits: Vec<CrossCardHit> = Vec::new();
        let mut cross_acts = CrossActs::default();
        let mut side_zone: Option<(f32, f32, f32)> = None;
        // The language rail's collapse toggle clicked this
        // frame (user ruling 2026-12-03): recorded by the
        // render pass (the rail header's fold button, or the
        // folded strip's expand button) and applied to the
        // App state in the epilogue, beside the other
        // deferred actions. Some(true) folds, Some(false)
        // reopens.
        let mut rail_toggle: Option<bool> = None;
        // #105 drawer (phase 2): its rail entry button was
        // removed by the 2026-12-01 module redesign (the
        // cross-source pick now lives on each module's +
        // button), so `open_drawer` never arms; the drawer
        // face and its settlement below stay in place,
        // unreachable, until a later cleanup line retires
        // them (see this line's REPORT).
        let open_drawer = false;
        let mut drawer_acts = DrawerActions::default();
        // A drawer anchored to another page (paged away, or a
        // different light's page) retires on sight: its binds
        // were snapshotted to that page (drag design §3.2),
        // and the language faces recompute per page.
        if let Some(drawer) = &self.bind_drawer {
            if !drawer.matches(&light) {
                self.bind_drawer = None;
            }
        }
        if light.targets.is_empty() {
            light.target_index = 0;
        } else {
            light.target_index = light.target_index.min(light.targets.len() - 1);
        }

        // Keyboard page navigation (←/→, PageUp/PageDown)
        // matching #406 slide flips: it walks the light's
        // page sequence (a single version's pages for the
        // Unit / Plain contexts, the deck's flattened order
        // for Deck), wrapping at both ends, and writes the
        // landing page back into the parent frame live — the
        // unit frame's selected page, or the deck frame's
        // (the convergence's form of the old preview's
        // close-time fold: the write happens as you flip, so
        // closing needs no fold at all).
        if !ui.ctx().egui_wants_keyboard_input() {
            let total = light.pages.len();
            if total > 1 {
                let prev = ui.input(|inp| {
                    inp.key_pressed(egui::Key::ArrowLeft) || inp.key_pressed(egui::Key::PageUp)
                });
                let next = ui.input(|inp| {
                    inp.key_pressed(egui::Key::ArrowRight) || inp.key_pressed(egui::Key::PageDown)
                });
                let landed = if prev {
                    Some(if light.index == 0 {
                        total - 1
                    } else {
                        light.index - 1
                    })
                } else if next {
                    Some((light.index + 1) % total)
                } else {
                    None
                };
                if let Some(index) = landed {
                    light.sync_to(index);
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == light.unit_id {
                            st.selected_page = Some(light.slot);
                            st.visual_sel = Some(UnitVisualSel::Page(light.slot));
                        }
                    }
                    if let LightCtx::Deck { item } = &light.ctx {
                        let item_id = s(item, "id");
                        if let SrFrame::Deck(deck) = self.showroom.stack.top_mut() {
                            if s(&deck.item, "id") == item_id {
                                deck.selected_page = Some(light.index);
                            }
                        }
                    }
                }
            }
        }

        // Resolve version eyebrow, version-policy footer, and optional Chinese original (#lbOrig).
        let ver_id = s(&light.version, "id");
        let page_count = i(&light.version, "page_count").max(1) as usize;
        // The frame derivations below speak for the light's
        // OWN unit frame only: a light opened from the index
        // detail (#7c, user ruling 2026-11-30) renders above
        // the index page while the content stack may hold
        // another unit's frame — that frame must not lend
        // this light its name, language or original. On the
        // content page the invariant already holds
        // (open_light builds the light from that very frame),
        // so the guard changes nothing there.
        let top_unit = match self.content.stack.top() {
            ContentFrame::Unit(st) if st.unit_id == light.unit_id => Some(st),
            _ => None,
        };
        let (unit_name, cur_lang, version_tag, zh_orig) = if let Some(st) = top_unit {
                // The eyebrow name resolves in the
                // light's presenting language
                // (names-by-language): main_lang first,
                // else the anchor page's own language.
                let name_lang = light
                    .main_lang
                    .clone()
                    .or_else(|| {
                        if light.cur_lang.is_empty() {
                            None
                        } else {
                            Some(light.cur_lang.clone())
                        }
                    });
                let uname = st
                    .detail
                    .get("unit")
                    .map(|u| self.obj_name(u, "name", name_lang.as_deref()))
                    .unwrap_or_default();
                let rows = rendition_rows(&st.detail);
                let cur_row = rows.iter().find(|r| {
                    r.working.as_ref().is_some_and(|w| s(w, "id") == ver_id)
                        || r.versions.iter().any(|v| s(v, "id") == ver_id)
                });
                // The stage version's OWN language
                // (per-version model, user ruling
                // 2026-12-03); its row's birth language
                // stands in while the stamp is empty.
                let lang = {
                    let own = s(&light.version, "lang");
                    if !own.is_empty() {
                        own
                    } else {
                        cur_row
                            .map(|r| r.lang.clone())
                            .unwrap_or_else(|| "zh".to_string())
                    }
                };
                let semver = s(&light.version, "semver");
                let ver_txt = if semver.is_empty() {
                    "草稿".to_string()
                } else {
                    format!("v{semver}")
                };
                let policy_txt = match &st.entry_policy {
                    Some(EntryPolicyView::Locked { .. }) => "锁定版本",
                    _ => "跟随最新",
                };
                let tag = format!("{ver_txt} · {policy_txt}");
                let orig = if lang != "zh" {
                    // The Chinese original: the first version
                    // whose OWN language is Chinese (per-version
                    // model), rows in payload order, a row's
                    // working / latest / numbered versions in
                    // that order.
                    let zh_version = rows.iter().find_map(|zr| {
                        zr.working
                            .iter()
                            .chain(zr.latest.iter())
                            .chain(zr.versions.iter())
                            .find(|v| {
                                let own = lang_code_of(&s(v, "lang"));
                                (if own.is_empty() {
                                    lang_code_of(&zr.lang)
                                } else {
                                    own
                                }) == "zh"
                            })
                            .cloned()
                    });
                    zh_version.and_then(|zv| {
                            let zvid = s(&zv, "id");
                            let zpages = i(&zv, "page_count").max(0) as usize;
                            if zpages == 0 {
                                return None;
                            }
                            let mapped_slot = light
                                .bindings
                                .iter()
                                .find(|b| {
                                    s(b, "from_version_id") == zvid
                                        && s(b, "to_version_id") == ver_id
                                        && i(b, "to_slot") == light.slot as i64
                                        && s(b, "kind") != "missing"
                                })
                                .map(|b| i(b, "from_slot").max(0) as usize)
                                .unwrap_or(light.slot)
                                .min(zpages - 1);
                            let zsem = s(&zv, "semver");
                            let zlabel = if zsem.is_empty() {
                                "草稿".to_string()
                            } else {
                                format!("v{zsem}")
                            };
                            Some((
                                page_title(&zv, mapped_slot),
                                page_desc(&zv, mapped_slot),
                                page_note(&zv, mapped_slot),
                                zlabel,
                            ))
                        })
                } else {
                    None
                };
                (uname, lang, tag, orig)
            } else {
                (String::new(), "zh".to_string(), String::new(), None)
            };

        // The eyebrow's position counts the sequence the
        // user is actually paging: a version's own pages for
        // Unit / Plain (the same numbers as before), the
        // deck's flattened order for Deck.
        let (pos, total) = match &light.ctx {
            LightCtx::Deck { .. } => (light.index + 1, light.pages.len().max(1)),
            _ => (light.slot + 1, page_count),
        };
        let eyebrow = if cur_lang != "zh" {
            format!(
                "{} · {} / {} · {}",
                unit_name,
                pos,
                total,
                cur_lang.to_uppercase()
            )
        } else if unit_name.is_empty() {
            format!("{} / {}", pos, total)
        } else {
            format!("{} · {} / {}", unit_name, pos, total)
        };

        let mut launch_present = false;

        // Language modules (language module phase 1, PLAN
        // §3.1): one candidate module per language of the
        // global list, in list order — the current page's own
        // language builds none — then any target language the
        // list does not name, in target order. A module's
        // target is the block's latest version in that
        // language, when one exists. The candidate set is
        // what replaces the old single-target segctl rail;
        // which candidates reach the rail is the membership
        // filter below (user ruling 2026-12-05: bound
        // languages only).
        // The current page's own language, as a CODE: the
        // derivations above hand back the rendition row's raw
        // `lang` string, which is not guaranteed code-form (it
        // may carry a display name — import's normalization
        // helper exists for exactly those rows — or be empty
        // when unset). The module codes are codes, so the raw
        // string can fail to match its own module and the
        // current language renders a module for itself (user
        // ruling 2026-12-01: the language rail lists only the
        // OTHER languages). Normalize with the same table the
        // import / marking paths use; an unset language is
        // Chinese by the standing default.
        let bind_cur_lang = {
            // With a main-language swap live, the language
            // the modules exclude is the MAIN language (the
            // stage's language), not the page's own — the
            // 19:05 exclusion follows the main view (user
            // ruling 2026-12-01). Frame lights derive the
            // same value from the stage version below; Plain
            // lights have no frame to derive from, so the
            // recorded choice leads for every context.
            let raw = if let Some(main) = &light.main_lang {
                main.clone()
            } else if top_unit.is_some() {
                cur_lang.clone()
            } else if !light.cur_lang.is_empty() {
                light.cur_lang.clone()
            } else {
                cur_lang.clone()
            };
            let code = lang_code_of(&raw);
            if code.is_empty() {
                "zh".to_string()
            } else {
                code
            }
        };
        let mut modules: Vec<LangModule> = Vec::new();
        for (code, name) in self.content_language_pairs() {
            if code == bind_cur_lang || modules.iter().any(|m| m.code == code) {
                continue;
            }
            let target = light
                .targets
                .iter()
                .find(|t| t.lang == code)
                .cloned();
            modules.push(LangModule {
                code,
                name,
                target,
            });
        }
        for t in &light.targets {
            if lang_code_of(&t.lang) == bind_cur_lang
                || modules.iter().any(|m| m.code == t.lang)
            {
                continue;
            }
            modules.push(LangModule {
                code: t.lang.clone(),
                name: lang_display_name(&t.lang),
                target: Some(t.clone()),
            });
        }
        // Module order: the global list order is the
        // base; with bound-only membership every module on
        // the rail is bound, so no partition is needed —
        // the rail simply follows the list order.
        // Rail membership (user rulings 2026-12-05 15:54 +
        // 15:56, the version-set model): a language keeps a
        // module ONLY when its target version is a member
        // of the stage version's SET — same module, same
        // number (see rail_set_bound). Draft or published
        // makes no difference to the seat itself; a
        // language the block merely holds, unbound, earns
        // no module. A language with no set member builds
        // no module; it is reached through the 新增语言
        // panel instead, whose rows jump straight into the
        // bind pick, and the module appears once the first
        // version joins the set. Inside a module that IS
        // on the rail, the member version's pages render
        // as plain cards — membership is per-version now,
        // so there are no unbound page cards inside a
        // bound module: every page of the member is a full
        // member of the language's list.
        {
            let bound_of = |m: &LangModule| -> bool {
                rail_set_bound(&light.version, m.target.as_ref())
            };
            modules.retain(|m| bound_of(m));
        }
        // The block's language-line count under the
        // effective-language caliber (each version's own
        // stamp, else its rendition's birth language, else
        // Chinese — the core's `binding_lang_of`), read
        // from the frame detail when the light is framed;
        // an unframed light falls back to the rail's own
        // evidence (the stage's line plus one per rendered
        // module). The split-out button's enabled state
        // reads it: a block down to one line has nothing to
        // split out — the button greys with the reason, and
        // the core refuses the same case behind it.
        let split_line_count = match top_unit {
            Some(st) => {
                let mut codes: Vec<String> = Vec::new();
                for row in rendition_rows(&st.detail) {
                    for v in row.working.iter().chain(row.versions.iter()) {
                        let own = lang_code_of(&s(v, "lang"));
                        let code = if !own.is_empty() {
                            own
                        } else {
                            let rc = lang_code_of(&row.lang);
                            if rc.is_empty() {
                                "zh".to_string()
                            } else {
                                rc
                            }
                        };
                        if !codes.contains(&code) {
                            codes.push(code);
                        }
                    }
                }
                codes.len()
            }
            None => modules.len() + 1,
        };
        // The drag state at render time: an armed press
        // suppresses the cards' click-bind (the release that
        // ends a drag must not also read as a click — the
        // resolve pass owns that release).
        let rail_drag_armed = light
            .rail_press
            .as_ref()
            .is_some_and(|p| p.gate.armed);

        // Render inside CentralPanel (.sheetpage #lightDlg inside #pageHost):
        // top bar, 268px left sidebar, and 46px bottom bar remain visible.
        egui::Frame::NONE
            .fill(palette_color(APP_BG))
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 16,
                bottom: 16,
            })
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let avail_h = ui.available_height();
                // Language-rail collapse (user ruling
                // 2026-12-03): folded, the rail leaves only
                // a slim expand strip and the stage column
                // takes the rest of the content width; the
                // stage's own fit below re-derives from
                // left_width, so the slide grows into the
                // freed space on its own.
                let rail_collapsed = self.light_rail_collapsed;
                let side_width = if rail_collapsed { 30.0 } else { 300.0 };
                let left_width = (avail_w - 14.0 - side_width).max(260.0);
                // The unbind zone's anchor for the drag resolve
                // pass: the sidebar column's left edge and the
                // light body's bottom (the zone is painted
                // viewport-fixed at the rail's foot, below the
                // scrolling rail content).
                side_zone = Some((
                    ui.max_rect().min.x + left_width + 14.0,
                    side_width,
                    ui.max_rect().max.y,
                ));
                // Notes split (user ruling 2026-12-03): the
                // stage's height budget is whatever the
                // notes pane leaves behind — the pane's
                // dragged height plus the invisible split
                // band while open, just the slim reopen
                // edge while closed — where a fixed 140
                // used to be reserved no matter what the
                // notes held. Together with left_width
                // (set by the rail above) the stage's fit
                // frame is now driven on both axes, and
                // the slide follows a change to either.
                let note_h_max =
                    (avail_h * LIGHT_NOTE_H_MAX_RATIO).max(LIGHT_NOTE_H_MIN);
                let note_h =
                    self.light_note_h.clamp(LIGHT_NOTE_H_MIN, note_h_max);
                let note_reserve = if self.light_note_closed {
                    LIGHT_NOTE_EDGE_H
                } else {
                    LIGHT_NOTE_SPLIT_H + note_h
                };
                let stage_width = left_width
                    .min(((avail_h - note_reserve).max(220.0)) * 16.0 / 9.0)
                    .max(260.0);
                let stage_px = (stage_width * ui.ctx().pixels_per_point())
                    .round()
                    .max(1280.0) as u32;
                if let Some(next) = light.pages.get(light.index + 1) {
                    let _ = self.stage_slide(&s(&next.version, "id"), next.slot, stage_px);
                }
                if light.index > 0 {
                    let prev = &light.pages[light.index - 1];
                    let _ = self.stage_slide(&s(&prev.version, "id"), prev.slot, stage_px);
                }

                // Scrollbar hidden, scrolling kept (user
                // ruling 2026-12-02): the language rail
                // shares this one body ScrollArea, and its
                // floating bar overlays the rail's right
                // edge — the bound-page cards under it.
                // AlwaysHidden drops the bar entirely;
                // wheel / drag scrolling is untouched, and
                // the width the bar floated over returns
                // to the content.
                egui::ScrollArea::vertical()
                    .id_salt("light_406_body")
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                    )
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            // ---- Left: .lb-main (stage + .note-box + optional .orig-box) ----
                            ui.vertical(|ui| {
                                ui.set_width(left_width);
                                if stage_width < left_width {
                                    ui.horizontal(|ui| {
                                        ui.add_space(((left_width - stage_width) / 2.0).max(0.0));
                                        let (present, rect) = self.light_stage_ui(
                                            ui,
                                            &light.version,
                                            light.slot,
                                            stage_width,
                                            &eyebrow,
                                            &version_tag,
                                        );
                                        stage_rect = rect;
                                        if present {
                                            launch_present = true;
                                        }
                                    });
                                } else {
                                    let (present, rect) = self.light_stage_ui(
                                        ui,
                                        &light.version,
                                        light.slot,
                                        stage_width,
                                        &eyebrow,
                                        &version_tag,
                                    );
                                    stage_rect = rect;
                                    if present {
                                        launch_present = true;
                                    }
                                }
                                // Notes split band (user ruling
                                // 2026-12-03): an invisible hit
                                // strip in the seam between the
                                // stage and the notes box — no
                                // line is ever painted; hovering
                                // it shows the vertical-resize
                                // cursor. Dragging moves the
                                // seam: down shrinks the notes
                                // box and the stage grows, up
                                // grows the box; a drag that
                                // would take the box below
                                // LIGHT_NOTE_CLOSE_UNDER closes
                                // the pane instead, and while
                                // closed this same slot is the
                                // slim edge an upward drag
                                // reopens from — close and open
                                // are the one gesture, no button.
                                // Press discipline is the
                                // sidebar stripe's: only a press
                                // that starts inside the strip
                                // engages it, so stage clicks,
                                // page flips and drag-bind
                                // gestures never see it. While
                                // the note editor is open the
                                // strip is hover-only: the pane
                                // cannot be resized or closed
                                // mid-edit. The drag writes the
                                // App state directly (the
                                // sidebar stripe's pattern) and
                                // persists on release; the
                                // stage above re-fits next frame
                                // from the new reserve, the box
                                // below follows live.
                                let band_h = if self.light_note_closed {
                                    LIGHT_NOTE_EDGE_H
                                } else {
                                    LIGHT_NOTE_SPLIT_H
                                };
                                let (_, band_resp) = ui.allocate_exact_size(
                                    egui::vec2(left_width, band_h),
                                    if light.note_edit.is_some() {
                                        egui::Sense::hover()
                                    } else {
                                        egui::Sense::click_and_drag()
                                    },
                                );
                                if band_resp.dragged() {
                                    let dy = band_resp.drag_delta().y;
                                    if self.light_note_closed {
                                        if dy < 0.0 {
                                            self.light_note_closed = false;
                                            self.light_note_h = LIGHT_NOTE_H_MIN;
                                        }
                                    } else {
                                        let h = self.light_note_h - dy;
                                        if h < LIGHT_NOTE_CLOSE_UNDER {
                                            self.light_note_closed = true;
                                        } else {
                                            self.light_note_h = h
                                                .clamp(LIGHT_NOTE_H_MIN, note_h_max);
                                        }
                                    }
                                }
                                if band_resp.drag_stopped() {
                                    save_light_note_h(self.light_note_h);
                                    save_light_note_closed(self.light_note_closed);
                                }
                                if band_resp.hovered() || band_resp.dragged() {
                                    ui.ctx().set_cursor_icon(
                                        egui::CursorIcon::ResizeVertical,
                                    );
                                }
                                let _ = band_resp.on_hover_text(tr(
                                    if self.light_note_closed {
                                        "向上拖动打开备注栏"
                                    } else {
                                        "拖动调整备注栏高度，拖到底关闭"
                                    },
                                ));
                                // The notes box itself (rendered
                                // live from the App state the
                                // band may have just moved): a
                                // closed pane skips the whole
                                // block below — data loads, the
                                // frame, its hit layer and the
                                // commit all resume untouched on
                                // reopen.
                                if !self.light_note_closed {
                                // #406 dual-track notes (org mode,
                                // user ruling 2026-11-30): with an
                                // organization session attached, a
                                // toggle — official (the version's
                                // script, read-only) vs mine (a
                                // personal note stored only on this
                                // machine) — rides at the right
                                // end of the note box's own top row
                                // (placement ruling 2026-11-30,
                                // option B: inside the box, where
                                // the deleted caption row's right
                                // corner would have put it; it is
                                // rendered inside the frame below
                                // and carved out of the box's
                                // double-click hit layer). The
                                // personal note reloads whenever
                                // the light's version or page
                                // changes, and an existing one
                                // makes its track the default.
                                let org_on = self.org_attached();
                                // Notes split sizing (user ruling
                                // 2026-12-03): the box's height is
                                // the App's dragged height, read
                                // live so a band drag lands the
                                // same frame. The read-only text
                                // gets whatever the frame margins
                                // and (in org mode) the track
                                // toggle leave of it.
                                let note_box_h = self
                                    .light_note_h
                                    .clamp(LIGHT_NOTE_H_MIN, note_h_max);
                                let note_text_cap = (note_box_h
                                    - 24.0
                                    - if org_on { 30.0 } else { 0.0 })
                                .max(24.0);
                                let note_vid = s(&light.version, "id");
                                if light.my_note_key.as_ref()
                                    != Some(&(note_vid.clone(), light.slot))
                                {
                                    light.my_note = load_my_note(&note_vid, light.slot);
                                    light.note_mine = light.my_note.is_some();
                                    light.my_note_key = Some((note_vid, light.slot));
                                }
                                let mut commit_note = false;
                                let mut note = page_note(&light.version, light.slot);
                                if note.is_empty() {
                                    // A page whose version payload
                                    // carries no full scripts array
                                    // (a deck page resolved to a
                                    // placeholder) still shows the
                                    // note its sequence was built
                                    // with — read-only, the #212
                                    // uncovered disposition.
                                    if let Some(page) = light.cur_page() {
                                        note = page.note.clone();
                                    }
                                }
                                // #406 note inline edit (user
                                // ruling 2026-11-30): when the
                                // version carries its FULL
                                // scripts array the note is
                                // editable in place — a multiline
                                // editor opens, focus loss commits
                                // through save_light_note (full-array
                                // PUT, never a bump), Esc cancels
                                // (the overlay Esc routing cancels
                                // an active edit before closing). A
                                // version without the full array
                                // stays read-only: PUTting a partial
                                // array would blank scripts at
                                // slots this view never loaded (the
                                // SrPresentState warning in main.rs).
                                // Entry gesture (user ruling
                                // 2026-11-30, option B, superseding
                                // the same day's click-to-edit for
                                // this box only): a DOUBLE-click
                                // anywhere in the box — padding,
                                // blank space and the hint line
                                // included — opens the editor; a
                                // single click does nothing. The
                                // hit layer is the interact laid
                                // over the frame rect right after
                                // the frame below.
                                let has_scripts = light
                                    .version
                                    .get("scripts")
                                    .is_some_and(Value::is_array);
                                // Dual-track derivation (org
                                // mode): the official track
                                // is read-only; the mine
                                // track shows the personal
                                // note — or the official
                                // text as its not-yet-saved
                                // base — and is always
                                // editable (it writes only
                                // the local KV, never the
                                // version's scripts, so the
                                // full-array guard does not
                                // apply to it). Outside org
                                // mode the box is the one
                                // official note, editable
                                // exactly as before.
                                let mine_track = org_on && light.note_mine;
                                let shown: String = if mine_track {
                                    light
                                        .my_note
                                        .clone()
                                        .unwrap_or_else(|| note.clone())
                                } else {
                                    note.clone()
                                };
                                let editable =
                                    if org_on { mine_track } else { has_scripts };
                                // Union rect of the in-box track
                                // toggle's labels, captured while
                                // the frame renders; the whole-box
                                // hit layer below carves it out so
                                // the toggle stays clickable and a
                                // double-click on it never opens
                                // the editor. None when org mode
                                // is off (no toggle in the box).
                                let mut toggle_rect: Option<egui::Rect> = None;
                                // Prototype .note-box: --panel2 fill, 12/14 padding;
                                // radius 6 here, not the prototype's 12px — pulled
                                // back into the site radius scale 0/2/4/6 (user
                                // ruling 2026-11-30).
                                let note_frame = egui::Frame::NONE
                                    .fill(palette_color(HOVER_BG))
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin {
                                        left: 14,
                                        right: 14,
                                        top: 12,
                                        bottom: 12,
                                    })
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width((left_width - 28.0).max(120.0));
                                            if org_on {
                                                // Track toggle at the
                                                // right end of the
                                                // box's own top row
                                                // (placement ruling
                                                // 2026-11-30, option
                                                // B); disabled while
                                                // the editor is open,
                                                // as before. Its
                                                // labels' union rect
                                                // is captured so the
                                                // hit layer below
                                                // can carve it out.
                                                ui.horizontal(|ui| {
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add_enabled_ui(
                                                                light.note_edit.is_none(),
                                                                |ui| {
                                                                    let mine_resp = ui
                                                                        .selectable_label(
                                                                            light.note_mine,
                                                                            tr("我的备注"),
                                                                        );
                                                                    if mine_resp.clicked() {
                                                                        light.note_mine = true;
                                                                    }
                                                                    let official_resp = ui
                                                                        .selectable_label(
                                                                            !light.note_mine,
                                                                            tr("官方备注"),
                                                                        );
                                                                    if official_resp.clicked() {
                                                                        light.note_mine = false;
                                                                    }
                                                                    toggle_rect = Some(
                                                                        mine_resp
                                                                            .rect
                                                                            .union(official_resp.rect),
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                                ui.add_space(6.0);
                                            }
                                            if light.note_edit.is_some() {
                                                let resp = ui.add(
                                                    egui::TextEdit::multiline(
                                                        light
                                                            .note_edit
                                                            .as_mut()
                                                            .expect("note editor open"),
                                                    )
                                                    .desired_width(
                                                        (left_width - 28.0).max(120.0),
                                                    )
                                                    .desired_rows(4),
                                                );
                                                if light.note_edit_focus {
                                                    resp.request_focus();
                                                    light.note_edit_focus = false;
                                                }
                                                if resp.lost_focus() {
                                                    commit_note = true;
                                                }
                                            } else {
                                                // The read-only text
                                                // rides in a capped
                                                // scroll area so the
                                                // box keeps the
                                                // dragged height
                                                // however long the
                                                // note runs (notes
                                                // split, user ruling
                                                // 2026-12-03); the
                                                // mine-track hint
                                                // travels with it.
                                                egui::ScrollArea::vertical()
                                                    .id_salt("light_note_text")
                                                    .max_height(note_text_cap)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(if shown.is_empty() {
                                                                    "这一页暂无备注。"
                                                                } else {
                                                                    &shown
                                                                })
                                                                .size(13.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                            )
                                                            .wrap(),
                                                        );
                                                        if mine_track && light.my_note.is_none() {
                                                            ui.add_space(4.0);
                                                            ui.label(
                                                                egui::RichText::new(
                                                                    "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                                )
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_FAINT)),
                                                            );
                                                        }
                                                    });
                                            }
                                            if light.note_edit.is_some()
                                                && mine_track
                                                && light.my_note.is_none()
                                            {
                                                ui.add_space(4.0);
                                                ui.label(
                                                    egui::RichText::new(
                                                        "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                    )
                                                    .size(11.5)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                            }
                                            // Hold the box at the
                                            // dragged height when its
                                            // content runs shorter
                                            // (the frame's vertical
                                            // margins ride on top of
                                            // this floor).
                                            ui.set_min_height(
                                                (note_box_h - 24.0).max(0.0),
                                            );
                                        });
                                    });
                                // Whole-box hit layer for the note
                                // box (user ruling 2026-11-30,
                                // option B): laid over the frame's
                                // rect, so the padding ring,
                                // blank space beside/below the text
                                // and the mine-track hint line are
                                // live too — not just the text's
                                // layout rect. Editable: a
                                // double-click anywhere in the box
                                // opens the editor (a single click
                                // deliberately does nothing);
                                // read-only: hover explains why.
                                // Click/hover senses only — drags
                                // fall through to the page
                                // ScrollArea, so scrolling from
                                // inside the box still works. The
                                // in-box toggle's rect is carved
                                // out (placement ruling
                                // 2026-11-30): a single rect
                                // cannot have a hole, so the
                                // remaining surface is laid as up
                                // to four strips — above the
                                // toggle's band, the band's left
                                // and right remainders, and below
                                // the band — each its own
                                // interact under an indexed salt.
                                if light.note_edit.is_none() {
                                    let full_rect = note_frame.response.rect;
                                    let mut hit_rects: Vec<egui::Rect> = Vec::new();
                                    match toggle_rect {
                                        Some(t) => {
                                            let strips = [
                                                egui::Rect::from_min_max(
                                                    full_rect.min,
                                                    egui::pos2(full_rect.max.x, t.min.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(full_rect.min.x, t.min.y),
                                                    egui::pos2(t.min.x, t.max.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(t.max.x, t.min.y),
                                                    egui::pos2(full_rect.max.x, t.max.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(full_rect.min.x, t.max.y),
                                                    full_rect.max,
                                                ),
                                            ];
                                            for r in strips {
                                                if r.width() > 0.0 && r.height() > 0.0 {
                                                    hit_rects.push(r);
                                                }
                                            }
                                        }
                                        None => hit_rects.push(full_rect),
                                    }
                                    for (part, hit_rect) in hit_rects.iter().enumerate() {
                                        let box_resp = ui.interact(
                                            *hit_rect,
                                            ui.scope_id().with((
                                                "note_box_406",
                                                s(&light.version, "id"),
                                                light.slot,
                                                part,
                                            )),
                                            if editable {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if editable {
                                            if box_resp.double_clicked() {
                                                light.note_edit = Some(shown.clone());
                                                light.note_edit_focus = true;
                                            }
                                            let _ = box_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("双击编辑备注");
                                        } else if org_on {
                                            let _ = box_resp.on_hover_text(
                                                "官方备注只读；要记录个人备注，请切换到「我的备注」。",
                                            );
                                        } else {
                                            let _ = box_resp.on_hover_text(
                                                "此版本讲稿数据不完整，备注只读。",
                                            );
                                        }
                                    }
                                }
                                if commit_note {
                                    if org_on && light.note_mine {
                                        self.save_my_note(&mut light);
                                    } else {
                                        self.save_light_note(&mut light);
                                    }
                                }
                                } // notes split: end of the open-pane block (see the band above)
                                if let Some((zt, zd, zn, zver)) = &zh_orig {
                                    ui.add_space(10.0);
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width((left_width - 26.0).max(120.0));
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "中文原文对照（中文 {zver}）"
                                                    ))
                                                    .size(12.5)
                                                    .strong(),
                                                );
                                                ui.add_space(4.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(format!(
                                                            "中文原题：{zt}"
                                                        ))
                                                        .size(12.5)
                                                        .color(palette_color(TEXT_WEAK)),
                                                    )
                                                    .wrap(),
                                                );
                                                if !zd.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!(
                                                                "中文说明：{zd}"
                                                            ))
                                                            .size(12.5)
                                                            .color(palette_color(TEXT_FAINT)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                if !zn.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!(
                                                                "中文讲稿：{zn}"
                                                            ))
                                                            .size(12.5)
                                                            .color(palette_color(TEXT_FAINT)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            });
                                        });
                                }
                                // Page historical variants
                                // (fingerprint dedup phase 2,
                                // design §5.5): pages merged
                                // into the page on show, listed
                                // under the stage column with a
                                // per-variant restore. Loaded
                                // per page id like the personal
                                // note; a restore clears the key
                                // so the list reloads without
                                // the restored page.
                                let cur_page_id = light
                                    .version
                                    .get("pages")
                                    .and_then(|ps| ps.get(light.slot))
                                    .map(|p| s(p, "id"))
                                    .unwrap_or_default();
                                if !cur_page_id.is_empty()
                                    && light.variants_for.as_deref()
                                        != Some(cur_page_id.as_str())
                                {
                                    let loaded = self
                                        .call_work(
                                            "GET",
                                            &format!("/v1/pages/{cur_page_id}/variants"),
                                            None,
                                        )
                                        .ok()
                                        .and_then(|v| {
                                            v.get("variants")
                                                .and_then(|a| a.as_array())
                                                .cloned()
                                        });
                                    light.variants = Some(loaded.unwrap_or_default());
                                    light.variants_for = Some(cur_page_id.clone());
                                }
                                let variants = light.variants.clone().unwrap_or_default();
                                if !variants.is_empty() {
                                    ui.add_space(10.0);
                                    let mut restore: Option<String> = None;
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width((left_width - 26.0).max(120.0));
                                                ui.label(
                                                    egui::RichText::new(
                                                        "历史版本（含合并来的变体）",
                                                    )
                                                    .size(12.5)
                                                    .strong(),
                                                );
                                                ui.add_space(4.0);
                                                for var in &variants {
                                                    let vtitle = s(var, "title");
                                                    let vtitle = if vtitle.is_empty() {
                                                        "（无标题）"
                                                    } else {
                                                        vtitle.as_str()
                                                    };
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            egui::RichText::new(vtitle)
                                                                .size(12.5)
                                                                .color(palette_color(
                                                                    TEXT_MAIN,
                                                                )),
                                                        );
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Min,
                                                            ),
                                                            |ui| {
                                                                if ui
                                                                    .button("还原为独立页")
                                                                    .clicked()
                                                                {
                                                                    restore = Some(s(
                                                                        var,
                                                                        "loser_id",
                                                                    ));
                                                                }
                                                            },
                                                        );
                                                    });
                                                    let vorigin = s(var, "origin");
                                                    let merged = i(var, "created_ms");
                                                    let mut meta =
                                                        format!("合并于 {}", fmt_time(merged));
                                                    if !vorigin.is_empty() {
                                                        meta = format!(
                                                            "来源：{vorigin} · {meta}"
                                                        );
                                                    }
                                                    ui.label(
                                                        egui::RichText::new(meta)
                                                            .size(12.0)
                                                            .color(palette_color(TEXT_FAINT)),
                                                    );
                                                    ui.add_space(4.0);
                                                }
                                            });
                                        });
                                    if let Some(loser_id) = restore {
                                        match self.call_work(
                                            "POST",
                                            "/v1/pages/unmerge",
                                            Some(json!({ "loser_id": loser_id })),
                                        ) {
                                            Ok(_) => {
                                                light.variants_for = None;
                                                self.thumbs.clear();
                                                self.changed(Change::Units);
                                                self.msg = "已还原为独立页".into();
                                            }
                                            Err(e) => {
                                                self.msg = format!("还原失败：{e}")
                                            }
                                        }
                                    }
                                }
                            });

                            // ---- Right: .lb-side (fixed 300px, direct on APP_BG) ----
                            // Language modules (language module phase 1,
                            // PLAN §3): the rail is the module stack — a
                            // 语言 header with the add-language tool, then
                            // one module per language of the global list.
                            // A deck page has no language-bind panel: the
                            // column stays entirely empty rather than
                            // claiming 暂无其他语言版本 for a face that
                            // never had variants.
                            ui.vertical(|ui| {
                                ui.set_width(side_width);
                                let side_left = ui.cursor().min.x;
                                if rail_collapsed {
                                    // Folded rail (user ruling
                                    // 2026-12-03): only the
                                    // expand entry rides the
                                    // strip — every module face
                                    // below stays unrendered
                                    // until it reopens. The
                                    // click is recorded, not
                                    // applied; the epilogue
                                    // moves the App state.
                                    if ChromeIcons
                                        .tool(
                                            ui,
                                            ChromeIcon::ChevronLeft,
                                            "展开多语言栏",
                                            true,
                                            false,
                                            true,
                                        )
                                        .clicked()
                                    {
                                        rail_toggle = Some(false);
                                    }
                                    return;
                                }
                                if matches!(light.ctx, LightCtx::Deck { .. }) {
                                    return;
                                }
                                // The docked drawer (phase 2)
                                // replaces the module face in
                                // place while it matches this
                                // page — Deck lights never reach
                                // here (returned above).
                                if self
                                    .bind_drawer
                                    .as_ref()
                                    .is_some_and(|d| d.matches(&light))
                                {
                                    self.bind_drawer_sidebar(
                                        ui,
                                        &light,
                                        &mut drawer_acts,
                                    );
                                    return;
                                }
                                // ---- Rail header: 多语言 + 新增语言 ----
                                // Icon caliber (user ruling
                                // 2026-12-03): the header pair
                                // matches the language rows
                                // below — same 24x24 box on the
                                // same right edge of the 300px
                                // rail, same 6px group spacing,
                                // and a compensated glyph paint
                                // (tool_glyph at 16.0) that
                                // lands the pair's visible ink
                                // in the rows' band: the plus
                                // and chevron artwork carries
                                // more internal padding than
                                // the rows' split/swap art, so
                                // at the shared 14.0 paint the
                                // pair read a size smaller on
                                // the real device even though
                                // the boxes already agreed.
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("多语言").strong().size(14.5));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            // Rail fold button
                                            // (user ruling
                                            // 2026-12-03): sits
                                            // beside 新增语言 in
                                            // the same
                                            // right-to-left group;
                                            // the click is
                                            // recorded for the
                                            // epilogue like the
                                            // strip's expand
                                            // button. The pair's
                                            // seats were swapped
                                            // the same day (user
                                            // ruling 2026-12-03):
                                            // the fold is added
                                            // first here, so in
                                            // the right-to-left
                                            // group it takes the
                                            // far-right seat and
                                            // 新增语言 sits to its
                                            // left.
                                            if ChromeIcons
                                                .tool_glyph(
                                                    ui,
                                                    ChromeIcon::ChevronRight,
                                                    "折叠多语言栏",
                                                    true,
                                                    false,
                                                    true,
                                                    16.0,
                                                )
                                                .clicked()
                                            {
                                                rail_toggle = Some(true);
                                            }
                                            if ChromeIcons
                                                .tool_glyph(
                                                    ui,
                                                    ChromeIcon::Plus,
                                                    "新增语言",
                                                    true,
                                                    light.lang_menu_open,
                                                    true,
                                                    16.0,
                                                )
                                                .clicked()
                                            {
                                                light.lang_menu_open = !light.lang_menu_open;
                                            }
                                        },
                                    );
                                });
                                if light.lang_menu_open {
                                    // The add-language panel (D1/D2): the
                                    // unbound listed languages' bind door
                                    // above, plus a custom name. The
                                    // preset nine were removed (user
                                    // ruling 2026-12-03) — custom input
                                    // alone covers every language. #105
                                    // only ever adds — removal stays on
                                    // the settings page.
                                    ui.add_space(8.0);
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin {
                                            left: 10,
                                            right: 10,
                                            top: 10,
                                            bottom: 10,
                                        })
                                        .show(ui, |ui| {
                                            ui.set_width(side_width - 20.0);
                                            // Listed languages with
                                            // no module on the rail
                                            // (rail membership, user
                                            // ruling 2026-12-05:
                                            // bound only): nothing
                                            // bound in them, whether
                                            // or not the block holds
                                            // a version of theirs
                                            // (draft or published),
                                            // so this panel is their
                                            // bind door — a row carries the
                                            // module "+" gestures from
                                            // another seat (single
                                            // click, deferred, into
                                            // the #31 bind pick;
                                            // double click into the
                                            // #30 wall pick; user
                                            // ruling 2026-12-03);
                                            // once a binding lands,
                                            // the module appears.
                                            // Target languages the
                                            // list does not name get
                                            // the same rows appended
                                            // below — the block
                                            // holding their versions
                                            // must not strand them
                                            // without a door.
                                            let mut unbound_listed: Vec<(String, String)> =
                                                self.content_language_pairs()
                                                    .into_iter()
                                                    .filter(|(code, _)| {
                                                        *code != bind_cur_lang
                                                            && !modules
                                                                .iter()
                                                                .any(|m| &m.code == code)
                                                    })
                                                    .collect();
                                            for t in &light.targets {
                                                if lang_code_of(&t.lang) == bind_cur_lang
                                                    || modules
                                                        .iter()
                                                        .any(|m| m.code == t.lang)
                                                    || unbound_listed
                                                        .iter()
                                                        .any(|(c, _)| *c == t.lang)
                                                {
                                                    continue;
                                                }
                                                unbound_listed.push((
                                                    t.lang.clone(),
                                                    lang_display_name(&t.lang),
                                                ));
                                            }
                                            if !unbound_listed.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(tr("尚未绑定"))
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                );
                                                ui.add_space(4.0);
                                                for (code, name) in &unbound_listed {
                                                    let row = ui
                                                        .add(
                                                            egui::Button::new(format!(
                                                                "{} · {}",
                                                                name,
                                                                tr("去绑定")
                                                            ))
                                                            .min_size(egui::vec2(
                                                                side_width - 20.0,
                                                                26.0,
                                                            )),
                                                        )
                                                        .on_hover_text(tr(
                                                            "单击：从版本中选页绑定 · 双击：从模块墙选页",
                                                        ));
                                                    // The module "+"
                                                    // pattern from
                                                    // another seat (user
                                                    // ruling 2026-12-03):
                                                    // the second click
                                                    // of a double-click
                                                    // reports clicked()
                                                    // as well, so the
                                                    // double form is
                                                    // tested first — it
                                                    // cancels the pending
                                                    // single click and
                                                    // jumps to the #30
                                                    // wall pick at once.
                                                    // The single form
                                                    // registers the same
                                                    // deferred pending
                                                    // the module "+"
                                                    // uses; the light_ui
                                                    // epilogue fires the
                                                    // #31 jump at the
                                                    // deadline and closes
                                                    // this menu then. The
                                                    // menu stays open
                                                    // during the window —
                                                    // closing it on the
                                                    // first click would
                                                    // remove the row from
                                                    // the next frame and
                                                    // no second click
                                                    // could ever land on
                                                    // it.
                                                    if row.double_clicked() {
                                                        light.plus_pending = None;
                                                        bind_jump = Some((
                                                            code.clone(),
                                                            name.clone(),
                                                        ));
                                                        light.lang_menu_open = false;
                                                        plus_touched = true;
                                                    } else if row.clicked() {
                                                        let now =
                                                            ui.input(|inp| inp.time);
                                                        let window =
                                                            ui.ctx().options(|o| {
                                                                o.input_options
                                                                    .max_double_click_delay
                                                            });
                                                        light.plus_pending =
                                                            Some(PlusPending {
                                                                code: code.clone(),
                                                                name: name.clone(),
                                                                deadline: now + window,
                                                                page_index: light.index,
                                                                version_id: s(
                                                                    &light.version,
                                                                    "id",
                                                                ),
                                                            });
                                                        plus_touched = true;
                                                        ui.ctx().request_repaint_after(
                                                            std::time::Duration::from_secs_f64(
                                                                window,
                                                            ),
                                                        );
                                                    }
                                                }
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                            }
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut light.lang_input,
                                                    )
                                                    .hint_text("自定义语言名称")
                                                    .desired_width(side_width - 20.0 - 62.0),
                                                );
                                                if ui.button("添加").clicked() {
                                                    add_lang =
                                                        Some(light.lang_input.clone());
                                                }
                                            });
                                        });
                                }
                                // ---- Language modules ----
                                if modules.is_empty() {
                                    // The D5 residue: the hint survives
                                    // only when there is nothing on
                                    // the rail. Under bound-only
                                    // membership (user ruling
                                    // 2026-12-05) an empty rail means
                                    // nothing is bound yet — the block
                                    // may well hold other languages,
                                    // which then wait behind the
                                    // 新增语言 panel; the hint names
                                    // the binding state in that case,
                                    // and only a block with no other
                                    // language at all keeps the old
                                    // words.
                                    ui.add_space(10.0);
                                    let any_other = light
                                        .targets
                                        .iter()
                                        .any(|t| lang_code_of(&t.lang) != bind_cur_lang);
                                    ui.label(
                                        egui::RichText::new(if any_other {
                                            "尚无已绑定的语言"
                                        } else {
                                            "暂无其他语言版本"
                                        })
                                        .size(13.0)
                                        .color(palette_color(TEXT_FAINT)),
                                    );
                                }
                                for (mi, module) in modules.iter().enumerate() {
                                    if mi > 0 {
                                        // Module divider (spacing
                                        // ruling 2026-12-02): the
                                        // old 6 + separator + 6
                                        // stack, on top of the
                                        // retired action row's
                                        // trailing 8, left a ~36px
                                        // blank band between
                                        // modules. The hairline
                                        // stays; its band is
                                        // pinned to 2px, so the
                                        // whole gap is the
                                        // standing item_spacing
                                        // (5) + 2 + 5 = 12px —
                                        // the rail's own rhythm
                                        // (cross-source rows sit
                                        // 11px apart).
                                        ui.add(egui::Separator::default().spacing(2.0));
                                    }
                                    let module_top = ui.cursor().min.y;
                                    let bound_count = module.target.as_ref().map_or(0, |t| {
                                        // The count is the member
                                        // version's LIST length
                                        // (version-set model): the
                                        // language's list is the
                                        // member's whole page list,
                                        // so the status line counts
                                        // pages, never pairing rows.
                                        if rail_set_bound(&light.version, Some(t)) {
                                            i(&t.version, "page_count").max(0) as usize
                                        } else {
                                            0
                                        }
                                    });
                                    let status = match &module.target {
                                        None => tr("尚无此语言版本").to_string(),
                                        Some(_) if bound_count > 0 => {
                                            craft_i18n::fmt(
                                                tr("已绑 {bound_count} 页"),
                                                &[(
                                                    "bound_count",
                                                    bound_count.to_string().as_str(),
                                                )],
                                            )
                                        }
                                        Some(_) => tr("未绑定").to_string(),
                                    };
                                    // Name row (layout ruling
                                    // 2026-12-02): the language
                                    // name on the left; on the
                                    // same row at its right, the
                                    // module's two tool buttons —
                                    // the merged "+" and the
                                    // switch button. There is no
                                    // separate action row any
                                    // more: the retired 绑定 text
                                    // button's #31 bind pick is
                                    // the "+" single click
                                    // (deferred past the
                                    // double-click window), the
                                    // old "+" button's #30 wall
                                    // pick is the "+" double
                                    // click, and the switch
                                    // button (user ruling
                                    // 2026-12-02, replacing the
                                    // set-main star) swaps this
                                    // language onto the stage —
                                    // its jump and its no-target
                                    // disabling unchanged from
                                    // the star's. In the
                                    // right-to-left row the add
                                    // order is rightmost-first,
                                    // so the switch is added
                                    // first and the visual order
                                    // reads + then 切换.
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(&module.name)
                                                .strong()
                                                .size(14.5),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                // Icon form (user ruling
                                                // 2026-12-03): the switch
                                                // wears the Swap chrome
                                                // glyph; its name and tip
                                                // keep the text button's
                                                // words, so the disabled
                                                // state still names itself.
                                                if ChromeIcons
                                                    .tool_with_tip(
                                                        ui,
                                                        ChromeIcon::Swap,
                                                        "切换",
                                                        "切换到此语言显示",
                                                        module.target.is_some(),
                                                        false,
                                                        true,
                                                    )
                                                    .clicked()
                                                {
                                                    set_main = Some(module.code.clone());
                                                }
                                                let plus = ChromeIcons.tool_with_tip(
                                                    ui,
                                                    ChromeIcon::Plus,
                                                    "选页绑定",
                                                    "单击：从版本中选页绑定 · 双击：从模块墙选页",
                                                    true,
                                                    false,
                                                    true,
                                                );
                                                // The second click of a
                                                // double-click reports
                                                // clicked() as well, so
                                                // the double form is
                                                // tested first (the
                                                // toolbar tabs' standing
                                                // pattern): it cancels
                                                // the pending single
                                                // click and jumps to
                                                // the #30 wall pick at
                                                // once.
                                                if plus.double_clicked() {
                                                    light.plus_pending = None;
                                                    bind_jump = Some((
                                                        module.code.clone(),
                                                        module.name.clone(),
                                                    ));
                                                    plus_touched = true;
                                                } else if plus.clicked() {
                                                    // Deferred commit:
                                                    // the #31 bind pick
                                                    // waits out the
                                                    // fork's double-click
                                                    // window, read live
                                                    // from the context
                                                    // options so the two
                                                    // can never drift
                                                    // apart. The light_ui
                                                    // epilogue governs
                                                    // the pending item
                                                    // from here (fire /
                                                    // retire); this
                                                    // repaint request
                                                    // guarantees a frame
                                                    // at the deadline.
                                                    let now = ui.input(|inp| inp.time);
                                                    let window = ui.ctx().options(|o| {
                                                        o.input_options.max_double_click_delay
                                                    });
                                                    light.plus_pending = Some(PlusPending {
                                                        code: module.code.clone(),
                                                        name: module.name.clone(),
                                                        deadline: now + window,
                                                        page_index: light.index,
                                                        version_id: s(&light.version, "id"),
                                                    });
                                                    plus_touched = true;
                                                    ui.ctx().request_repaint_after(
                                                        std::time::Duration::from_secs_f64(window),
                                                    );
                                                }
                                                // Split-out (user ruling
                                                // 2026-12-03): this
                                                // module's whole
                                                // language line becomes
                                                // a module of its own.
                                                // Added last in the
                                                // right-to-left row, so
                                                // the visual order reads
                                                // 拆出, +, 切换. Greyed
                                                // with its reason when
                                                // the block is down to
                                                // one language line.
                                                let can_split = matches!(
                                                    light.ctx,
                                                    LightCtx::Unit
                                                ) && split_line_count >= 2;
                                                if ChromeIcons
                                                    .tool_with_tip(
                                                        ui,
                                                        ChromeIcon::Split,
                                                        "拆出",
                                                        if can_split {
                                                            "拆出为独立模块"
                                                        } else {
                                                            "只剩一种语言，无法拆出"
                                                        },
                                                        can_split,
                                                        false,
                                                        true,
                                                    )
                                                    .clicked()
                                                {
                                                    split_out = Some((
                                                        module.code.clone(),
                                                        module.name.clone(),
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                    // The module's status line
                                    // rides under the name row
                                    // (layout ruling 2026-12-02):
                                    // no longer right-aligned on
                                    // the name row, and never on
                                    // the buttons' line.
                                    ui.label(
                                        egui::RichText::new(status)
                                            .size(12.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                    match &module.target {
                                        Some(t) => {
                                            // Status line to first
                                            // card: the rail's
                                            // standing 6px step (11px
                                            // with item_spacing).
                                            ui.add_space(6.0);
                                            let target = t.clone();
                                            let target_id = s(&target.version, "id");
                                            let pages =
                                                i(&target.version, "page_count").max(0) as usize;
                                            for slot in 0..pages {
                                                if slot > 0 {
                                                    ui.add_space(6.0);
                                                }
                                                // The standard card itself
                                                // (user ruling 2026-12-03):
                                                // the rail's module cards
                                                // assemble through
                                                // App::std_card like every
                                                // wall — its cover slot
                                                // paints the bound page
                                                // itself (cover_page =
                                                // slot), the tag row is
                                                // the shared card_tag_row,
                                                // and the selection rides
                                                // the spec's selected
                                                // stroke, anchor-checked
                                                // exactly as the retired
                                                // SEL_BG wash was (the
                                                // selection names the
                                                // stage page it was made
                                                // against; paging retires
                                                // it silently). Bound-ness
                                                // no longer reads from
                                                // the stroke: it shows in
                                                // the chips (the corner
                                                // unbind button is gone,
                                                // user ruling 2026-12-03
                                                // — unbinding is the
                                                // rail-foot drag zone
                                                // only).
                                                let card_title =
                                                    page_title(&target.version, slot);
                                                let card_selected = light
                                                    .module_sel
                                                    .as_ref()
                                                    .is_some_and(
                                                        |(av, aslot, tv, tslot)| {
                                                            av == &s(&light.version, "id")
                                                                && *aslot
                                                                    == light.slot as i64
                                                                && tv == &target_id
                                                                && *tslot == slot as i64
                                                        },
                                                    );
                                                let cand_desc =
                                                    page_desc(&target.version, slot);
                                                let card_resp = self.std_card(
                                                    ui,
                                                    StdCard {
                                                        width: side_width - 2.0,
                                                        min_height: 0.0,
                                                        title: &card_title,
                                                        cover: &target_id,
                                                        cover_page: slot,
                                                        selected: card_selected,
                                                        scope: None,
                                                        variant: CardVariant::Normal,
                                                    },
                                                    |_app, ui| {
                                                        if !cand_desc.is_empty() {
                                                            card_tag_row(ui, None, |ui| {
                                                                chip(
                                                                    ui,
                                                                    &desc_line(
                                                                        &cand_desc,
                                                                        26,
                                                                    ),
                                                                    palette_color(
                                                                        ACCENT_DEEP,
                                                                    ),
                                                                    CHIP_BLUE_BG,
                                                                );
                                                            });
                                                        }
                                                    },
                                                );
                                                let card_rect = card_resp.response.rect;
                                                // No corner unbind button
                                                // (user ruling 2026-12-03):
                                                // the × that used to ride
                                                // a bound card's cover is
                                                // retired — unbinding a
                                                // module card is the
                                                // long-press drag to the
                                                // rail-foot zone only,
                                                // the same `unbind` local
                                                // the resolve pass feeds.
                                                // Whole-card click selects the card
                                                // and, on an unbound card, binds.
                                                // While a drag press is armed the release
                                                // belongs to the resolve pass, not to this
                                                // click (drag-bind design §三).
                                                if card_rect.is_positive()
                                                    && !rail_drag_armed
                                                    && ui.input(|inp| {
                                                        inp.pointer.primary_clicked()
                                                    })
                                                {
                                                    if let Some(pos) =
                                                        ui.input(|inp| inp.pointer.interact_pos())
                                                    {
                                                        if card_rect.contains(pos) {
                                                            // Every card click
                                                            // lands on the
                                                            // module's card
                                                            // selection — the
                                                            // thumbnail takes
                                                            // the same click
                                                            // the card does
                                                            // (user ruling
                                                            // 2026-12-02). An
                                                            // unbound card's
                                                            // bind rides along
                                                            // exactly as
                                                            // before; a bound
                                                            // card's click,
                                                            // previously a
                                                            // silent no-op,
                                                            // now selects.
                                                            select_card = Some((
                                                                target_id.clone(),
                                                                slot as i64,
                                                            ));
                                                        }
                                                    }
                                                }
                                                // Rail drag press (the shared
                                                // drag machine, in the
                                                // CardPress discipline; user
                                                // ruling 2026-12-03): a
                                                // primary press starting
                                                // anywhere on the card — its
                                                // thumbnail or its body —
                                                // becomes a candidate
                                                // RailPress; the
                                                // shared long-press gate arms
                                                // it after 0.25s, and the
                                                // resolve pass after the
                                                // render settles the drop.
                                                // The click path above stays
                                                // as it was — an armed
                                                // release is owned by the
                                                // resolve pass.
                                                if light.rail_press.is_none()
                                                    && card_rect.is_positive()
                                                    && ui.input(|inp| {
                                                        inp.pointer.primary_pressed()
                                                    })
                                                {
                                                    if let Some(origin) =
                                                        ui.input(|inp| inp.pointer.press_origin())
                                                    {
                                                        if card_rect.contains(origin) {
                                                            let now = ui.input(|inp| inp.time);
                                                            light.rail_press = Some(RailPress {
                                                                drag: RailDrag::Bind {
                                                                    from_version_id: s(
                                                                        &light.version,
                                                                        "id",
                                                                    ),
                                                                    from_slot: light.slot as i64,
                                                                    to_version_id: target_id
                                                                        .clone(),
                                                                    to_slot: slot as i64,
                                                                    lang: module.code.clone(),
                                                                    bound: true,
                                                                    occupied: false,
                                                                },
                                                                title: card_title.clone(),
                                                                gate: LongPressGate::start(
                                                                    now, origin,
                                                                ),
                                                                grab: origin
                                                                    - card_rect.min,
                                                                size: card_rect.size(),
                                                            });
                                                        }
                                                    }
                                                }
                                                card_hits.push(BindCardHit {
                                                    to_version_id: target_id.clone(),
                                                    to_slot: slot as i64,
                                                    card_rect,
                                                    exact: true,
                                                });
                                            }
                                        }
                                        None => {
                                            // No version in this language
                                            // yet: the module is its
                                            // name row and status line
                                            // only.
                                        }
                                    }
                                    let module_bottom = ui.cursor().min.y;
                                    module_rects.push((
                                        module.code.clone(),
                                        egui::Rect::from_min_max(
                                            egui::pos2(side_left, module_top),
                                            egui::pos2(side_left + side_width, module_bottom),
                                        ),
                                    ));
                                }
                                // Cross-source bound rows (phase
                                // 2): pages bound to this page
                                // from other blocks, grouped by
                                // their own language below the
                                // modules.
                                self.cross_bound_section(
                                    ui,
                                    &mut light,
                                    &mut unbind,
                                    &mut select_card,
                                    &mut card_hits,
                                    rail_drag_armed,
                                    &mut cross_groups,
                                    &mut cross_hits,
                                    &mut cross_acts,
                                );
                            });
                        });
                    });
            });

        // Rail collapse toggle (user ruling 2026-12-03):
        // the render pass only recorded the click; the App
        // state and its persisted copy move here, so the
        // next frame lays out with the new rail width.
        if let Some(collapsed) = rail_toggle {
            self.light_rail_collapsed = collapsed;
            save_light_rail_collapsed(collapsed);
        }

        // ---- Rail drag resolve (the shared drag machine,
        // in the #30 wall's form; user ruling 2026-12-03) ----
        // One press type for both rail card families
        // (RailPress, drag.rs): the gate advances here, after
        // the rail rendered (the cards created the press
        // during the render). On Arm the RailCardDrag payload
        // is set and kept warm every frame, the content wall's
        // CardDrag discipline; Escape is routed by the overlay
        // stack (main.rs) — an armed rail drag takes the Esc
        // and only the drag dies, never the light under it.
        // An armed release settles the drop against the
        // geometry this frame collected: the stage and the
        // press's own-language module for a bind, the
        // rail-foot unbind zone for a bound card, another
        // language group / module for a re-bind, the home
        // group for a re-order. The anchor is the press's
        // snapshot from the drag-start frame: the current page
        // may have been flipped mid-drag; the drop still
        // names the page the drag started from. An unarmed
        // release was a click; the click paths already handled
        // it during the render. Nothing paints before the gate
        // arms — a resting press is not a drag yet (the walls'
        // discipline; the retired rail passes painted their
        // whole theatre on a mere hold).
        if light.rail_press.is_some() {
            let released = ui.input(|inp| inp.pointer.primary_released());
            let mut press = light.rail_press.take().unwrap();
            let mut keep = false;
            if released {
                if press.gate.armed {
                    let pos = ui.input(|inp| inp.pointer.interact_pos());
                    match &press.drag {
                        RailDrag::Bind {
                            from_version_id,
                            from_slot,
                            to_version_id,
                            to_slot,
                            lang,
                            bound,
                            ..
                        } => {
                            // A bound drag from a language
                            // module card is a SET gesture now
                            // (version-set model): its target
                            // version is one of the light's own
                            // module targets. The rail-foot
                            // zone unbinds the VERSION (it
                            // leaves the set by number); a drop
                            // back inside its own module
                            // reorders the member's page list.
                            // A bound drag whose target is NOT
                            // a module target is the cross
                            // section's card — it still carries
                            // a borrowing ROW, and its zone
                            // drop deletes that row exactly as
                            // before.
                            let is_member = light
                                .targets
                                .iter()
                                .any(|t| s(&t.version, "id") == *to_version_id);
                            if *bound && is_member {
                                if let Some(pos) = pos {
                                    let mut in_zone = false;
                                    if let Some((zx, zw, zb)) = side_zone {
                                        let zone = egui::Rect::from_min_max(
                                            egui::pos2(zx, zb - 44.0),
                                            egui::pos2(zx + zw, zb - 8.0),
                                        );
                                        in_zone = zone.contains(pos);
                                    }
                                    if in_zone {
                                        unbind_version =
                                            Some(to_version_id.clone());
                                    } else {
                                        let own_module = module_rects
                                            .iter()
                                            .find(|(code, _)| code == lang)
                                            .map(|(_, r)| *r);
                                        if own_module
                                            .is_some_and(|r| r.contains(pos))
                                        {
                                            let from = *to_slot as usize;
                                            let hits: Vec<&BindCardHit> =
                                                card_hits
                                                    .iter()
                                                    .filter(|h| {
                                                        h.to_version_id
                                                            == *to_version_id
                                                    })
                                                    .collect();
                                            let new_idx = hits
                                                .iter()
                                                .enumerate()
                                                .filter(|(i2, h)| {
                                                    *i2 != from
                                                        && h.card_rect.center().y
                                                            < pos.y
                                                })
                                                .count();
                                            if new_idx != from {
                                                rail_reorder = Some((
                                                    to_version_id.clone(),
                                                    from,
                                                    new_idx,
                                                ));
                                            }
                                        }
                                    }
                                }
                            } else if *bound {
                                if let (Some(pos), Some((zx, zw, zb))) =
                                    (pos, side_zone)
                                {
                                    let zone = egui::Rect::from_min_max(
                                        egui::pos2(zx, zb - 44.0),
                                        egui::pos2(zx + zw, zb - 8.0),
                                    );
                                    if zone.contains(pos) {
                                        let probe = PageBindingRequest {
                                            unit_id: light.unit_id.clone(),
                                            from_version_id: from_version_id
                                                .clone(),
                                            from_slot: *from_slot,
                                            to_version_id: to_version_id.clone(),
                                            to_slot: *to_slot,
                                        };
                                        if let Some(row) =
                                            exact_binding(&light.bindings, &probe)
                                        {
                                            unbind = Some(row);
                                        }
                                    }
                                }
                            } else if let Some(pos) = pos {
                                let own_module = module_rects
                                    .iter()
                                    .find(|(code, _)| code == lang)
                                    .map(|(_, r)| *r);
                                if stage_rect.contains(pos)
                                    || own_module.is_some_and(|r| r.contains(pos))
                                {
                                    drag_request = Some(PageBindingRequest {
                                        unit_id: light.unit_id.clone(),
                                        from_version_id: from_version_id.clone(),
                                        from_slot: *from_slot,
                                        to_version_id: to_version_id.clone(),
                                        to_slot: *to_slot,
                                    });
                                }
                            }
                        }
                        RailDrag::Cross {
                            binding_id,
                            group,
                            ..
                        } => {
                            if let Some(pos) = pos {
                                // Drop targets: the cross
                                // groups themselves, and the
                                // language modules above them
                                // — a cross card dropped on a
                                // language module re-binds to
                                // that language exactly as if it
                                // had landed on the language's
                                // cross group (the two are one
                                // language's two faces in this
                                // rail; cross cards participate
                                // with full rights, user ruling
                                // 2026-12-02 22:35). The home
                                // cross group is the re-order
                                // landing; the home language's
                                // module is a plain return
                                // (no-op).
                                let over_group = cross_groups
                                    .iter()
                                    .find(|(_, r)| r.contains(pos))
                                    .map(|(g, _)| g.clone());
                                let over_module = module_rects
                                    .iter()
                                    .find(|(_, r)| r.contains(pos))
                                    .map(|(g, _)| g.clone());
                                let home =
                                    over_group.as_deref() == Some(group.as_str());
                                let target = over_group
                                    .filter(|g| g != group)
                                    .or_else(|| {
                                        over_module.filter(|c| c != group)
                                    });
                                if home {
                                    // Re-order inside the
                                    // group: the insertion
                                    // index counts the group's
                                    // OTHER cards whose centers
                                    // sit above the pointer
                                    // (the hits ride in display
                                    // order), then the group's
                                    // sorts are rewritten
                                    // whole — one meta write,
                                    // one undo entry.
                                    let group_hits: Vec<&CrossCardHit> =
                                        cross_hits
                                            .iter()
                                            .filter(|h| h.group == *group)
                                            .collect();
                                    let old_idx = group_hits
                                        .iter()
                                        .position(|h| {
                                            h.binding_id == *binding_id
                                        });
                                    if let Some(old_idx) = old_idx {
                                        let new_idx = group_hits
                                            .iter()
                                            .enumerate()
                                            .filter(|(i2, h)| {
                                                *i2 != old_idx
                                                    && h.card_rect.center().y
                                                        < pos.y
                                            })
                                            .count();
                                        if new_idx != old_idx {
                                            let mut order: Vec<String> =
                                                group_hits
                                                    .iter()
                                                    .map(|h| {
                                                        h.binding_id.clone()
                                                    })
                                                    .collect();
                                            let moved = order.remove(old_idx);
                                            order.insert(new_idx, moved);
                                            let changes: Vec<(
                                                String,
                                                Option<String>,
                                                Option<i64>,
                                            )> = order
                                                .iter()
                                                .enumerate()
                                                .map(|(i2, bid)| {
                                                    (
                                                        bid.clone(),
                                                        None,
                                                        Some(
                                                            ((i2 + 1) * 1024)
                                                                as i64,
                                                        ),
                                                    )
                                                })
                                                .collect();
                                            if self.apply_binding_meta(
                                                &light.unit_id,
                                                &changes,
                                                "绑定排序",
                                            ) {
                                                self.msg =
                                                    tr("已调整绑定顺序")
                                                        .to_string();
                                                self.refresh_light_bindings(
                                                    &mut light,
                                                );
                                            }
                                        }
                                    }
                                } else if let Some(target_group) = target {
                                    // Re-bind: attribution
                                    // becomes the drop group;
                                    // the row lands at the
                                    // group's end.
                                    let max_sort = cross_hits
                                        .iter()
                                        .filter(|h| h.group == target_group)
                                        .filter_map(|h| {
                                            light.bindings.iter().find(|b| {
                                                s(b, "id") == h.binding_id
                                            })
                                        })
                                        .map(|b| i(b, "sort"))
                                        .max()
                                        .unwrap_or(0);
                                    let changes = vec![(
                                        binding_id.clone(),
                                        Some(target_group.clone()),
                                        Some(max_sort + 1024),
                                    )];
                                    if self.apply_binding_meta(
                                        &light.unit_id,
                                        &changes,
                                        "换绑",
                                    ) {
                                        self.msg = craft_i18n::fmt(
                                            tr("已换绑到{lang}。"),
                                            &[(
                                                "lang",
                                                &lang_display_name(
                                                    &target_group,
                                                ),
                                            )],
                                        );
                                        self.refresh_light_bindings(&mut light);
                                    }
                                }
                            }
                        }
                    }
                }
                // An unarmed release was a click; the click
                // paths already handled it during the render.
            } else {
                match press.gate.update(ui.ctx()) {
                    LongPressStep::Cancel => {}
                    LongPressStep::Arm | LongPressStep::Keep => {
                        keep = true;
                    }
                }
            }
            if keep {
                if press.gate.armed {
                    // The payload rides from the arm on, kept
                    // warm every frame (the content wall's
                    // CardDrag discipline).
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        RailCardDrag {
                            drag: press.drag.clone(),
                        },
                    );
                    // Paint the drag in the shared inks, and
                    // only once armed: the source card dims
                    // (the walls' dragged-set dim), the
                    // hovered target wears the folder drop's
                    // dashed frame, the home group shows its
                    // insertion seam, the unbind zone announces
                    // itself at the rail's foot for a bound
                    // source, and the ghost is the shared drag
                    // ghost (drag_ghost_rect + paint_drag_ghost
                    // — the pressed card's size and grip, its
                    // title, no count line: a rail drag always
                    // carries the one pressed card).
                    let pos = ui.input(|inp| inp.pointer.interact_pos());
                    let painter = ui.painter().clone();
                    let dim =
                        egui::Color32::from_rgba_unmultiplied(10, 10, 14, 153);
                    match &press.drag {
                        RailDrag::Bind {
                            to_version_id,
                            to_slot,
                            ..
                        } => {
                            if let Some(hit) = card_hits.iter().find(|h| {
                                &h.to_version_id == to_version_id
                                    && h.to_slot == *to_slot
                            }) {
                                painter.rect_filled(hit.card_rect, 6.0, dim);
                            }
                        }
                        RailDrag::Cross { binding_id, .. } => {
                            if let Some(hit) = cross_hits
                                .iter()
                                .find(|h| &h.binding_id == binding_id)
                            {
                                painter.rect_filled(hit.card_rect, 6.0, dim);
                            }
                        }
                    }
                    if let Some(pos) = pos {
                        let dashed = |r: egui::Rect| {
                            let r = r.shrink(0.5);
                            let corners = [
                                r.left_top(),
                                r.right_top(),
                                r.right_bottom(),
                                r.left_bottom(),
                                r.left_top(),
                            ];
                            for shape in egui::Shape::dashed_line(
                                &corners,
                                egui::Stroke::new(1.0, ACCENT),
                                5.0,
                                4.0,
                            ) {
                                painter.add(shape);
                            }
                        };
                        match &press.drag {
                            RailDrag::Bind { lang, bound, .. } => {
                                if *bound {
                                    if let Some((zx, zw, zb)) = side_zone {
                                        let zone = egui::Rect::from_min_max(
                                            egui::pos2(zx, zb - 44.0),
                                            egui::pos2(zx + zw, zb - 8.0),
                                        );
                                        let hover = zone.contains(pos);
                                        if hover {
                                            painter.rect_filled(
                                                zone,
                                                6.0,
                                                palette_color(ROSE)
                                                    .gamma_multiply(0.10),
                                            );
                                            painter.rect_stroke(
                                                zone,
                                                6.0,
                                                egui::Stroke::new(
                                                    1.5,
                                                    palette_color(ROSE),
                                                ),
                                                egui::StrokeKind::Inside,
                                            );
                                        } else {
                                            let r = zone.shrink(0.5);
                                            let corners = [
                                                r.left_top(),
                                                r.right_top(),
                                                r.right_bottom(),
                                                r.left_bottom(),
                                                r.left_top(),
                                            ];
                                            for shape in
                                                egui::Shape::dashed_line(
                                                    &corners,
                                                    egui::Stroke::new(
                                                        1.0,
                                                        palette_color(TEXT_WEAK),
                                                    ),
                                                    5.0,
                                                    4.0,
                                                )
                                            {
                                                painter.add(shape);
                                            }
                                        }
                                        painter.text(
                                            zone.center(),
                                            egui::Align2::CENTER_CENTER,
                                            if hover {
                                                "松开：解除绑定"
                                            } else {
                                                "拖到这里解除绑定"
                                            },
                                            egui::FontId::proportional(12.5),
                                            if hover {
                                                palette_color(ROSE)
                                            } else {
                                                palette_color(TEXT_WEAK)
                                            },
                                        );
                                    }
                                } else if stage_rect.contains(pos) {
                                    dashed(stage_rect);
                                } else if let Some((_, r)) =
                                    module_rects.iter().find(|(code, r)| {
                                        code == lang && r.contains(pos)
                                    })
                                {
                                    dashed(*r);
                                }
                            }
                            RailDrag::Cross {
                                binding_id,
                                group,
                                ..
                            } => {
                                if let Some((g, r)) = cross_groups
                                    .iter()
                                    .find(|(_, r)| r.contains(pos))
                                {
                                    if g == group {
                                        // The insertion seam
                                        // inside the home group,
                                        // at the position the
                                        // release would take —
                                        // the seam ink of
                                        // paint_drag_seam's
                                        // horizontal branch (a
                                        // vertical stack has no
                                        // vertical seam).
                                        let group_hits: Vec<&CrossCardHit> =
                                            cross_hits
                                                .iter()
                                                .filter(|h| h.group == *group)
                                                .collect();
                                        if let Some(old_idx) =
                                            group_hits.iter().position(|h| {
                                                h.binding_id == *binding_id
                                            })
                                        {
                                            let others: Vec<&&CrossCardHit> =
                                                group_hits
                                                    .iter()
                                                    .enumerate()
                                                    .filter(|(i2, _)| {
                                                        *i2 != old_idx
                                                    })
                                                    .map(|(_, h)| h)
                                                    .collect();
                                            let new_idx = others
                                                .iter()
                                                .filter(|h| {
                                                    h.card_rect.center().y < pos.y
                                                })
                                                .count();
                                            if new_idx != old_idx
                                                && !others.is_empty()
                                            {
                                                let seam_y = if new_idx == 0 {
                                                    others[0].card_rect.top()
                                                        - 3.0
                                                } else if new_idx
                                                    >= others.len()
                                                {
                                                    others[others.len() - 1]
                                                        .card_rect
                                                        .bottom()
                                                        + 3.0
                                                } else {
                                                    (others[new_idx - 1]
                                                        .card_rect
                                                        .bottom()
                                                        + others[new_idx]
                                                            .card_rect
                                                            .top())
                                                        / 2.0
                                                };
                                                painter.rect_filled(
                                                    egui::Rect::from_min_max(
                                                        egui::pos2(
                                                            r.left() + 2.0,
                                                            seam_y - 1.0,
                                                        ),
                                                        egui::pos2(
                                                            r.right() - 2.0,
                                                            seam_y + 1.0,
                                                        ),
                                                    ),
                                                    1.0,
                                                    ACCENT,
                                                );
                                            }
                                        }
                                    } else {
                                        dashed(*r);
                                    }
                                } else if let Some((_, r)) =
                                    module_rects.iter().find(|(code, r)| {
                                        code != group && r.contains(pos)
                                    })
                                {
                                    dashed(*r);
                                }
                            }
                        }
                        let ghost = drag_ghost_rect(
                            pos,
                            press.grab,
                            press.size,
                            ui.clip_rect(),
                        );
                        paint_drag_ghost(ui, ghost, &press.title, 1);
                    }
                }
                light.rail_press = Some(press);
            }
        }

        // ---- #105 drawer settlement (phase 2) ----
        if open_drawer {
            self.bind_drawer = Some(BindDrawerState::new(
                light.unit_id.clone(),
                s(&light.version, "id"),
                light.slot as i64,
            ));
        }
        if drawer_acts.close {
            self.bind_drawer = None;
        }
        let mut drawer_bind: Vec<DrawerPageRef> = drawer_acts.bind;
        // An armed drawer drag: paint the stage feedback and
        // the ghost, and settle the drop against the stage
        // rect captured this frame. The drag set and the
        // press ride out of the drawer state first, so the
        // thumbnail cache can be borrowed freely.
        let drag_view = self.bind_drawer.as_ref().and_then(|d| {
            d.drag
                .as_ref()
                .map(|set| (set.clone(), d.press.clone()))
        });
        if let Some((set, press)) = drag_view {
            let painter = ui.painter().clone();
            match ui.input(|i| i.pointer.interact_pos()) {
                Some(pos) => {
                    let over_stage =
                        stage_rect.is_positive() && stage_rect.contains(pos);
                    if over_stage {
                        painter.rect_filled(
                            stage_rect,
                            6.0,
                            egui::Color32::from_rgba_unmultiplied(
                                ACCENT.r(),
                                ACCENT.g(),
                                ACCENT.b(),
                                26,
                            ),
                        );
                        painter.rect_stroke(
                            stage_rect,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                        let label = if set.len() > 1 {
                            format!("松开：绑定所选 {} 页到当前页", set.len())
                        } else {
                            "松开：绑定到当前页".to_string()
                        };
                        let font = egui::FontId::new(
                            12.5,
                            egui::FontFamily::Proportional,
                        );
                        let galley = painter.layout_no_wrap(
                            label,
                            font,
                            palette_color(ACCENT),
                        );
                        let chip_size = galley.size() + egui::vec2(20.0, 12.0);
                        let chip_rect = egui::Rect::from_center_size(
                            egui::pos2(
                                stage_rect.center().x,
                                stage_rect.max.y - 14.0 - chip_size.y / 2.0,
                            ),
                            chip_size,
                        );
                        painter.rect_filled(
                            chip_rect,
                            6.0,
                            palette_color(PANEL_BG),
                        );
                        painter.galley(
                            chip_rect.min + egui::vec2(10.0, 6.0),
                            galley,
                            palette_color(ACCENT),
                        );
                    } else if stage_rect.is_positive() {
                        let corners = [
                            stage_rect.min,
                            egui::pos2(stage_rect.max.x, stage_rect.min.y),
                            stage_rect.max,
                            egui::pos2(stage_rect.min.x, stage_rect.max.y),
                            stage_rect.min,
                        ];
                        for shape in egui::Shape::dashed_line(
                            &corners,
                            egui::Stroke::new(1.0, ACCENT),
                            5.0,
                            4.0,
                        ) {
                            painter.add(shape);
                        }
                    }
                    // The ghost: the first page's real
                    // thumbnail, alpha 205, 1.5px accent
                    // stroke — the #31 wall's ghost verbatim
                    // (drag design §7), with the group count
                    // as a corner chip.
                    if let Some(first) = set.first() {
                        let size = press
                            .as_ref()
                            .map(|p| p.size)
                            .unwrap_or(egui::vec2(180.0, 101.0));
                        let grab = press
                            .as_ref()
                            .map(|p| p.grab)
                            .unwrap_or(size * 0.5);
                        let ghost =
                            egui::Rect::from_min_size(pos - grab, size);
                        if let Some(tex) =
                            self.thumb(&first.version_id, first.slot)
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
                        if set.len() > 1 {
                            let font = egui::FontId::new(
                                12.5,
                                egui::FontFamily::Proportional,
                            );
                            let galley = painter.layout_no_wrap(
                                format!("共 {} 页", set.len()),
                                font,
                                palette_color(ACCENT),
                            );
                            let chip_size =
                                galley.size() + egui::vec2(16.0, 8.0);
                            let chip_rect = egui::Rect::from_min_max(
                                ghost.max - chip_size,
                                ghost.max,
                            );
                            painter.rect_filled(
                                chip_rect,
                                6.0,
                                palette_color(PANEL_BG),
                            );
                            painter.galley(
                                chip_rect.min + egui::vec2(8.0, 4.0),
                                galley,
                                palette_color(ACCENT),
                            );
                        }
                    }
                    if ui.input(|i| i.pointer.primary_released()) {
                        if over_stage {
                            drawer_bind.extend(set);
                        }
                        if let Some(d) = &mut self.bind_drawer {
                            d.drag = None;
                            d.press = None;
                        }
                    }
                }
                None => {
                    if !ui.input(|i| i.pointer.primary_down()) {
                        if let Some(d) = &mut self.bind_drawer {
                            d.drag = None;
                            d.press = None;
                        }
                    }
                }
            }
        }
        if !drawer_bind.is_empty() {
            // Every bind lands on the drawer's anchor snapshot
            // (drag design §3.2), never on a page the light
            // may have moved to in the meantime.
            let (from_version_id, from_slot) = self
                .bind_drawer
                .as_ref()
                .map(|d| (d.from_version_id.clone(), d.from_slot))
                .unwrap_or_else(|| (s(&light.version, "id"), light.slot as i64));
            let mut landed = 0usize;
            for page in &drawer_bind {
                let request = CrossBindingRequest {
                    unit_id: light.unit_id.clone(),
                    from_version_id: from_version_id.clone(),
                    from_slot,
                    to_version_id: page.version_id.clone(),
                    to_slot: page.slot as i64,
                    to_page_id: page.page_id.clone(),
                    to_lang: page.lang.clone(),
                    to_unit_name: page.unit_name.clone(),
                };
                if self.apply_cross_page_binding(&request) {
                    landed += 1;
                }
            }
            if landed > 1 {
                self.msg = format!("已绑定 {landed} 页到当前页。");
            }
            if landed > 0 {
                // Refresh the light's own binding rows from
                // the store (the Unit-frame backfill below
                // only speaks for the frame's unit face; the
                // drawer also serves Plain lights).
                if let Ok(v) = self.call_work(
                    "GET",
                    &format!("/v1/units/{}/page-bindings", light.unit_id),
                    None,
                ) {
                    light.bindings =
                        v["bindings"].as_array().cloned().unwrap_or_default();
                }
                if let Some(d) = &mut self.bind_drawer {
                    d.selected.clear();
                    d.anchor = None;
                }
            }
        }

        // Merged "+" pending commit (user ruling
        // 2026-12-02; unbound panel rows joined the same
        // pending 2026-12-03): a module "+" or an unbound
        // panel row single click registered
        // a deferred #31 bind jump in the render pass; this
        // governor is its only consumer. Frames where a "+"
        // was clicked (plus_touched) stand down — the
        // render pass already wrote the pending item's new
        // state (a fresh item, or none after a double
        // click). On any other frame the item fires only
        // when its deadline has passed AND the frame's
        // final state still matches the click's context;
        // every other gesture retires it silently instead:
        // Esc pressed this frame; any other click this
        // frame (another module's "+" replaces it by
        // re-registering — the plus_touched path above;
        // the star, a card, the stage, empty space — any
        // click at all retires it); the page flipped since
        // the click (index / version no longer the
        // click's); a drag-bind press in flight; the
        // click's seat vanished (the module left the
        // rail, or the panel language was removed or
        // became the stage's own — main-language swap
        // re-derivation, language removed). A light that
        // closes or navigates away takes the item with it
        // (it lives on LightState), and the bind jumps
        // below consume the light whole — no path leaves
        // a pending item behind to fire later.
        if !plus_touched {
            if let Some(pending) = light.plus_pending.take() {
                let now = ui.input(|inp| inp.time);
                // The click's seat must still exist: a
                // module of that code in the rail, or —
                // for a pending registered by an unbound
                // panel row — the language still listed or
                // still named by one of the block's targets,
                // still not the stage's own, and still
                // without a module (the panel's own
                // unbound filter, recomputed here).
                let seat_alive = modules.iter().any(|m| m.code == pending.code)
                    || (pending.code != bind_cur_lang
                        && (self
                            .content_language_pairs()
                            .iter()
                            .any(|(code, _)| *code == pending.code)
                            || light.targets.iter().any(|t| t.lang == pending.code)));
                let retire = pending.page_index != light.index
                    || pending.version_id != s(&light.version, "id")
                    || !seat_alive
                    || light.rail_press.is_some()
                    || ui.input(|inp| inp.key_pressed(egui::Key::Escape))
                    || ui.input(|inp| inp.pointer.any_click());
                if !retire {
                    if now >= pending.deadline {
                        bind31_jump = Some((pending.code, pending.name));
                        // A row-seat pending kept the
                        // add-language menu open during its
                        // window (its second click had to
                        // land somewhere); the jump closes
                        // it, as the row's old immediate
                        // click did.
                        light.lang_menu_open = false;
                    } else {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(
                            (pending.deadline - now).max(0.0),
                        ));
                        light.plus_pending = Some(pending);
                    }
                }
            }
        }

        if let Some((to_version_id, to_slot)) = select_card {
            light.module_sel = Some((
                s(&light.version, "id"),
                light.slot as i64,
                to_version_id,
                to_slot,
            ));
        }
        if let Some(binding) = unbind {
            // A cut naming the row that just went away dies
            // with it — its paste targets would have nothing
            // left to land.
            if light
                .bind_cut
                .as_ref()
                .is_some_and(|cut| cut.binding_id == s(&binding, "id"))
            {
                light.bind_cut = None;
            }
            self.delete_page_binding(&light.unit_id, &s(&binding, "id"));
            self.refresh_light_bindings(&mut light);
        }
        if let Some(version_id) = unbind_version {
            // Set unbind (version-set model): the member
            // version leaves the set by number — no row is
            // deleted, the set keeps the old number.
            self.unbind_version_from_set_ui(&light.unit_id, &version_id);
            self.refresh_light_bindings(&mut light);
        }
        if let Some((version_id, from_idx, new_idx)) = rail_reorder {
            // Member-list reorder (version-set model): the
            // dragged order persists as the member version's
            // OWN page order, so the set's presentation
            // follows at once. The version's page ids are
            // resolved from a fresh detail read; the write
            // goes through the member reorder route (the
            // core rebuilds the version's fragment in the
            // new order).
            let mut landed = false;
            if let Ok(detail) =
                self.call_work("GET", &format!("/v1/units/{}", light.unit_id), None)
            {
                let mut ids: Vec<String> = Vec::new();
                for row in rendition_rows(&detail) {
                    for v in row
                        .working
                        .iter()
                        .chain(row.versions.iter())
                        .chain(row.latest.iter())
                    {
                        if s(v, "id") == version_id {
                            ids = v
                                .get("pages")
                                .and_then(Value::as_array)
                                .map(|ps| ps.iter().map(|p| s(p, "id")).collect())
                                .unwrap_or_default();
                        }
                    }
                }
                if from_idx < ids.len() && !ids.iter().any(|id| id.is_empty()) {
                    let moved = ids.remove(from_idx);
                    let at = new_idx.min(ids.len());
                    ids.insert(at, moved);
                    match self.call_work(
                        "POST",
                        &format!("/v1/versions/{version_id}/reorder-member-pages"),
                        Some(json!({ "page_ids": ids })),
                    ) {
                        Ok(_) => landed = true,
                        Err(e) => {
                            self.msg = format!("调整清单顺序失败：{e}");
                        }
                    }
                }
            }
            if landed {
                self.msg = tr("已调整该语言清单顺序").to_string();
                self.reload_unit_detail_if_open(&light.unit_id);
                self.changed(Change::Units);
            }
            self.refresh_light_bindings(&mut light);
        }
        // Binding maintenance (user ruling 2026-12-02): the
        // cross section's cut / paste actions land here.
        if cross_acts.cancel_cut {
            light.bind_cut = None;
        }
        if let Some((row, group)) = cross_acts.cut {
            light.bind_cut = Some(BindCut {
                binding_id: s(&row, "id"),
                from_version_id: s(&row, "from_version_id"),
                from_slot: i(&row, "from_slot"),
                group,
            });
            self.msg = tr("已剪切绑定卡：在目标语言组点「粘贴到此组」完成换绑").to_string();
        }
        if let Some(target_group) = cross_acts.paste_to {
            if let Some(cut) = light.bind_cut.take() {
                if cut.group == target_group {
                    // Pasted back onto its home group: a
                    // return, not a re-bind — the row never
                    // moved.
                    self.msg = tr("绑定卡已回原位").to_string();
                } else {
                    let anchor_vid = s(&light.version, "id");
                    let max_sort = light
                        .bindings
                        .iter()
                        .filter(|b| {
                            s(b, "from_version_id") == anchor_vid
                                && i(b, "from_slot") == light.slot as i64
                                && is_cross_binding(&self.units, &light.unit_id, b)
                        })
                        .filter(|b| {
                            let fallback = version_owner(
                                &self.units,
                                &s(b, "to_version_id"),
                            )
                            .map(|(_, _, lang, _)| lang)
                            .unwrap_or_default();
                            binding_group_lang(b, &fallback) == target_group
                        })
                        .map(|b| i(b, "sort"))
                        .max()
                        .unwrap_or(0);
                    let changes = vec![(
                        cut.binding_id.clone(),
                        Some(target_group.clone()),
                        Some(max_sort + 1024),
                    )];
                    if self.apply_binding_meta(&light.unit_id, &changes, "换绑") {
                        self.msg = craft_i18n::fmt(
                            tr("已换绑到{lang}。"),
                            &[("lang", &lang_display_name(&target_group))],
                        );
                        self.refresh_light_bindings(&mut light);
                    } else {
                        // The write refused: the cut stands
                        // so the paste can be retried.
                        light.bind_cut = Some(cut);
                    }
                }
            }
        }
        if let Some(request) = request {
            self.request_page_binding(request, &light.bindings);
            self.refresh_light_bindings(&mut light);
        }
        if let Some(request) = drag_request {
            // Drag-bind lands directly (D8): no move-bind
            // confirm — the hover copy promised the outcome,
            // and the write entered the undo stack (D10).
            self.apply_page_binding(request);
            self.refresh_light_bindings(&mut light);
        }
        if let Some(name) = add_lang {
            if self.add_content_language(&name) {
                light.lang_menu_open = false;
                light.lang_input.clear();
                // The bind door (rail membership, user ruling
                // 2026-12-02): a just-added language has no
                // bindings, so it builds no module to carry a
                // "+" — adding it here continues straight
                // into the #31 bind pick for it, and the
                // module appears once the first binding
                // lands.
                bind31_jump = Some((lang_code_of(&name), name.clone()));
            }
            // On failure the panel stays open (its state is
            // untouched) so the name can be corrected.
        }
        if let Some(code) = set_main {
            self.apply_main_swap(&mut light, &code);
        }
        if let Some((code, display_name)) = split_out {
            self.split_out_module(&mut light, &code, &display_name, &unit_name);
        }
        if let Some((lang, lang_name)) = bind31_jump {
            // Jump to the #31 bind pick (user ruling
            // 2026-12-01): the light is stashed whole in the
            // pick state and restored on settle, exactly like
            // the #30 jump below. A refused entry (the unit's
            // detail frame would not open) hands the light
            // back and the view simply stays.
            match self.start_bind31_pick(light, lang, lang_name) {
                Some(returned) => return Some(Overlay::Light(returned)),
                None => return None,
            }
        }
        if let Some((lang, lang_name)) = bind_jump {
            // Jump to the #30 bind pick (user口径 2026-12-01
            // 19:06): the light is stashed whole in the pick
            // state and restored on settle, so the flow works
            // the same over a unit frame and under a Plain
            // light — the old #31 arm below this point needed
            // the frame and dead-ended without one. Returning
            // None closes the overlay for the jump's duration.
            self.start_bind_pick(light, lang, lang_name);
            return None;
        }
        if launch_present {
            match &light.ctx {
                // The stage's present door speaks for the
                // whole deck from the current page — the same
                // landing the retired preview's stage
                // double-click had: DeckCraft first, the
                // built-in show as the fallback, fed the very
                // sequence this light is paging.
                LightCtx::Deck { item } => {
                    let item = item.clone();
                    let pages: Vec<ShowroomPage> = light
                        .pages
                        .iter()
                        .map(|page| {
                            let mut note = page_note(&page.version, page.slot);
                            if note.is_empty() {
                                note = page.note.clone();
                            }
                            ShowroomPage {
                                version_id: s(&page.version, "id"),
                                slot: page.slot,
                                note,
                            }
                        })
                        .collect();
                    if !self.present_via_deckcraft(
                        &s(&item, "id"),
                        &s(&item, "title"),
                        DcMode::Play,
                        light.index,
                    ) {
                        self.start_presentation(ui, &item, &pages, false);
                    }
                }
                _ => {
                    self.present_unit_version(
                        &unit_name,
                        &light.version,
                        DcMode::Play,
                        light.slot,
                    );
                }
            }
        }
        Some(Overlay::Light(light))
    }

    /// The #105 split-out gesture (user ruling 2026-12-03):
    /// the clicked language module's whole line becomes a
    /// module of its own, named 《{原名}·{语言显名}》, born
    /// in the source's folder. The write goes through the
    /// local dispatch like every #105 write (the split is a
    /// local-library write — #105's module data is read
    /// from the local store, so what is split is always
    /// the local module, never a server original); the
    /// response's split record becomes the composite undo
    /// entry verbatim, so one Ctrl+Z merges the line back.
    pub(crate) fn split_out_module(
        &mut self,
        light: &mut LightState,
        code: &str,
        display_name: &str,
        unit_name: &str,
    ) {
        if !matches!(light.ctx, LightCtx::Unit) {
            return;
        }
        if !self.need_identity_local("拆出模块") {
            return;
        }
        let unit_id = light.unit_id.clone();
        // The source module's name: the frame's when the
        // light is framed, else the local store's own unit
        // record (an unframed Unit light still names its
        // unit there).
        let base_name = if !unit_name.is_empty() {
            unit_name.to_string()
        } else {
            match self.call_work("GET", &format!("/v1/units/{unit_id}"), None) {
                Ok(detail) => s(&detail["unit"], "name"),
                Err(_) => String::new(),
            }
        };
        if base_name.is_empty() {
            self.msg = "拆出失败：读取模块信息失败".to_string();
            return;
        }
        let new_name = format!("{base_name}·{display_name}");
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/split-out-line"),
            Some(json!({ "lang": code, "name": new_name })),
        ) {
            Ok(resp) => {
                match serde_json::from_value::<SplitOutRecord>(
                    resp.get("record").cloned().unwrap_or(Value::Null),
                ) {
                    Ok(record) => {
                        self.push_undo(
                            format!("拆出模块《{new_name}》"),
                            UndoAction::SplitOutLine { record },
                        );
                        self.msg = format!("已拆出为独立模块《{new_name}》");
                    }
                    Err(_) => {
                        // The split is committed; only the
                        // undo record failed to decode. Say
                        // so plainly rather than reporting a
                        // failure that did not happen.
                        self.msg = format!(
                            "已拆出为独立模块《{new_name}》（撤销记录读取失败，本次拆出不可撤销）"
                        );
                    }
                }
                self.refresh_light_bindings(light);
                let framed = match self.content.stack.top() {
                    ContentFrame::Unit(st) => st.unit_id == unit_id,
                    _ => false,
                };
                if framed {
                    self.reload_unit_detail(&unit_id);
                }
                self.changed(Change::Units);
            }
            Err(e) => {
                self.msg = format!("拆出失败：{e}");
            }
        }
    }

    pub(crate) fn open_light_editor(&mut self) {
        let Some(Overlay::Light(light_ref)) = self.overlays.last() else {
            return;
        };
        let light = light_ref.clone();
        // The editor door belongs to the Unit context only:
        // a Plain / Deck light's version does not belong to
        // the unit frame underneath, and pairing them would
        // edit the wrong object.
        if !matches!(light.ctx, LightCtx::Unit) {
            return;
        }
        let unit = match self.content.stack.top() {
            ContentFrame::Unit(st) => st.detail["unit"].clone(),
            _ => return,
        };
        self.overlays.pop();
        self.open_page_editor(&unit, &light.version, light.slot);
    }
}

/// Rail membership's bound test (user rulings
/// 2026-12-05 15:54 + 15:56, the version-set model): a
/// language module stays on the #105 rail only when the
/// module's target version is a member of the stage
/// version's SET — the target carries the stage
/// version's number. Nothing else earns the seat: not a
/// published version in the block, not a pairing row —
/// bound is same-number, and the target's status is
/// never consulted here. A module without a target
/// version, or a stage version without a number, is
/// never bound.
fn rail_set_bound(stage_version: &Value, target: Option<&UnitVersion>) -> bool {
    let Some(t) = target else {
        return false;
    };
    let stage_num = s(stage_version, "semver");
    !stage_num.is_empty() && s(&t.version, "semver") == stage_num
}

#[cfg(test)]
mod rail_membership_tests {
    use super::*;
    use serde_json::json;

    fn stage(semver: &str) -> Value {
        json!({ "id": "v-stage", "semver": semver, "page_count": 1 })
    }

    fn target(semver: &str, pages: i64) -> UnitVersion {
        UnitVersion {
            rendition_id: "r-en".to_string(),
            form: "std".to_string(),
            lang: "en".to_string(),
            version: json!({ "id": "v-en", "semver": semver, "page_count": pages }),
        }
    }

    /// 未绑不上栏: an unbound language earns no rail seat —
    /// a target with a different number (or no target, or
    /// an unnumbered stage) is simply not in the set,
    /// however many pages or pairing rows it may have.
    #[test]
    fn unbound_target_is_not_bound() {
        assert!(!rail_set_bound(&stage("1.0.0"), Some(&target("2.0.0", 3))));
        assert!(!rail_set_bound(&stage("1.0.0"), None));
        assert!(!rail_set_bound(&stage(""), Some(&target("1.0.0", 1))));
        assert!(!rail_set_bound(&stage("1.0.0"), Some(&target("", 1))));
    }

    /// 已绑在栏: a target carrying the stage version's
    /// number is a set member and seats the module.
    #[test]
    fn a_bound_module_is_bound() {
        assert!(rail_set_bound(&stage("1.0.0"), Some(&target("1.0.0", 1))));
    }

    /// 页数不等仍在栏: membership is per-version — the
    /// member's page count need not match the stage's
    /// (the acceptance shape: a 1-page Chinese stage and
    /// a 3-page English member are both full members).
    #[test]
    fn member_with_different_page_count_is_bound() {
        assert!(rail_set_bound(&stage("1.0.0"), Some(&target("1.0.0", 3))));
    }
}
