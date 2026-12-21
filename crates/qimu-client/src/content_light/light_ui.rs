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
    /// fallback discipline. Canon lights are NOT
    /// projected: their sequence derives from the version's
    /// own language group, whose switch the light itself
    /// owns, and no host frame changes it while the light
    /// stands.
    pub(crate) fn refresh_light_projection(&mut self, light: &mut LightState) {
        let LightCtx::Deck { item } = &light.ctx else {
            return;
        };
        let item_id = s(item, "id");
        let display = match self.showroom.stack.top() {
            SrFrame::Deck(d) if s(&d.item, "id") == item_id => deck_display_pages(d),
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
                // The payload the light already holds for
                // this version, else the minimal placeholder
                // (the builder's discipline — a canonical
                // deck carries no legacy version payloads).
                let version = light
                    .pages
                    .iter()
                    .find(|lp| s(&lp.version, "id") == p.version_id)
                    .map(|lp| lp.version.clone())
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
        // (target version + slot + language code), recorded
        // by the render pass and applied in the epilogue:
        // a Canon module card lands the stage on that page.
        // The rail card double-clicked this frame
        // (language code + slot): the epilogue swaps the
        // stage to that group landing on that page — the
        // action the single click used to perform, moved
        // to the double click (user ruling 2026-12-15:
        // single click selects, double click executes).
        let mut rail_open: Option<(String, usize)> = None;
        // A rail drag's landing, resolved in the render
        // and executed in the epilogue: reorder within
        // one language group, or move the reference into
        // another group at the seam (creating the group
        // first when the module holds none yet).
        enum RailAct {
            Reorder {
                code: String,
                group_id: String,
                ids: Vec<String>,
            },
            Move {
                reference_ids: Vec<String>,
                code: String,
                before: Option<String>,
                after: Option<String>,
                create_group: bool,
            },
            /// The six-ability segment's pick (line S6):
            /// kind is the SIX_* offset, on this rail
            /// card of this language module.
            Six {
                kind: usize,
                reference_id: String,
                code: String,
            },
        }
        let mut rail_act: Option<RailAct> = None;
        // The module whose switch button was clicked this
        // frame (language code); the epilogue swaps the
        // stage to that language's version.
        let mut set_main: Option<String> = None;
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

        // Resolve version eyebrow and version-policy footer.
        let ver_id = s(&light.version, "id");
        let page_count = i(&light.version, "page_count").max(1) as usize;
        // The frame derivations below speak for the light's
        // OWN unit frame only: a light opened from elsewhere
        // renders above another page while the content stack
        // may hold another unit's frame — that frame must not
        // lend this light its name or language. A Deck light
        // carries no unit id, so it never matches a frame.
        let top_unit = match self.content.stack.top() {
            ContentFrame::Unit(st)
                if !light.unit_id.is_empty() && st.unit_id == light.unit_id =>
            {
                Some(st)
            }
            _ => None,
        };
        let (unit_name, cur_lang, version_tag) = if let Some(st) = top_unit {
            // The eyebrow name resolves in the light's
            // presenting language (names-by-language):
            // main_lang first, else the anchor page's own
            // language.
            let name_lang = light.main_lang.clone().or_else(|| {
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
            // The stage version's OWN language; an unstamped
            // version defaults to Chinese.
            let lang = {
                let own = s(&light.version, "lang");
                if own.is_empty() {
                    "zh".to_string()
                } else {
                    own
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
            (uname, lang, format!("{ver_txt} · {policy_txt}"))
        } else {
            (String::new(), "zh".to_string(), String::new())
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
        // A Canon light's modules: one per language of the
        // global list (the stage language excluded), its
        // target the version's own group in that language
        // carried in the synthetic version-row shape the
        // rail renders; a language the version holds no
        // group for keeps the 尚无此语言版本 module. Groups
        // in languages the list does not name follow. A
        // Deck light builds no modules — its rail column
        // stays empty (the render below returns on it).
        // (The legacy Unit derivation over binding targets
        // retired with the old object face, batch 5.)
        let mut modules: Vec<LangModule> = Vec::new();
        if is_canon {
            for (code, name) in self.content_language_pairs() {
                if code == bind_cur_lang || modules.iter().any(|m| m.code == code) {
                    continue;
                }
                let target = light
                    .canon_groups
                    .iter()
                    .find(|g| lang_code_of(&g.language) == code)
                    .map(|g| LangTarget {
                        lang: g.language.clone(),
                        version: json!({
                            "id": ver_id.clone(),
                            "page_count": g.pages.len() as i64,
                            "lang": g.language,
                            "pages": g.pages.iter().map(|pg| {
                                json!({ "title": pg.title, "desc": pg.description })
                            }).collect::<Vec<_>>(),
                        }),
                    });
                modules.push(LangModule { code, name, target });
            }
            for g in &light.canon_groups {
                let code = lang_code_of(&g.language);
                if code == bind_cur_lang || modules.iter().any(|m| m.code == code) {
                    continue;
                }
                modules.push(LangModule {
                    code: code.clone(),
                    name: self.lang_list_name(&g.language),
                    target: Some(LangTarget {
                        lang: g.language.clone(),
                        version: json!({
                            "id": ver_id.clone(),
                            "page_count": g.pages.len() as i64,
                            "lang": g.language,
                            "pages": g.pages.iter().map(|pg| {
                                json!({ "title": pg.title, "desc": pg.description })
                            }).collect::<Vec<_>>(),
                        }),
                    }),
                });
            }
        }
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
                                // Outside org mode only a
                                // Canon page edits in place;
                                // a Deck light's official
                                // note is read-only since the
                                // legacy scripts channel
                                // retired (batch 5).
                                let editable = if org_on {
                                    mine_track
                                } else {
                                    canon_writable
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
                                                "官方备注只读。",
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
                            });

                            // ---- Right: .lb-side (fixed 300px, direct on APP_BG) ----
                            // Language modules (language module phase 1,
                            // PLAN §3): the rail is the module stack — a
                            // 语言 header with the add-language tool, then
                            // one module per language of the global list.
                            // A deck page has no language-bind panel: the
                            // column stays entirely empty rather than
                            // claiming 暂无其他语言版本. A canonical page
                            // renders the same rail over its version's
                            // own language groups (user report
                            // 2026-12-11: the column stood empty) —
                            // modules, switch and cards below read
                            // canon_groups through the modules
                            // derived above.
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
                                    ui.label(
                                        egui::RichText::new("暂无其他语言版本")
                                        .size(13.0)
                                        .color(palette_color(TEXT_FAINT)),
                                    );
                                }
                                // The rail gestures' collected
                                // geometry (user ruling
                                // 2026-12-15): content rects
                                // for the blank-click clear
                                // (module heads and status
                                // lines count as content, so
                                // clicking a language name
                                // never clears), one section
                                // per module for the seam
                                // seats and the drag landing,
                                // and the display order the
                                // Shift range walks (rail
                                // order, across modules).
                                // The rail drag seat's
                                // housekeeping (line B): a
                                // press that moves off or
                                // lifts before the 0.25s
                                // rest cancels.
                                if let Some(d) = &mut light.rail_drag {
                                    if matches!(
                                        d.seat.gate.update(ui.ctx()),
                                        LongPressStep::Cancel
                                    ) {
                                        light.rail_drag = None;
                                    }
                                }
                                let mut rail_content: Vec<egui::Rect> = Vec::new();
                                let mut rail_sections: Vec<(
                                    String,
                                    egui::Rect,
                                    Vec<(usize, egui::Rect)>,
                                    Vec<String>,
                                )> = Vec::new();
                                let rail_order: Vec<String> = modules
                                    .iter()
                                    .flat_map(|m| {
                                        light
                                            .canon_groups
                                            .iter()
                                            .find(|g| {
                                                lang_code_of(&g.language) == m.code
                                            })
                                            .map(|g| {
                                                g.pages
                                                    .iter()
                                                    .map(|pg| {
                                                        pg.reference_id.clone()
                                                    })
                                                    .collect::<Vec<_>>()
                                            })
                                            .unwrap_or_default()
                                    })
                                    .collect();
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
                                    let bound_count = module
                                        .target
                                        .as_ref()
                                        .map_or(0, |t| {
                                            i(&t.version, "page_count").max(0) as usize
                                        });
                                    let status = match &module.target {
                                        None => tr("尚无此语言版本").to_string(),
                                        Some(_) => craft_i18n::fmt(
                                            tr("{bound_count} 页"),
                                            &[(
                                                "bound_count",
                                                bound_count.to_string().as_str(),
                                            )],
                                        ),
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
                                    let name_resp = ui.horizontal(|ui| {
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
                                            },
                                        );
                                    });
                                    // The module's status line
                                    // rides under the name row
                                    // (layout ruling 2026-12-02):
                                    // no longer right-aligned on
                                    // the name row, and never on
                                    // the buttons' line.
                                    let status_resp = ui.label(
                                        egui::RichText::new(status)
                                            .size(12.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                    rail_content.push(name_resp.response.rect);
                                    rail_content.push(status_resp.rect);
                                    let section_top = name_resp.response.rect.top();
                                    match &module.target {
                                        Some(t) => {
                                            // Status line to first
                                            // card: the rail's
                                            // standing 6px step (11px
                                            // with item_spacing).
                                            ui.add_space(6.0);
                                            let target = t.clone();
                                            let target_id = s(&target.version, "id");
                                            // The group's rows whole:
                                            // reference identity for
                                            // selection / seam / drag.
                                            let group_pages: Vec<
                                                crate::content_detail::CanonicalPage,
                                            > = light
                                                .canon_groups
                                                .iter()
                                                .find(|g| {
                                                    lang_code_of(&g.language)
                                                        == module.code
                                                })
                                                .map(|g| g.pages.clone())
                                                .unwrap_or_default();
                                            let mut slots: Vec<(usize, egui::Rect)> =
                                                Vec::new();
                                            let mut slot_ids: Vec<String> = Vec::new();
                                            // The placeholder order
                                            // (drag-float batch, user
                                            // ruling 2026-12-21): in
                                            // the dragged cards' home
                                            // group the batch leaves
                                            // the rail and a
                                            // placeholder slot stands
                                            // at the seat; the other
                                            // cards shift in display
                                            // order (no shift glide —
                                            // the card body is one
                                            // inline loop, the #31
                                            // walls' declared
                                            // remainder). A cross-group
                                            // drag keeps the target
                                            // group's seam line: the
                                            // placeholder stays home,
                                            // so the source never
                                            // collapses under a move
                                            // that may still cancel.
                                            let rail_dragged: Vec<String> = light
                                                .rail_drag
                                                .as_ref()
                                                .filter(|d| {
                                                    d.seat.armed()
                                                        && d.from_code
                                                            == module.code
                                                })
                                                .map(|d| d.seat.ids.clone())
                                                .unwrap_or_default();
                                            let group_ids: Vec<String> =
                                                group_pages
                                                    .iter()
                                                    .map(|pg| {
                                                        pg.reference_id.clone()
                                                    })
                                                    .collect();
                                            let rail_rect_key = format!(
                                                "light-rail-rects:{}",
                                                module.code
                                            );
                                            let display_slots: Vec<
                                                Option<usize>,
                                            > = if rail_dragged.is_empty() {
                                                (0..group_pages.len())
                                                    .map(Some)
                                                    .collect()
                                            } else {
                                                match dragfloat_begin(
                                                    ui,
                                                    &rail_rect_key,
                                                    "light-rail-order",
                                                    &group_ids,
                                                    &rail_dragged,
                                                    true,
                                                ) {
                                                    Some(slots) => slots
                                                        .iter()
                                                        .map(|slot| {
                                                            slot.as_ref().map(
                                                                |id| {
                                                                    group_ids
                                                                        .iter()
                                                                        .position(
                                                                            |r| {
                                                                                r == id
                                                                            },
                                                                        )
                                                                        .unwrap_or(0)
                                                                },
                                                            )
                                                        })
                                                        .collect(),
                                                    None => (0..group_pages
                                                        .len())
                                                        .map(Some)
                                                        .collect(),
                                                }
                                            };
                                            for (display_at, display_slot) in
                                                display_slots.iter().enumerate()
                                            {
                                                if display_at > 0 {
                                                    // Card gap 12 with
                                                    // item_spacing (the
                                                    // grid walls' gap, so
                                                    // the seam seat's
                                                    // hit band matches).
                                                    ui.add_space(7.0);
                                                }
                                                let Some(slot) = *display_slot
                                                else {
                                                    let height = light
                                                        .rail_drag
                                                        .as_ref()
                                                        .map(|d| d.seat.size.y)
                                                        .unwrap_or(
                                                            (side_width - 2.0)
                                                                * 9.0
                                                                / 16.0
                                                                + CARD_BODY_H,
                                                        );
                                                    let rect =
                                                        dragfloat_placeholder_slot(
                                                            ui,
                                                            egui::vec2(
                                                                side_width - 2.0,
                                                                height,
                                                            ),
                                                        );
                                                    let at = rail_dragged
                                                        .first()
                                                        .and_then(|id| {
                                                            group_ids
                                                                .iter()
                                                                .position(|r| {
                                                                    r == id
                                                                })
                                                        })
                                                        .unwrap_or(0);
                                                    slots.push((at, rect));
                                                    if let Some(first) =
                                                        rail_dragged.first()
                                                    {
                                                        slot_ids
                                                            .push(first.clone());
                                                    }
                                                    rail_content.push(rect);
                                                    continue;
                                                };
                                                let page = &group_pages[slot];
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
                                                let card_selected = Self::light_rail_effective_selection(&light)
                                                    .contains(&page.reference_id);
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
                                                        cover_lang: Some(
                                                            module.code.as_str(),
                                                        ),
                                                        cover_presentation: None,
                                                        selected: card_selected,
                                                        scope: None,
                                                        variant: CardVariant::Normal,
                                                        cut: self.page_ref.clipboard.is_cut(crate::page_ref_state::ClipPayloadKind::PageRefs, &page.reference_id),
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
                                                slots.push((slot, card_rect));
                                                slot_ids
                                                    .push(page.reference_id.clone());
                                                rail_content.push(card_rect);
                                                // The standard card
                                                // gestures (user ruling
                                                // 2026-12-15): single
                                                // click selects (the
                                                // shared wall model —
                                                // plain / Ctrl / Shift
                                                // over the rail display
                                                // order) and activates
                                                // the card as the paste
                                                // target, topping any
                                                // located seam; double
                                                // click executes the
                                                // stage switch the
                                                // single click used to;
                                                // drag reorders / moves
                                                // (resolved after the
                                                // modules). Open is
                                                // consumed before
                                                // select, the site-wide
                                                // chain.
                                                let signals = std_card_signals(
                                                    ui,
                                                    card_rect,
                                                    ui.id().with((
                                                        "light-rail-card",
                                                        page.reference_id.as_str(),
                                                    )),
                                                    egui::Sense::click_and_drag(),
                                                );
                                                if matches!(
                                                    &light.rail_drag,
                                                    Some(d) if d.seat.carries(&page.reference_id)
                                                ) {
                                                    paint_armed_wash(ui, card_rect);
                                                    // The armed drag
                                                    // owns the gesture.
                                                } else if signals.open {
                                                    rail_open = Some((
                                                        module.code.clone(),
                                                        slot,
                                                    ));
                                                } else if signals.select {
                                                    let mods =
                                                        ui.input(|i| i.modifiers);
                                                    apply_wall_select(
                                                        &mut light.rail_anchor,
                                                        &mut light.rail_selected,
                                                        &rail_order,
                                                        &page.reference_id,
                                                        mods,
                                                    );
                                                    self.page_ref
                                                        .target
                                                        .activate_card(
                                                            Self::light_rail_list_id(
                                                                &target_id,
                                                                &module.code,
                                                            ),
                                                            page.reference_id
                                                                .clone(),
                                                        );
                                                }
                                                if light.rail_drag.is_none() {
                                                    // The drag's
                                                    // initiation
                                                    // (line B): a
                                                    // fresh press
                                                    // seats the
                                                    // shared
                                                    // long-press
                                                    // watch.
                                                    if let Some((origin, now)) =
                                                        press_hit(ui, card_rect)
                                                    {
                                                        let drag_ids: Vec<String> =
                                                            if light
                                                                .rail_selected
                                                                .iter()
                                                                .any(|r| {
                                                                    r == &page
                                                                        .reference_id
                                                                })
                                                            {
                                                                rail_order
                                                                    .iter()
                                                                    .filter(|r| {
                                                                        light
                                                                            .rail_selected
                                                                            .contains(r)
                                                                    })
                                                                    .cloned()
                                                                    .collect()
                                                            } else {
                                                                vec![page
                                                                    .reference_id
                                                                    .clone()]
                                                            };
                                                        light.rail_drag =
                                                            Some(RailDrag {
                                                                reference_id: page
                                                                    .reference_id
                                                                    .clone(),
                                                                from_code: module
                                                                    .code
                                                                    .clone(),
                                                                seat: CardDragSeat::new(
                                                                    drag_ids,
                                                                    card_title.clone(),
                                                                    origin,
                                                                    card_rect,
                                                                    now,
                                                                ),
                                                            });
                                                    }
                                                }
                                                // Right-click selects
                                                // first (line S6) and
                                                // the six-ability
                                                // segment rides the
                                                // card menu: copy/
                                                // cut/delete act on
                                                // the rail selection
                                                // through the
                                                // standing page-ref
                                                // service, paste
                                                // greys unless the
                                                // clipboard holds
                                                // pages.
                                                if !card_selected
                                                    && signals
                                                        .response
                                                        .secondary_clicked()
                                                {
                                                    light.rail_anchor = Some(
                                                        page.reference_id
                                                            .clone(),
                                                    );
                                                    light.rail_selected =
                                                        vec![page
                                                            .reference_id
                                                            .clone()];
                                                }
                                                let mut rail_nodes =
                                                    six_ability_nodes(
                                                        0,
                                                        SixAbility::new(
                                                            Some(true),
                                                            Some(true),
                                                            // Page-group
                                                            // face
                                                            // (batch-2
                                                            // line A).
                                                            Some(
                                                                self.clip_paste_compatible(
                                                                    crate::page_ref_state::PasteFace::UnitPageGroup,
                                                                ),
                                                            ),
                                                            Some(true),
                                                        ),
                                                    );
                                                // S4's seam segment
                                                // (batch-2 line A
                                                // wiring), base 10:
                                                // locate rides the
                                                // render, the paste
                                                // pick defers as a
                                                // Six kind the
                                                // epilogue reads as
                                                // seam-paste.
                                                rail_nodes.extend(
                                                    seam_menu_nodes(
                                                        10,
                                                        self.clip_paste_compatible(
                                                            crate::page_ref_state::PasteFace::UnitPageGroup,
                                                        ),
                                                    ),
                                                );
                                                if let Some(kind) =
                                                    card_context_menu(
                                                        &signals.response,
                                                        140.0,
                                                        &rail_nodes,
                                                    )
                                                {
                                                    if seam_menu_pick(
                                                        Some(kind),
                                                        10,
                                                    )
                                                    .is_some()
                                                    {
                                                        locate_seam_before(
                                                            &mut self
                                                                .page_ref
                                                                .target,
                                                            Self::light_rail_list_id(
                                                                &target_id,
                                                                &module.code,
                                                            ),
                                                            &rail_order,
                                                            &page.reference_id,
                                                        );
                                                    }
                                                    if kind != 10 {
                                                        rail_act =
                                                            Some(RailAct::Six {
                                                                kind,
                                                                reference_id: page
                                                                    .reference_id
                                                                    .clone(),
                                                                code: module
                                                                    .code
                                                                    .clone(),
                                                            });
                                                    }
                                                }
                                            }
                                            // The module's insertion-
                                            // seam seat: clicking the
                                            // gap locates the seam
                                            // (paste lands there),
                                            // hover previews, the
                                            // located line stays lit
                                            // with endpoint dots.
                                            // Never while a rail drag
                                            // is armed — the drag
                                            // owns the seam then.
                                            // An empty group still
                                            // seats seam 0 (user
                                            // ruling 2026-12-15):
                                            // a strip where the
                                            // first card would
                                            // stand.
                                            let empty_area =
                                                if slots.is_empty() {
                                                    let (rect, _) = ui
                                                        .allocate_exact_size(
                                                            egui::vec2(
                                                                side_width,
                                                                28.0,
                                                            ),
                                                            egui::Sense::hover(),
                                                        );
                                                    rail_content.push(rect);
                                                    Some(rect)
                                                } else {
                                                    None
                                                };
                                            if !matches!(&light.rail_drag, Some(d) if d.seat.armed()) {
                                                column_seam_seat(
                                                    ui,
                                                    &slots,
                                                    &slot_ids,
                                                    Some(Self::light_rail_list_id(
                                                        &target_id,
                                                        &module.code,
                                                    )),
                                                    empty_area,
                                                    &mut self.page_ref.target,
                                                );
                                            }
                                            // Leave the layout
                                            // rects for the next
                                            // frame's placeholder
                                            // seat (drag-float
                                            // batch).
                                            dragfloat_store_rects(
                                                ui,
                                                &rail_rect_key,
                                                slot_ids
                                                    .iter()
                                                    .cloned()
                                                    .zip(
                                                        slots
                                                            .iter()
                                                            .map(|(_, r)| *r),
                                                    )
                                                    .collect(),
                                            );
                                            let section_bottom = slots
                                                .last()
                                                .map(|(_, r)| r.bottom())
                                                .unwrap_or(status_resp.rect.bottom());
                                            rail_sections.push((
                                                module.code.clone(),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(
                                                        status_resp.rect.left(),
                                                        section_top,
                                                    ),
                                                    egui::pos2(
                                                        status_resp.rect.left()
                                                            + side_width,
                                                        section_bottom,
                                                    ),
                                                ),
                                                slots,
                                                slot_ids,
                                            ));
                                        }
                                        None => {
                                            // No version in this language
                                            // yet: name row and status
                                            // line only — still a drag
                                            // landing (the drop creates
                                            // the group, the 标记语言
                                            // create-on-the-way-in
                                            // seat).
                                            rail_sections.push((
                                                module.code.clone(),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(
                                                        status_resp.rect.left(),
                                                        section_top,
                                                    ),
                                                    egui::pos2(
                                                        status_resp.rect.left()
                                                            + side_width,
                                                        status_resp.rect.bottom(),
                                                    ),
                                                ),
                                                Vec::new(),
                                                Vec::new(),
                                            ));
                                        }
                                    }
                                }
                                // Blank rail click clears the
                                // selection (module heads,
                                // status lines and cards are
                                // content; a seam-gap click
                                // inside a section's card band
                                // is the seam's, not blank).
                                if !matches!(&light.rail_drag, Some(d) if d.seat.armed())
                                    && blank_click_clear(ui, &rail_content)
                                {
                                    let release =
                                        ui.input(|i| i.pointer.interact_pos());
                                    let in_seam_band = release.is_some_and(|pos| {
                                        rail_sections.iter().any(|(_, rect, slots, _)| {
                                            !slots.is_empty()
                                                && pos.x >= rect.left()
                                                && pos.x <= rect.right()
                                                && pos.y
                                                    >= slots.first().map_or(
                                                        rect.top(),
                                                        |(_, r)| r.top() - 12.0,
                                                    )
                                                && pos.y
                                                    <= slots.last().map_or(
                                                        rect.bottom(),
                                                        |(_, r)| r.bottom() + 12.0,
                                                    )
                                        })
                                    });
                                    if !in_seam_band {
                                        light.rail_selected.clear();
                                        light.rail_anchor = None;
                                    }
                                }
                                // The rail drag's resolve: the
                                // seam line at the landing
                                // seat, the title ghost, edge
                                // auto-scroll inside the rail's
                                // scroll area, and on release
                                // the reorder / cross-group
                                // move recorded for the
                                // epilogue. Only the dragged
                                // card moves (the #31 rule).
                                if let Some(drag) = light.rail_drag.clone().filter(|d| d.seat.armed()) {
                                    if ui.input(|i| {
                                        i.key_pressed(egui::Key::Escape)
                                    }) {
                                        light.rail_drag = None;
                                    } else if let Some(pos) = ui.input(|i| {
                                        i.pointer
                                            .interact_pos()
                                            .or_else(|| i.pointer.hover_pos())
                                    }) {
                                        let released =
                                            ui.input(|i| i.pointer.any_released());
                                        let clip = ui.clip_rect();
                                        // Edge auto-scroll: a drag
                                        // resting near the scroll
                                        // area's edge walks the
                                        // rail under it.
                                        if !released {
                                            if pos.y < clip.top() + 40.0 {
                                                ui.scroll_to_rect(
                                                    egui::Rect::from_min_size(
                                                        egui::pos2(pos.x, pos.y - 60.0),
                                                        egui::vec2(1.0, 1.0),
                                                    ),
                                                    Some(egui::Align::TOP),
                                                );
                                                ui.ctx().request_repaint();
                                            } else if pos.y > clip.bottom() - 40.0 {
                                                ui.scroll_to_rect(
                                                    egui::Rect::from_min_size(
                                                        egui::pos2(pos.x, pos.y + 60.0),
                                                        egui::vec2(1.0, 1.0),
                                                    ),
                                                    Some(egui::Align::BOTTOM),
                                                );
                                                ui.ctx().request_repaint();
                                            }
                                        }
                                        let landing = rail_sections
                                            .iter()
                                            .find(|(_, rect, _, _)| {
                                                pos.x >= rect.left() - 6.0
                                                    && pos.x <= rect.right() + 6.0
                                                    && pos.y >= rect.top() - 6.0
                                                    && pos.y <= rect.bottom() + 12.0
                                            })
                                            .map(|(code, rect, slots, ids)| {
                                                (
                                                    code.clone(),
                                                    *rect,
                                                    slots.clone(),
                                                    ids.clone(),
                                                )
                                            });
                                        if let Some((code, rect, slots, ids)) =
                                            &landing
                                        {
                                            let seam = if slots.is_empty() {
                                                0
                                            } else {
                                                column_seam_slot(slots, pos)
                                            };
                                            if slots.is_empty() {
                                                // Empty group: the
                                                // landing line under
                                                // its status row —
                                                // the shared 2pt seam
                                                // stroke (tail line
                                                // T8), as the column
                                                // seam beside it.
                                                let y = rect.bottom() + 6.0;
                                                ui.painter().line_segment(
                                                    [
                                                        egui::pos2(
                                                            clip.left() + 4.0,
                                                            y,
                                                        ),
                                                        egui::pos2(
                                                            clip.right() - 4.0,
                                                            y,
                                                        ),
                                                    ],
                                                    seam_stroke(),
                                                );
                                            } else if !(code == &drag.from_code
                                                && dragfloat_active_before_for(
                                                    ui,
                                                    "light-rail-order",
                                                    &drag.seat.ids,
                                                )
                                                .is_some())
                                            {
                                                // Same-group, the
                                                // placeholder slot is
                                                // the seat (drag-float
                                                // batch); cross-group
                                                // keeps the seam line
                                                // in the target group.
                                                paint_column_seam(
                                                    ui.painter(),
                                                    slots,
                                                    seam,
                                                    clip,
                                                    false,
                                                );
                                            }
                                            if released {
                                                if *code == drag.from_code {
                                                    // Batch reseat (S5):
                                                    // only this group's
                                                    // dragged ids reseat
                                                    // here, as one block.
                                                    // The group's own
                                                    // order, not the
                                                    // rendered slot ids:
                                                    // while the
                                                    // placeholder stands
                                                    // the dragged cards
                                                    // leave the render
                                                    // (drag-float batch).
                                                    let orig_ids: Vec<String> =
                                                        light
                                                            .canon_groups
                                                            .iter()
                                                            .find(|g| {
                                                                lang_code_of(
                                                                    &g.language,
                                                                ) == *code
                                                            })
                                                            .map(|g| {
                                                                g.pages
                                                                    .iter()
                                                                    .map(|pg| {
                                                                        pg.reference_id
                                                                            .clone()
                                                                    })
                                                                    .collect()
                                                            })
                                                            .unwrap_or_else(|| {
                                                                ids.clone()
                                                            });
                                                    let here: Vec<String> = drag
                                                        .seat
                                                        .ids
                                                        .iter()
                                                        .filter(|r| {
                                                            orig_ids.contains(r)
                                                        })
                                                        .cloned()
                                                        .collect();
                                                    // The placeholder
                                                    // seat is the drop;
                                                    // no placeholder
                                                    // keeps the seam's
                                                    // own before.
                                                    let before_id =
                                                        match dragfloat_active_before_for(
                                                            ui,
                                                            "light-rail-order",
                                                            &drag.seat.ids,
                                                        ) {
                                                            Some(before) => {
                                                                dragfloat_clear(
                                                                    ui,
                                                                    "light-rail-order",
                                                                );
                                                                before
                                                            }
                                                            None => orig_ids
                                                                [seam.min(
                                                                    orig_ids.len(),
                                                                )..]
                                                                .iter()
                                                                .find(|r| {
                                                                    !here
                                                                        .iter()
                                                                        .any(|d| {
                                                                            d == *r
                                                                        })
                                                                })
                                                                .cloned(),
                                                        };
                                                    if let Some(order) =
                                                        batch_reseat_order(
                                                            &orig_ids,
                                                            &here,
                                                            before_id.as_deref(),
                                                        )
                                                    {
                                                        let group_id = light
                                                            .canon_groups
                                                            .iter()
                                                            .find(|g| {
                                                                lang_code_of(
                                                                    &g.language,
                                                                ) == *code
                                                            })
                                                            .map(|g| g.group_id.clone())
                                                            .unwrap_or_default();
                                                        rail_act = Some(
                                                            RailAct::Reorder {
                                                                code: code.clone(),
                                                                group_id,
                                                                ids: order,
                                                            },
                                                        );
                                                    }
                                                } else {
                                                    rail_act =
                                                        Some(RailAct::Move {
                                                            reference_ids: drag
                                                                .seat
                                                                .ids
                                                                .clone(),
                                                            code: code.clone(),
                                                            before: seam
                                                                .checked_sub(1)
                                                                .and_then(|i| {
                                                                    ids.get(i)
                                                                        .cloned()
                                                                }),
                                                            after: ids
                                                                .get(seam)
                                                                .cloned(),
                                                            create_group: !light
                                                                .canon_groups
                                                                .iter()
                                                                .any(|g| {
                                                                    lang_code_of(
                                                                        &g.language,
                                                                    ) == *code
                                                                }),
                                                        });
                                                }
                                            }
                                        }
                                        if released {
                                            light.rail_drag = None;
                                        } else if clip.contains(pos) {
                                            // The card itself
                                            // floats (drag-float
                                            // batch): the bound
                                            // page as cover, in
                                            // its language group,
                                            // title as pressed.
                                            let (cover, cover_page) = modules
                                                .iter()
                                                .find(|m| {
                                                    m.code == drag.from_code
                                                })
                                                .and_then(|m| {
                                                    m.target.as_ref().map(|t| {
                                                        s(&t.version, "id")
                                                    })
                                                })
                                                .map(|vid| {
                                                    let slot = light
                                                        .canon_groups
                                                        .iter()
                                                        .find(|g| {
                                                            lang_code_of(
                                                                &g.language,
                                                            ) == drag.from_code
                                                        })
                                                        .and_then(|g| {
                                                            g.pages
                                                                .iter()
                                                                .position(|pg| {
                                                                    pg.reference_id
                                                                        == drag
                                                                            .reference_id
                                                                })
                                                        })
                                                        .unwrap_or(0);
                                                    (vid, slot)
                                                })
                                                .unwrap_or_default();
                                            let face = drag_float_face(
                                                drag.seat.title.clone(),
                                                cover,
                                                cover_page,
                                                Some(drag.from_code.clone()),
                                                None,
                                                CardTags::default(),
                                            );
                                            let rect = drag_ghost_rect(
                                                pos,
                                                drag.seat.grab,
                                                drag.seat.size,
                                                clip,
                                            );
                                            self.paint_drag_float(
                                                ui,
                                                rect,
                                                &face,
                                                drag.seat.ids.len(),
                                            );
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

        if let Some((code, landing)) = rail_open {
            // A Canon module card double-clicked: the stage
            // lands on that page of its group (the switch,
            // at the card's slot) — the single click's old
            // action, now the double click's.
            if is_canon {
                self.switch_canonical_light_group(&mut light, &code, landing);
            }
        }
        if let Some(act) = rail_act {
            if is_canon {
                let version_id = s(&light.version, "id");
                let result: Result<Option<String>, String> = match act {
                    RailAct::Reorder {
                        code,
                        group_id,
                        ids,
                    } => {
                        let body = if group_id.is_empty() {
                            json!({
                                "version_id": &version_id,
                                "language": &code,
                                "ordered_reference_ids": ids,
                            })
                        } else {
                            json!({
                                "group_id": group_id,
                                "ordered_reference_ids": ids,
                            })
                        };
                        match self.call_work(
                            "POST",
                            "/v1/page-ref-ops/reorder",
                            Some(body),
                        ) {
                            Ok(resp) => {
                                let record = crate::content_detail::reorder_record_from_outcome(
                                    &resp, &version_id, &code,
                                );
                                crate::page_history::PAGE_REF_HISTORY
                                    .lock()
                                    .unwrap()
                                    .record(record);
                                Ok(None)
                            }
                            Err(e) => Err(e.to_string()),
                        }
                    }
                    RailAct::Move {
                        reference_ids,
                        code,
                        before,
                        after,
                        create_group,
                    } => {
                        let pages: Vec<crate::content_detail::CanonicalPage> =
                            light
                                .canon_groups
                                .iter()
                                .flat_map(|g| g.pages.iter().cloned())
                                .collect();
                        let created = if create_group {
                            self.call_work(
                                "POST",
                                &format!(
                                    "/v1/module-versions/{version_id}/languages"
                                ),
                                Some(json!({ "language": code })),
                            )
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                        } else {
                            Ok(())
                        };
                        created.and_then(|_| {
                            // Batch move-in (S5): each
                            // reference lands after the
                            // previous, so the batch keeps
                            // its order at the seam.
                            let mut prev = before;
                            let mut last = None;
                            for rid in &reference_ids {
                                last = Some(self.page_ref_move_to_language_at(
                                    rid,
                                    &version_id,
                                    &code,
                                    prev.clone(),
                                    after.clone(),
                                    false,
                                    &pages,
                                )?);
                                prev = Some(rid.clone());
                            }
                            Ok(last)
                        })
                    }
                    RailAct::Six {
                        kind,
                        reference_id,
                        code,
                    } => {
                        // The effective rail selection, or
                        // this card alone (right-click
                        // selected it first).
                        let selected =
                            Self::light_rail_effective_selection(&light);
                        let ids: Vec<String> =
                            if selected.contains(&reference_id) {
                                selected
                            } else {
                                vec![reference_id.clone()]
                            };
                        let pages: Vec<crate::content_detail::CanonicalPage> =
                            light
                                .canon_groups
                                .iter()
                                .flat_map(|g| g.pages.iter().cloned())
                                .collect();
                        if kind == SIX_COPY || kind == SIX_CUT {
                            let items: Vec<crate::page_ref_state::ClipItem> =
                                pages
                                    .iter()
                                    .filter(|p| ids.contains(&p.reference_id))
                                    .map(|p| {
                                        crate::page_ref_state::ClipItem {
                                            reference_id: p
                                                .reference_id
                                                .clone(),
                                            page_id: p.id.clone(),
                                        }
                                    })
                                    .collect();
                            let count = items.len();
                            let source = Self::light_rail_list_id(
                                &version_id,
                                &code,
                            );
                            if kind == SIX_COPY {
                                self.page_ref
                                    .clipboard
                                    .set_copy(items, source);
                                Ok(Some(format!("已复制 {count} 页")))
                            } else {
                                self.page_ref
                                    .clipboard
                                    .set_cut(items, source);
                                Ok(Some(format!(
                                    "已剪切 {count} 页：粘贴成功后来源引用才会移除"
                                )))
                            }
                        } else if kind == SIX_PASTE || kind == 11 {
                            // kind 11 is the seam segment's
                            // paste pick: the seam is already
                            // located, so the card activation
                            // below stands down for it.
                            let group = light
                                .canon_groups
                                .iter()
                                .find(|g| {
                                    lang_code_of(&g.language) == code
                                })
                                .cloned();
                            match group {
                                Some(group) => {
                                    let group_id =
                                        if group.group_id.is_empty() {
                                            group
                                                .pages
                                                .first()
                                                .map(|p| p.group_id.clone())
                                                .unwrap_or_default()
                                        } else {
                                            group.group_id.clone()
                                        };
                                    if group_id.is_empty() {
                                        Err("目标语言组不存在，无法粘贴"
                                            .to_string())
                                    } else {
                                        if kind == SIX_PASTE {
                                            self.page_ref
                                                .target
                                                .activate_card(
                                                    Self::light_rail_list_id(
                                                        &version_id,
                                                        &code,
                                                    ),
                                                    reference_id.clone(),
                                                );
                                        }
                                        self.page_ref_paste(
                                            &group_id,
                                            &group.pages,
                                            &version_id,
                                            &group.language,
                                        )
                                        .map(Some)
                                    }
                                }
                                None => Err(
                                    "激活的插入位置不属于当前页面组"
                                        .to_string(),
                                ),
                            }
                        } else if kind == SIX_DELETE {
                            self.page_ref_delete(&pages, &ids)
                                .map(|count| {
                                    Some(format!(
                                        "已删除 {count} 条页面引用"
                                    ))
                                })
                        } else {
                            Ok(None)
                        }
                    }
                };
                match result {
                    Ok(msg) => {
                        if let Some(msg) = msg {
                            self.say(msg);
                        }
                        self.refresh_canonical_light(&mut light);
                    }
                    Err(e) => self.say(format!("操作失败：{e}")),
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
            }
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
                                lang: String::new(),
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
                // starts at the page on stage.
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
            }
        }
        Some(Overlay::Light(light))
    }

}
