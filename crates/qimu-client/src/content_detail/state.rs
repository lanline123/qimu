use super::*;

// UnitState：详情页打开期间的全部会话状态。

pub(crate) struct UnitState {
    pub(crate) unit_id: String,
    pub(crate) detail: Value,
    /// Canonical face (phase-4 line D): when the opened unit
    /// is a canonical module, this snapshot is the body's
    /// whole data source and every #31 read/write goes
    /// through the canonical routes; `detail` then only
    /// carries the synthesized header payload. None on
    /// old-model frames.
    pub(crate) canonical: Option<CanonicalUnit>,
    /// The entry policy carried in by the opening path (see
    /// EntryPolicyView); survives detail reloads, which mutate
    /// this state in place.
    pub(crate) entry_policy: Option<EntryPolicyView>,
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
    /// Header meta inline edit: (field, draft text) while the
    /// title or the intro is being edited in place.
    pub(crate) meta_edit: Option<(MetaField, String)>,
    pub(crate) meta_edit_focus: bool,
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
            entry_policy: None,
            selected_rendition: None,
            selected_version: None,
            wall_lang_pin: None,
            selected_working_card: false,
            selected_page: None,
            visual_sel: None,
            page_anchor: None,
            page_sel: Vec::new(),
            meta_edit: None,
            meta_edit_focus: false,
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

