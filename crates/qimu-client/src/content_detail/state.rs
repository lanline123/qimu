use super::*;

// UnitState：详情页打开期间的全部会话状态。

pub(crate) struct UnitState {
    pub(crate) unit_id: String,
    pub(crate) detail: Value,
    /// Canonical face (phase-4 line D): when the opened unit
    /// is a canonical module, this snapshot is the body's
    /// whole data source and every #31 read/write goes
    /// through the canonical routes; `detail` then only
    /// carries the synthesized header payload and `bindings`
    /// stays empty. None on old-model frames.
    pub(crate) canonical: Option<CanonicalUnit>,
    /// Async P1-B: the open's detail read is still in flight
    /// (the frame was pushed over an empty detail); the
    /// fill-in completes the frame or retires it.
    pub(crate) open_in_flight: bool,
    /// Async P1-B: the standing reload's landed legs, if a
    /// reload is in flight.
    pub(crate) reload_acc: Option<UnitReloadAcc>,
    /// The entry policy carried in by the opening path (see
    /// EntryPolicyView); survives detail reloads, which mutate
    /// this state in place.
    pub(crate) entry_policy: Option<EntryPolicyView>,
    pub(crate) publish_bump: usize, // 0 major 1 minor 2 patch
    pub(crate) publish_form: String,
    pub(crate) publish_lang: String,
    pub(crate) publish_note: String,
    pub(crate) publish_file: Option<std::path::PathBuf>,
    pub(crate) bindings: Vec<Value>,
    pub(crate) selected_rendition: Option<String>,
    /// The history version the user clicked in the version list:
    /// the card selection, and the version the bottom-bar views
    /// open (views unification, user ruling 2026-11-25). Since
    /// the rebuild2 page the WALL no longer follows the pick —
    /// the prototype's history cards only select (user ruling
    /// 2026-11-25 21:22, DIFFERENCES 差 4) — the wall always
    /// shows the rendition's working head. Cleared by the
    /// rendition chips; survives detail reloads (reload mutates
    /// the frame in place).
    pub(crate) selected_version: Option<String>,
    /// The version the language-group switch (the segctl on
    /// the thumbnails title row) last landed the page wall
    /// on: the picked group's representative version. The
    /// wall's shown derivation honors it over the row's
    /// working/using/latest chain — since language lives on
    /// the version (user ruling 2026-12-03), several groups
    /// can share one rendition row, where writing
    /// selected_rendition alone changes nothing the wall
    /// shows. A working draft OF THE PINNED LANGUAGE still
    /// outranks the pin (it is that group's own edit head).
    /// Cleared when the frame is re-landed (entry default,
    /// bind-pick entry); a pin naming no version of the
    /// shown row simply lapses in the derivation. NOT the
    /// card selection: selected_version keeps its own
    /// meaning and the switch still clears it.
    pub(crate) wall_lang_pin: Option<String>,
    /// True when the user selected the unnumbered working card
    /// directly (needed when `row.working` is absent and the
    /// card mirrors `row.latest` so clicking it does not also
    /// highlight the numbered `latest` card).
    pub(crate) selected_working_card: bool,
    pub(crate) selected_page: Option<usize>,
    /// The visual selection (see UnitVisualSel): the last
    /// card clicked on this page, and the only one framed.
    /// Written alongside the functional selection fields
    /// at every card click (and wherever the frame's page
    /// selection is synced from the light); read by every
    /// card frame painter in their place.
    pub(crate) visual_sel: Option<UnitVisualSel>,
    /// #101 wall page drag (mirrors DeckState's N4 fields):
    /// the candidate press (slot + long-press gate) and the
    /// slot being dragged once the gate arms. The governed
    /// reorder entry decides where a drop lands (draft/working
    /// in place, published via the working draft) — the wall
    /// itself is always draggable.
    pub(crate) page_press: Option<PagePress>,
    pub(crate) page_drag: Option<usize>,
    /// Page multi-selection on #31's two page faces (the
    /// page wall above and the version wall's working
    /// card), mirroring the index entry wall's anchor + set
    /// (20.1.1): the anchor is the last plain/Ctrl-clicked
    /// slot, the set the extra Ctrl/Shift picks, and
    /// unit_page_targets() resolves the pair. The slots
    /// address the shown / working version's page sequence;
    /// any commit that renumbers pages clears both fields.
    pub(crate) page_anchor: Option<usize>,
    pub(crate) page_sel: Vec<usize>,
    /// Working-card page drag (the version wall's twin of
    /// page_press / page_drag): the candidate press on a
    /// working-card thumbnail and the slot being dragged
    /// once the long-press gate arms. A drop lands through
    /// DetailAct::ReorderPages on the working version.
    pub(crate) wp_press: Option<PagePress>,
    pub(crate) wp_drag: Option<usize>,
    /// The pinned insertion seam of the page wall (paste plan
    /// §2.2 — the content wall's state machine in this wall's
    /// indexing): a clean click in a cell gap pins the
    /// insertion index a Ctrl+V lands at. One-shot: a paste
    /// consumes it; Esc / an arming page drag / a rendition
    /// switch clears it.
    pub(crate) pinned_seam: Option<usize>,
    /// A primary press that landed in a seam band of the page
    /// wall, remembered until the release (the content wall's
    /// seam_press pattern): (press origin, insertion index).
    pub(crate) seam_press: Option<(egui::Pos2, usize)>,
    /// The #101 bind panel's open state (prototype bindPanel):
    /// which page of the shown version it serves, and the target
    /// language its candidates currently show.
    pub(crate) bind_panel: Option<BindPanelState>,
    /// Header meta inline edit: (field, draft text) while the
    /// title or the intro is being edited in place.
    pub(crate) meta_edit: Option<(MetaField, String)>,
    pub(crate) meta_edit_focus: bool,
    /// History renumber inline edit (super admin): (version
    /// id, text) while a card's bigver is being edited.
    pub(crate) renum_edit: Option<(String, String)>,
    pub(crate) renum_focus: bool,
    /// History card drag (line reorder / draft insert): the
    /// candidate press (the card's key — a version id, or the
    /// working card's key — plus its long-press gate) and the
    /// card being dragged once the gate arms.
    pub(crate) vh_press: Option<VhPress>,
    pub(crate) vh_drag: Option<String>,
    /// The rendition line the dragged history card belongs
    /// to (version-wall full display, user ruling
    /// 2026-12-03): vh_drag's key alone no longer names a
    /// card once every line is on screen ("working" exists
    /// once per line), so the drag carries its home line —
    /// set when the drag arms, cleared wherever vh_drag is.
    pub(crate) vh_drag_rid: Option<String>,
    /// Last history-card background click (rendition id,
    /// card key, time) for the double-click → open #406
    /// rule: the line rides along (full display) so a click
    /// on one line's working card and a click on another
    /// line's working card never read as a double-click.
    pub(crate) vh_last_click: Option<(String, String, f64)>,
    /// History card row equalization (visual pass 2026-11-26,
    /// H2): last measured NATURAL outer height per card key
    /// ("working" or a version id) at `hist_card_w` card width.
    /// The prototype's .vh-list is align-items:stretch; egui
    /// has no stretch, so each row pads its cards to the row's
    /// tallest natural height measured on the previous frame
    /// (the FlowMetrics measured-height precedent).
    pub(crate) hist_card_h: std::collections::HashMap<String, f32>,
    /// The card width `hist_card_h` was measured at; a width
    /// change invalidates the measurements.
    pub(crate) hist_card_w: f32,
    /// Previous-frame history card rects for EVERY line
    /// (version-wall full display, user ruling 2026-12-03):
    /// (rendition id, that line's card rects). The version
    /// cards are not widgets (their clicks resolve from raw
    /// pointer state), so the whole-card right-click marking
    /// layer rides these rects, created before the cards
    /// draw — the hist_card_h previous-frame precedent.
    /// Each line's entry is filed by that line's own
    /// render, so a line switch no longer voids the others.
    pub(crate) hist_card_rects: Vec<(String, Vec<(String, egui::Rect)>)>,
    /// The pinned insertion seam of the VERSION wall (user
    /// ruling 2026-12-02 — the page wall's click-to-pin state
    /// machine on the version cards): (rendition id, seat) —
    /// a clean click in a numbered card's gap band pins the
    /// seat a paste lands at by birthing a NEW version there.
    /// The rendition id rides along so a line switch voids
    /// the pin. One-shot: a paste consumes it; Esc / a blank
    /// click / an arming card drag / leaving the detail face
    /// clears it. A detail page holds ONE paste pin at a
    /// time across its two walls: pinning here releases the
    /// page wall's pinned_seam, and pinning there releases
    /// this one (last pin wins).
    pub(crate) vh_pinned_seam: Option<(String, usize)>,
    /// A primary press that landed in a version-wall seam
    /// band, remembered until the release (the page wall's
    /// seam_press pattern): (press origin, seat).
    pub(crate) vh_seam_press: Option<(egui::Pos2, usize)>,
    /// A primary press that landed on version-wall blank
    /// (inside the card row's extent but on no card and in
    /// no seam band), remembered until the release: a clean
    /// click there releases the pinned seam (the page wall's
    /// blank-click rule, scoped to the version wall).
    pub(crate) vh_blank_press: Option<egui::Pos2>,
    /// History drag-add (user supplement 2026-12-01): a
    /// candidate press on a numbered card's thumbnail, and
    /// the (version id, slot) being dragged once the gate
    /// arms — the drop lands on the working card's strip
    /// through the governed insert channel.
    pub(crate) hist_add_press: Option<HistAddPress>,
    pub(crate) hist_add_drag: Option<(String, usize)>,
    /// Wall thumbnail cell height equalization per row.
    pub(crate) thumb_cell_h: std::collections::HashMap<usize, f32>,
    pub(crate) thumb_cell_w: f32,
    /// Which of the block's deck views the detail body
    /// shows: the detail face itself, or the native 缩略
    /// (#211) / 备注 (#212) view of the bar version. 普通视图
    /// (104) is NOT one of these — a unit target's 普通视图
    /// reroutes to the 大图预览 105 since the 31.1 abolition.
    /// Switching views never
    /// touches the detail's governance state (selection,
    /// drag, publish form all keep their values
    /// underneath).
    pub(crate) deck_view: UnitDeckView,
    pub(crate) scripts_for: Option<String>, // version id whose 讲稿 is being edited
    pub(crate) scripts_edit: Vec<String>,
    /// The notes view's open editor (notes convergence,
    /// user ruling 2026-11-30 — the #212 standard's
    /// two-state discipline): the slot whose note is being
    /// edited in place; every other slot renders its buffer
    /// as display text, and a double-click on it opens the
    /// editor. None = all display.
    pub(crate) notes_editing: Option<usize>,
    /// One-shot focus request for the freshly opened note
    /// editor (the #406 note_edit_focus pattern).
    pub(crate) notes_edit_focus: bool,
    /// The open editor's buffer as it was when the editor
    /// opened: Esc restores the slot's buffer to exactly
    /// this (which may itself be an earlier failed commit's
    /// unsaved text — cancel discards only this session's
    /// typing, never an older leavings).
    pub(crate) notes_edit_base: Option<String>,
    /// Dual-track note state for the notes view (org mode),
    /// keyed by page identity (version id + slot) — the
    /// #212 discipline (PresentNoteTrack, the 讲稿视图's own
    /// type): lazily loaded from the local KV on the row's
    /// first render in this view, cleared when the view
    /// re-seeds for another version.
    pub(crate) notes_tracks:
        std::collections::HashMap<(String, usize), PresentNoteTrack>,
    /// Personal-track edit buffers for the notes view, by
    /// slot: a mine track's text lives here, never in
    /// scripts_edit — the official commit folds
    /// scripts_edit wholesale into the version's scripts
    /// array, and a personal note must never leak into it.
    pub(crate) notes_mine_edit: std::collections::HashMap<usize, String>,
    /// The notes-view row whose last official commit did
    /// not file (a failed save): its editor stays open with
    /// its buffer — the #212 failure discipline.
    pub(crate) notes_edit_failed: Option<usize>,
    /// Set by the frame's own close actions （返回 / 删除模块）;
    /// the dispatcher pops instead of putting the frame back.
    pub(crate) closed: bool,
}

