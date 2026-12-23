//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// Can this share / library reference be opened from a wall
    /// right now (share extension, user ruling 2026-11-30):
    /// showroom decks open online or from a complete local
    /// bundle; unit / index references resolve through the
    /// server, so they need the org connection. A canonical
    /// index reference (line SR3-d) lands on the canonical
    /// face, whose reads run over the same connection.
    pub(crate) fn share_ref_openable(&self, item: &Value, item_id: &str) -> bool {
        match item["item_kind"].as_str() {
            Some("showroom") => self.org_online() || self.showroom_is_local(item_id),
            Some("unit") | Some("index") | Some("module_index") => self.org_online(),
            _ => false,
        }
    }

    /// Open a library / inbox / group reference of any shareable
    /// kind: a unit reference lands on its #101 detail and an
    /// index reference on its #7c detail — through the same
    /// loaders the walls themselves use — while a canonical
    /// index reference lands on the canonical index face and
    /// a showroom reference keeps the deck path below.
    pub(crate) fn open_shared_ref(&mut self, item_kind: &str, item_id: &str, title: &str) {
        match item_kind {
            "unit" => {
                self.page = Page::Content;
                self.open_unit_detail(item_id);
            }
            "index" => {
                self.page = Page::Index;
                self.open_index_face();
            }
            "module_index" => {
                self.pd_open_canonical_index(item_id);
            }
            _ => self.open_deck_for_ref(item_kind, item_id, title),
        }
    }

    /// Open the deck view for a library/inbox/group reference to a
    /// showroom entry: resolve the live entry when this account can see
    /// it, otherwise open with the reference's own fields (the deck view
    /// then states honestly that pages can't be loaded).
    pub(crate) fn open_deck_for_ref(&mut self, item_kind: &str, item_id: &str, title: &str) {
        if item_kind != "showroom" {
            self.msg = "该条目暂不支持逐页查看".into();
            return;
        }
        // A shadowed server item (org-copy line) is deleted
        // on this machine — a stale reference (a message, a
        // stale frame) must not resurrect it.
        if self.org_shadowed.contains(item_id) {
            self.msg = tr("该演示已在本机删除（原件在服务器上未动）").to_string();
            return;
        }
        if let Some(it) = self
            .showroom_live
            .iter()
            .find(|x| s(x, "id") == item_id)
            .cloned()
        {
            self.open_showroom_deck(&it);
        } else if let Some(it) = self.group_space_item(item_id) {
            // A group-zone publication (line VX): outside
            // the org list, but its own payload is the full
            // canonical presentation — open it directly
            // rather than through the cache fallback below.
            self.open_showroom_deck(&it);
        } else {
            // Retirement (line XK, rulings 2026-12-06
            // 23:28 + 2026-12-07 01:06): a reference that
            // resolves neither in the live list nor in the
            // group space no longer opens from the offline
            // cache bundle — that ghost road dressed
            // old-format cache copies up as the deck. The
            // honest word instead, the posture the
            // shadowed branch above already takes.
            self.msg = "该演示不在当前列表中，无法打开".into();
        }
    }

    /// Open a showroom entry's whole-deck view (H): page through
    /// the item's resolved entries. The item's own payload is the
    /// primary source — the showroom list resolves it with the
    /// item's publish pins, so the deck view shows the formal
    /// version the push confirmed; the source index detail (the
    /// index layer's own face, following latest) is only a
    /// fallback for item payloads that carry no resolved rows.
    pub(crate) fn open_showroom_deck(&mut self, item: &Value) {
        // A shadowed server item (org-copy line) is deleted
        // on this machine — its local copy lives in the
        // trash; the wall never hands this item out, and a
        // stale caller gets the honest word instead.
        if self.org_shadowed.contains(&s(item, "id")) {
            self.msg = tr("该演示已在本机删除（原件在服务器上未动）").to_string();
            return;
        }
        // Toolbar view switches use the same parent as a double-click.
        // Unrelated jumps still start at the showroom root.
        let parent = self.showroom.stack.frames.iter().position(|frame| {
            matches!(frame, SrFrame::History(page) if item["showroom_id"] == page.show)
        }).unwrap_or(0);
        self.showroom.stack.pop_to(parent);
        self.push_showroom_deck(item);
    }

    /// Push a showroom entry's deck frame over the current
    /// stack WITHOUT resetting it, then resolve its pages
    /// exactly as `open_showroom_deck` does (the item payload's
    /// pinned rows first, the source index as fallback, the
    /// offline cache last — one construction, one page-order
    /// semantics). `open_showroom_deck` is this after a reset
    /// to the wall; the 「查看我的副本」 jump (S7) is this on
    /// its own, so the source deck stays underneath and back
    /// returns to it in one step.
    pub(crate) fn push_showroom_deck(&mut self, item: &Value) {
        self.showroom.missing_release=None;
        self.note_recent("showroom", &s(item, "id"), &s(item, "title"), "");
        self.showroom.stack.push(SrFrame::Deck(DeckState {
            item: item.clone(),
            pages: Vec::new(),
            titles: Vec::new(),
            selected_page: None,
            page_request: None,
            normal_rail_w: 150.0,
            normal_notes_h: 132.0,
            preview_request: None,
            paste_request: false,
            closed: false,
            reorder: None,
            saved_copy: None,
            page_press: None,
            page_drag: None,
            jump_to: None,
            history_request: None,
            view_lang: None,
            lang_spans: Vec::new(),
            lang_avail: None,
            lang_canon: false,
            lang_own: None,
            canon_entries_orig: None,
            lang_auto_pref: false,
            lang_kept: Vec::new(),
            lang_scattered: Vec::new(),
        }));
        // Canonical decks (line VY): the item payload
        // carries entries, not pages — the frame's page
        // sequence is the canonical presentation object's,
        // read through the one channel
        // (`canon_item_presentation`: local dispatch for
        // items this library holds, the server for
        // organization items). A failed read — and a
        // legacy item, which has no presentation — leaves
        // the wall empty: the honest posture for a deck
        // whose content this client cannot read.
        if let Some(pres) = self.canon_item_presentation(item) {
            let (pages, titles, _) = canon_presentation_rows(&pres);
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.pages = pages;
                d.titles = titles;
            }
        }
        // 整份语言切换 (line C): with the pages settled,
        // probe the deck's switchable languages once, here
        // at open — the toolbar's Swap slot reads the
        // stored outcome and never calls from a render.
        self.probe_deck_lang();
    }



    /// The canonical deck's language probe (line SR1-e):
    /// the frame is marked as a canonical-channel deck and
    /// its own language is captured from the presentation
    /// it opened with; the available languages come from
    /// the local library's canonical read of the anchored
    /// index (`LocalStore::showroom_canon_languages`) — no
    /// lang-resolve harvest is submitted, in either
    /// direction. A deck whose index this library does not
    /// hold (an organization deck) keeps `lang_avail`
    /// None: the Swap seat renders its standing
    /// not-in-this-library wording, exactly the gate the
    /// legacy probe applied to organization decks. The
    /// read is local and synchronous, so the probe settles
    /// here at open; the preference auto-presentation then
    /// fires under the same once-per-open discipline as
    /// the legacy probe's landing.
    pub(crate) fn probe_deck_lang(&mut self) {
        let item = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.item.clone(),
            _ => return,
        };
        let item = &item;
        let index_id = s(item, "canon_index_id");
        let commit_id = s(item, "canon_commit_id");
        let avail = self.local.as_ref().and_then(|local| {
            local.showroom_canon_languages(
                &index_id,
                (!commit_id.is_empty()).then_some(commit_id.as_str()),
            )
        });
        let own = deck_own_lang(item);
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == s(item, "id") {
                d.lang_canon = true;
                d.lang_own = Some(own.clone());
                d.lang_avail = avail.clone();
            }
        }
        // Preference auto-presentation (user ruling
        // 2026-12-04), the legacy probe landing's rule
        // verbatim: a freshly opened deck whose own
        // language is not the priority head opens IN that
        // language when the probe found it among the
        // available languages — at most once per open (the
        // flag rides the frame; this probe settles once).
        let pref = self.lang_priority_codes().into_iter().next();
        let mut pref_pick: Option<String> = None;
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == s(item, "id") && !d.lang_auto_pref {
                d.lang_auto_pref = true;
                if let (Some(p), Some(avail)) = (&pref, &avail) {
                    if *p != own && avail.iter().any(|c| c == p) {
                        pref_pick = Some(p.clone());
                    }
                }
            }
        }
        if let Some(p) = pref_pick {
            self.deck_lang_switch(Some(p));
        }
    }

    /// Apply (or, with None, clear) a canonical deck's
    /// language switch (line SR1-e): the frame's
    /// `canon_entries` are replaced by the anchored
    /// index's presentation re-read at the target language
    /// through the unified resolution chain
    /// (`LocalStore::showroom_canon_entries_at` — core's
    /// `read_showroom_canon_entries`, the #20.1.3
    /// published face's own read, so the switched deck
    /// presents exactly what the published face presents
    /// in that language). There is no published/working
    /// split to reproduce: the canonical chain is the one
    /// chain both faces share (ruling 2026-12-06 00:16).
    /// A VIEW state only, like the legacy switch: nothing
    /// is written, and clearing restores the pre-switch
    /// entries verbatim from `canon_entries_orig`. A deck
    /// whose index this library does not hold cannot
    /// switch — its probe never answered, so the seat
    /// never offers a pick; a stale call lands here and
    /// gets the honest failure instead.
    pub(crate) fn deck_lang_switch(&mut self, target: Option<String>) {
        let Some(target) = target else {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                if let Some(orig) = d.canon_entries_orig.take() {
                    d.item["canon_entries"] = json!(orig);
                }
                d.view_lang = None;
            }
            self.rebuild_canon_deck_pages();
            self.say("已切回原文");
            return;
        };
        let (index_id, commit_id) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (
                s(&d.item, "canon_index_id"),
                s(&d.item, "canon_commit_id"),
            ),
            _ => return,
        };
        let Some(local) = self.local.clone() else {
            self.msg = "语言切换失败：本地库不可用".into();
            return;
        };
        match local.showroom_canon_entries_at(
            &index_id,
            (!commit_id.is_empty()).then_some(commit_id.as_str()),
            &target,
        ) {
            Some(entries) => {
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if d.canon_entries_orig.is_none() {
                        d.canon_entries_orig = Some(showroom_canon_entries(&d.item));
                    }
                    d.item["canon_entries"] = json!(entries);
                    d.view_lang = Some(target.clone());
                }
                self.rebuild_canon_deck_pages();
                self.say(format!(
                    "已切换为{}视图（只读）",
                    self.lang_list_name(&target)
                ));
            }
            None => {
                self.msg = "语言切换失败：该演示的索引不在本地库".into();
            }
        }
    }

    /// Rebuild the top canonical deck frame's page
    /// sequence after a language switch landed or cleared
    /// (line VY): the frame's item now carries the entries
    /// of the language it presents, so the presentation
    /// re-read (`canon_item_presentation` asks for the
    /// frame's switch target while one stands) lands
    /// exactly where the frame presents, and the wall, the
    /// normal view's projection and the light all follow
    /// from the one sequence. The switch's per-entry marks
    /// ride along: the spans are the entries' page
    /// segments, and an entry that landed in a language
    /// other than the target is kept （缺译） — canonical
    /// resolution lands a whole group in one language, so
    /// no entry is ever scattered, and availability is the
    /// resolution's own outcome, never a counterpart
    /// probe. An unswitched frame clears the marks. A
    /// failed re-read leaves the standing pages untouched.
    fn rebuild_canon_deck_pages(&mut self) {
        let item = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.item.clone(),
            _ => return,
        };
        let Some(pres) = self.canon_item_presentation(&item) else {
            return;
        };
        let (pages, titles, _) = canon_presentation_rows(&pres);
        let target = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.view_lang.clone(),
            _ => None,
        };
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut kept: Vec<bool> = Vec::new();
        if let Some(target) = &target {
            let mut start = 0usize;
            for entry in &pres.entries {
                spans.push((start, entry.pages.len()));
                kept.push(!target.is_empty() && lang_code_of(&entry.language) != *target);
                start += entry.pages.len();
            }
        }
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            d.pages = pages;
            d.titles = titles;
            // A working order or a press in flight addresses
            // the previous presentation's pages positionally:
            // neither survives the sequence change (the
            // view-projection refresh's discipline).
            d.reorder = None;
            d.page_press = None;
            d.page_drag = None;
            d.lang_spans = spans;
            let kept_len = kept.len();
            d.lang_kept = kept;
            d.lang_scattered = vec![false; kept_len];
            if d.selected_page.is_some_and(|sel| sel >= d.pages.len()) {
                d.selected_page = None;
            }
        }
    }
}
