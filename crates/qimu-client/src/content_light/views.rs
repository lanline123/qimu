//! #105 视图壳：整块 Deck 视图（缩略/备注）的打开、关闭与分发。

use super::*;

impl App {
    /// Open one of the detail's native deck views (缩略 /
    /// 备注) for the bar version, from the bottom bar's view
    /// buttons. Leaving the notes view folds its buffers
    /// back through the scripts
    /// PUT before the switch, so a view switch never drops
    /// an edit. The switch is view state only — the detail's
    /// governance state is not touched.
    pub(crate) fn open_unit_deck_view(&mut self, view: UnitDeckView) {
        self.commit_top_unit_notes();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            // The commit above filed (or deliberately kept)
            // the buffers; an editor left marked open would
            // point at a stale slot in the next view.
            st.notes_editing = None;
            st.notes_edit_base = None;
            st.notes_edit_failed = None;
            st.deck_view = view;
            if view == UnitDeckView::Notes {
                seed_unit_notes(st);
            }
        }
    }

    /// Fold the top unit frame's deck view back to the
    /// detail face (bottom-bar back / Esc / opening the
    /// embedded normal view). Returns true when a view was
    /// open and is now closed; the notes view commits on
    /// the way out.
    pub(crate) fn close_top_unit_deck_view(&mut self) -> bool {
        if self.top_unit_deck_view() == UnitDeckView::Detail {
            return false;
        }
        self.commit_top_unit_notes();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.notes_editing = None;
            st.notes_edit_base = None;
            st.notes_edit_failed = None;
            st.deck_view = UnitDeckView::Detail;
        }
        true
    }

    /// The top unit frame's deck view, for the badge and
    /// the bar's selected states: Detail everywhere else
    /// (other pages, the wall), so a view left open on a
    /// block never leaks its number or its lit button onto
    /// another page.
    pub(crate) fn top_unit_deck_view(&self) -> UnitDeckView {
        if self.page != Page::Content {
            return UnitDeckView::Detail;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => st.deck_view,
            _ => UnitDeckView::Detail,
        }
    }

    /// The detail body while a native deck view is open:
    /// the view replaces the detail face inside the same
    /// scroll area, under the unit header (the header, the
    /// Esc/back order and the bottom bar are the detail's
    /// own and stay).
    pub(crate) fn unit_deck_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        match st.deck_view {
            UnitDeckView::Thumbnails => self.unit_thumbs_view_body(ui, st),
            UnitDeckView::Notes => self.unit_notes_view_body(ui, st),
            UnitDeckView::Detail => {}
        }
    }

    /// 缩略视图 (#211) of the bar version, natively in the
    /// detail body: the version's pages as a 280-standard
    /// tile wall — the same tile the detail's own wall
    /// draws (frame, art, caption), minus the governance
    /// strips (bind bar / drag), which belong to the
    /// detail face. One page is a one-tile wall: the wall
    /// never short-circuits on count (user report
    /// 2026-11-30: a single-page drill must still switch).
    /// Click selects the page (the bar's single-page rule
    /// follows it), double-click opens #406 on it.
    fn unit_thumbs_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // No leading add_space(20) (user ruling 2026-12-01):
        // the gap under the header is the std_title B segment
        // composed in unit_header_ui, on this face too.
        let Some((uv, _)) = resolve_unit_bar_version(st) else {
            ui.label(egui::RichText::new("暂无可查看的版本").color(palette_color(TEXT_WEAK)));
            return;
        };
        let version = uv.version.clone();
        let version_id = s(&version, "id");
        let page_count = i(&version, "page_count").max(0) as usize;
        if page_count == 0 {
            ui.label(egui::RichText::new("该版本暂无页面").color(palette_color(TEXT_WEAK)));
            return;
        }
        // The bind session's page face (user ruling
        // 2026-12-03): while the session is live, the tiles
        // are page picks — each tile's key is its page's
        // entity id (the synthetic version#slot key for
        // id-less stock, the session stock's own rule), its
        // state reads the session's binding snapshot, and
        // its click feeds the session's shared selection
        // model over the shown version's selectable keys in
        // slot order. Pages bound to the anchor wear the
        // accent stroke; pages bound to other anchors are
        // inert. A double-click opens nothing — the light
        // is the session's own host, restored at settle.
        // Outside the session the face is untouched.
        let bind_keys: Vec<String> = if matches!(self.pick, Some(PickState::Bind { .. })) {
            version
                .get("pages")
                .and_then(Value::as_array)
                .map(|ps| {
                    ps.iter()
                        .enumerate()
                        .map(|(slot, pg)| {
                            let pid = s(pg, "id");
                            if pid.is_empty() {
                                format!("{version_id}#{slot}")
                            } else {
                                pid
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let bind_states: Vec<Option<BindPickPageState>> = bind_keys
            .iter()
            .enumerate()
            .map(|(slot, key)| match &self.pick {
                Some(PickState::Bind { light, bindings, .. }) => {
                    let page = DrawerPageRef {
                        unit_id: st.unit_id.clone(),
                        unit_name: String::new(),
                        version_id: version_id.clone(),
                        slot,
                        page_id: key.clone(),
                        lang: String::new(),
                        title: String::new(),
                        desc: String::new(),
                        wall: false,
                    };
                    Some(bind_pick_page_state(bindings, light, &page))
                }
                _ => None,
            })
            .collect();
        let bind_selected: Vec<String> = match &self.pick {
            Some(PickState::Bind {
                anchor, selected, ..
            }) => {
                if selected.is_empty() {
                    anchor.iter().cloned().collect()
                } else {
                    selected.clone()
                }
            }
            _ => Vec::new(),
        };
        let (cols, cell_w) = showroom_columns(ui, 280.0);
        let inner_w = (cell_w - 4.0).max(120.0);
        let mut open_slot: Option<usize> = None;
        for row_start in (0..page_count).step_by(cols) {
            let row_end = (row_start + cols).min(page_count);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for slot in row_start..row_end {
                    egui::Frame::NONE
                        .fill(palette_color(PANEL_BG))
                        .stroke(egui::Stroke::new(
                            1.5,
                            if !bind_keys.is_empty() {
                                // The bind session's tile
                                // states (see the prelude):
                                // picked and bound-to-anchor
                                // tiles wear the accent
                                // stroke; everything else
                                // keeps the plain line.
                                let key = bind_keys.get(slot);
                                let picked = key
                                    .is_some_and(|k| bind_selected.contains(k));
                                let bound = matches!(
                                    bind_states.get(slot),
                                    Some(Some(BindPickPageState::Bound))
                                );
                                if picked || bound {
                                    ACCENT
                                } else {
                                    palette_color(LINE_34)
                                }
                            } else if matches!(&st.visual_sel, Some(UnitVisualSel::Page(s)) if *s == slot) {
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
                                    &page_title(&version, slot),
                                );
                                if response.clicked() {
                                    if !bind_keys.is_empty() {
                                        // The bind session's
                                        // tile click (see the
                                        // prelude): selectable
                                        // tiles only, into the
                                        // session's selection
                                        // model; the frame's
                                        // own page selection is
                                        // not the session's to
                                        // move.
                                        if matches!(
                                            bind_states.get(slot),
                                            Some(Some(BindPickPageState::Selectable))
                                        ) {
                                            if let Some(key) =
                                                bind_keys.get(slot).cloned()
                                            {
                                                let order: Vec<String> = bind_keys
                                                    .iter()
                                                    .zip(bind_states.iter())
                                                    .filter(|(_, state)| {
                                                        matches!(
                                                            state,
                                                            Some(BindPickPageState::Selectable)
                                                        )
                                                    })
                                                    .map(|(k, _)| k.clone())
                                                    .collect();
                                                let mods =
                                                    ui.input(|i| i.modifiers);
                                                if let Some(PickState::Bind {
                                                    anchor,
                                                    selected,
                                                    ..
                                                }) = &mut self.pick
                                                {
                                                    apply_wall_select(
                                                        anchor, selected, &order,
                                                        &key, mods,
                                                    );
                                                }
                                            }
                                        }
                                    } else {
                                        st.selected_page = Some(slot);
                                        st.visual_sel =
                                            Some(UnitVisualSel::Page(slot));
                                    }
                                }
                                if response.double_clicked() && bind_keys.is_empty() {
                                    open_slot = Some(slot);
                                }
                                match bind_states.get(slot) {
                                    Some(Some(BindPickPageState::Bound)) => {
                                        response.on_hover_text(tr("已绑到当前页"));
                                    }
                                    Some(Some(BindPickPageState::Occupied)) => {
                                        response
                                            .on_hover_text(tr("这一页已绑在其他页上"));
                                    }
                                    _ => {}
                                }
                                ui.add_space(10.0);
                            });
                        });
                }
            });
            ui.add_space(12.0);
        }
        if let Some(slot) = open_slot {
            self.open_light(st, &version, slot);
        }
    }

    /// Close the Deck-context light ahead of a deck view-page
    /// switch: the switch opens its page over the deck frame,
    /// and the light may not stay floating above it (the
    /// #406 convergence disposition). An editor still open
    /// on the light commits first, through the same dispatch
    /// light_ui's focus loss uses — a close never eats an
    /// unsaved script (the #212 close discipline). No-op
    /// when no Deck light is open.
    pub(crate) fn close_deck_light(&mut self) {
        let Some(pos) = self.overlays.iter().rposition(|o| {
            matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Deck { .. }))
        }) else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Close the open light, whichever context it carries
    /// (Unit / Plain / Deck) — the bottom-bar view
    /// switches' close-first. #105 is an overlay that every
    /// view body renders in its own place (the substitution
    /// in the content / index / showroom bodies and in
    /// seq_thumbs_body / notes_body / normal_slot_body), so
    /// a switch that leaves it open installs its view where
    /// nobody can see it: the slot lands, the lit state
    /// follows, and the screen stays on the light. The
    /// close runs the same note commit as close_deck_light
    /// — an editor still open on the light files first, a
    /// close never eats an unsaved script. No-op when no
    /// light is open.
    pub(crate) fn close_light(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Whether this light is the Deck-context light of the
    /// deck frame currently on top of the showroom stack —
    /// the gate both the showroom host (showroom_body) and
    /// the overlay stack's keep condition read, so a light
    /// whose deck is gone is never rendered or kept.
    pub(crate) fn deck_light_matches(&self, light: &LightState) -> bool {
        let LightCtx::Deck { item } = &light.ctx else {
            return false;
        };
        match self.showroom.stack.top() {
            SrFrame::Deck(d) => s(&d.item, "id") == s(item, "id"),
            _ => false,
        }
    }
}
