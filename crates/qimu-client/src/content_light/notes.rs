//! #105 备注域：备注视图本体与讲稿的保存、提交。

use super::*;

impl App {
    /// Scripts save with a live-base merge (page edit lock
    /// phase 2, design ~/workspace/qimu-pagelock/DESIGN.md
    /// §5.7): the commit sites used to PUT the full array
    /// they were seeded with, so two windows editing
    /// DIFFERENT pages' scripts of one version silently
    /// reverted each other — the later PUT restored the
    /// earlier window's slot from its stale base. This save
    /// re-reads the version's current array (the dispatch
    /// GET scripts arm), lays only the slots that differ
    /// from `base` — the slots this site actually edited —
    /// over it, and PUTs the merged array; the merged array
    /// comes back so the caller adopts it as its new base.
    /// When the re-read cannot be had (a server-resident
    /// version, outside the local lock's scope) the merge
    /// degenerates to the caller's own array — the
    /// pre-phase-2 behavior. A slot BOTH sides edited still
    /// goes to the later writer: no merge can reconcile one
    /// slot, and the dispatch gate already refuses outright
    /// while another window holds the version's edit lock.
    pub(crate) fn put_scripts_merged(
        &mut self,
        version_id: &str,
        base: &[String],
        edited: &[String],
    ) -> Result<Vec<String>, String> {
        // Async P3: the org-copy gate that stood here (build
        // the version's copy first through
        // org_ensure_version_copy) now runs as the notes
        // driver's version stage (org_copy.rs `drive_notes`)
        // before this body is ever entered — by the time a
        // save reaches this seat the copy stands, and the
        // remap below resolves. A version that cannot be
        // copied fails in the driver with the honest reason;
        // the server original is never written (user ruling
        // 2026-12-02).
        // A server version whose deck was materialized into
        // a local copy (org-copy line, user ruling
        // 2026-12-02) writes its local counterpart instead:
        // the caller's arrays and bookkeeping stay keyed on
        // the version it knows — only the wire target
        // changes, for the re-read and the PUT alike.
        let wire_id = self
            .org_local_version(version_id)
            .unwrap_or_else(|| version_id.to_string());
        let version_id = wire_id.as_str();
        let n = base.len().max(edited.len());
        let changed: Vec<usize> = (0..n)
            .filter(|&i| {
                base.get(i).map(String::as_str).unwrap_or("")
                    != edited.get(i).map(String::as_str).unwrap_or("")
            })
            .collect();
        if changed.is_empty() {
            return Ok(edited.to_vec());
        }
        let current: Option<Vec<String>> = self
            .call_work(
                "GET",
                &format!("/v1/versions/{version_id}/scripts"),
                None,
            )
            .ok()
            .and_then(|r| {
                r.get("scripts").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .map(|x| x.as_str().unwrap_or("").to_string())
                        .collect()
                })
            });
        let mut merged = current.unwrap_or_else(|| base.to_vec());
        if merged.len() < edited.len() {
            merged.resize(edited.len(), String::new());
        }
        for i in changed {
            merged[i] = edited.get(i).cloned().unwrap_or_default();
        }
        self.call_work(
            "PUT",
            &format!("/v1/versions/{version_id}/scripts"),
            Some(json!({ "scripts": merged })),
        )?;
        Ok(merged)
    }

    /// Commit the #406 note editor (user ruling 2026-11-30):
    /// fold the buffer into the version's FULL scripts array
    /// and PUT it — the exact path save_present_script uses;
    /// saving never bumps the version. The payload starts
    /// from the version's complete array (cloned verbatim,
    /// only the edited slot replaced): rebuilding a partial
    /// array would blank scripts at slots this view never
    /// loaded. A failed save keeps the buffer (the next
    /// focus loss retries) and reports through the status
    /// line; an unchanged buffer closes without a request.
    pub(super) fn save_light_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        // Canonical lights (line VM): the note is the page
        // entity's notes_text and writes through the
        // canonical page channel — the legacy full-array
        // path below speaks for old version payloads only,
        // and a module version id has no scripts array to
        // merge into (its dispatch arms would only fail).
        // Every commit site (focus loss, the close
        // discipline) funnels through this one function, so
        // the dispatch lives here, not at the callers.
        if matches!(light.ctx, LightCtx::Canon) {
            self.save_light_note_canon(light);
            return;
        }
        let vid = s(&light.version, "id");
        // Phase 2: the Light's array is the merge BASE, not
        // the payload — put_scripts_merged lays this one
        // edited slot over the library's live array, so a
        // slot another window saved meanwhile survives.
        let base: Vec<String> = light
            .version
            .get("scripts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        let mut edited = base.clone();
        if edited.len() <= light.slot {
            edited.resize(light.slot + 1, String::new());
        }
        if edited[light.slot] == new_text {
            light.note_edit = None;
            return;
        }
        edited[light.slot] = new_text;
        // Async P3: the materialize-first step and the
        // merged save now run as the notes driver's stages
        // (org_copy.rs `drive_notes`): inline whenever no
        // build is needed; parked as a pipeline continuation
        // otherwise — the buffer stays, and the landing
        // applies the outcome through
        // `apply_light_note_save`.
        let deck_item = match &light.ctx {
            LightCtx::Deck { item } => Some(s(item, "id")),
            _ => None,
        };
        let cont = NotesCont {
            vid: vid.clone(),
            base: base.clone(),
            edited: edited.clone(),
            deck_item,
            deck_done: false,
            version_done: false,
            surface: NotesSurface::Light,
        };
        match self.drive_notes_inline(cont) {
            Some(Ok(merged)) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                light.version["scripts"] = Value::Array(merged_v.clone());
                // Propagate into the sequence: the same
                // version can appear at several positions of
                // a deck's page order, and those pages hold
                // their own clones — without this they would
                // keep showing (and re-saving) the old array.
                for page in &mut light.pages {
                    if s(&page.version, "id") == vid {
                        page.version["scripts"] = Value::Array(merged_v.clone());
                        page.note = merged
                            .get(page.slot)
                            .cloned()
                            .unwrap_or_default();
                    }
                }
                light.note_edit = None;
            }
            Some(Err(e)) => self.msg = format!("讲稿保存失败：{e}"),
            // Parked on a materialization: the buffer stays
            // (the failure discipline), the landing applies.
            None => {}
        }
    }

    /// The canonical arm of the light's note save (line
    /// VM): the edited page's notes_text written back
    /// through the unified page channel — the PUT carries
    /// the page's standing meta with the new notes (the
    /// notes view's canonical save shape, save_present_
    /// script's canon arm), and the store's notes write
    /// runs the fingerprint-refresh chain, so a notes edit
    /// never leaves a stale fingerprint behind. The write
    /// is synchronous, like the canonical faces' own
    /// writes: canonical content is local-first, so the
    /// org-copy driver's materialize-first stages have
    /// nothing to stage. A failure keeps the buffer (the
    /// next focus loss retries) and reports through the
    /// status line; an unchanged buffer closes without a
    /// request — save_light_note's own discipline.
    fn save_light_note_canon(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        let slot = light.slot;
        let Some(cref) = light.canon_notes.get(&(vid.clone(), slot)).cloned() else {
            self.msg = "讲稿保存失败：页面信息未就绪".into();
            return;
        };
        if light.cur_page().is_some_and(|p| p.note == new_text) {
            light.note_edit = None;
            return;
        }
        match self.call_work(
            "PUT",
            &format!("/v1/module-pages/{}", cref.page_id),
            Some(json!({
                "content_hash": cref.content_hash,
                "title": cref.title,
                "description": cref.description,
                "notes_text": new_text,
            })),
        ) {
            Ok(_) => {
                // Every sequence position holding this
                // entity takes the note (a group may
                // reference one entity more than once;
                // each position keeps its own save base).
                let page_id = cref.page_id.clone();
                for (at, page) in light.pages.iter_mut().enumerate() {
                    let holds = light
                        .canon_notes
                        .get(&(vid.clone(), at))
                        .is_some_and(|r| r.page_id == page_id);
                    if holds {
                        page.note = new_text.clone();
                    }
                }
                light.note_edit = None;
                // The notes write rebuilt the page's
                // package, so its content hash moved: the
                // store's metadata entry refuses a stale
                // asserted hash, and a second edit in this
                // same light would ride the dead one.
                // Re-read the group and refresh every save
                // base (and any note another writer moved)
                // from the fresh rows. A failed re-read
                // keeps the standing refs — the next save
                // then fails honestly at the store, the
                // notes view's posture for the same case.
                let language = light.cur_lang.clone();
                if !language.is_empty() {
                    if let Ok(resp) = self.call_work(
                        "GET",
                        &format!("/v1/module-versions/{vid}/pages?language={language}"),
                        None,
                    ) {
                        let (_resolved, _fallback, fresh) =
                            crate::content_detail::canonical_pages_from(&resp);
                        if fresh.len() == light.pages.len() {
                            for (at, p) in fresh.iter().enumerate() {
                                light.canon_notes.insert(
                                    (vid.clone(), at),
                                    CanonNoteRef {
                                        page_id: p.id.clone(),
                                        content_hash: p.content_hash.clone(),
                                        title: p.title.clone(),
                                        description: p.description.clone(),
                                    },
                                );
                                if let Some(page) = light.pages.get_mut(at) {
                                    page.note = p.notes_text.clone();
                                }
                            }
                        }
                    }
                }
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
        }
    }

    /// A parked light save's landing (async P3): replay
    /// save_light_note's Ok/Err arms against the re-found
    /// Light overlay (matched by version id). The save
    /// itself has already landed in the library; if the
    /// overlay closed meanwhile only the state application
    /// is skipped.
    pub(crate) fn apply_light_note_save(
        &mut self,
        vid: &str,
        result: Result<Vec<String>, String>,
    ) {
        let merged = match result {
            Ok(m) => m,
            Err(e) => {
                self.msg = format!("讲稿保存失败：{e}");
                return;
            }
        };
        let merged_v: Vec<Value> = merged
            .iter()
            .map(|x| Value::String(x.clone()))
            .collect();
        let light = self.overlays.iter_mut().rev().find_map(|o| match o {
            Overlay::Light(l) if s(&l.version, "id") == vid => Some(l),
            _ => None,
        });
        let Some(light) = light else { return };
        light.version["scripts"] = Value::Array(merged_v.clone());
        for page in &mut light.pages {
            if s(&page.version, "id") == vid {
                page.version["scripts"] = Value::Array(merged_v.clone());
                page.note = merged
                    .get(page.slot)
                    .cloned()
                    .unwrap_or_default();
            }
        }
        light.note_edit = None;
    }

    /// Commit the in-stack notes view's buffers (the frame
    /// is inside the content stack here, so the payload is
    /// folded out under a short borrow, the PUT runs, and
    /// the result lands back under a second short borrow).
    /// On failure the buffers stay seeded, so re-entering
    /// the notes view shows the unsaved text instead of
    /// losing it.
    pub(crate) fn commit_top_unit_notes(&mut self) {
        // A personal-track editor open in the notes view
        // files to the local KV first (never the scripts
        // array) — settle it before the official fold below,
        // so a view switch never drops it.
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.deck_view == UnitDeckView::Notes {
                if let Some(slot) = st.notes_editing {
                    settle_unit_mine_edit(st, slot);
                }
            }
        }
        let pending = match self.content.stack.top_mut() {
            ContentFrame::Unit(st) if st.deck_view == UnitDeckView::Notes => {
                unit_notes_payload(st).map(|p| (st.unit_id.clone(), p))
            }
            _ => None,
        };
        let Some((unit_id, (vid, base, scripts))) = pending else {
            return;
        };
        // Phase 2 merged save: only the slots this view
        // edited land, over the library's live array; the
        // detail adopts the merged array as its new base.
        let base_s: Vec<String> = base
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        let edited_s: Vec<String> = scripts
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        // Async P3: the merged save drives through the
        // notes driver; parked on a materialization, the
        // buffers stay seeded (the failure discipline) and
        // the landing applies through
        // `apply_unit_notes_save`.
        let cont = NotesCont {
            vid: vid.clone(),
            base: base_s,
            edited: edited_s,
            deck_item: None,
            deck_done: false,
            version_done: false,
            surface: NotesSurface::UnitTop { unit_id },
        };
        match self.drive_notes_inline(cont) {
            Some(Ok(merged)) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    set_version_scripts(&mut st.detail, &vid, &merged_v);
                    st.scripts_for = None;
                    st.scripts_edit = Vec::new();
                }
            }
            Some(Err(e)) => self.msg = format!("讲稿保存失败：{e}"),
            None => {}
        }
    }

    /// Commit the notes view's buffers while the frame is
    /// out of the stack (the detail body's render path):
    /// the same fold + PUT as commit_top_unit_notes, with
    /// the state in hand. A failed save keeps the buffers
    /// (the next focus loss or view switch retries).
    /// Returns whether the save filed — the notes body's
    /// per-row discipline (the #212 failure retention) keys
    /// on it; a nothing-to-save fold counts as filed.
    pub(crate) fn commit_unit_notes(&mut self, st: &mut UnitState) -> bool {
        // A personal-track editor files to the KV first —
        // it never rides this fold.
        if let Some(slot) = st.notes_editing {
            settle_unit_mine_edit(st, slot);
        }
        let Some((vid, base, scripts)) = unit_notes_payload(st) else {
            return true;
        };
        // Phase 2 merged save, same shape as
        // commit_top_unit_notes.
        let base_s: Vec<String> = base
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        let edited_s: Vec<String> = scripts
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        // Async P3: the merged save drives through the
        // notes driver. Parked on a materialization it
        // counts as not filed yet — the caller keeps the
        // row's editor and failure mark, and the landing
        // applies the save and clears them
        // (`apply_unit_notes_save`).
        let cont = NotesCont {
            vid: vid.clone(),
            base: base_s,
            edited: edited_s,
            deck_item: None,
            deck_done: false,
            version_done: false,
            surface: NotesSurface::UnitHand {
                unit_id: st.unit_id.clone(),
            },
        };
        match self.drive_notes_inline(cont) {
            Some(Ok(merged)) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                set_version_scripts(&mut st.detail, &vid, &merged_v);
                st.scripts_for = None;
                st.scripts_edit = Vec::new();
                true
            }
            Some(Err(e)) => {
                self.msg = format!("讲稿保存失败：{e}");
                false
            }
            None => false,
        }
    }

    /// A parked unit-notes save's landing (async P3):
    /// replay the commit's Ok arm against the re-found Unit
    /// frame (by unit id). For the in-hand flavor, also run
    /// the caller's filed tail — the row editor and failure
    /// mark the not-filed verdict left behind are cleared
    /// now that the save has landed.
    pub(crate) fn apply_unit_notes_save(
        &mut self,
        unit_id: &str,
        vid: &str,
        result: Result<Vec<String>, String>,
        clear_marks: bool,
    ) {
        let merged = match result {
            Ok(m) => m,
            Err(e) => {
                self.msg = format!("讲稿保存失败：{e}");
                return;
            }
        };
        let merged_v: Vec<Value> = merged
            .iter()
            .map(|x| Value::String(x.clone()))
            .collect();
        let st = self.content.stack.iter_mut().rev().find_map(|f| match f {
            ContentFrame::Unit(st) if st.unit_id == unit_id => Some(st),
            _ => None,
        });
        let Some(st) = st else { return };
        set_version_scripts(&mut st.detail, vid, &merged_v);
        st.scripts_for = None;
        st.scripts_edit = Vec::new();
        if clear_marks {
            if let Some(slot) = st.notes_edit_failed {
                if st.notes_editing == Some(slot) {
                    st.notes_editing = None;
                    st.notes_edit_base = None;
                }
                st.notes_edit_failed = None;
            }
        }
    }

    /// Commit one notes-view row's editor by its track (the
    /// #212 commit_present_row discipline, converged here):
    /// the mine track files to the local KV and always
    /// files; the official track goes through
    /// commit_unit_notes and reports whether the save
    /// filed, so the caller can keep a failed row's editor
    /// open with its buffer.
    pub(crate) fn commit_unit_note_edit(
        &mut self,
        st: &mut UnitState,
        slot: usize,
    ) -> bool {
        let mine = st.scripts_for.as_ref().is_some_and(|vid| {
            st.notes_tracks
                .get(&(vid.clone(), slot))
                .is_some_and(|t| t.mine)
        });
        if mine {
            settle_unit_mine_edit(st, slot);
            true
        } else {
            self.commit_unit_notes(st)
        }
    }

    /// 备注视图 (#212) of the bar version, natively in the
    /// detail body: one row per page. Since the all-notes
    /// convergence (user ruling 2026-12-01 00:57: every
    /// notes view site-wide is #212's implementation and
    /// shape) the row IS the #212 row — the slide at the
    /// prototype's 0.55 / 1.55 share, the note box beside
    /// it at the slide's height (fill HOVER_BG, radius 6),
    /// the meta row inside the box as its first row (page
    /// number + page title), the org dual-track toggle
    /// under it, and the editor discipline identical: a
    /// double-click on the box body opens the editor, Esc
    /// cancels to the open-time text, focus loss commits,
    /// a failed official save keeps the editor open with
    /// its buffer. What stays this page's own is the host:
    /// a page-local form inside #101, never a view-slot
    /// occupant (slot ruling 2026-12-01 00:30) — and the
    /// state it edits: the UnitState scripts pair seeded
    /// from the bar version's full scripts array, folded
    /// back through the same full-array PUT #212 uses
    /// (save_present_script), never a version bump, never
    /// a partial array.
    ///
    /// Two deliberate mappings, stated rather than skipped:
    /// (1) Page order. #212's meta row carries 前移 / 后移
    /// buttons and its rows take a long-press drag, because
    /// a deck's view holds a WORKING order that folds back
    /// into the deck frame on close. A version's page
    /// sequence has no working-order counterpart: it is
    /// canonical data (a numbered version is immutable),
    /// and its order is governed on this detail's own face
    /// — the page wall's drag, which lands in the working
    /// draft (the standing publish governance). So the meta
    /// row here carries the page number and title only: no
    /// move buttons, no row drag — reordering is one wall
    /// away, in the surface that owns it.
    /// (2) Tracks. In org mode #212's official track is
    /// read-only (a published deck's scripts are the org's,
    /// not the viewer's to rewrite); this view is the
    /// block's own authoring surface — the official track
    /// stays editable here, through the same full PUT, or
    /// the block's scripts would have no in-place editor
    /// in org mode at all. The mine track is identical to
    /// #212's: local KV only, never folded into the array.
    pub(super) fn unit_notes_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // No leading add_space(20) (user ruling 2026-12-01):
        // the gap under the header is the std_title B segment
        // composed in unit_header_ui, on this face too.
        let order = self.lang_priority_codes();
        let Some((uv, _)) = resolve_unit_bar_version(st, &order) else {
            ui.label(egui::RichText::new("暂无可查看的版本").color(palette_color(TEXT_WEAK)));
            return;
        };
        let version = uv.version.clone();
        let version_id = s(&version, "id");
        let page_count = i(&version, "page_count").max(0) as usize;
        if st.scripts_for.as_deref() != Some(version_id.as_str())
            || st.scripts_edit.len() != page_count
        {
            seed_unit_notes(st, &self.lang_priority_codes());
            // The dual-track state belongs to the version
            // just seeded: another version's tracks, mine
            // buffers and failure marks do not carry over.
            // (The open-editor marker is NOT reset here: a
            // filed official commit also lands in this reseed
            // — it clears the buffers by design — and the
            // editor opened over that commit must survive
            // into the re-seeded buffers, the standing
            // behavior.)
            st.notes_tracks.clear();
            st.notes_mine_edit.clear();
            st.notes_edit_failed = None;
        }
        if page_count == 0 {
            ui.label(egui::RichText::new("该版本暂无页面").color(palette_color(TEXT_WEAK)));
            return;
        }
        // An editor marker past the page list (the version
        // changed under it) is void.
        if st.notes_editing.is_some_and(|slot| slot >= page_count) {
            st.notes_editing = None;
            st.notes_edit_base = None;
        }
        if st.notes_edit_failed.is_some_and(|slot| slot >= page_count) {
            st.notes_edit_failed = None;
        }
        let org_on = self.org_attached();
        // Row outcomes, collected during the render and
        // applied after the rows (the #212 pattern: a commit
        // addresses the row state as rendered, and applying
        // inline would fight the borrows the rows hold).
        let mut save_slot: Option<usize> = None;
        let mut cancel_slot: Option<usize> = None;
        let mut open_slot: Option<usize> = None;
        let mut track_flip: Option<((String, usize), bool)> = None;
        for slot in 0..page_count {
            let title = version["pages"]
                .get(slot)
                .map(|p| s(p, "title"))
                .unwrap_or_default();
            let covered = slot < st.scripts_edit.len();
            // Dual-track state for this page identity,
            // loaded lazily on first render (org mode only —
            // outside it the box is the one official note,
            // edited as before). An existing personal note
            // makes its track the default (the #406
            // derivation, as in #212).
            let (track_mine, track_my) = if org_on {
                let t = st
                    .notes_tracks
                    .entry((version_id.clone(), slot))
                    .or_insert_with(|| {
                        let my = load_my_note(&version_id, slot);
                        PresentNoteTrack {
                            mine: my.is_some(),
                            my_note: my,
                        }
                    });
                (t.mine, t.my_note.clone())
            } else {
                (false, None)
            };
            let mine_track = org_on && track_mine;
            let shown = unit_note_shown(st, slot, org_on);
            let is_editing = st.notes_editing == Some(slot);
            ui.horizontal_top(|ui| {
                let avail = ui.available_width();
                let gap = 14.0;
                // The #212 row caliber: the slide at the
                // prototype's 0.55 / 1.55 share of the
                // post-gap row, 16:9; the note box beside it
                // matches its height. The row-height floor
                // matches the notes view's 150 (user ruling
                // 2026-12-01 19:12), applied to the width
                // through the 9 / 16 ratio so the slide
                // keeps its exact shape.
                let slide_w = ((avail - gap) * (0.55 / 1.55))
                    .max(200.0)
                    .max(150.0 * 16.0 / 9.0);
                let img_h = slide_w * 9.0 / 16.0;
                // The left column is the slide alone (the
                // #212 row layout: no caption rides under it).
                ui.allocate_ui(egui::vec2(slide_w, img_h), |ui| {
                    self.thumb_ui(ui, &version_id, slot, slide_w);
                });
                let note_w = (avail - gap - slide_w).max(160.0);
                let mut box_rect: Option<egui::Rect> = None;
                // The in-box track toggle's union rect (org
                // mode), captured while the frame renders so
                // the hit layer below can carve it out.
                let mut toggle_rect: Option<egui::Rect> = None;
                // The in-box meta row's rect, captured the
                // same way: the hit layer's header band ends
                // below it (and below the toggle).
                let mut meta_rect: Option<egui::Rect> = None;
                ui.allocate_ui(egui::vec2(note_w, img_h), |ui| {
                    ui.with_layout(
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            // The note box is the column's
                            // only frame (the #212 form): it
                            // fills the column's whole height
                            // — the slide's height — and the
                            // row's meta rides inside it as
                            // its first row.
                            let box_h = ui.available_height();
                            let frame = egui::Frame::NONE
                                .fill(palette_color(HOVER_BG))
                                .corner_radius(egui::CornerRadius::same(6))
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 14,
                                    top: 12,
                                    bottom: 12,
                                })
                                .show(ui, |ui| {
                                    ui.set_min_width(note_w - 28.0);
                                    ui.set_min_height((box_h - 24.0).max(0.0));
                                    // The meta row — the
                                    // box's first row, on one
                                    // line: the page number,
                                    // then the page title
                                    // (12px, faint / weak; an
                                    // empty title takes no
                                    // space). No move buttons
                                    // ride here — the
                                    // page-order mapping in
                                    // this function's doc.
                                    let meta_row = ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "第 {} 页",
                                                slot + 1
                                            ))
                                            .size(12.0)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                        if !title.is_empty() {
                                            ui.add_space(6.0);
                                            // Truncated, the full
                                            // title on hover (the
                                            // #212 notes-overflow
                                            // fix, user ruling
                                            // 2026-12-01, plan A):
                                            // nothing follows the
                                            // title in this row, so
                                            // it takes the rest of
                                            // the box width and
                                            // cuts there instead
                                            // of widening the
                                            // frame.
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&title)
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_WEAK)),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&title);
                                        }
                                    });
                                    meta_rect = Some(meta_row.response.rect);
                                    ui.add_space(6.0);
                                    if org_on {
                                        // Dual-track toggle at
                                        // the right end of the
                                        // box's own top row
                                        // (the #406 / #212
                                        // placement); disabled
                                        // while this row's
                                        // editor is open.
                                        ui.horizontal(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(
                                                    egui::Align::Center,
                                                ),
                                                |ui| {
                                                    ui.add_enabled_ui(!is_editing, |ui| {
                                                        let mine_resp = ui
                                                            .selectable_label(
                                                                track_mine,
                                                                tr("我的备注"),
                                                            );
                                                        if mine_resp.clicked() {
                                                            track_flip = Some((
                                                                (version_id.clone(), slot),
                                                                true,
                                                            ));
                                                        }
                                                        let official_resp = ui
                                                            .selectable_label(
                                                                !track_mine,
                                                                tr("官方备注"),
                                                            );
                                                        if official_resp.clicked() {
                                                            track_flip = Some((
                                                                (version_id.clone(), slot),
                                                                false,
                                                            ));
                                                        }
                                                        toggle_rect = Some(
                                                            mine_resp
                                                                .rect
                                                                .union(official_resp.rect),
                                                        );
                                                    });
                                                },
                                            );
                                        });
                                        ui.add_space(6.0);
                                    }
                                    // The body region (the #212 notes-overflow
                                    // fix, user ruling 2026-12-01, plan A):
                                    // everything below the header band lives in
                                    // a scroll area whose height is what the
                                    // band leaves of the box — measured here,
                                    // not estimated, so the meta row and, in org
                                    // mode, the toggle row are accounted
                                    // exactly, and the hint line below rides
                                    // inside the same budget. A long note
                                    // scrolls inside its box; the box itself
                                    // never grows past the slide height.
                                    // Drag scrolling stays at the egui
                                    // default (touch only), so mouse drags
                                    // stay with text selection. The salt is
                                    // per version and page, so rows never
                                    // share a scroll state.
                                    let body_h = ui.available_height().max(0.0);
                                    let edit_rows =
                                        ((body_h / 19.0).floor() as usize).clamp(2, 5);
                                    egui::ScrollArea::vertical()
                                        .id_salt((
                                            "note-body-101",
                                            version_id.as_str(),
                                            slot,
                                        ))
                                        .max_height(body_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                        if is_editing {
                                            // The editor binds the
                                            // active track's buffer:
                                            // the mine track's own
                                            // buffer (seeded from
                                            // its shown text on
                                            // first edit), never
                                            // scripts_edit — the
                                            // official fold must
                                            // never see it.
                                            let buf = if mine_track {
                                                st.notes_mine_edit
                                                    .entry(slot)
                                                    .or_insert_with(|| shown.clone())
                                            } else {
                                                &mut st.scripts_edit[slot]
                                            };
                                            let resp = ui.add(
                                                egui::TextEdit::multiline(buf)
                                                    .desired_width(ui.available_width())
                                                    .desired_rows(edit_rows)
                                                    .frame(egui::Frame::NONE)
                                                    .hint_text("暂无讲稿"),
                                            );
                                            if st.notes_edit_focus {
                                                resp.request_focus();
                                                st.notes_edit_focus = false;
                                            }
                                            // Esc cancels (the
                                            // site-wide edit
                                            // rule): surrender
                                            // focus and let the
                                            // cancel handling
                                            // below restore the
                                            // buffer; the
                                            // focus-loss save the
                                            // surrender sets up is
                                            // suppressed there.
                                            if resp.has_focus()
                                                && ui.input(|i| {
                                                    i.key_pressed(egui::Key::Escape)
                                                })
                                            {
                                                cancel_slot = Some(slot);
                                                resp.surrender_focus();
                                            }
                                            if resp.lost_focus() {
                                                save_slot = Some(slot);
                                            }
                                        } else {
                                            // Display state (the
                                            // #212 box's form):
                                            // the note as weak
                                            // text; the editor
                                            // exists only while
                                            // the row is being
                                            // edited.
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
                                        }
                                        if mine_track && track_my.is_none() {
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
                                });
                            box_rect = Some(frame.response.rect);
                        },
                    );
                });
                if !is_editing {
                    // Note-body hit layer (the #212
                    // discipline): laid over the frame's rect
                    // below its header band, so the padding
                    // ring and blank space are live too — a
                    // double-click on the body opens the
                    // editor, a single click deliberately does
                    // nothing. The header band — the meta row
                    // and, in org mode, the track toggle under
                    // it — is carved out whole, so its controls
                    // stay clickable and a double-click on them
                    // never opens the editor.
                    if let Some(full_rect) = box_rect {
                        let header_bottom = [
                            meta_rect.map(|r| r.max.y),
                            toggle_rect.map(|r| r.max.y),
                        ]
                        .into_iter()
                        .flatten()
                        .fold(full_rect.min.y, |a: f32, b: f32| a.max(b));
                        let body_rect = egui::Rect::from_min_max(
                            egui::pos2(full_rect.min.x, header_bottom),
                            full_rect.max,
                        );
                        if body_rect.height() > 0.0 {
                            let box_resp = ui.interact(
                                body_rect,
                                ui.scope_id().with(("note_box_101", slot)),
                                if covered {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                },
                            );
                            if covered {
                                if box_resp.double_clicked() {
                                    open_slot = Some(slot);
                                }
                                let _ = box_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("双击编辑备注");
                            } else {
                                let _ = box_resp.on_hover_text(
                                    "此版本讲稿数据不完整，备注只读。",
                                );
                            }
                        }
                    }
                }
            });
            ui.add_space(16.0);
        }
        // An Esc-cancelled edit restores its buffer from
        // the open-time text and never reaches the save
        // path — Esc means the edit did not happen. The
        // editor closes with it, and a recorded save failure
        // for the row is moot once its buffer is restored.
        if let Some(slot) = cancel_slot {
            if save_slot == Some(slot) {
                save_slot = None;
            }
            if let Some(base) = st.notes_edit_base.clone() {
                let mine = org_on
                    && st
                        .notes_tracks
                        .get(&(version_id.clone(), slot))
                        .is_some_and(|t| t.mine);
                if mine {
                    st.notes_mine_edit.insert(slot, base);
                } else if let Some(buf) = st.scripts_edit.get_mut(slot) {
                    *buf = base;
                }
            }
            if st.notes_editing == Some(slot) {
                st.notes_editing = None;
            }
            st.notes_edit_base = None;
            if st.notes_edit_failed == Some(slot) {
                st.notes_edit_failed = None;
            }
        }
        if let Some(slot) = save_slot {
            // Focus-loss commit, by track: a filed save
            // closes the editor; a failed official save
            // keeps it open with its buffer and marks the
            // row (the #212 failure discipline — the old
            // close-anyway behavior retires with the
            // convergence).
            let filed = self.commit_unit_note_edit(st, slot);
            if filed {
                if st.notes_editing == Some(slot) {
                    st.notes_editing = None;
                }
                st.notes_edit_base = None;
                if st.notes_edit_failed == Some(slot) {
                    st.notes_edit_failed = None;
                }
            } else {
                st.notes_edit_failed = Some(slot);
            }
        }
        // A dual-track toggle flip lands in the
        // identity-keyed track map; the row's shown text
        // re-derives from it next frame (the #212 pattern).
        if let Some(((fvid, fslot), mine)) = track_flip {
            let entry = st
                .notes_tracks
                .entry((fvid.clone(), fslot))
                .or_insert_with(|| {
                    let my = load_my_note(&fvid, fslot);
                    PresentNoteTrack {
                        mine: my.is_some(),
                        my_note: my,
                    }
                });
            entry.mine = mine;
        }
        // Opening a row's editor: another row's open editor
        // commits first (the notes-view (101) page-switch rule) — and
        // if that commit does not file, the old editor
        // stays and the new one does not open (the #212
        // guard). The new editor's base is the row's shown
        // text as it stands — which may be an earlier
        // failed commit's unsaved text, and a later Esc
        // returns to exactly that, never further back.
        if let Some(slot) = open_slot {
            // The new editor's base is captured BEFORE the
            // current row's commit: a filed official commit
            // clears the buffers (they re-seed from the saved
            // array next render), and the base must be the
            // row's text as it stood when its editor opened,
            // not the cleared state.
            let base = unit_note_shown(st, slot, org_on);
            if let Some(cur) = st.notes_editing {
                if cur != slot {
                    let filed = self.commit_unit_note_edit(st, cur);
                    if filed {
                        st.notes_editing = None;
                        st.notes_edit_base = None;
                        if st.notes_edit_failed == Some(cur) {
                            st.notes_edit_failed = None;
                        }
                    } else {
                        st.notes_edit_failed = Some(cur);
                    }
                }
            }
            if st.notes_editing != Some(slot) {
                st.notes_editing = Some(slot);
                st.notes_edit_base = Some(base);
                st.notes_edit_focus = true;
            }
        }
    }

    /// Commit the #406 personal-note editor (org dual-track,
    /// user ruling 2026-11-30): the buffer goes to the local
    /// client-settings KV only — the version's official
    /// scripts are never touched, so an official update can
    /// never overwrite a personal note (it only re-seeds the
    /// base shown while no personal note exists). An empty
    /// buffer deletes the personal note.
    pub(super) fn save_my_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        store_my_note(&vid, light.slot, &new_text);
        light.my_note = if new_text.is_empty() {
            None
        } else {
            Some(new_text)
        };
        light.note_edit = None;
    }
}
