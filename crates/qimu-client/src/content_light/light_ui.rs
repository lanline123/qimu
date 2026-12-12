//! #105 主渲染：light_ui 本体（左舞台/右栏语言模块/备注栏/尾声结算）。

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
        // The language-module card clicked this frame
        // (target version + slot), recorded by the render
        // pass and applied to the light's module selection
        // in the epilogue, beside the bind it may ride with.
        let mut select_card: Option<(String, i64, Option<String>)> = None;
        // The module whose switch button was clicked this
        // frame (language code); the epilogue swaps the
        // stage to that language's version.
        let mut set_main: Option<String> = None;
        // The module whose split-out button was clicked
        // this frame (language code + display name); the
        // epilogue runs the split and pushes the composite
        // undo entry.
        let mut split_out: Option<(String, String)> = None;
        // A language name chosen in the add-language panel.
        let mut add_lang: Option<String> = None;
        // The language rail's collapse toggle clicked this
        // frame (user ruling 2026-12-03): recorded by the
        // render pass (the rail header's fold button, or the
        // folded strip's expand button) and applied to the
        // App state in the epilogue, beside the other
        // deferred actions. Some(true) folds, Some(false)
        // reopens.
        let mut rail_toggle: Option<bool> = None;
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
                            let zpages = i(&zv, "page_count").max(0) as usize;
                            if zpages == 0 {
                                return None;
                            }
                            // The counterpart slot used to be
                            // read off the page-binding rows;
                            // the binding model retired (line
                            // R1), so the original shows the
                            // same slot, clamped to its list.
                            let mapped_slot = light.slot.min(zpages - 1);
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
                lang_display_name(&cur_lang)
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
        let is_canon = matches!(light.ctx, LightCtx::Canon);
        let mut modules: Vec<LangModule> = Vec::new();
        for (code, name) in self.content_language_pairs() {
            if code == bind_cur_lang || modules.iter().any(|m| m.code == code) {
                continue;
            }
            // A Canon light's module target is the version's
            // own group in that language, carried in the
            // synthetic version-row shape the rail renders
            // (id = the module version, page_count + per-page
            // title/desc from the group inventory); a
            // language the version holds no group for keeps
            // the 尚无此语言版本 module, exactly the legacy
            // rail's no-version state.
            let target = if is_canon {
                light
                    .canon_groups
                    .iter()
                    .find(|g| lang_code_of(&g.language) == code)
                    .map(|g| UnitVersion {
                        rendition_id: String::new(),
                        form: String::new(),
                        lang: g.language.clone(),
                        version: json!({
                            "id": ver_id.clone(),
                            "page_count": g.pages.len() as i64,
                            "lang": g.language,
                            "pages": g.pages.iter().map(|(title, desc)| {
                                json!({ "title": title, "desc": desc })
                            }).collect::<Vec<_>>(),
                        }),
                    })
            } else {
                light
                    .targets
                    .iter()
                    .find(|t| t.lang == code)
                    .cloned()
            };
            modules.push(LangModule {
                code,
                name,
                target,
            });
        }
        if is_canon {
            for g in &light.canon_groups {
                let code = lang_code_of(&g.language);
                if code == bind_cur_lang
                    || modules.iter().any(|m| m.code == code)
                {
                    continue;
                }
                modules.push(LangModule {
                    code: code.clone(),
                    name: self.lang_list_name(&g.language),
                    target: Some(UnitVersion {
                        rendition_id: String::new(),
                        form: String::new(),
                        lang: g.language.clone(),
                        version: json!({
                            "id": ver_id.clone(),
                            "page_count": g.pages.len() as i64,
                            "lang": g.language,
                            "pages": g.pages.iter().map(|(title, desc)| {
                                json!({ "title": title, "desc": desc })
                            }).collect::<Vec<_>>(),
                        }),
                    }),
                });
            }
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
        // no module; the module appears once the first
        // version joins the set. Inside a module that IS
        // on the rail, the member version's pages render
        // as plain cards — membership is per-version now,
        // so there are no unbound page cards inside a
        // bound module: every page of the member is a full
        // member of the language's list.
        if !is_canon {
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
                // The stage group of a Canon light, named for
                // the render legs: after a rail switch the
                // stage pages another group than the
                // preference chain would resolve, so its
                // pixels must come from that group.
                let canon_stage_lang: Option<String> = if is_canon {
                    Some(
                        light
                            .main_lang
                            .clone()
                            .unwrap_or_else(|| light.cur_lang.clone()),
                    )
                } else {
                    None
                };
                if let Some(next) = light.pages.get(light.index + 1) {
                    let _ = self.stage_slide_lang(
                        &s(&next.version, "id"),
                        next.slot,
                        stage_px,
                        canon_stage_lang.as_deref(),
                    );
                }
                if light.index > 0 {
                    let prev = &light.pages[light.index - 1];
                    let _ = self.stage_slide_lang(
                        &s(&prev.version, "id"),
                        prev.slot,
                        stage_px,
                        canon_stage_lang.as_deref(),
                    );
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
                                        let (present, _) = self.light_stage_ui(
                                            ui,
                                            &light.version,
                                            light.slot,
                                            stage_width,
                                            &eyebrow,
                                            &version_tag,
                                            canon_stage_lang.as_deref(),
                                        );
                                        if present {
                                            launch_present = true;
                                        }
                                    });
                                } else {
                                    let (present, _) = self.light_stage_ui(
                                        ui,
                                        &light.version,
                                        light.slot,
                                        stage_width,
                                        &eyebrow,
                                        &version_tag,
                                        canon_stage_lang.as_deref(),
                                    );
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
                                // A canonical page's note is
                                // its entity's notes_text, held
                                // in full by construction (line
                                // VM): the page is editable
                                // whenever its canonical save
                                // base stands — the save routes
                                // through save_light_note's
                                // canon arm, never the
                                // full-array path has_scripts
                                // guards.
                                let canon_writable = matches!(
                                    light.ctx,
                                    LightCtx::Canon
                                ) && light
                                    .canon_notes
                                    .contains_key(&(ver_id.clone(), light.slot));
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
                                let editable = if org_on {
                                    mine_track
                                } else {
                                    has_scripts || canon_writable
                                };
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
                                                ui.label(mini_title_text(format!(
                                                    "中文原文对照（中文 {zver}）"
                                                )));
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
                                                ui.label(mini_title_text(
                                                    "历史版本（含合并来的变体）",
                                                ));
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
                                                self.changed(Change::IndexMeta);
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
                            // never had variants. A canonical page
                            // renders the same rail over its version's
                            // own language groups (user report
                            // 2026-12-11: the column stood empty) —
                            // modules, switch and cards below read
                            // canon_groups through the synthetic
                            // targets derived above.
                            ui.vertical(|ui| {
                                ui.set_width(side_width);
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
                                    ui.label(mini_title_text("多语言"));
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
                                    // The add-language panel (D1/D2): a
                                    // custom name only — the preset
                                    // nine were removed (user ruling
                                    // 2026-12-03), and the unbound
                                    // languages' bind-door rows retired
                                    // with the binding model (line R1).
                                    // #105 only ever adds — removal
                                    // stays on the settings page.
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
                                        .any(|t| lang_code_of(&t.lang) != bind_cur_lang)
                                        || light.canon_groups.iter().any(|g| {
                                            lang_code_of(&g.language) != bind_cur_lang
                                        });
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
                                    let bound_count = module.target.as_ref().map_or(0, |t| {
                                        if is_canon {
                                            // The group's own page
                                            // count; there is no
                                            // binding to count.
                                            i(&t.version, "page_count").max(0) as usize
                                        } else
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
                                                tr(if is_canon {
                                                    "{bound_count} 页"
                                                } else {
                                                    "已绑 {bound_count} 页"
                                                }),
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
                                    // module's tool buttons — the
                                    // switch button (user ruling
                                    // 2026-12-02, replacing the
                                    // set-main star) swaps this
                                    // language onto the stage,
                                    // its jump and its no-target
                                    // disabling unchanged from
                                    // the star's. The merged "+"
                                    // (the retired bind picks'
                                    // door) left with the binding
                                    // model (line R1). In the
                                    // right-to-left row the add
                                    // order is rightmost-first,
                                    // so the switch is added
                                    // first.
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
                                                // Split-out (user ruling
                                                // 2026-12-03): this
                                                // module's whole
                                                // language line becomes
                                                // a module of its own.
                                                // Added last in the
                                                // right-to-left row, so
                                                // the visual order reads
                                                // 拆出, 切换. Greyed
                                                // with its reason when
                                                // the block is down to
                                                // one language line.
                                                let can_split = matches!(
                                                    light.ctx,
                                                    LightCtx::Unit
                                                ) && split_line_count >= 2;
                                                // No canonical split-out
                                                // seat stands yet (the
                                                // legacy line split has
                                                // no group equivalent
                                                // ruled), so a Canon
                                                // module shows the
                                                // switch alone rather
                                                // than a dead button.
                                                if !is_canon && ChromeIcons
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
                                                        cover_lang: if is_canon {
                                                            Some(module.code.as_str())
                                                        } else {
                                                            None
                                                        },
                                                        selected: card_selected,
                                                        scope: None,
                                                        variant: CardVariant::Normal,
                                                    },
                                                    |_app, ui| {
                                                        if !cand_desc.is_empty() {
                                                            // None of the four
                                                            // merged tags (user
                                                            // ruling 2026-12-06
                                                            // 23:08) rides this
                                                            // page card — the
                                                            // description chip is
                                                            // the caller's own.
                                                            card_tag_row(ui, &CardTags::default(), |ui| {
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
                                                                Some(module.code.clone()),
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        None => {
                                            // No version in this language
                                            // yet: the module is its
                                            // name row and status line
                                            // only.
                                        }
                                    }
                                }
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

        if let Some((to_version_id, to_slot, to_code)) = select_card {
            light.module_sel = Some((
                s(&light.version, "id"),
                light.slot as i64,
                to_version_id,
                to_slot,
            ));
            // A Canon module card is the page itself in its
            // group: clicking it lands the stage on that
            // page (the switch, at the card's slot).
            if is_canon {
                if let Some(code) = to_code {
                    let landing = to_slot.max(0) as usize;
                    self.switch_canonical_light_group(&mut light, &code, landing);
                }
            }
        }
        if let Some(name) = add_lang {
            if self.add_content_language(&name) {
                light.lang_menu_open = false;
                light.lang_input.clear();
            }
            // On failure the panel stays open (its state is
            // untouched) so the name can be corrected.
        }
        if let Some(code) = set_main {
            if is_canon {
                let landing = light.slot;
                self.switch_canonical_light_group(&mut light, &code, landing);
            } else {
                self.apply_main_swap(&mut light, &code);
            }
        }
        if let Some((code, display_name)) = split_out {
            self.split_out_module(&mut light, &code, &display_name, &unit_name);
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
                // A canonical page (line VM): the show
                // assembles from the local material channel
                // over the page's module version — the seat
                // the bottom bar's canonical Play takes
                // (open_canonical_show_for_top_frame) — and
                // starts at the page on stage. The unit road
                // below resolves legacy version payloads,
                // which a module version is not.
                LightCtx::Canon => {
                    let version_id = s(&light.version, "id");
                    let title = if !unit_name.is_empty() {
                        unit_name.clone()
                    } else {
                        s(&light.version, "module_name")
                    };
                    match self.local.as_ref().and_then(|l| {
                        l.assemble_product_material_deck("module_version", &version_id)
                    }) {
                        Some(Ok((bytes, count))) => {
                            self.open_deck_views(&title, &bytes, count, DcMode::Play, light.slot);
                        }
                        Some(Err(e)) => {
                            self.say(format!("{}：{e}", tr("演示失败")));
                        }
                        None => {
                            self.say(tr("本地库未打开，无法演示"));
                        }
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
    /// the local module, never a server original).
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
            Ok(_) => {
                self.msg = format!("已拆出为独立模块《{new_name}》");
                self.refresh_light_targets(light);
                let framed = match self.content.stack.top() {
                    ContentFrame::Unit(st) => st.unit_id == unit_id,
                    _ => false,
                };
                if framed {
                    self.reload_unit_detail(&unit_id);
                }
                self.changed(Change::IndexMeta);
            }
            Err(e) => {
                self.msg = format!("拆出失败：{e}");
            }
        }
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
