use super::*;

// ----------------------------------------------------------------
// #101 内容块详情 — Light 大图预览簇 (#406 / 105). Split from
// content_detail.rs (structure audit §4): LightPage / LightCtx /
// LightState, the light open/save methods, the light stage UI,
// and the in-page deck views (31.2 缩略 / 31.3 备注 forms) that
// render a unit version inside the detail page.
// ----------------------------------------------------------------

/// One page of the light's sequence (#406 convergence,
/// user ruling 2026-12-01: one #406, the content-side form):
/// the page's own version payload plus its slot in it. The
/// version rides whole so the note editor's full-array save
/// and the stage render read exactly what the unit-side
/// light reads today; a page whose version payload could
/// not be resolved carries a minimal `{id}` placeholder —
/// the stage still renders by (id, slot) and the note falls
/// back to `note`, read-only (the #212 uncovered rule).
#[derive(Clone)]
pub(super) struct LightPage {
    pub version: Value,
    pub slot: usize,
    /// The note text captured when the sequence was built:
    /// the display fallback for pages whose version carries
    /// no full scripts array (deck pages resolved from a
    /// payload that kept only the flattened note).
    pub note: String,
}

/// Where the light was opened from. Unit: the #101 detail's
/// own frame (bindings / targets / editor door live). Plain:
/// an index-side face (#7c cards, the sequence thumbnails
/// view) — the version rides whole, no bind panel. Deck: a
/// showroom deck's page sequence — the deck frame stays
/// beneath, paging writes its selected page back live, and
/// the stage's present door speaks for the whole deck.
#[derive(Clone)]
pub(super) enum LightCtx {
    Unit,
    Plain,
    Deck { item: Value },
}

/// The page sequence of a single version, in slot order —
/// the Unit / Plain construction: every page of the version,
/// each carrying the version payload and its own note.
pub(super) fn light_pages_of(version: &Value) -> Vec<LightPage> {
    let total = i(version, "page_count").max(0) as usize;
    (0..total)
        .map(|slot| LightPage {
            version: version.clone(),
            slot,
            note: page_note(version, slot),
        })
        .collect()
}

#[derive(Clone)]
pub(super) struct LightState {
    pub unit_id: String,
    pub version: Value,
    pub slot: usize,
    /// The page sequence this light pages through, and the
    /// current page's position in it. `version` / `slot`
    /// above are the current page's own pair, re-synced from
    /// `pages[index]` on every page change (sync_light_page),
    /// so every existing reader of the pair keeps working.
    pub pages: Vec<LightPage>,
    pub index: usize,
    pub ctx: LightCtx,
    pub bindings: Vec<Value>,
    pub targets: Vec<UnitVersion>,
    pub target_index: usize,
    /// #406 note inline edit (user ruling 2026-11-30): the
    /// edit buffer while the note box is being edited in
    /// place; None renders the note itself. Focus loss
    /// commits through save_light_note (full scripts array
    /// PUT, never a version bump); Esc cancels — the
    /// overlay Esc routing cancels an active edit before
    /// it would close the light view.
    pub note_edit: Option<String>,
    /// One-shot focus request for the note editor (the
    /// renum_focus / idx_edit_focus pattern).
    pub note_edit_focus: bool,
    /// #406 dual-track notes (org mode, user ruling
    /// 2026-11-30): which track the note box shows — the
    /// official script (read-only in org mode) or the
    /// personal note. Meaningful only while an organization
    /// session is attached; outside org mode the box is the
    /// single official note, edited as before.
    pub note_mine: bool,
    /// The personal note loaded for (version, slot); None =
    /// none stored on this machine. While none exists, the
    /// mine track displays the official text as its base.
    pub my_note: Option<String>,
    /// The (version id, slot) `my_note` was loaded for; a
    /// mismatch reloads it (page and version switches reuse
    /// this same LightState).
    pub my_note_key: Option<(String, usize)>,
    /// Page historical variants (fingerprint dedup phase 2,
    /// design §5.5): the pages merged into the page on show,
    /// each restorable as an independent page. Loaded per
    /// page id like the personal note.
    pub variants: Option<Vec<Value>>,
    /// The page id `variants` was loaded for; a mismatch
    /// reloads (page and version switches reuse this same
    /// LightState). A restore clears it to force a reload.
    pub variants_for: Option<String>,
}

