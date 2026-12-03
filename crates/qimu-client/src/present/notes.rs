//! 备注槽：各来源备注的构建、备注视图与恢复 / 同步。

use crate::*;
use super::*;

impl App {
    /// Build the 备注视图 payload (prototype presentDlg,
    /// #212) for a showroom deck: a full-page stream of the
    /// deck's pages, each page's script editable in place.
    /// The save base (full per-version scripts) comes from
    /// the same payloads the deck's pages were resolved
    /// from, in the deck loader's own order: the item
    /// itself, the offline cache bundle, then the source
    /// index detail. Builds WITHOUT touching the notes slot
    /// (the slot discipline: prepare first — a failed build
    /// returns None and the open view, if any, stays exactly
    /// as it was).
    pub(crate) fn build_deck_notes(
        &mut self,
        item: &Value,
        pages: &[ShowroomPage],
    ) -> Option<SrPresentState> {
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".into();
            return None;
        }
        let mut scripts = version_scripts_map(item);
        let mut titles = showroom_page_titles(item);
        let uncovered = |scripts: &std::collections::HashMap<String, Vec<String>>| {
            pages.iter().any(|p| !scripts.contains_key(&p.version_id))
        };
        if uncovered(&scripts) || titles.len() < pages.len() {
            if let Some(v) = self.cached_index_detail(&s(item, "id")) {
                for (k, arr) in version_scripts_map(&v) {
                    scripts.entry(k).or_insert(arr);
                }
                if titles.len() < pages.len() {
                    let t = showroom_page_titles(&v);
                    if t.len() > titles.len() {
                        titles = t;
                    }
                }
            }
        }
        if uncovered(&scripts) || titles.len() < pages.len() {
            let src = s(item, "source_index_id");
            if !src.is_empty() {
                // P4 sync-registered: constructor supplementary
                // read — local data first, this GET only fills
                // uncovered scripts/titles and its failure is
                // tolerated; the state is built inline below.
                if let Ok(v) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    for (k, arr) in version_scripts_map(&v) {
                        scripts.entry(k).or_insert(arr);
                    }
                    if titles.len() < pages.len() {
                        let t = showroom_page_titles(&v);
                        if t.len() > titles.len() {
                            titles = t;
                        }
                    }
                }
            }
        }
        titles.resize(pages.len(), String::new());
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let title = s(item, "title");
        Some(SrPresentState {
            item: item.clone(),
            pages: pages.to_vec(),
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            order_locked: false,
            script_on: true,
            saved_once: false,
            home: Page::Showroom,
            host: NotesHost::Deck,
            title,
            view_key: format!("deck:{}", s(item, "id")),
        })
    }

    /// Open the 备注视图 for the deck on top of the showroom
    /// stack (the chain's own entries: the deck's segctl,
    /// the 普通视图's switch, a parked bar request): the
    /// deck frame stays beneath untouched — the slot renders
    /// over it and closing the slot restores it exactly
    /// (drill standard: 浮层关闭回发起帧、状态恢复）.
    pub(crate) fn open_deck_notes(&mut self) {
        let (item, pages) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (d.item.clone(), d.pages.clone()),
            _ => return,
        };
        if let Some(mut st) = self.build_deck_notes(&item, &pages) {
            self.adopt_deck_switch_notes(&mut st);
            self.install_notes_slot(st);
        }
    }

    /// Adopt the open deck frame's language-switch state
    /// into a freshly built deck notes payload (lang-switch
    /// line C's merge, shared since the langviews line by
    /// the chain entry above and the bottom bar's slot
    /// entry): a switched deck's counterpart versions are
    /// covered by neither the item payload nor its
    /// fallbacks — the scripts fetched at switch time ride
    /// the deck frame for this merge, and the captions
    /// follow the switched pages, not the originals. The
    /// payload's page order locks with the switch
    /// (langviews line): the switched view is read-only,
    /// so no reorder collected in the view may fold into
    /// the deck frame's working order on close. A frame
    /// that is not this deck, or not switched, leaves the
    /// payload untouched.
    pub(crate) fn adopt_deck_switch_notes(&self, st: &mut SrPresentState) {
        let SrFrame::Deck(d) = self.showroom.stack.top() else {
            return;
        };
        if d.view_lang.is_none() || s(&d.item, "id") != s(&st.item, "id") {
            return;
        }
        for (k, arr) in d.lang_scripts.clone() {
            st.scripts.entry(k).or_insert(arr);
        }
        if !d.lang_titles.is_empty() {
            st.titles = d.lang_titles.clone();
            st.titles.resize(st.pages.len(), String::new());
        }
        st.order_locked = true;
    }

    /// Build the 备注视图 payload for an index target (the
    /// #7 overview's selected index, or #7c): the page
    /// sequence is showroom_pages over the index detail
    /// payload — the pinned-version flattening the share /
    /// multi-play resolutions use — and the save base is
    /// version_scripts_map over the same payload (the data
    /// layer already eats this shape; what phase 2 adds is
    /// the entry). The payload is the open detail frame's
    /// own when it already shows this index on this branch
    /// (no refetch of what the user is looking at — the
    /// thumbnails builder's discipline); otherwise it is
    /// the detail's own GET. Builds WITHOUT touching the
    /// notes slot.
    pub(crate) fn build_index_notes(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
    ) -> Option<SrPresentState> {
        let branch = if branch.is_empty() {
            "main".to_string()
        } else {
            branch.to_string()
        };
        // A switched frame's views follow the switch
        // (langviews line): the open frame hands over its
        // view payload — its synthetic switched rows in
        // place of the original resolution — and the view
        // locks its page order with the switch.
        let (detail, view_switched) = match self.index.stack.top() {
            IndexFrame::Detail(d)
                if d.index_id == index_id
                    && (if d.branch.is_empty() {
                        "main".to_string()
                    } else {
                        d.branch.clone()
                    }) == branch =>
            {
                d.view_payload()
            }
            _ => match self.call_work(
                "GET",
                &format!(
                    "/v1/indexes/{index_id}?branch={}",
                    query_component(&branch)
                ),
                None,
            ) {
                Ok(v) => (v, false),
                Err(e) => {
                    self.msg = format!("打开索引失败：{e}");
                    return None;
                }
            },
        };
        let pages = showroom_pages(&detail);
        if pages.is_empty() {
            self.msg = "该索引暂无可查看的页面".into();
            return None;
        }
        let scripts = version_scripts_map(&detail);
        let mut titles = showroom_page_titles(&detail);
        titles.resize(pages.len(), String::new());
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let mut title = s(&detail["index"], "name");
        if title.is_empty() {
            title = name.to_string();
        }
        if title.is_empty() {
            title = "索引".to_string();
        }
        Some(SrPresentState {
            item: detail,
            pages,
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            order_locked: view_switched,
            script_on: true,
            saved_once: false,
            home: Page::Index,
            host: NotesHost::Index,
            title,
            view_key: format!("index:{index_id}:{branch}"),
        })
    }

    /// Build the 备注视图 payload for a multi-select
    /// temporary sequence (a Pages target): the flattened
    /// pages ARE the selection — taken over as the target
    /// resolution built them, never re-resolved. The save
    /// base and the row titles come from the version
    /// payloads the client already holds (held_ctx — the
    /// thumbnails view's context collection, the same
    /// per-version extraction version_scripts_map
    /// performs): a page whose version is not held stays
    /// read-only in its row, exactly the uncovered rule of
    /// the deck chain. Builds WITHOUT touching the notes
    /// slot.
    pub(crate) fn build_pages_notes(
        &self,
        title: &str,
        pages: &[ShowroomPage],
    ) -> SrPresentState {
        let ctx = self.held_ctx(pages);
        let mut scripts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (_, version) in ctx.values() {
            let vid = s(version, "id");
            if vid.is_empty() || scripts.contains_key(&vid) {
                continue;
            }
            let total = i(version, "page_count").max(0) as usize;
            let mut arr: Vec<String> = version["scripts"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            arr.resize(total, String::new());
            scripts.insert(vid, arr);
        }
        let titles = pages
            .iter()
            .map(|p| {
                ctx.get(&p.version_id)
                    .and_then(|(_, v)| v["pages"].get(p.slot))
                    .map(|pg| s(pg, "title"))
                    .unwrap_or_default()
            })
            .collect();
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        SrPresentState {
            item: json!({ "title": title }),
            pages: pages.to_vec(),
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            order_locked: false,
            script_on: true,
            saved_once: false,
            home: self.page,
            host: NotesHost::Plain,
            title: title.to_string(),
            view_key: format!("pages:{title}"),
        }
    }

    /// Build the 备注视图 payload for a wall-context Unit
    /// target (#7c's one picked entry, the #6 wall's one
    /// picked block, a wall's single picked page): the
    /// version's pages in order via version_pages; a
    /// single-page target is a one-row view. The save base
    /// is the version's own scripts array — the thumbnails
    /// builder's construction. Builds WITHOUT touching the
    /// notes slot.
    pub(crate) fn build_unit_notes(
        &self,
        title: &str,
        version: &Value,
        single_page: bool,
        from: usize,
    ) -> SrPresentState {
        let version_id = s(version, "id");
        let pages = if single_page {
            let note = version["scripts"]
                .get(from)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            vec![ShowroomPage {
                version_id: version_id.clone(),
                slot: from,
                note,
            }]
        } else {
            version_pages(version)
        };
        let total = i(version, "page_count").max(0) as usize;
        let mut arr: Vec<String> = version["scripts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        arr.resize(total, String::new());
        let mut scripts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if !version_id.is_empty() {
            scripts.insert(version_id.clone(), arr);
        }
        let titles = pages
            .iter()
            .map(|p| {
                version["pages"]
                    .get(p.slot)
                    .map(|pg| s(pg, "title"))
                    .unwrap_or_default()
            })
            .collect();
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let view_key = if single_page {
            format!("unit:{version_id}@{from}")
        } else {
            format!("unit:{version_id}")
        };
        SrPresentState {
            item: version.clone(),
            pages,
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            order_locked: false,
            script_on: true,
            saved_once: false,
            home: self.page,
            host: NotesHost::Plain,
            title: title.to_string(),
            view_key,
        }
    }

    /// Install a freshly built 备注视图 payload into the
    /// notes slot (view slots, phase 2): re-opening the
    /// object already open is a no-op — the live view and
    /// its open editor stay exactly as they are. Otherwise
    /// the old opening closes first under the close-old
    /// discipline (settle_notes_slot): its uncommitted edit
    /// commits, then it folds back into its host; a save
    /// that fails no longer keeps the old view — the
    /// unfiled draft is stashed into the view-recovery
    /// area and the new view opens (user ruling
    /// 2026-12-01 13:17, superseding the evaluation's R2
    /// blocking branch). A stashed draft for the incoming
    /// object itself lands back on the fresh payload
    /// before it installs (restore_notes_recovery). The
    /// thumbnails slot on the same home page folds away
    /// too — the two whole-page views never stack.
    pub(crate) fn install_notes_slot(&mut self, st: SrPresentState) {
        if let Some(old) = &self.view_slots.notes {
            let same = old.view_key == st.view_key
                && old.pages.len() == st.pages.len()
                && old
                    .pages
                    .iter()
                    .zip(st.pages.iter())
                    .all(|(a, b)| a.version_id == b.version_id && a.slot == b.slot);
            if same {
                return;
            }
        }
        if !self.settle_notes_slot() {
            return;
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
        self.restore_notes_recovery(&mut st);
        self.view_slots.notes = Some(st);
    }

    /// Settle one notes opening's uncommitted edits (the
    /// close-old commit discipline): an open editor commits
    /// through commit_present_row — the official track's
    /// full scripts PUT, the mine track's local KV — and a
    /// row left in the failed state retries once. Returns
    /// false when a save still did not file: the caller
    /// keeps the old view open and does not open the new
    /// one (R2).
    fn settle_notes_state(&mut self, st: &mut SrPresentState) -> bool {
        if let Some(idx) = st.editing {
            self.commit_present_row(st, idx);
        }
        if st.editing.is_some() {
            return false;
        }
        if let Some(idx) = st.edit_failed {
            self.commit_present_row(st, idx);
        }
        st.edit_failed.is_none()
    }

    /// Close the notes slot's current opening under the
    /// close-old discipline: settle it, fold it back into
    /// its host, drop it. On a settle failure the unfiled
    /// draft is stashed into the view-recovery area and
    /// the close proceeds — the new view opens anyway
    /// (user ruling 2026-12-01 13:17). Only when the
    /// stash itself cannot be written is the opening
    /// restored untouched with false coming back: a draft
    /// that cannot even be stashed is never dropped.
    fn settle_notes_slot(&mut self) -> bool {
        let Some(mut st) = self.view_slots.notes.take() else {
            return true;
        };
        if self.settle_notes_state(&mut st) {
            self.fold_notes_back(&st);
            true
        } else if self.stash_notes_recovery(&st) {
            self.fold_notes_back(&st);
            self.msg = "上一视图的草稿保存失败，已另存待恢复".into();
            true
        } else {
            self.view_slots.notes = Some(st);
            false
        }
    }

    /// The notes opening's unsaved rows, as recovery
    /// records: the rows a failed settle could not file —
    /// the open editor's row and a row already carrying a
    /// failed commit — whose buffer differs from the text
    /// the row shows (its saved side, present_row_shown).
    /// Each record keys its page by identity (version id
    /// + slot) and remembers its track, so a restore can
    /// land the text on the right page of a fresh payload
    /// and file it through the right channel.
    fn unsaved_notes_rows(&self, st: &SrPresentState) -> Vec<Value> {
        let mut idxs: Vec<usize> = Vec::new();
        if let Some(idx) = st.editing {
            idxs.push(idx);
        }
        if let Some(idx) = st.edit_failed {
            if !idxs.contains(&idx) {
                idxs.push(idx);
            }
        }
        let org_on = self.org_attached();
        let mut rows = Vec::new();
        for idx in idxs {
            let Some(page) = st.pages.get(idx) else {
                continue;
            };
            let text = st.edits.get(idx).cloned().unwrap_or_default();
            if text == present_row_shown(st, idx, org_on) {
                continue;
            }
            let mine = org_on
                && st
                    .note_tracks
                    .get(&(page.version_id.clone(), page.slot))
                    .is_some_and(|t| t.mine);
            rows.push(json!({
                "version_id": page.version_id,
                "slot": page.slot,
                "mine": mine,
                "text": text,
            }));
        }
        rows
    }

    /// Stash a notes opening's unfiled rows into the
    /// view-recovery area (view_slots.rs), keyed by the
    /// opening's view_key — the slot's own identity
    /// (deck:{id} / index:{id}:{branch} / pages:{title} /
    /// unit:{version}). False when there is nothing
    /// unsaved or the file could not be written.
    fn stash_notes_recovery(&self, st: &SrPresentState) -> bool {
        let rows = self.unsaved_notes_rows(st);
        if rows.is_empty() {
            return false;
        }
        stash_view_recovery(
            "notes",
            &json!({
                "kind": "notes",
                "key": st.view_key,
                "title": st.title,
                "saved_at": view_recovery_now(),
                "rows": rows,
            }),
        )
    }

    /// Land a stashed notes draft on a freshly built
    /// opening of the same object (install_notes_slot,
    /// after the old opening settled): each recovered row
    /// finds its page by identity, takes its buffer back,
    /// and gets one commit attempt through the standing
    /// path — the failure that stashed it was usually
    /// transient, so most drafts simply file here. A row
    /// whose page is gone from the new payload cannot
    /// land; if no row lands, the file stays where it is
    /// (identity mismatch — unrestored, undeleted). A row
    /// that still does not file keeps the failure-
    /// retention state (its buffer plus edit_failed); a
    /// further row left unfiled without that mark is
    /// stashed again under the same identity, so its
    /// text is never the one thing lost.
    fn restore_notes_recovery(&mut self, st: &mut SrPresentState) {
        let Some((path, body)) = find_view_recovery("notes", &st.view_key) else {
            return;
        };
        let Some(rows) = body.get("rows").and_then(Value::as_array) else {
            return;
        };
        let mut landed: Vec<usize> = Vec::new();
        for row in rows {
            let vid = s(row, "version_id");
            let slot = row.get("slot").and_then(Value::as_u64).unwrap_or(0) as usize;
            let Some(idx) = st
                .pages
                .iter()
                .position(|p| p.version_id == vid && p.slot == slot)
            else {
                continue;
            };
            if row.get("mine").and_then(Value::as_bool).unwrap_or(false) {
                // The commit decides the track off this
                // map: seed it, so a personal text can
                // never file into the official scripts.
                st.note_tracks
                    .entry((vid.clone(), slot))
                    .or_insert_with(|| {
                        let my = load_my_note(&vid, slot);
                        PresentNoteTrack {
                            mine: true,
                            my_note: my,
                        }
                    });
            }
            if idx < st.edits.len() {
                st.edits[idx] = s(row, "text");
            }
            self.commit_present_row(st, idx);
            landed.push(idx);
        }
        if landed.is_empty() {
            return;
        }
        let mut unfiled: Vec<Value> = Vec::new();
        for &idx in &landed {
            if st.edit_failed == Some(idx) {
                continue;
            }
            let Some(page) = st.pages.get(idx) else {
                continue;
            };
            let mine = st
                .note_tracks
                .get(&(page.version_id.clone(), page.slot))
                .is_some_and(|t| t.mine);
            if mine {
                continue;
            }
            if st.edits.get(idx) != Some(&page.note) {
                unfiled.push(json!({
                    "version_id": page.version_id,
                    "slot": page.slot,
                    "mine": false,
                    "text": st.edits.get(idx).cloned().unwrap_or_default(),
                }));
            }
        }
        if !unfiled.is_empty() {
            stash_view_recovery(
                "notes",
                &json!({
                    "kind": "notes",
                    "key": st.view_key,
                    "title": st.title,
                    "saved_at": view_recovery_now(),
                    "rows": unfiled,
                }),
            );
        }
        let _ = std::fs::remove_file(&path);
        self.msg = "已恢复上次未保存的草稿".into();
    }

    /// Drop the notes slot's opening outright (an explicit
    /// close, or the deck-delete cleanup): the open editor
    /// still gets its commit attempt on the way out — the
    /// frame era dropped it silently — but the close itself
    /// is not gated on the save: the user asked to leave,
    /// and a failed save has already reported itself
    /// through the status line.
    pub(crate) fn drop_notes_slot(&mut self) {
        if let Some(mut st) = self.view_slots.notes.take() {
            let _ = self.settle_notes_state(&mut st);
            self.fold_notes_back(&st);
        }
    }

    /// The 备注视图 is open AND its home is the current page
    /// (the scoping the badge, the lit bar button and the
    /// back chain all share — the seq_thumbs discipline).
    pub(crate) fn notes_here(&self) -> bool {
        self.view_slots
            .notes
            .as_ref()
            .is_some_and(|st| st.home == self.page)
    }

    /// Fold the notes view away (back / Esc / a replacing
    /// bar view). Returns true when one was open on the
    /// current page and is now closed.
    pub(crate) fn close_notes_view(&mut self) -> bool {
        if self.notes_here() {
            self.drop_notes_slot();
            true
        } else {
            false
        }
    }

    /// Fold a closing notes opening back into its host: a
    /// deck host takes the scripts and any working order
    /// into its frame (identity-checked — a deck that is no
    /// longer on top keeps nothing), an index host writes
    /// the saved scripts into the open detail frame's
    /// payload so the detail the user returns to reads them
    /// without a reload, a plain host has nothing to fold
    /// into (its saves already went straight to the store).
    fn fold_notes_back(&mut self, st: &SrPresentState) {
        match st.host {
            NotesHost::Deck => {
                let deck_id = s(&st.item, "id");
                self.sync_present_notes(&deck_id, st.pages.clone());
            }
            NotesHost::Index => {
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    let index_id = s(&st.item["index"], "id");
                    if !index_id.is_empty() && d.index_id == index_id {
                        for entry in d
                            .detail
                            .get_mut("resolved_entries")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            let version = &mut entry["resolved"];
                            let vid = s(version, "id");
                            let Some(arr) = version
                                .get_mut("scripts")
                                .and_then(Value::as_array_mut)
                            else {
                                continue;
                            };
                            for page in
                                st.pages.iter().filter(|p| p.version_id == vid)
                            {
                                if let Some(cell) = arr.get_mut(page.slot) {
                                    *cell = json!(page.note);
                                }
                            }
                        }
                    }
                }
            }
            NotesHost::Plain => {}
        }
    }

    /// The 备注视图 body: replaces the home page's body
    /// while the view is open (the workspace dispatch checks
    /// notes_here first). A Light above it renders instead
    /// of the rows, the seq_thumbs substitution pattern;
    /// the state rides out of the slot for the render and
    /// back in after, the frame take-out idiom.
    pub(crate) fn notes_body(&mut self, ui: &mut egui::Ui) {
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| {
                        self.light_ui(ui, light)
                    })
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut st) = self.view_slots.notes.take() else {
            return;
        };
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01) — showroom_present's
        // header already assumes that frame's top padding;
        // this mount used to ride the raw panel with none
        // of it, flush on all four sides.
        body_frame().show(ui, |ui| self.showroom_present(ui, &mut st));
        self.view_slots.notes = Some(st);
    }

    /// Commit one page's edited script （就地保存）: write the
    /// page's slot into its version's full scripts array and PUT
    /// it through the exact path the unit detail's scripts
    /// editor uses — saving never bumps a version. A failed save
    /// keeps the buffer text (the next focus loss retries) and
    /// reports through the status line.
    pub(crate) fn save_present_script(&mut self, st: &mut SrPresentState, idx: usize) {
        let Some(page) = st.pages.get(idx) else { return };
        let new_text = st.edits.get(idx).cloned().unwrap_or_default();
        if new_text == page.note {
            return;
        }
        let (vid, slot) = (page.version_id.clone(), page.slot);
        // Phase 2 merged save (content_light's
        // put_scripts_merged): the view's array is the merge
        // base — only this call's slot is laid over the
        // library's live array, and the merged array becomes
        // the view's new base. On failure the edited array
        // stays in the view, exactly as the pre-merge code
        // left it, so the next focus loss retries the save.
        let Some(base) = st.scripts.get(&vid).cloned() else {
            return;
        };
        let mut edited = base.clone();
        if edited.len() <= slot {
            edited.resize(slot + 1, String::new());
        }
        edited[slot] = new_text.clone();
        // Async P3: the materialize-first step and the
        // merged save run as the notes driver's stages;
        // parked on a build, the edited array stays in the
        // view (the failure discipline) and the landing
        // applies through `apply_present_note_save`.
        let item_id = s(&st.item, "id");
        let cont = NotesCont {
            vid: vid.clone(),
            base: base.clone(),
            edited: edited.clone(),
            deck_item: Some(item_id.clone()),
            deck_done: false,
            version_done: false,
            surface: NotesSurface::Present {
                item_id,
                slot,
                idx,
                text: new_text.clone(),
            },
        };
        match self.drive_notes_inline(cont) {
            Some(Ok(merged)) => {
                st.scripts.insert(vid, merged);
                st.pages[idx].note = new_text;
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Some(Err(e)) => {
                st.scripts.insert(vid, edited);
                self.msg = format!("讲稿保存失败：{e}");
            }
            None => {
                st.scripts.insert(vid, edited);
            }
        }
    }

    /// A parked presenter-notes save's landing (async P3):
    /// replay save_present_script's arms against the notes
    /// view slot (matched by item id). The save itself has
    /// already landed in the library; a slot that moved on
    /// to another deck only skips the state application.
    pub(crate) fn apply_present_note_save(
        &mut self,
        item_id: &str,
        vid: &str,
        idx: usize,
        text: &str,
        edited: &[String],
        result: Result<Vec<String>, String>,
    ) {
        let Some(st) = self.view_slots.notes.as_mut() else {
            if let Err(e) = result {
                self.msg = format!("讲稿保存失败：{e}");
            }
            return;
        };
        if s(&st.item, "id") != item_id {
            if let Err(e) = result {
                self.msg = format!("讲稿保存失败：{e}");
            }
            return;
        }
        match result {
            Ok(merged) => {
                st.scripts.insert(vid.to_string(), merged);
                if let Some(page) = st.pages.get_mut(idx) {
                    page.note = text.to_string();
                }
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Err(e) => {
                st.scripts.insert(vid.to_string(), edited.to_vec());
                self.msg = format!("讲稿保存失败：{e}");
            }
        }
    }

    /// Fold a closed 讲稿视图's state back into the deck frame
    /// it covered, so the detail the user returns to is current
    /// without a reload. The scripts fold back by page identity
    /// (version + slot), not by position: the rows can be
    /// reordered with the restored 前移/后移 buttons, so position
    /// no longer identifies a page (with an untouched order the
    /// identity fold is the old positional fold, page for page).
    /// When the closed order differs from the deck's pinned
    /// order, it also lands as the deck frame's WORKING order —
    /// the one reorder mechanism the wall drag uses
    /// (DeckState.reorder): the wall renders it, the detail
    /// toolbar offers the save-as / discard bar, and leaving
    /// the deck with it unsaved is guarded exactly like a
    /// wall-drag reorder. A net-zero rearrangement folds no
    /// order and leaves any earlier working order untouched.
    /// The fold is identity-checked (the notes-slot era): it
    /// lands only when the deck frame on top IS the deck the
    /// view was opened over — a view outliving its deck (the
    /// slot survives page switches) folds into nothing.
    pub(crate) fn sync_present_notes(
        &mut self,
        deck_id: &str,
        pages: Vec<ShowroomPage>,
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") != deck_id {
                return;
            }
            for page in &pages {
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
                d.reorder = Some(pages);
                d.saved_copy = None;
            }
        }
    }

    /// Commit one row's open note editor by its track (the
    /// notes convergence, user ruling 2026-11-30): the mine
    /// track writes only the local KV (an empty buffer
    /// deletes the personal note, the #406 save_my_note
    /// rule) and always closes; the official track goes
    /// through save_present_script, and a save that did not
    /// file (a failure) keeps the editor open with its
    /// buffer and marks the row in `edit_failed` — the #406
    /// failure discipline. A filed commit closes the editor.
    pub(crate) fn commit_present_row(&mut self, st: &mut SrPresentState, idx: usize) {
        let Some(page) = st.pages.get(idx) else {
            return;
        };
        let (vid, slot) = (page.version_id.clone(), page.slot);
        let mine = self.org_attached()
            && st
                .note_tracks
                .get(&(vid.clone(), slot))
                .is_some_and(|t| t.mine);
        if mine {
            let text = st.edits.get(idx).cloned().unwrap_or_default();
            store_my_note(&vid, slot, &text);
            let entry = st
                .note_tracks
                .entry((vid, slot))
                .or_insert(PresentNoteTrack {
                    mine: true,
                    my_note: None,
                });
            entry.my_note = if text.is_empty() { None } else { Some(text) };
            if st.editing == Some(idx) {
                st.editing = None;
            }
        } else {
            self.save_present_script(st, idx);
            let filed = st
                .pages
                .get(idx)
                .is_some_and(|p| st.edits.get(idx) == Some(&p.note));
            if filed {
                if st.editing == Some(idx) {
                    st.editing = None;
                }
                if st.edit_failed == Some(idx) {
                    st.edit_failed = None;
                }
            } else {
                st.edit_failed = Some(idx);
            }
        }
    }
}

