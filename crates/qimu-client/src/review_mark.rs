//! 人工复核标记（中性安家，六阶段 R0）：工具栏复核座位与版本
//! 复核 chip 的绘制。原住 content_detail/review_mark.rs，被
//! products / showroom 多墙与工具栏共用，现整文件迁此；本体
//! 逐字不变。

use super::*;

// ------------------------------------------------------------
// 人工复核 — the toolbar seat for the version review mark
// (user ruling 2026-12-04 20:54 / 20:58).
//
// The mark itself lives in core (one flag per version, two
// source wordings): a version born from AI translation
// carries the machine mark (「机翻」) from birth — set at
// the translation landing in translate_service.rs — and this seat
// is the human side of the same flag. ONE icon button in
// the top toolbar, standing next to the Swap seat and the
// AI-translation seat on every page the toolbar renders.
// No selection → the face shows, greyed, with the reason on
// hover (the toolbar's standing three-state rule).
//
// The object model is the bottom-to-top ladder (user
// ruling 2026-12-12, superseding the translation-twin
// collection): a mark sits on ONE object and displays
// upward through whoever references it, never downward.
// A selected module / entry card marks that VERSION; a
// selected index (no entry card active), deck or product
// marks the CONTAINER ITSELF — the versions inside are
// untouched. Display follows the same ladder: a version
// mark shows wherever the version is referenced, an
// index mark on the index and on decks referencing /
// published from it, a deck or product mark on itself
// alone. (The translation seat keeps its own collection;
// the two seats no longer twin.)
//
// A click flips EVERY named object individually: a
// marked object clears its mark — a human has reviewed
// it; an unmarked object gains the manual mark
// (「需复核」). The mark is a pure reminder: it gates no
// publish, no export, no action anywhere. The flip itself
// runs through the local dispatcher's review-mark-toggle
// arm under one lock; objects this library does not hold
// count as refused — marks are writable only on locally
// held objects, server-held ones following the standing
// materialize-first discipline (the same rule the
// translation seat's 甲案 landing applies).
// ------------------------------------------------------------

/// The selection as the click collected it, one list per
/// ladder rung: `direct` version ids (already resolved —
/// the shown / in-use picks only the UI can see), and
/// container ids for the index / deck / product rungs.
/// The dispatch arm flips each named object itself; it
/// never resolves a container down to its versions.
#[derive(Default)]
struct ReviewAsk {
    direct: Vec<String>,
    indexes: Vec<String>,
    decks: Vec<String>,
    products: Vec<String>,
}

impl ReviewAsk {
    fn is_empty(&self) -> bool {
        self.direct.is_empty()
            && self.indexes.is_empty()
            && self.decks.is_empty()
            && self.products.is_empty()
    }
}

impl App {
    /// The toolbar's 人工复核 seat: an eye icon beside the
    /// translation seat. Enabled, a click flips every
    /// selected target's review mark at once; the summary
    /// toast speaks the tallies.
    pub(crate) fn review_toolbar_seat(&mut self, ui: &mut egui::Ui, icons: ChromeIcons) {
        let (enabled, tip) = self.review_seat_state();
        if !enabled {
            icons.tool_with_tip(
                ui,
                ChromeIcon::Eye,
                "人工复核",
                tip,
                false,
                false,
                true,
            );
            return;
        }
        let resp = icons.tool(ui, ChromeIcon::Eye, "人工复核", true, false, true);
        if resp.clicked() {
            self.run_review_toggle();
        }
    }

    /// Why the seat cannot flip, when it cannot — the gates
    /// in their reading order: the toggle writes to the
    /// local library, so a closed library leaves nothing to
    /// write to; a detail standing in its language-switched
    /// view is read-only for writes (the standing carve-outs
    /// do not include marking); and with no selection
    /// anywhere there is no object.
    fn review_seat_state(&self) -> (bool, &'static str) {
        if self.local.is_none() {
            return (false, "本地库未打开");
        }
        let switched = match self.page {
            Page::Index => false,
            Page::Showroom => matches!(
                self.showroom.stack.top(),
                SrFrame::Deck(d) if d.view_lang.is_some()
            ),
            Page::Products => matches!(
                self.products.stack.top(),
                ProductsFrame::Detail(d) if d.view_lang.is_some()
            ),
            _ => false,
        };
        if switched {
            return (false, "语言切换查看中，请先切回原文");
        }
        if !self.review_selection_present() {
            return (false, "先选择要复核的对象");
        }
        (true, "")
    }

