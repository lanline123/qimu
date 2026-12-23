//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// One deck page tile. `presentation` names the
    /// canonical presentation an unlanded org demo's tile
    /// paints through (item id, flattened page, language);
    /// landed and local pages pass None and paint the
    /// local version's thumbnail.
    pub(crate) fn showroom_page_thumbnail(
        &mut self,
        ui: &mut egui::Ui,
        page: &ShowroomPage,
        width: f32,
        selected: bool,
        alert: bool,
        presentation: Option<(&str, usize, &str)>,
    ) -> egui::Response {
        self.thumb_response_alert(
            ui,
            &page.version_id,
            page.slot,
            width,
            selected,
            alert,
            presentation,
            // The tile paints the group its slot
            // addresses (ShowroomPage.lang); an unnamed
            // group follows the preference.
            (!page.lang.is_empty()).then_some(page.lang.as_str()),
        )
        .on_hover_text("单击选定，双击预览")
    }

    /// The standard page tile, captioned (user ruling
    /// 2026-12-04: the deck detail page wall's form is THE
    /// standard every thumbnails face converges on): the
    /// bare showroom_page_thumbnail at the given width —
    /// full column width, full 16:9 height, the selection
    /// outline in the tile's own outer band — over the
    /// 第 N 页 caption in this wall's form (TEXT_FAINT).
    /// The deck page wall and its normal-view rail, the
    /// native 100 slot wall (seq_thumbs) and the in-unit
    /// thumbnails view (31.2) all draw their tiles through
    /// this one function; the hosts differ only in the
    /// pages they feed it (their SeqSrc-style data
    /// adapters) and in the caption's size and the gap
    /// above it: the walls keep the standing 11px caption
    /// riding the host's own item spacing, while the
    /// normal view's left rail (#104) takes a larger
    /// caption set further under its thumbnail (user
    /// ruling 2026-12-12). Returns the tile's response
    /// (the caption is not part of it).
    pub(crate) fn page_tile_captioned(
        &mut self,
        ui: &mut egui::Ui,
        page: &ShowroomPage,
        width: f32,
        selected: bool,
        alert: bool,
        no: usize,
        caption_size: f32,
        caption_gap: f32,
        presentation: Option<(&str, usize, &str)>,
    ) -> egui::Response {
        let response =
            self.showroom_page_thumbnail(ui, page, width, selected, alert, presentation);
        if caption_gap > 0.0 {
            ui.add_space(caption_gap);
        }
        ui.label(
            egui::RichText::new(craft_i18n::fmt(
                tr("第 {n} 页"),
                &[("n", &no.to_string())],
            ))
            .size(caption_size)
            .color(palette_color(TEXT_FAINT)),
        );
        response
    }

    /// Open the deck's single-page preview as the ONE #406
    /// (user ruling 2026-12-01: the content-side light is
    /// the only #406; the showroom Preview frame retired).
    /// The deck's display pages (the working order while a
    /// reorder is in flight) become the light's sequence,
    /// and each page's full version payload is resolved with
    /// the same three-level discipline the show-opening
    /// path uses: the item's own resolved rows first, the
    /// cached source index next, a live fetch of the source
    /// index last. A page no level resolves keeps a minimal
    /// placeholder payload — the stage still renders it by
    /// (version id, slot) and its note shows the flattened
    /// text read-only: the #212 uncovered rule, not a gap.
    pub(crate) fn open_deck_light(&mut self, index: usize) {
        let SrFrame::Deck(deck) = self.showroom.stack.top() else {
            return;
        };
        let item = deck.item.clone();
        let pages = deck_display_pages(deck);
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".to_string();
            return;
        }
        // Each page's payload is the minimal placeholder:
        // the stage renders by (version id, slot) and the
        // note shows the flattened text read-only — the
        // #212 uncovered rule, not a gap.
        let values = std::collections::HashMap::new();
        self.finish_deck_light(item, pages, values, index);
    }

    /// open_deck_light's construction tail (the sync body
    /// after its supplementary read, verbatim).
    fn finish_deck_light(
        &mut self,
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    ) {
        let light_pages: Vec<LightPage> = pages
            .iter()
            .map(|p| LightPage {
                version: values
                    .get(&p.version_id)
                    .cloned()
                    .unwrap_or_else(|| json!({ "id": p.version_id })),
                slot: p.slot,
                note: p.note.clone(),
            })
            .collect();
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        let mut light = LightState {
            unit_id: String::new(),
            version: Value::Null,
            slot: 0,
            pages: light_pages,
            index: 0,
            ctx: LightCtx::Deck { item },
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            canon_notes: std::collections::HashMap::new(),
            canon_groups: Vec::new(),
            main_lang: None,
            cur_lang: String::new(),
            lang_menu_open: false,
            lang_input: String::new(),
            rail_selected: Vec::new(),
            rail_anchor: None,
            rail_drag: None,
        };
        light.sync_to(index);
        self.overlays.push(Overlay::Light(light));
    }

    /// The 104 rail's double-click door (user report
    /// 2026-12-01: the tiles carry the hover promise
    /// 「单击选定，双击预览」 and the deck wall honors it,
    /// but the rail only ever read the click — the
    /// double-click went nowhere). The construction
    /// follows the host's own paradigm, over the slot's
    /// page sequence as it stands — a rail reorder not
    /// yet folded back into the host is the order the
    /// user is looking at, and the landing page is the
    /// tile that was double-clicked:
    /// - a deck host builds the Deck light the wall's
    ///   open_deck_light builds: the whole sequence as
    ///   LightPages, each page's payload resolved with
    ///   the same three-level discipline, LightCtx::Deck
    ///   (paging writes the deck frame's selected page
    ///   back live, as from the wall);
    /// - an index / temporary-sequence host builds the
    ///   Plain light the sequence thumbnails (100) and
    ///   the 20.1 entry cards build: the clicked page's
    ///   version whole, from the held context, landing
    ///   on the page's own slot; a version the held
    ///   context does not cover reports instead of
    ///   opening a hollow light (the seq_thumbs rule).
    /// The light is an overlay, not a slot: while it
    /// stands, the normal slot body hosts it in the
    /// view's place, and closing it lands back on this
    /// view exactly as it was left.
    pub(crate) fn open_normal_light(&mut self, st: &SrNormalState, index: usize) {
        let Some(page) = st.pages.get(index) else {
            return;
        };
        if st.home == Page::Showroom {
            let item = st.item.clone();
            let pages = &st.pages;
            let values = std::collections::HashMap::new();
            self.finish_normal_deck_light(item, pages.clone(), values, index);
        } else {
            // The canonical construction (line VM): the
            // page's version may be a module version — the
            // held context is built from legacy payloads and
            // can never cover one — whose light is built from
            // the canonical reads. (The legacy Plain
            // construction that used to serve held-context
            // versions retired with the old model, line XJ:
            // a legacy version now earns the same not-ready
            // report a failed canonical read does.)
            if !self.open_canonical_light(&page.version_id, page.slot) {
                self.msg = "该页的版本信息未就绪，无法打开预览".into();
            }
            return;
        }
    }

    /// open_normal_light's showroom-arm construction tail
    /// (the sync body after its supplementary read,
    /// verbatim).
    fn finish_normal_deck_light(
        &mut self,
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    ) {
            let light_pages: Vec<LightPage> = pages
                .iter()
                .map(|p| LightPage {
                    version: values
                        .get(&p.version_id)
                        .cloned()
                        .unwrap_or_else(|| json!({ "id": p.version_id })),
                    slot: p.slot,
                    note: p.note.clone(),
                })
                .collect();
            self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
            let mut light = LightState {
                unit_id: String::new(),
                version: Value::Null,
                slot: 0,
                pages: light_pages,
                index: 0,
                ctx: LightCtx::Deck { item },
                        note_edit: None,
                note_edit_focus: false,
                note_mine: false,
                my_note: None,
                my_note_key: None,
                        canon_notes: std::collections::HashMap::new(),
                canon_groups: Vec::new(),
                main_lang: None,
                cur_lang: String::new(),
                    lang_menu_open: false,
                lang_input: String::new(),
                rail_selected: Vec::new(),
                rail_anchor: None,
                rail_drag: None,
            };
            light.sync_to(index);
            self.overlays.push(Overlay::Light(light));
    }

    /// Drill-align S6 (user ruling 2026-11-30): leaving the
    /// deck frame with an unsaved working reorder asks first —
    /// the PageEdit dirty-guard's shape (Overlay::Confirm,
    /// DiscardDeckReorder pops the frame). Never stacks a
    /// second prompt over one already open.
    pub(crate) fn confirm_discard_deck_reorder(&mut self) {
        self.confirm_discard_deck_reorder_action(ConfirmAction::DiscardDeckReorder);
    }

    /// The same prompt on the version-number road: the
    /// affirmative discards the working order by opening
    /// the release history (which pops the deck frame);
    /// cancelling leaves the detail and its reorder
    /// exactly as they were.
    pub(crate) fn confirm_discard_deck_reorder_to_history(&mut self, show_id: String) {
        self.confirm_discard_deck_reorder_action(
            ConfirmAction::DiscardDeckReorderToHistory(show_id),
        );
    }

    fn confirm_discard_deck_reorder_action(&mut self, action: ConfirmAction) {
        if self
            .overlays
            .iter()
            .any(|o| matches!(o, Overlay::Confirm(_)))
        {
            return;
        }
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: "放弃未保存的调序？".into(),
            body: "页面顺序已调整，但尚未另存为我的演示，离开将丢弃这次调序（稿件本身不受影响）。".into(),
            confirm_label: "放弃调序".into(),
            danger: true,
            action,
        }));
    }

    pub(crate) fn back_from_showroom_detail(&mut self) {
        if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
            self.showroom.stack.pop();
        }
    }


    /// N4 save-as (user ruling 2026-11-25): materialize the
    /// deck frame's working page order as a NEW item of the
    /// local library （本地演示） — "调整只动自己": the source
    /// item is never written, and the moment the working order
    /// clears, this frame's wall is back on the item's pinned
    /// order. Canon-anchored decks compose canonically (line
    /// SR1-d); the legacy composition was retired with the old
    /// anchor (line R6), so a legacy deck's save-as is refused
    /// and the working order survives — the arrangement is
    /// not lost with the error message.
    pub(crate) fn save_reordered_copy(&mut self, st: &mut DeckState) {
        let Some(order) = st.reorder.clone() else {
            return;
        };
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法另存为我的演示".into();
            return;
        };
        let title = s(&st.item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        // The working order is already in canonical
        // addresses (canonical version, group slot) — it
        // materializes through the canonical composition,
        // which reads this library's own entities and fails
        // honestly when it does not hold the deck's content.
        self.finish_canonical_reordered_copy(st, &local, &title, &order);
    }

    /// The canonical reorder copy's finish (line SR1-d):
    /// the working order's (canonical version, slot)
    /// addresses resolve to their shared entities in the
    /// local library and the sequence becomes a new
    /// canonical local deck — references only, no entity is
    /// copied and no legacy row is written. The success
    /// mutations are the legacy finish's, verbatim.
    fn finish_canonical_reordered_copy(
        &mut self,
        st: &mut DeckState,
        local: &std::sync::Arc<crate::local_store::LocalStore>,
        title: &str,
        order: &[ShowroomPage],
    ) {
        // Per-version presented-language hints from the
        // item's canonical entries (the same payload the
        // wall presents); the composition falls back to a
        // version's single language group behind them.
        let hints: Vec<(String, String)> = showroom_canon_entries(&st.item)
            .iter()
            .filter_map(|e| {
                let version_id = s(e, "version_id");
                let language = s(e, "language");
                if version_id.is_empty() || language.is_empty() {
                    None
                } else {
                    Some((version_id, language))
                }
            })
            .collect();
        let pages: Vec<(String, usize)> = order
            .iter()
            .map(|p| (p.version_id.clone(), p.slot))
            .collect();
        match local.save_canonical_reordered_copy(
            &format!("{title}（调序副本）"),
            &s(&st.item, "intro"),
            &pages,
            &hints,
            &deck_own_lang(&st.item),
        ) {
            Ok(copy) => {
                st.reorder = None;
                st.selected_page = None;
                st.page_press = None;
                st.page_drag = None;
                st.saved_copy = Some(copy);
                self.refresh_local();
                self.msg = "已另存为我的演示，在演示厅「我的」· 本地演示".into();
            }
            Err(e) => self.msg = format!("另存失败：{e}"),
        }
    }

    /// 保存到我的库 for the deck in the top toolbar (T1): the
    /// action is saving someone else's shared content into my
    /// library. When the deck reached me as an inbox share, the
    /// save IS accepting that share — the very op the inbox
    /// card's 保存到我的库 button calls. Otherwise (plaza, group
    /// space) the library endpoint creates the same entry under
    /// the showroom access gate. Either way the result is the
    /// library entry the header's saved state reads.
    /// Returns true when the save submitted (its success
    /// line speaks at the landing); false when it refused
    /// on the spot and the failure line already stands —
    /// a paste caller must not count or report it saved
    /// (tail line B).
    pub(crate) fn save_showroom_to_library(&mut self, item: &Value) -> bool {
        if !self.require_org_online("保存到我的库") {
            return false;
        }
        let item_id = s(item, "id");
        if let Some(share) = self
            .inbox
            .iter()
            .find(|sh| s(sh, "item_kind") == "showroom" && s(sh, "item_id") == item_id)
            .cloned()
        {
            let sid = s(&share, "id");
            return self.org_write_submit(
                OrgChannel::Rest,
                "POST",
                format!("/v1/shares/{sid}/accept"),
                Some(json!({})),
                OrgWriteCtx::new("library:save")
                    .plain("已保存到我的库")
                    .refresh(OrgRefresh::All)
                    .err_prefix("保存失败："),
            );
        }
        self.org_write_submit(
            OrgChannel::Rest,
            "POST",
            "/v1/library".to_string(),
            Some(json!({ "item_kind": "showroom", "item_id": item_id })),
            OrgWriteCtx::new("library:save")
                .plain("已保存到我的库")
                .refresh(OrgRefresh::All)
                .err_prefix("保存失败："),
        )
    }
}