/// One of a #212 row's two reorder buttons （前移 / 后移）,
/// as an icon button (row layout ruling 2026-11-30: the
/// text buttons retired with the slide's caption row).
/// The glyph is the icon system's one plain arrow —
/// ChromeIcon::Back, a shaft-and-head arrow — turned a
/// quarter turn around the box centre: +90° reads as an
/// up arrow （前移）, −90° as a down arrow （后移）; no new
/// glyph is drawn. The button itself is the fixed bars'
/// own construction — the same craft-ui IconButton at
/// 24×24 with a 14px glyph, styled by bar_button_style
/// (grey when it cannot be clicked, accent outline at
/// rest), wrapped in the same enabled scope the tool
/// slots use, so the position-disabled form is the bars'
/// disabled form. The label doubles as tooltip (shown
/// disabled too) and accessibility name.
pub(crate) fn row_move_button(ui: &mut egui::Ui, enabled: bool, label: &str, angle: f32) -> bool {
    let style = bar_button_style(enabled, None);
    let resp = ui
        .add_enabled_ui(enabled, |ui| {
            craft_ui::buttons::IconButton::new(label, egui::vec2(24.0, 24.0), &style).show(
                ui,
                |ui, rect, icon_tint| {
                    ChromeIcon::Back
                        .image(14.0, icon_tint)
                        .rotate(angle, egui::Vec2::splat(0.5))
                        .paint_at(
                            ui,
                            egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
                        );
                },
            )
        })
        .inner;
    resp.on_hover_text(label).on_disabled_hover_text(label).clicked()
}

/// The text one 讲稿视图 row's note box displays (the #406
/// dual-track derivation, merged into #212 by the notes
/// convergence, user ruling 2026-11-30): in org mode on the
/// mine track, the personal note — or the official script
/// as its not-yet-saved base; everywhere else the official
/// script itself.
pub(crate) fn present_row_shown(st: &SrPresentState, idx: usize, org_on: bool) -> String {
    let Some(page) = st.pages.get(idx) else {
        return String::new();
    };
    if org_on {
        if let Some(t) = st
            .note_tracks
            .get(&(page.version_id.clone(), page.slot))
        {
            if t.mine {
                return t.my_note.clone().unwrap_or_else(|| page.note.clone());
            }
        }
    }
    page.note.clone()
}