impl LightState {
    /// The current page of the sequence, if any.
    pub(super) fn cur_page(&self) -> Option<&LightPage> {
        self.pages.get(self.index)
    }

    /// Move the current page to `index` (clamped) and re-sync
    /// the `version` / `slot` pair from it. Returns the new
    /// index. Every page change in light_ui goes through
    /// here, so the pair can never drift from the sequence.
    pub(super) fn sync_to(&mut self, index: usize) -> usize {
        if self.pages.is_empty() {
            self.index = 0;
            return 0;
        }
        self.index = index.min(self.pages.len() - 1);
        let page = &self.pages[self.index];
        self.version = page.version.clone();
        self.slot = page.slot;
        self.index
    }
}

impl App {

    /// Open #406 (the light view) at one page of one version.
    pub(super) fn open_light(&mut self, st: &mut UnitState, version: &Value, slot: usize) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 || slot >= page_count {
            return;
        }
        let unit_id = st.unit_id.clone();
        let version_id = s(version, "id");
        let bindings = st.bindings.clone();
        let targets = binding_targets(&st.detail, &version_id);
        st.selected_page = Some(slot);
        st.visual_sel = Some(UnitVisualSel::Page(slot));
        st.bind_pick = None;
        self.overlays
            .retain(|overlay| !matches!(overlay, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(LightState {
            unit_id,
            version: version.clone(),
            slot,
            pages: light_pages_of(version),
            index: slot,
            ctx: LightCtx::Unit,
            bindings,
            targets,
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
        }));
    }

