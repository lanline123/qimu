//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// Open the 普通视图 page (#216) for the deck frame on
    /// top of the showroom stack: the prototype's normal
    /// view (left thumbnail rail + one large page + its
    /// script). Since view-slots phase 4 the view lives in
    /// the normal slot, not in a frame over the deck — the
    /// deck frame stays beneath untouched, and closing the
    /// slot restores it exactly, with the reading position
    /// folded back (sync_normal_back). The pages are the
    /// deck's display pages, the same snapshot the single-
    /// page preview opens from, so the page the user was
    /// looking at on the wall is the page this opens on.
    /// Chain-internal callers (the deck page's own switch,
    /// the parked pending switch) land here; the bar's
    /// entry is open_view (view_slots.rs).
    pub(crate) fn open_showroom_normal(&mut self) {
        if let Some(st) = self.build_deck_normal() {
            self.install_normal_slot(st);
        }
    }

    /// Build the #216 payload from the deck frame on top
    /// of the showroom stack, WITHOUT touching the normal
    /// slot (the slot discipline: prepare the new view
    /// fully before the old one closes — a failed build
    /// leaves the open view exactly as it was).
    pub(crate) fn build_deck_normal(&mut self) -> Option<SrNormalState> {
        let (item, pages, selected, rail_w, notes_h, order_locked, view_lang) =
            match self.showroom.stack.top() {
                SrFrame::Deck(d) => (
                    d.item.clone(),
                    deck_display_pages(d),
                    d.selected_page.unwrap_or(0),
                    d.normal_rail_w,
                    d.normal_notes_h,
                    d.view_lang.is_some(),
                    d.view_lang.clone(),
                ),
                _ => return None,
            };
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".into();
            return None;
        }
        // The rows' note save base is the canonical
        // presentation object's per-page entity refs; the
        // legacy scripts map stays empty (old-format rows
        // are read-only in the notes box and their save is
        // refused by put_scripts_merged).
        let scripts = std::collections::HashMap::new();
        let canon_notes = self
            .canon_item_presentation(&item)
            .map(|pres| canon_presentation_rows(&pres).2)
            .unwrap_or_default();
        let selected_page = selected.min(pages.len() - 1);
        Some(SrNormalState {
            item,
            src: NormalSrc::Deck,
            index_id: String::new(),
            branch: String::new(),
            view_order: None,
            home: Page::Showroom,
            pages,
            selected_page,
            rail_w,
            notes_h,
            scripts,
            canon_notes,
            note_edit: None,
            note_edit_page: 0,
            note_edit_focus: false,
            saved_once: false,
            page_press: None,
            page_drag: None,
            closed: false,
            switch_to: None,
            order_changed: false,
            order_locked,
            view_lang,
            canon_host: None,
        })
    }



    /// Build the #216 payload for a multi-select temporary
    /// sequence (a Pages target): the flattened pages ARE
    /// the selection, taken over as the target resolution
    /// built them. The note save base can only cover what
    /// an open index detail carries (the #7c multi-entry
    /// case); a wall sequence's pages stay read-only in
    /// the notes box — a temporary sequence has no single
    /// save base, and inventing one is not this phase's
    /// call. Builds WITHOUT touching the slot.
    pub(crate) fn build_pages_normal(
        &mut self,
        title: &str,
        pages: &[ShowroomPage],
        from: usize,
        canon_host: Option<CanonViewHost>,
    ) -> Option<SrNormalState> {
        if pages.is_empty() {
            self.msg = "所选内容暂无可查看的页面".into();
            return None;
        }
        let scripts = std::collections::HashMap::new();
        let selected_page = from.min(pages.len() - 1);
        Some(SrNormalState {
            item: json!({ "id": "", "title": title }),
            src: NormalSrc::Pages,
            index_id: String::new(),
            branch: String::new(),
            view_order: None,
            home: self.page,
            pages: pages.to_vec(),
            selected_page,
            rail_w: 150.0,
            notes_h: 132.0,
            scripts,
            canon_notes: std::collections::HashMap::new(),
            note_edit: None,
            note_edit_page: 0,
            note_edit_focus: false,
            saved_once: false,
            page_press: None,
            page_drag: None,
            closed: false,
            switch_to: None,
            order_changed: false,
            order_locked: false,
            view_lang: None,
            canon_host,
        })
    }

    /// Install a fully built normal payload into the slot:
    /// the old view, if any, closes first with its full
    /// close-out (install_normal_slot is the one replace
    /// point — open-new-closes-old, user ruling
    /// 2026-12-01). The replace path settles the old
    /// view's open note editor before the close-out: a
    /// save that does not file no longer loses the draft
    /// or blocks the new view — the draft is stashed into
    /// the view-recovery area and the new view opens
    /// (ruling 2026-12-01 13:17); only a stash that
    /// itself cannot be written keeps the old view. A
    /// stashed draft for the incoming object lands back
    /// on the fresh payload before it installs
    /// (restore_normal_recovery).
    pub(crate) fn install_normal_slot(&mut self, st: SrNormalState) {
        if let Some(mut old) = self.view_slots.normal.take() {
            let mut stashed = false;
            if old.note_edit.is_some() {
                self.commit_normal_note(&mut old);
                if old.note_edit.is_some() {
                    if self.stash_normal_recovery(&old) {
                        stashed = true;
                        old.note_edit = None;
                    } else {
                        self.view_slots.normal = Some(old);
                        return;
                    }
                }
            }
            self.close_out_normal(old);
            if stashed {
                self.msg = "上一视图的草稿保存失败，已另存待恢复".into();
            }
        }
        // Group-A exclusivity (user ruling 2026-12-01
        // 14:12: 缩略 / 备注 / 普通 mutually switch): a
        // same-home sibling slot view would keep covering
        // this page after the install — the workspace
        // arbitration draws thumbnails, then notes, ahead
        // of the normal view — so the click would not
        // switch anything the user can see. Close the
        // covering siblings first, each by its standing
        // close discipline: the notes slot through its
        // settle-and-fold body (drop_notes_slot, the same
        // body the bar's other view switches use), the
        // thumbnails slot by plain drop (it is a read-only
        // projection with nothing to settle — the mirror
        // of install_notes_slot clearing a same-home
        // thumbnails slot). Slots homed on other pages are
        // not this page's to close and stay alive.
        if self
            .view_slots
            .notes
            .as_ref()
            .is_some_and(|n| n.home == st.home)
        {
            self.drop_notes_slot();
        }
        if self
            .view_slots
            .thumbnails
            .as_ref()
            .is_some_and(|t| t.home == st.home)
        {
            self.view_slots.thumbnails = None;
        }
        let mut st = st;
        self.restore_normal_recovery(&mut st);
        self.view_slots.normal = Some(st);
    }

    /// The normal opening's recovery identity (the
    /// view-recovery key, view_slots.rs): the deck id
    /// for a deck's view, the index id for an index's,
    /// the sequence title for a temporary sequence
    /// (whose item carries no id).
    fn normal_recovery_key(st: &SrNormalState) -> String {
        let id = s(&st.item, "id");
        if id.is_empty() {
            format!("pages:{}", s(&st.item, "title"))
        } else if st.home == Page::Index {
            format!("index:{id}")
        } else {
            format!("deck:{id}")
        }
    }

    /// Stash a normal opening's unfiled note draft into
    /// the view-recovery area: the buffer text plus the
    /// page it belongs to, keyed by page identity
    /// (version id + slot), so a restore lands it on the
    /// same page of a fresh payload, never by position.
    /// False when there is no unfiled draft or the file
    /// could not be written.
    fn stash_normal_recovery(&self, st: &SrNormalState) -> bool {
        let Some(text) = &st.note_edit else {
            return false;
        };
        let Some(page) = st.pages.get(st.note_edit_page) else {
            return false;
        };
        if *text == page.note {
            return false;
        }
        stash_view_recovery(
            "normal",
            &json!({
                "kind": "normal",
                "key": Self::normal_recovery_key(st),
                "title": s(&st.item, "title"),
                "saved_at": view_recovery_now(),
                "note": {
                    "version_id": page.version_id,
                    "slot": page.slot,
                    "text": text,
                },
            }),
        )
    }

    /// Land a stashed normal-view draft on a freshly
    /// built opening of the same object
    /// (install_normal_slot): the page finds itself by
    /// identity, becomes the reading page, and its note
    /// editor reopens with the recovered text — the next
    /// focus loss files it through the standing commit.
    /// A page gone from the new payload cannot land: the
    /// file then stays where it is, unrestored and
    /// undeleted.
    fn restore_normal_recovery(&mut self, st: &mut SrNormalState) {
        let key = Self::normal_recovery_key(st);
        let Some((path, body)) = find_view_recovery("normal", &key) else {
            return;
        };
        let Some(note) = body.get("note") else {
            return;
        };
        let vid = s(note, "version_id");
        let slot = note.get("slot").and_then(Value::as_u64).unwrap_or(0) as usize;
        let Some(idx) = st
            .pages
            .iter()
            .position(|p| p.version_id == vid && p.slot == slot)
        else {
            return;
        };
        st.selected_page = idx;
        st.note_edit_page = idx;
        st.note_edit = Some(s(note, "text"));
        st.note_edit_focus = true;
        let _ = std::fs::remove_file(&path);
        self.msg = "已恢复上次未保存的草稿".into();
    }

    /// Close out a normal view state (explicit close and
    /// open-new-closes-old share this one body): an open
    /// note editor commits first through the standing
    /// scripts path (a failed commit keeps its words in
    /// the message line, exactly as the frame close did);
    /// the reading position, the rail / notes geometry,
    /// the saved notes and a changed working order fold
    /// back into the host deck frame when that frame is
    /// still on the showroom stack under its own identity.
    /// When the host is gone, a changed working order has
    /// nowhere to fold — the close prompts instead of
    /// dropping it silently (user ruling 2026-12-01
    /// 00:31: prompt at close, no new save channel).
    pub(crate) fn close_out_normal(&mut self, mut st: SrNormalState) {
        let note_failed = if st.note_edit.is_some() {
            self.commit_normal_note(&mut st);
            st.note_edit.is_some()
        } else {
            false
        };
        let host_here = st.home == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id"));
        if host_here {
            let (sel, rail_w, notes_h, pages) = (
                st.selected_page,
                st.rail_w,
                st.notes_h,
                std::mem::take(&mut st.pages),
            );
            self.sync_normal_back(sel, rail_w, notes_h, &pages);
        } else if st.order_changed && !note_failed {
            self.msg = format!(
                "「{}」在普通视图中调整过的页序未保存（宿主稿件已关闭）",
                s(&st.item, "title")
            );
        }
    }

    /// Explicitly close the normal slot (the bottom bar's
    /// back / Esc on its home page): the close-out above,
    /// nothing else.
    pub(crate) fn close_normal_slot(&mut self) {
        if let Some(st) = self.view_slots.normal.take() {
            self.close_out_normal(st);
        }
    }

    /// Write one page's saved note into the deck frame it
    /// belongs to (the note write-through, view projection
    /// 2026-12-04): a note saved inside a view lands in the
    /// host frame's own pages by identity, so the frame —
    /// and every view projecting from it — reads the saved
    /// text without a reload. Identity-checked: a frame
    /// that is not this deck keeps nothing.
    pub(crate) fn write_note_to_deck_frame(
        &mut self,
        item_id: &str,
        vid: &str,
        slot: usize,
        text: &str,
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == item_id {
                for p in d.pages.iter_mut() {
                    if p.version_id == vid && p.slot == slot {
                        p.note = text.to_string();
                    }
                }
            }
        }
    }

    /// Re-derive the open 普通视图's page sequence from its
    /// host's CURRENT payload (view projection, user ruling
    /// 2026-12-04: a view is a presentation switch over the
    /// host's one content, never an open-time snapshot).
    /// Runs at the top of every normal_slot_body frame —
    /// the same per-frame read the view's title already
    /// does for the host's name. A language switch landing,
    /// a rename-driven reload, a reorder or a page change
    /// on the host is visible in the view on the very next
    /// frame, with no hook in any landing path. The
    /// derivation is a pure flatten of payloads the host
    /// already holds (deck_display_pages / the detail
    /// frame's view rows) — no re-parse, no store read.
    ///
    /// Anchoring: the reading position and an open note
    /// editor follow their page by identity; a page that
    /// left the host falls back to the nearest valid
    /// position, never silently to page one. An open note
    /// editor whose page is leaving commits first through
    /// the standing path; text that still cannot file is
    /// stashed into the view-recovery area (the 2026-12-01
    /// discipline), never dropped. When no matching host
    /// frame stands (the view outlived its host), the last
    /// derived sequence stands as it is.
    pub(crate) fn refresh_normal_projection(&mut self) {
        let Some(mut st) = self.view_slots.normal.take() else {
            return;
        };
        let derived: Option<(Vec<ShowroomPage>, bool, Option<String>)> = match st.src {
            NormalSrc::Deck => match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id") => Some((
                    deck_display_pages(d),
                    d.view_lang.is_some(),
                    d.view_lang.clone(),
                )),
                _ => None,
            },
            // A Pages opening with a canonical host
            // re-derives whole at the language-preference
            // rebuild (refresh.rs), not per frame: its
            // derivation is a store read, not a flatten
            // of a held payload. A true temporary
            // sequence has no host and stands.
            NormalSrc::Pages => None,
        };
        if let Some((mut pages, locked, view_lang)) = derived {
            st.order_locked = locked;
            st.view_lang = view_lang;
            if let Some(order) = &st.view_order {
                pages = permute_pages_by_order(pages, order);
            }
            if same_page_identities(&pages, &st.pages) {
                // Same pages, fresh notes (host-side folds
                // land here): take the derivation as it is.
                st.pages = pages;
            } else {
                if st.note_edit.is_some() {
                    let edit_id = st.pages.get(st.note_edit_page).map(page_identity);
                    let survives = edit_id.as_ref().is_some_and(|id| {
                        pages
                            .iter()
                            .any(|p| p.version_id == id.0 && p.slot == id.1)
                    });
                    if !survives {
                        self.commit_normal_note(&mut st);
                        if st.note_edit.is_some() {
                            let _ = self.stash_normal_recovery(&st);
                            st.note_edit = None;
                            self.msg = tr("上一视图的草稿保存失败，已另存待恢复").to_string();
                        }
                    }
                }
                let sel_id = st.pages.get(st.selected_page).map(page_identity);
                let edit_id = if st.note_edit.is_some() {
                    st.pages.get(st.note_edit_page).map(page_identity)
                } else {
                    None
                };
                let old_sel = st.selected_page;
                st.pages = pages;
                if st.pages.is_empty() {
                    st.selected_page = 0;
                } else {
                    st.selected_page = match &sel_id {
                        Some(id) => st
                            .pages
                            .iter()
                            .position(|p| p.version_id == id.0 && p.slot == id.1)
                            .unwrap_or_else(|| old_sel.min(st.pages.len() - 1)),
                        None => old_sel.min(st.pages.len() - 1),
                    };
                }
                if let Some(id) = &edit_id {
                    if let Some(pos) = st
                        .pages
                        .iter()
                        .position(|p| p.version_id == id.0 && p.slot == id.1)
                    {
                        st.note_edit_page = pos;
                    }
                }
                // A press / drag in flight addresses the old
                // sequence positionally: it does not survive
                // a sequence change.
                st.page_press = None;
                st.page_drag = None;
                // Canonical decks (line VY): the save base
                // follows the sequence — the identities just
                // changed (a language switch landing is the
                // standing cause), so the rows' per-page
                // entity refs re-read from the presentation
                // object. The same-identities path above
                // never re-reads: this runs on the change,
                // not per frame.
                if showroom_is_canon(&st.item) {
                    if let Some(pres) = self.canon_item_presentation(&st.item) {
                        st.canon_notes = canon_presentation_rows(&pres).2;
                    }
                }
            }
        }
        self.view_slots.normal = Some(st);
    }

    /// One rail-drag move inside the 普通视图 (the
    /// renderer's drop): the view's own sequence moves as
    /// it always did, and the move lands in the host at the
    /// same moment — a deck host takes it into the deck
    /// frame's working order through deck_move_page (the
    /// wall drag's one mechanism, net-zero normalization
    /// included), so the close-out fold finds nothing left
    /// to fold; an Index / Pages host never absorbs a
    /// view's order, so the order is recorded as the
    /// view-local identity sequence the projection
    /// re-applies over each fresh derivation.
    pub(crate) fn normal_view_move(
        &mut self,
        st: &mut SrNormalState,
        from: usize,
        target: usize,
    ) {
        let before: Vec<(String, usize)> = st.pages.iter().map(page_identity).collect();
        normal_move_page(st, from, target);
        let after: Vec<(String, usize)> = st.pages.iter().map(page_identity).collect();
        if before == after {
            return;
        }
        match st.src {
            NormalSrc::Deck => {
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if s(&d.item, "id") == s(&st.item, "id") {
                        deck_move_page(d, from, target);
                    }
                }
            }
            NormalSrc::Pages => {
                st.view_order = Some(after);
            }
        }
    }

    /// The normal slot's body: covers its home page's body
    /// while open (the workspace dispatch checks
    /// normal_here first, the seq_thumbs pattern). A Light
    /// above it renders instead of the view, the
    /// seq_thumbs_body hosting verbatim. The state rides
    /// out of the slot for the render and back in after;
    /// a close or a view switch chosen inside the render
    /// lands through the same close-out the frame close
    /// used, and a switch to the notes page opens it over
    /// the deck frame the close-out just restored.
    pub(crate) fn normal_slot_body(&mut self, ui: &mut egui::Ui) {
        // View projection (user ruling 2026-12-04): the
        // view's pages re-derive from the host's current
        // payload before anything renders — a Light above
        // the view included, so closing it lands on a view
        // that is already current.
        self.refresh_normal_projection();
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut st) = self.view_slots.normal.take() else {
            return;
        };
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01) — showroom_normal's
        // content starts at that shared top margin (the
        // view carries no title row of its own, ruling
        // 2026-12-07); this mount used to ride the raw
        // panel with none of it, flush on all four sides.
        body_frame().show(ui, |ui| self.showroom_normal(ui, &mut st));
        let switch = st.switch_to.take();
        if st.closed || switch.is_some() {
            // The notes switch lands on the notes slot
            // (view slots phase 2): the target is read off
            // the state before its close-out consumes it.
            let notes_target = (switch == Some(DeckView::Notes)).then(|| {
                BarViewTarget::Showroom {
                    item: st.item.clone(),
                    pages: st.pages.clone(),
                    from: st.selected_page,
                }
            });
            self.close_out_normal(st);
            if let Some(target) = notes_target {
                self.open_notes_view(ui, &target);
            }
        } else {
            self.view_slots.normal = Some(st);
        }
    }

    /// Commit the 普通视图 page's open note editor （就地保存）:
    /// write the buffer's page slot into its version's full
    /// scripts array and PUT it through the exact path
    /// save_present_script uses — saving never bumps a
    /// version. A failed save restores the buffer, so the
    /// words stay in the editor (on its own page) instead of
    /// being eaten; the next commit point retries.
    pub(crate) fn commit_normal_note(&mut self, st: &mut SrNormalState) {
        let Some(text) = st.note_edit.take() else {
            return;
        };
        let idx = st.note_edit_page;
        let Some(page) = st.pages.get(idx) else {
            return;
        };
        if text == page.note {
            return;
        }
        let (vid, slot) = (page.version_id.clone(), page.slot);
        // Canonical rows (line VY): the row's note is its
        // page entity's notes_text, written back through
        // the canonical notes channel — save_present_script's
        // canonical arm, the #212 save shape (the site-wide
        // notes unification: one channel, one discipline).
        // The write is synchronous, like the canonical
        // faces' own writes. A notes write rebuilds the
        // page's package and moves its content hash while
        // the store hard-checks the asserted hash, so a
        // filed save re-reads the presentation and refreshes
        // every row's save base — a second edit in this same
        // view never rides a dead hash (the #105 line's
        // pitfall, line VM). A failure restores the buffer,
        // exactly as the legacy arm's discipline below.
        if let Some(cref) = st.canon_notes.get(&(vid.clone(), slot)).cloned() {
            match self.call_work(
                "PUT",
                &format!("/v1/module-pages/{}", cref.page_id),
                Some(json!({
                    "content_hash": cref.content_hash,
                    "title": cref.title,
                    "description": cref.description,
                    "notes_text": text,
                })),
            ) {
                Ok(_) => {
                    st.pages[idx].note = text.clone();
                    // Projection write-through, the legacy
                    // arm's own move: the saved note lands in
                    // the host deck frame too, so the next
                    // frame's derivation keeps it.
                    if matches!(st.src, NormalSrc::Deck) {
                        let item_id = s(&st.item, "id");
                        self.write_note_to_deck_frame(&item_id, &vid, slot, &text);
                    }
                    if let Some(pres) = self.canon_item_presentation(&st.item) {
                        let (_, _, fresh) = canon_presentation_rows(&pres);
                        if !fresh.is_empty() {
                            st.canon_notes = fresh;
                        }
                    }
                    if !st.saved_once {
                        st.saved_once = true;
                        self.msg = "已就地保存这一页。".into();
                    }
                }
                Err(e) => {
                    st.note_edit = Some(text);
                    self.msg = format!("讲稿保存失败：{e}");
                }
            }
            return;
        }
        // No canonical save base: the row is read-only
        // since the legacy scripts channel retired (batch
        // 5); restore the buffer so the words stay in the
        // editor instead of being eaten.
        st.note_edit = Some(text);
    }


    /// Fold the 普通视图 page's state back into the deck
    /// frame it covered: the page it stopped on becomes the
    /// deck's selected page (the #212 close folds its saved
    /// scripts back the same way), the rail width and the
    /// notes-box height are remembered on the deck for the
    /// next opening, saved notes fold back by page identity,
    /// and a rail reorder lands as the deck frame's working
    /// order (DeckState.reorder — the wall drag's one
    /// mechanism, compared against the pinned pages exactly
    /// like sync_present_notes compares).
    pub(crate) fn sync_normal_back(
        &mut self,
        selected_page: usize,
        rail_w: f32,
        notes_h: f32,
        pages: &[ShowroomPage],
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if selected_page < deck_display_pages(d).len() {
                d.selected_page = Some(selected_page);
            }
            d.normal_rail_w = rail_w;
            d.normal_notes_h = notes_h;
            for page in pages {
                if let Some(dp) = d
                    .pages
                    .iter_mut()
                    .find(|p| p.version_id == page.version_id && p.slot == page.slot)
                {
                    dp.note = page.note.clone();
                }
            }
            let changed = pages.len() != d.pages.len()
                || pages
                    .iter()
                    .zip(d.pages.iter())
                    .any(|(a, b)| a.version_id != b.version_id || a.slot != b.slot);
            if changed {
                d.reorder = Some(pages.to_vec());
                d.saved_copy = None;
            }
        }
    }

    /// PPTX export for the showroom deck on screen: assembled
    /// in-process when the deck lives in the local library,
    /// otherwise the server assembles it; lands through a save
    /// dialog either way. This is also the current phase's
    /// export-style share path — the exported file is the share
    /// artifact (standalone ruling: sharing is export-only for
    /// now) — so the deck header's 导出 and the bottom bar's 分享
    /// call this same handler. Local assembly includes
    /// the speaker notes (include_notes = true): the
    /// exported file is the notes-carrying artifact, the
    /// same discipline as the external-open group (user
    /// ruling 2026-11-30).
    pub(crate) fn export_showroom_pptx(&mut self, item: &Value) {
        self.showroom.pptx_export = Some((item.clone(), qimu_core::store_media::ExportImageQuality::Original));
    }

    pub(crate) fn showroom_pptx_export_ui(&mut self, ctx: &egui::Context) {
        use qimu_core::store_media::ExportImageQuality::*;
        let Some((item, mut quality)) = self.showroom.pptx_export.take() else {
            return;
        };
        let mut open = true;
        let mut start = false;
        let mut cancel = false;
        egui::Window::new(tr("导出 PPTX：图片品质"))
            .id(egui::Id::new("showroom_pptx_image_quality"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.radio_value(&mut quality, Original, tr("原始品质"));
                ui.radio_value(&mut quality, Ppi220, tr("高清 220 PPI"));
                ui.radio_value(&mut quality, Ppi150, tr("标准 150 PPI"));
                ui.radio_value(&mut quality, Ppi96, tr("小文件 96 PPI"));
                ui.label(tr("只复用当前档位且尺寸足够的压缩副本；没有合适的副本时保留当前页面图片。"));
                ui.horizontal(|ui| {
                    start = ui.button(tr("导出")).clicked();
                    cancel = ui.button(tr("取消")).clicked();
                });
            });
        if start {
            self.save_showroom_pptx(&item, quality);
        } else if open && !cancel {
            self.showroom.pptx_export = Some((item, quality));
        }
    }

    fn save_showroom_pptx(&mut self, item: &Value, image_quality: qimu_core::store_media::ExportImageQuality) {
        // Local-first P4: a deck that lives in the local library
        // is assembled in-process (the same LocalStore assembly
        // the PDF path uses since T1) — standalone sharing depends
        // on it, there being no server to assemble for us. A local
        // assembly failure falls back to the server path below,
        // unchanged (T1 discipline).
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck_with_quality(&s(item, "id"), true, image_quality) {
                Some(Ok((bytes, _page_count))) => {
                    // Export gate, taken at the write point: the
                    // local assembly funnel is shared with the PDF
                    // path, whose renderer tolerates what PowerPoint
                    // rejects, so the structural verdict belongs
                    // here, on the exact bytes about to be saved. A
                    // refusal is final — no server fallback, the
                    // server would assemble the same package from
                    // the same pages.
                    if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
                        self.msg = format!("导出失败：{e}");
                        return;
                    }
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("{}.pptx", s(&item, "title")))
                        .save_file()
                    {
                        // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                        self.msg = match std::fs::write(path, bytes) {
                            Ok(()) => "已保存".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                    }
                    return;
                }
                Some(Err(e)) => {
                    startup_log(&format!("本地组装稿件失败，回退服务端导出：{e}"));
                }
                None => {}
            }
        }
        // Async P3: the server arm rides a TM production
        // flight; its landing runs the same gate + dialog +
        // write seats (produce.rs, ShowroomExport).
        match self.submit_produce(
            RemoteKind::ProduceShowroomPptx,
            &format!("showroom-pptx:{}", s(item, "id")),
            ProduceJob::ShowroomExport {
                item_id: s(item, "id"),
                image_quality,
            },
            ProduceCtx::ShowroomExport {
                title: s(item, "title"),
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("导出失败：{}", f.into_string()),
        }
    }

    /// PDF export for the showroom deck on screen (Q21): asks the
    /// server for the DeckCraft PDF (the whole deck in the chosen
    /// form, or one deck-global page) and saves it through the same
    /// file dialog flow as the PPTX export. Works in every session
    /// state the PPTX export works in, standalone included.
    ///
    /// Async P3: both roads ride TM production flights — the
    /// local road assembles at the entrance (try_pdf_local's
    /// head, verbatim: the page-range verdict is settled here)
    /// and its render lands in produce.rs's ShowroomPdfRender
    /// finish; the server road's export-pdf leg lands in the
    /// ShowroomPdfServer finish with the same dialog + write
    /// seats.
    pub(crate) fn export_showroom_pdf(&mut self, item: &Value, form: &str, page: Option<usize>) {
        let title = s(item, "title");
        let stem = match (form, page) {
            ("handout", _) => format!("{title}-讲义"),
            ("notes", _) => format!("{title}-备注页"),
            (_, Some(p)) => format!("{title}-第{}页", p + 1),
            _ => title.clone(),
        };
        // Transplant T1: when this deck lives in the local
        // library, assemble and export it in-process instead;
        // anything else keeps the server path.
        let outcome = match &self.local {
            Some(local) => local.assemble_showroom_deck(&s(item, "id"), form == "notes"),
            None => None,
        };
        match outcome {
            Some(Ok((deck, page_count))) => {
                if let Some(p) = page {
                    if (p as i64) >= page_count {
                        self.msg = "导出 PDF 失败：页码超出演示稿页数".into();
                        return;
                    }
                }
                if let Err(f) = self.submit_produce(
                    RemoteKind::ProduceShowroomPdf,
                    &format!("showroom-pdf:{}", s(item, "id")),
                    ProduceJob::ShowroomPdfRender {
                        deck,
                        form: form.to_string(),
                        page,
                        text_layer: true,
                    },
                    ProduceCtx::ShowroomPdfRender {
                        stem,
                        ledger: None,
                        text_layer: true,
                        form: form.to_string(),
                        page,
                    },
                ) {
                    self.msg = format!("导出 PDF 失败：{}", f.into_string());
                }
            }
            other => {
                if let Some(Err(e)) = other {
                    startup_log(&format!("本地组装稿件失败，回退服务端导出：{e}"));
                }
                if let Err(f) = self.submit_produce(
                    RemoteKind::ProduceShowroomPdf,
                    &format!("showroom-pdf:{}", s(item, "id")),
                    ProduceJob::ShowroomPdfServer {
                        item_id: s(item, "id"),
                        form: form.to_string(),
                        page,
                    },
                    ProduceCtx::ShowroomPdfServer { stem },
                ) {
                    self.msg = format!("导出 PDF 失败：{}", f.into_string());
                }
            }
        }
    }
}