    /// Whether the current page carries a selection the seat
    /// can act on — the cheap presence half of
    /// `collect_review_ask`, the twin of the translation
    /// seat's presence read.
    fn review_selection_present(&self) -> bool {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(_) => true,
                ContentFrame::Wall(_) => {
                    !self.wall_bar_targets().is_empty()
                        || (self.content.module_selected_id.is_some()
                            && !self.content.cache_open)
                }
            },
            Page::Index => {
                self.canonical_review_target().is_some()
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(_) => true,
                SrFrame::Wall => !self.showroom.targets().is_empty(),
            },
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(_) => true,
                ProductsFrame::Wall => {
                    !self.products.multi.is_empty() || self.products.selected.is_some()
                }
            },
            _ => false,
        }
    }

    /// Collect the current selection as a ReviewAsk — the
    /// twin of `collect_translate_ask`, minus the names.
    /// Direct module versions resolve HERE, from the
    /// payloads on screen — the #31 frame's shown version,
    /// and for wall cards the cover pair (`wall_cover_row`:
    /// the same three-key in-use derivation the card face
    /// itself runs, so the flipped version is the very
    /// version the card shows; a draft-only block falls back
    /// to its working draft, the version its detail would
    /// show). Containers travel as ids or as the version
    /// references their held payloads already carry; the
    /// dispatch arm resolves the rest.
    fn collect_review_ask(&self) -> ReviewAsk {
        let mut ask = ReviewAsk::default();
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    if let Some(cu) = &st.canonical {
                        // A canonical #31 frame (line UB,
                        // gap G-U1): the frame's own selected
                        // version — the twin of the translation
                        // seat's canonical arm.
                        if let Some(vid) = &cu.selected_version {
                            ask.direct.push(vid.clone());
                        }
                    } else {
                        let prio = self.lang_priority_codes();
                        if let Some(shown) =
                            crate::content_detail::unit_wall_shown_version(st, &prio)
                        {
                            let vid = s(&shown, "id");
                            if !vid.is_empty() {
                                ask.direct.push(vid);
                            }
                        }
                    }
                }
                ContentFrame::Wall(_) => {
                    let prio = self.lang_priority_codes();
                    for uid in self.wall_bar_targets() {
                        let Some(item) = self.units.iter().find(|it| {
                            it.get("unit")
                                .map(|u| s(u, "id") == uid)
                                .unwrap_or(false)
                        }) else {
                            continue;
                        };
                        let rends = item
                            .get("renditions")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if let Some((_, v)) = wall_cover_row(&prio, &rends) {
                            let vid = s(&v, "id");
                            if !vid.is_empty() {
                                ask.direct.push(vid);
                                continue;
                            }
                        }
                        // A draft-only block: its working
                        // draft is the version on show.
                        for row in &rends {
                            if let Some(w) = row.get("working") {
                                let vid = s(w, "id");
                                if !vid.is_empty() {
                                    ask.direct.push(vid);
                                    break;
                                }
                            }
                        }
                    }
                    // The canonical #30 workspace's own
                    // selection (line UB, gap G-U1): the
                    // twin of the translation seat's arm.
                    if !self.content.cache_open {
                        if let Some(mid) = self.content.module_selected_id.clone() {
                            if let Some((vid, _)) =
                                self.canonical_module_seat_target(&mid)
                            {
                                ask.direct.push(vid);
                            }
                        }
                    }
                }
            },
            Page::Index => {
                // The ladder on this face: an active entry
                // card marks its resolved VERSION; no card
                // active marks the INDEX itself (open detail
                // or #20 wall selection alike).
                if let Some((is_version, id)) = self.canonical_review_target() {
                    if is_version {
                        ask.direct.push(id);
                    } else {
                        ask.indexes.push(id);
                    }
                }
            }
            Page::Showroom => match self.showroom.stack.top() {
                // A deck marks ITSELF (2026-12-12): the open
                // deck, or each selected wall card's deck —
                // never the versions inside it.
                SrFrame::Deck(st) => {
                    let id = s(&st.item, "id");
                    if !id.is_empty() {
                        ask.decks.push(id);
                    }
                }
                SrFrame::Wall => {
                    for id in self.showroom.targets() {
                        if let Some(item) = self.review_find_showroom_item(&id) {
                            let deck_id = s(&item, "id");
                            if !deck_id.is_empty() && !ask.decks.contains(&deck_id) {
                                ask.decks.push(deck_id);
                            }
                        }
                    }
                }
            },
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(st) => {
                    ask.products.push(st.product_id.clone());
                }
                ProductsFrame::Wall => {
                    if !self.products.multi.is_empty() {
                        ask.products.extend(self.products.multi.iter().cloned());
                    } else if let Some(sel) = &self.products.selected {
                        ask.products.push(sel.clone());
                    }
                }
            },
            _ => {}
        }
        ask
    }

    /// Find one showroom item payload among the lists the
    /// client already holds — the twin of the translation
    /// seat's finder: the merged walls' entries first (their
    /// selection ids are the merged rows' own), then the
    /// plain local / live lists. An item found nowhere
    /// contributes nothing.
    fn review_find_showroom_item(&self, id: &str) -> Option<Value> {
        let hit = |e: &Value| Self::sr_entry_sel_id(e) == id || s(e, "id") == id;
        if let Some(e) = self.uni_entries().into_iter().find(|e| hit(e)) {
            return Some(e);
        }
        if let Some(e) = self.all_zone_entries().into_iter().find(|e| hit(e)) {
            return Some(e);
        }
        if let Some(e) = self.local_showroom.iter().find(|e| hit(e)) {
            return Some(e.clone());
        }
        if let Some(e) = self.showroom_live.iter().find(|e| hit(e)) {
            return Some(e.clone());
        }
        None
    }

    /// Run the flip through the local dispatcher's toggle
    /// arm (synchronous, local-first — the same call seat
    /// the #31 rename writes through), speak the tallies,
    /// and refresh the faces that draw the chips: the units
    /// channel re-reads the walls, and an open module detail
    /// whose module was touched reloads in place.
    fn run_review_toggle(&mut self) {
        let ask = self.collect_review_ask();
        if ask.is_empty() {
            self.say(tr("先选择要复核的对象"));
            return;
        }
        let body = json!({
            "direct": ask.direct,
            "indexes": ask.indexes,
            "decks": ask.decks,
            "products": ask.products,
        });
        match self.call_work("POST", "/v1/versions/review-mark-toggle", Some(body)) {
            Ok(v) => {
                let marked = v["marked"].as_u64().unwrap_or(0);
                let cleared = v["cleared"].as_u64().unwrap_or(0);
                let refused = v["refused"].as_u64().unwrap_or(0);
                let mut parts: Vec<String> = Vec::new();
                if marked > 0 {
                    parts.push(craft_i18n::fmt(
                        tr("已打上需复核标记（{n} 处）"),
                        &[("n", &marked.to_string())],
                    ));
                }
                if cleared > 0 {
                    parts.push(craft_i18n::fmt(
                        tr("已取消复核标记（{n} 处）"),
                        &[("n", &cleared.to_string())],
                    ));
                }
                if refused > 0 {
                    parts.push(craft_i18n::fmt(
                        tr("另有 {n} 个对象不在本地库中，已跳过"),
                        &[("n", &refused.to_string())],
                    ));
                }
                if parts.is_empty() {
                    parts.push(tr("未找到可标记的对象").to_string());
                }
                self.say(parts.join("；"));
                self.changed(Change::Units);
                let open_unit = match self.content.stack.top() {
                    ContentFrame::Unit(st) => Some(st.unit_id.clone()),
                    _ => None,
                };
                if let Some(uid) = open_unit {
                    let touched = v["units"]
                        .as_array()
                        .map(|a| a.iter().any(|u| u.as_str() == Some(uid.as_str())))
                        .unwrap_or(false);
                    if touched {
                        self.reload_unit_detail(&uid);
                    }
                }
            }
            Err(e) => self.say(e),
        }
    }
}