    /// The rerouted content-block view entry (user ruling
    /// 2026-12-01 13:36): the 内容块视图 31.1 is abolished —
    /// what used to open it (the bottom bar's 普通视图 button
    /// on a unit target, from the block detail 31, the pages
    /// wall or an index detail's single entry) now opens the
    /// 大图预览 105 on the same version at the same page.
    /// The light carries the Unit context: over the block's
    /// own detail frame it takes the frame's bindings /
    /// targets and syncs the frame's page selection, exactly
    /// like open_light; from the wall or an index entry no
    /// unit frame stands underneath, so bindings / targets
    /// ride empty (the Plain construction's values) while
    /// the context stays Unit — a light never survives page
    /// navigation (navigate_to drops it), so the editor
    /// door's own frame check (open_light_editor) can only
    /// ever pair this light with the frame it was opened
    /// over, and the 106 path 详情 → 105 → 编辑这一页 stays
    /// whole. A single-page target holds just its page —
    /// the retired view's single-page form, one page in the
    /// sequence, not the whole version at that page.
    pub(super) fn open_unit_light(
        &mut self,
        unit_id: &str,
        version: &Value,
        from: usize,
        single_page: bool,
    ) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 {
            return;
        }
        let slot = from.min(page_count - 1);
        let version_id = s(version, "id");
        let mut bindings: Vec<Value> = Vec::new();
        let mut targets: Vec<UnitVersion> = Vec::new();
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                if st.unit_id == unit_id {
                    bindings = st.bindings.clone();
                    targets = binding_targets(&st.detail, &version_id);
                    st.selected_page = Some(slot);
                    st.visual_sel = Some(UnitVisualSel::Page(slot));
                    st.bind_pick = None;
                }
            }
        }
        let pages = if single_page {
            vec![LightPage {
                version: version.clone(),
                slot,
                note: page_note(version, slot),
            }]
        } else {
            light_pages_of(version)
        };
        let index = if single_page { 0 } else { slot };
        self.overlays
            .retain(|overlay| !matches!(overlay, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(LightState {
            unit_id: unit_id.to_string(),
            version: version.clone(),
            slot,
            pages,
            index,
            ctx: LightCtx::Unit,
            bindings,
            targets,
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
        }));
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
    fn save_light_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        let mut scripts: Vec<Value> = light
            .version
            .get("scripts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if scripts.len() <= light.slot {
            scripts.resize(light.slot + 1, Value::String(String::new()));
        }
        if scripts[light.slot].as_str() == Some(new_text.as_str()) {
            light.note_edit = None;
            return;
        }
        scripts[light.slot] = Value::String(new_text);
        match self.call_work(
            "PUT",
            &format!("/v1/versions/{vid}/scripts"),
            Some(json!({ "scripts": scripts.clone() })),
        ) {
            Ok(_) => {
                light.version["scripts"] = Value::Array(scripts.clone());
                // Propagate into the sequence: the same
                // version can appear at several positions of
                // a deck's page order, and those pages hold
                // their own clones — without this they would
                // keep showing (and re-saving) the old array.
                for page in &mut light.pages {
                    if s(&page.version, "id") == vid {
                        page.version["scripts"] = Value::Array(scripts.clone());
                        page.note = scripts
                            .get(page.slot)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                    }
                }
                light.note_edit = None;
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
        }
    }

    /// Open one of the detail's native deck views (缩略 /
    /// 备注) for the bar version, from the bottom bar's view
    /// buttons. Leaving the notes view folds its buffers
    /// back through the scripts
    /// PUT before the switch, so a view switch never drops
    /// an edit. The switch is view state only — the detail's
    /// governance state is not touched.
    pub(super) fn open_unit_deck_view(&mut self, view: UnitDeckView) {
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
    pub(super) fn close_top_unit_deck_view(&mut self) -> bool {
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
    pub(super) fn top_unit_deck_view(&self) -> UnitDeckView {
        if self.page != Page::Content {
            return UnitDeckView::Detail;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => st.deck_view,
            _ => UnitDeckView::Detail,
        }
    }

    /// Commit the in-stack notes view's buffers (the frame
    /// is inside the content stack here, so the payload is
    /// folded out under a short borrow, the PUT runs, and
    /// the result lands back under a second short borrow).
    /// On failure the buffers stay seeded, so re-entering
    /// the notes view shows the unsaved text instead of
    /// losing it.
    pub(super) fn commit_top_unit_notes(&mut self) {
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
                unit_notes_payload(st)
            }
            _ => None,
        };
        let Some((vid, scripts)) = pending else {
            return;
        };
        match self.call_work(
            "PUT",
            &format!("/v1/versions/{vid}/scripts"),
            Some(json!({ "scripts": scripts.clone() })),
        ) {
            Ok(_) => {
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    set_version_scripts(&mut st.detail, &vid, &scripts);
                    st.scripts_for = None;
                    st.scripts_edit = Vec::new();
                }
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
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
    pub(super) fn commit_unit_notes(&mut self, st: &mut UnitState) -> bool {
        // A personal-track editor files to the KV first —
        // it never rides this fold.
        if let Some(slot) = st.notes_editing {
            settle_unit_mine_edit(st, slot);
        }
        let Some((vid, scripts)) = unit_notes_payload(st) else {
            return true;
        };
        match self.call_work(
            "PUT",
            &format!("/v1/versions/{vid}/scripts"),
            Some(json!({ "scripts": scripts.clone() })),
        ) {
            Ok(_) => {
                set_version_scripts(&mut st.detail, &vid, &scripts);
                st.scripts_for = None;
                st.scripts_edit = Vec::new();
                true
            }
            Err(e) => {
                self.msg = format!("讲稿保存失败：{e}");
                false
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
    pub(super) fn commit_unit_note_edit(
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

    /// The detail body while a native deck view is open:
    /// the view replaces the detail face inside the same
    /// scroll area, under the unit header (the header, the
    /// Esc/back order and the bottom bar are the detail's
    /// own and stay).
    pub(super) fn unit_deck_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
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
                            if matches!(&st.visual_sel, Some(UnitVisualSel::Page(s)) if *s == slot) {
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
                                    st.selected_page = Some(slot);
                                    st.visual_sel = Some(UnitVisualSel::Page(slot));
                                }
                                if response.double_clicked() {
                                    open_slot = Some(slot);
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
    fn unit_notes_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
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
        if st.scripts_for.as_deref() != Some(version_id.as_str())
            || st.scripts_edit.len() != page_count
        {
            seed_unit_notes(st);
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
                // matches its height.
                let slide_w = ((avail - gap) * (0.55 / 1.55)).max(200.0);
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
    fn save_my_note(&mut self, light: &mut LightState) {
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

    /// Close the Deck-context light ahead of a deck view-page
    /// switch: the switch opens its page over the deck frame,
    /// and the light may not stay floating above it (the
    /// #406 convergence disposition). An editor still open
    /// on the light commits first, through the same dispatch
    /// light_ui's focus loss uses — a close never eats an
    /// unsaved script (the #212 close discipline). No-op
    /// when no Deck light is open.
    pub(super) fn close_deck_light(&mut self) {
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
    pub(super) fn close_light(&mut self) {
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
    pub(super) fn deck_light_matches(&self, light: &LightState) -> bool {
        let LightCtx::Deck { item } = &light.ctx else {
            return false;
        };
        match self.showroom.stack.top() {
            SrFrame::Deck(d) => s(&d.item, "id") == s(item, "id"),
            _ => false,
        }
    }
}

impl App {

    /// Render #406 stage slide (.big-slide): full-resolution real page
    /// rendered directly from the PPTX package (never reuses thumbnails).
    /// Returns true when the stage was double-clicked to launch live show.
    fn light_stage_ui(
        &mut self,
        ui: &mut egui::Ui,
        version: &Value,
        slot: usize,
        width: f32,
        eyebrow: &str,
        version_tag: &str,
    ) -> bool {
        let h = width * 9.0 / 16.0;
        let version_id = s(version, "id");
        let target_px = (width * ui.ctx().pixels_per_point()).round().max(1280.0) as u32;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        let state = self.stage_slide(&version_id, slot, target_px);
        match state {
            ThumbState::Ready(tex) => {
                ui.painter().rect_filled(rect, 6.0, palette_color(PANEL_BG));
                let inner = rect.shrink(1.0);
                let ts = tex.size_vec2();
                let draw_rect = if ts.x > 0.0 && ts.y > 0.0 {
                    let scale = (inner.width() / ts.x).min(inner.height() / ts.y);
                    egui::Rect::from_center_size(inner.center(), ts * scale)
                } else {
                    inner
                };
                // The stage is a radius-6 panel (the rounded
                // ground above, the Inside stroke below); the
                // slide texture must wear the panel's inner arc
                // (5) or its square corners poke past the
                // panel's rounded corners (user report
                // 2026-11-30).
                paint_tex_rounded(
                    ui.painter(),
                    tex.id(),
                    draw_rect,
                    egui::CornerRadius::same(5),
                );
                ui.painter().rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
            }
            ThumbState::Loading => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "正在渲染真实页面…",
                    egui::FontId::new(13.5, egui::FontFamily::Proportional),
                    palette_color(TEXT_WEAK),
                );
            }
            ThumbState::Failed(_) => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                let inner = rect.shrink(24.0);
                let clip = painter.with_clip_rect(inner);
                let mut y = inner.min.y;
                if !eyebrow.is_empty() {
                    let g = clip.layout_no_wrap(
                        eyebrow.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    y += g.size().y + 8.0;
                    clip.galley(inner.min, g, palette_color(TEXT_FAINT));
                }
                let title = page_title(version, slot);
                if !title.is_empty() {
                    let title_size = (width * 0.032).clamp(20.0, 32.0);
                    let g = clip.layout(
                        title,
                        egui::FontId::new(title_size, egui::FontFamily::Proportional),
                        palette_color(TEXT_MAIN),
                        inner.width(),
                    );
                    let g_h = g.size().y;
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_MAIN));
                    y += g_h + 10.0;
                }
                let desc = page_desc(version, slot);
                if !desc.is_empty() && y < inner.max.y - 36.0 {
                    let g = clip.layout(
                        desc.clone(),
                        egui::FontId::new(14.5, egui::FontFamily::Proportional),
                        palette_color(TEXT_WEAK),
                        inner.width(),
                    );
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_WEAK));
                }
                let foot_h = 24.0;
                let rule_y = inner.max.y - foot_h - 8.0;
                if rule_y > inner.min.y + 40.0 {
                    painter.line_segment(
                        [
                            egui::pos2(inner.min.x, rule_y),
                            egui::pos2(inner.max.x, rule_y),
                        ],
                        egui::Stroke::new(1.0, palette_color(LINE_34)),
                    );
                }
                let foot_left = if desc.is_empty() {
                    format!("第 {} 页", slot + 1)
                } else {
                    desc
                };
                let fl = clip.layout_no_wrap(
                    foot_left,
                    egui::FontId::new(12.0, egui::FontFamily::Proportional),
                    palette_color(TEXT_FAINT),
                );
                clip.galley(
                    egui::pos2(inner.min.x, inner.max.y - fl.size().y),
                    fl,
                    palette_color(TEXT_FAINT),
                );
                if !version_tag.is_empty() {
                    let fr = clip.layout_no_wrap(
                        version_tag.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    clip.galley(
                        egui::pos2(inner.max.x - fr.size().x, inner.max.y - fr.size().y),
                        fr,
                        palette_color(TEXT_FAINT),
                    );
                }
            }
        }
        resp.on_hover_text("真实页面预览 · ←/→ 翻页 · 双击进入放映")
            .double_clicked()
    }

    pub(super) fn light_ui(&mut self, ui: &mut egui::Ui, mut light: LightState) -> Option<Overlay> {
        let mut request = None;
        let mut unbind = None;
        let mut start_pick = false;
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
                let uname = st
                    .detail
                    .get("unit")
                    .map(|u| s(u, "name"))
                    .unwrap_or_default();
                let rows = rendition_rows(&st.detail);
                let cur_row = rows.iter().find(|r| {
                    r.working.as_ref().is_some_and(|w| s(w, "id") == ver_id)
                        || r.versions.iter().any(|v| s(v, "id") == ver_id)
                });
                let lang = cur_row
                    .map(|r| r.lang.clone())
                    .unwrap_or_else(|| "zh".to_string());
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
                    rows.iter()
                        .find(|r| r.lang == "zh")
                        .and_then(|zr| zr.working.as_ref().or(zr.latest.as_ref()))
                        .and_then(|zv| {
                            let zvid = s(zv, "id");
                            let zpages = i(zv, "page_count").max(0) as usize;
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
                            let zsem = s(zv, "semver");
                            let zlabel = if zsem.is_empty() {
                                "草稿".to_string()
                            } else {
                                format!("v{zsem}")
                            };
                            Some((
                                page_title(zv, mapped_slot),
                                page_desc(zv, mapped_slot),
                                page_note(zv, mapped_slot),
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
                let side_width = 300.0;
                let left_width = (avail_w - 14.0 - side_width).max(260.0);
                let stage_width = left_width
                    .min(((avail_h - 140.0).max(220.0)) * 16.0 / 9.0)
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

                egui::ScrollArea::vertical()
                    .id_salt("light_406_body")
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            // ---- Left: .lb-main (stage + .note-box + optional .orig-box) ----
                            ui.vertical(|ui| {
                                ui.set_width(left_width);
                                if stage_width < left_width {
                                    ui.horizontal(|ui| {
                                        ui.add_space(((left_width - stage_width) / 2.0).max(0.0));
                                        if self.light_stage_ui(
                                            ui,
                                            &light.version,
                                            light.slot,
                                            stage_width,
                                            &eyebrow,
                                            &version_tag,
                                        ) {
                                            launch_present = true;
                                        }
                                    });
                                } else if self.light_stage_ui(
                                    ui,
                                    &light.version,
                                    light.slot,
                                    stage_width,
                                    &eyebrow,
                                    &version_tag,
                                ) {
                                    launch_present = true;
                                }
                                ui.add_space(10.0);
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
                            ui.vertical(|ui| {
                                ui.set_width(side_width);
                                if matches!(light.ctx, LightCtx::Deck { .. }) {
                                    // A deck page has no language-bind
                                    // panel: the column stays empty
                                    // rather than claiming 暂无其他语言版本
                                    // for a face that never had variants.
                                    return;
                                }
                                if light.targets.is_empty() {
                                    ui.label(
                                        egui::RichText::new("暂无其他语言版本")
                                            .size(13.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                    return;
                                }
                                let target = light.targets[light.target_index].clone();
                                if light.targets.len() > 1 {
                                    let labels: Vec<String> = light
                                        .targets
                                        .iter()
                                        .map(|t| lang_display_name(&t.lang))
                                        .collect();
                                    let label_refs: Vec<&str> =
                                        labels.iter().map(|s| s.as_str()).collect();
                                    if let Some(next) = segmented(
                                        ui,
                                        &label_refs,
                                        light.target_index,
                                        SegStyle::Soft,
                                    ) {
                                        light.target_index = next;
                                    }
                                } else {
                                    ui.label(
                                        egui::RichText::new(lang_display_name(&target.lang))
                                            .strong()
                                            .size(14.5),
                                    );
                                }
                                ui.add_space(6.0);
                                let target = light.targets[light.target_index].clone();
                                let target_id = s(&target.version, "id");
                                let pages = i(&target.version, "page_count").max(0) as usize;
                                for slot in 0..pages {
                                    if slot > 0 {
                                        ui.add_space(6.0);
                                    }
                                    let candidate = PageBindingRequest {
                                        unit_id: light.unit_id.clone(),
                                        from_version_id: s(&light.version, "id"),
                                        from_slot: light.slot as i64,
                                        to_version_id: target_id.clone(),
                                        to_slot: slot as i64,
                                    };
                                    let exact = exact_binding(&light.bindings, &candidate);
                                    let occupied = occupied_binding(&light.bindings, &candidate);
                                    let mut cover_rect = egui::Rect::NOTHING;
                                    let mut unbind_rect = egui::Rect::NOTHING;
                                    let card_resp = standard_card_v(
                                        ui,
                                        exact.is_some(),
                                        None,
                                        true,
                                        CardVariant::Normal,
                                        |ui| {
                                            ui.set_width(side_width - 2.0);
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            let cover_resp = self.thumb_response_art(
                                                ui,
                                                &target_id,
                                                slot,
                                                side_width - 2.0,
                                                false,
                                                &format!(
                                                    "{} · {} / {}",
                                                    lang_display_name(&target.lang),
                                                    slot + 1,
                                                    pages
                                                ),
                                                &page_title(&target.version, slot),
                                            );
                                            cover_rect = cover_resp.rect;
                                            egui::Frame::NONE
                                                .inner_margin(egui::Margin {
                                                    left: 12,
                                                    right: 12,
                                                    top: 10,
                                                    bottom: 10,
                                                })
                                                .show(ui, |ui| {
                                                    ui.vertical(|ui| {
                                                        ui.set_width(side_width - 26.0);
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(page_title(
                                                                    &target.version,
                                                                    slot,
                                                                ))
                                                                .strong()
                                                                .size(13.0),
                                                            )
                                                            .truncate(),
                                                        );
                                                        let cand_desc =
                                                            page_desc(&target.version, slot);
                                                        if !cand_desc.is_empty()
                                                            || occupied.is_some()
                                                        {
                                                            ui.add_space(6.0);
                                                            ui.horizontal_wrapped(|ui| {
                                                                ui.spacing_mut().item_spacing =
                                                                    egui::vec2(5.0, 4.0);
                                                                if !cand_desc.is_empty() {
                                                                    chip(
                                                                        ui,
                                                                        &desc_line(&cand_desc, 26),
                                                                        palette_color(ACCENT_DEEP),
                                                                        CHIP_BLUE_BG,
                                                                    );
                                                                }
                                                                if occupied.is_some() {
                                                                    chip(
                                                                        ui,
                                                                        "已被其他页占用",
                                                                        palette_color(
                                                                            CHIP_ORANGE_FG,
                                                                        ),
                                                                        CHIP_ORANGE_BG,
                                                                    );
                                                                }
                                                            });
                                                        }
                                                    });
                                                });
                                        },
                                    );
                                    let card_rect = card_resp.response.rect;
                                    // Top-right corner × button on bound cards (.cache-corner > .cache-ic).
                                    if exact.is_some() && cover_rect.is_positive() {
                                        let btn_rect = egui::Rect::from_min_size(
                                            egui::pos2(
                                                cover_rect.max.x - 6.0 - 26.0,
                                                cover_rect.min.y + 6.0,
                                            ),
                                            egui::vec2(26.0, 26.0),
                                        );
                                        unbind_rect = btn_rect;
                                        let u_resp = ui.interact(
                                            btn_rect,
                                            ui.scope_id().with(("lb_unbind", &target_id, slot)),
                                            egui::Sense::click(),
                                        );
                                        let bg = if u_resp.hovered() {
                                            egui::Color32::from_rgba_unmultiplied(8, 10, 9, 210)
                                        } else {
                                            egui::Color32::from_rgba_unmultiplied(8, 10, 9, 150)
                                        };
                                        ui.painter().rect(
                                            btn_rect,
                                            6.0,
                                            bg,
                                            egui::Stroke::new(
                                                1.0,
                                                egui::Color32::from_rgba_unmultiplied(
                                                    255, 255, 255, 80,
                                                ),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            btn_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "×",
                                            egui::FontId::proportional(14.0),
                                            egui::Color32::WHITE,
                                        );
                                        if u_resp.clicked() {
                                            unbind = exact.clone();
                                        }
                                        let _ = u_resp
                                            .on_hover_text("解除绑定")
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    }
                                    // Whole-card click binds (unless click landed on ×).
                                    if card_rect.is_positive()
                                        && ui.input(|inp| inp.pointer.primary_clicked())
                                    {
                                        if let Some(pos) =
                                            ui.input(|inp| inp.pointer.interact_pos())
                                        {
                                            if card_rect.contains(pos)
                                                && !unbind_rect.contains(pos)
                                                && exact.is_none()
                                            {
                                                request = Some(candidate);
                                            }
                                        }
                                    }
                                }
                                ui.add_space(10.0);
                                // Prototype #lbGoBind: primary full-width button.
                                if ui
                                    .add_sized(
                                        egui::vec2(side_width, 30.0),
                                        egui::Button::new(
                                            egui::RichText::new(tr("绑定"))
                                                .size(12.5)
                                                .strong()
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    start_pick = true;
                                }
                            });
                        });
                    });
            });

        if let Some(binding) = unbind {
            self.delete_page_binding(&light.unit_id, &s(&binding, "id"));
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                light.bindings = st.bindings.clone();
                light.targets = binding_targets(&st.detail, &s(&light.version, "id"));
            }
        }
        if let Some(request) = request {
            self.request_page_binding(request, &light.bindings);
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                light.bindings = st.bindings.clone();
                light.targets = binding_targets(&st.detail, &s(&light.version, "id"));
            }
        }
        if start_pick {
            let Some(target) = light.targets.get(light.target_index).cloned() else {
                return Some(Overlay::Light(light));
            };
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.selected_rendition = Some(target.rendition_id);
                st.bind_pick = Some(PageBindingPick {
                    from_version_id: s(&light.version, "id"),
                    from_slot: light.slot as i64,
                    to_version_id: s(&target.version, "id"),
                    target_lang: target.lang,
                });
            }
            self.msg = format!("为第 {} 页挑对应页——单击缩略图完成绑定", light.slot + 1);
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

    pub(super) fn open_light_editor(&mut self) {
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