impl UnitState {
    pub(crate) fn new(unit_id: &str, detail: Value) -> Self {
        Self {
            unit_id: unit_id.to_string(),
            detail,
            canonical: None,
            open_in_flight: false,
            reload_acc: None,
            entry_policy: None,
            publish_bump: 1, // default preselect: minor （小版本）, as at App::new before
            publish_form: String::new(),
            publish_lang: String::new(),
            publish_note: String::new(),
            publish_file: None,
            bindings: Vec::new(),
            selected_rendition: None,
            selected_version: None,
            wall_lang_pin: None,
            selected_working_card: false,
            selected_page: None,
            visual_sel: None,
            page_press: None,
            page_drag: None,
            page_anchor: None,
            page_sel: Vec::new(),
            wp_press: None,
            wp_drag: None,
            pinned_seam: None,
            seam_press: None,
            vh_pinned_seam: None,
            vh_seam_press: None,
            vh_blank_press: None,
            bind_panel: None,
            meta_edit: None,
            meta_edit_focus: false,
            renum_edit: None,
            renum_focus: false,
            vh_press: None,
            vh_drag: None,
            vh_drag_rid: None,
            vh_last_click: None,
            hist_card_h: std::collections::HashMap::new(),
            hist_card_w: 0.0,
            hist_card_rects: Vec::new(),
            hist_add_press: None,
            hist_add_drag: None,
            thumb_cell_h: std::collections::HashMap::new(),
            thumb_cell_w: 0.0,
            deck_view: UnitDeckView::Detail,
            scripts_for: None,
            scripts_edit: Vec::new(),
            notes_editing: None,
            notes_edit_focus: false,
            notes_edit_base: None,
            notes_tracks: std::collections::HashMap::new(),
            notes_mine_edit: std::collections::HashMap::new(),
            notes_edit_failed: None,
            closed: false,
        }
    }

}