impl App {
    /// The review mark standing on one version, as its
    /// source wording ("machine" / "manual"). The units
    /// payload answers first — every row is the local
    /// dispatcher's `unit_json`, whose `review_marks` map
    /// is keyed by version id. That map joins the LEGACY
    /// versions/renditions tables, so a canonical module
    /// version's mark never appears in it: the seat
    /// flipped the mark in core's table and no card face
    /// ever painted the chip (only the toast showed —
    /// user report 2026-12-12 on #20.1.1). The fallback
    /// reads core's mark table through the local library
    /// directly, so canonical versions surface their chip
    /// on every face below — entry cards, wall cards,
    /// deck cards, product faces (user ruling 2026-12-04
    /// 22:37/22:38: the display propagates up every
    /// level). Marks are only ever written on locally
    /// held versions (the toggle's materialize-first
    /// rule), so a version this library does not hold
    /// still reads None.
    pub(crate) fn review_mark_source(&self, vid: &str) -> Option<String> {
        if vid.is_empty() {
            return None;
        }
        for item in &self.units {
            if let Some(mark) = item
                .get("review_marks")
                .and_then(Value::as_object)
                .and_then(|m| m.get(vid))
            {
                return Some(s(mark, "source"));
            }
        }
        self.local
            .as_ref()
            .and_then(|local| local.review_mark_source(vid))
    }

    /// Paint the review reminder chip for one mark source
    /// — the violet pair, 「机翻」 for a machine-born
    /// version, 「需复核」 for a human-marked one. The one
    /// painting every propagated face shares, identical to
    /// the #30 / #31 chips the review line landed.
    pub(crate) fn paint_review_chip(ui: &mut egui::Ui, source: &str) {
        let label = if source == "machine" {
            tr("机翻")
        } else {
            tr("需复核")
        };
        chip(ui, label, palette_color(CHIP_VIOLET_FG), CHIP_VIOLET_BG);
    }

    /// Lookup + paint in one call, for the card faces that
    /// present a version by id (deck wall cards, deck
    /// detail segments, product faces): paints the chip
    /// when the presented version carries a mark, nothing
    /// when it does not. Returns whether a chip was
    /// painted.
    pub(crate) fn paint_review_chip_for(&self, ui: &mut egui::Ui, vid: &str) -> bool {
        match self.review_mark_source(vid) {
            Some(source) => {
                Self::paint_review_chip(ui, &source);
                true
            }
            None => false,
        }
    }

    /// One container's own mark source (index / deck /
    /// product), read from the local library — the upper
    /// rungs of the ladder (2026-12-12).
    pub(crate) fn object_review_mark_source(&self, kind: &str, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        self.local
            .as_ref()
            .and_then(|local| local.object_review_mark_source(kind, id))
    }

    /// Lookup + paint for one container's own mark.
    pub(crate) fn paint_object_review_chip_for(
        &self,
        ui: &mut egui::Ui,
        kind: &str,
        id: &str,
    ) -> bool {
        match self.object_review_mark_source(kind, id) {
            Some(source) => {
                Self::paint_review_chip(ui, &source);
                true
            }
            None => false,
        }
    }

    /// The propagated chip for a container card (index /
    /// deck / product wall cards and detail heads): ONE
    /// chip when anything on the ladder under — or at —
    /// this card carries a mark: any referenced version in
    /// `version_ids`, the referencing index's own mark, the
    /// deck's own, the product's own. Empty ids stand for
    /// rungs the card does not have. A manual mark outranks
    /// the machine wording when both stand (the human
    /// reminder is the one asking for action). Returns
    /// whether a chip was painted.
    pub(crate) fn paint_propagated_review_chip(
        &self,
        ui: &mut egui::Ui,
        version_ids: &[String],
        index_id: &str,
        deck_id: &str,
        product_id: &str,
    ) -> bool {
        match self.propagated_review_source(version_ids, index_id, deck_id, product_id) {
            Some(source) => {
                Self::paint_review_chip(ui, &source);
                true
            }
            None => false,
        }
    }

    /// The propagated chip's source alone, for seats that
    /// paint inside a component row (the std_title title
    /// chip): the same ladder read as
    /// `paint_propagated_review_chip`, live from the local
    /// library every frame.
    pub(crate) fn propagated_review_source(
        &self,
        version_ids: &[String],
        index_id: &str,
        deck_id: &str,
        product_id: &str,
    ) -> Option<String> {
        fn merge(found: Option<String>, source: Option<String>) -> Option<String> {
            match (found, source) {
                (Some(f), _) if f == "manual" => Some(f),
                (_, Some(s)) => Some(s),
                (f, None) => f,
            }
        }
        let mut found: Option<String> = None;
        for vid in version_ids {
            found = merge(found, self.review_mark_source(vid));
            if found.as_deref() == Some("manual") {
                break;
            }
        }
        if found.as_deref() != Some("manual") {
            found = merge(found, self.object_review_mark_source("index", index_id));
            found = merge(found, self.object_review_mark_source("deck", deck_id));
            found = merge(found, self.object_review_mark_source("product", product_id));
        }
        found
    }

    /// The propagated chip for one deck payload (wall card
    /// or detail head): its referenced versions (canonical
    /// entries / resolved entries / the cover the caller
    /// presents), its source index's own mark, and the
    /// deck's own mark.
    pub(crate) fn paint_deck_review_chip(
        &self,
        ui: &mut egui::Ui,
        item: &Value,
        cover_vid: &str,
    ) -> bool {
        match self.deck_review_source(item, cover_vid) {
            Some(source) => {
                Self::paint_review_chip(ui, &source);
                true
            }
            None => false,
        }
    }

    /// The deck chip's source alone (the std_title seat).
    pub(crate) fn deck_review_source(&self, item: &Value, cover_vid: &str) -> Option<String> {
        let mut vids: Vec<String> = Vec::new();
        if !cover_vid.is_empty() {
            vids.push(cover_vid.to_string());
        }
        if let Some(rows) = item["canon_entries"].as_array() {
            for row in rows {
                let vid = s(row, "version_id");
                if !vid.is_empty() && !vids.contains(&vid) {
                    vids.push(vid);
                }
            }
        }
        if let Some(rows) = item["resolved_entries"].as_array() {
            for row in rows {
                let vid = s(&row["resolved"], "id");
                if !vid.is_empty() && !vids.contains(&vid) {
                    vids.push(vid);
                }
            }
        }
        let index_id = {
            let canon = s(item, "canon_index_id");
            if canon.is_empty() {
                s(item, "source_index_id")
            } else {
                canon
            }
        };
        self.propagated_review_source(&vids, &index_id, &s(item, "id"), "")
    }
}
