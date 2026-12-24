use super::*;

// 模块墙页级状态：ContentState / ContentFrame / WallState。

/// Content page state. Only page-level fields live here: the
/// folder filter (driven by the nav frame, covers every frame)
/// and the import group (wall toolbar). The
/// open block's detail and forms — formerly Option-assembled on
/// this struct — live in the frames of `stack` now (drill-down
/// discipline: a frame owns its identity and its drafts, created
/// on push, destroyed on pop).
pub(crate) struct ContentState {
    pub(crate) folder_filter: Option<String>,
    /// The folder tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): set by a double-click on a
    /// folder row, cleared by any plain click. While it is
    /// Some, the wall narrows to the anchor's subtree (each
    /// subtree folder still rendering its own block); the
    /// Some("") sentinel anchors on the folder-less tail
    /// group alone. `folder_filter` above stays the plain
    /// selection — the locate / create / import landing —
    /// in both states.
    pub(crate) folder_anchor: Option<String>,
    /// One-shot scroll intent for the content wall, registered
    /// by exactly one action: a sidebar folder click, from any
    /// depth (the unified landing in tree_click_landing, user
    /// ruling 2026-12-05). `Some(None)` = scroll to the top
    /// (the 全部 row); `Some(Some(id))` = scroll to that
    /// folder's block. The wall takes it in the same frame it
    /// was registered (the sidebar renders before the body),
    /// so it can never survive into a drill-down return, a
    /// page re-entry or any other later render — those change
    /// the selection only and never scroll (scrolling is
    /// event-driven, never derived from a selection
    /// difference).
    pub(crate) scroll_intent: Option<Option<String>>,
    pub(crate) import_group: String,
    /// Content page mode: the local-cache management view
    /// (prototype #6b) replaces the wall while this is set.
    pub(crate) cache_open: bool,
    /// Canonical module/version workspace state (PR11
    /// foundation): since line Q the #30 wall IS the canonical
    /// module list — the legacy content wall retired wholesale
    /// in phase 6 (line R2, ruling D1), so no face flag remains.
    pub(crate) module_selected_id: Option<String>,
    pub(crate) module_new_name: String,
    /// The empty-folder placeholder's create dialog (line
    /// UK): the folder id a new module will be filed into
    /// while the dialog stands; the name rides in
    /// `module_new_name`. The wall-top create form that
    /// used to take the name was removed (user ruling
    /// 2026-12-06 18:07); the placeholder's entry now
    /// opens this dialog instead.
    pub(crate) module_pending_create: Option<String>,
    /// The home page's disposable offline sample (shared
    /// page text + optional separated copy): window-local
    /// state only, never written to the library, dropped
    /// when the sample dialog closes.
    pub(crate) sample_page: Option<(String, Option<String>)>,
    /// The #30 wall's own interaction state (line UF, the
    /// original wall's form restored over the canonical data):
    /// the name search over the card grid (presentation only),
    /// the Ctrl/⌘ multi-selection of module cards (click
    /// order; `module_selected_id` stays the anchor — the
    /// deck bar's lit clipboard/combine slots and the wall's
    /// own bulk gestures read this set), the card rename
    /// dialog (module id + name draft + the description the
    /// rename write must carry back verbatim), and the create
    /// field's one-shot focus (armed by an empty folder's
    /// 新建模块 placeholder).
    pub(crate) module_search: String,
    pub(crate) module_multi: Vec<String>,
    pub(crate) module_rename: Option<(String, String, String)>,
    pub(crate) module_name_focus: bool,
    /// A whole-module delete standing at its standard
    /// confirmation (line XT-6, gap G5): the bottom bar's
    /// module targets arm this instead of deleting — the
    /// face renders the US standard confirm naming each
    /// module and its version count, and only the
    /// confirmed answer runs the module-bin route. Entries
    /// are (module id, display name, active version count),
    /// in selection order.
    /// The module-reference snapshot behind the missing
    /// chips and the delete/purge confirms. No TTL: it is
    /// invalidated by `changed()` and by every mutating
    /// `call_work` (see module_refs), so a wall frame never
    /// re-queries it. RefCell because `call_work` is &self.
    pub(crate) refs_cache: std::cell::RefCell<Option<std::sync::Arc<qimu_core::module_model::ModuleReferences>>>,
    pub(crate) replacement: Option<String>,
    pub(crate) replacement_choices: Option<Vec<(String, String)>>,
    pub(crate) module_delete_confirm: Option<Vec<(String, String, usize)>>,
    /// A module merge standing at its three-choice review
    /// (user ruling 2026-12-20: merge popups stand — the
    /// version-merge confirm and this module-merge
    /// three-choice; the 2026-12-07 no-popup ruling is
    /// overturned). Entries are (source module id, target
    /// module id, source label with version counts, target
    /// name, simple-bind block reason when ineligible).
    /// Arming writes nothing; cancelling is side-effect
    /// free; only a choice runs a merge route.
    pub(crate) merge_review: Option<(
        String,
        String,
        String,
        String,
        Option<String>,
        serde_json::Value,
        serde_json::Value,
    )>,
    /// The module card drag currently running on the wall
    /// (line UF, press record restored by line WK): homegrown
    /// drag state in the version drag's posture (a payload
    /// read at release time cannot rely on egui's DragAndDrop
    /// store, which clears as the pointer lifts). Set at drag
    /// start, spent by the drop resolve in the same render,
    /// cleared on release.
    pub(crate) module_card_drag: Option<ModuleCardDrag>,
    /// The armed drag's floating face + placeholder seat
    /// (drag-float batch 2026-12-21): created at the same
    /// press that seats `module_card_drag`, cleared with
    /// it on release / cancel / Escape. Kept beside the
    /// seat rather than inside it — CardDragSeat is the
    /// shared drag machine's type (drag.rs) and carries
    /// no face; this wall's face, home group, shown
    /// placeholder seat and shift animation are this
    /// wall's own state with the drag's exact lifetime.
    pub(crate) module_drag_float: Option<ModuleDragFloat>,
    /// The #30 wall's module list cache (perf batch
    /// 2026-12-12): (change stamp, requested language,
    /// modules) as last read by the wall render. The
    /// language-enriched list dispatch is an N+1 query
    /// fan-out in core; while the library's change stamp
    /// and the presentation language stand, the wall
    /// borrows this instead of re-running it every frame.
    /// See `Store::change_stamp`.
    pub(crate) module_wall_cache:
        Option<((u64, i64), String, std::rc::Rc<Vec<Value>>)>,
    /// The #30 sections partition cache (perf batch
    /// 2026-12-12), memoized on its full input key:
    /// (change stamp, language, folders generation,
    /// filter anchor, search term, language priority).
    pub(crate) module_sections_cache: Option<(
        ((u64, i64), String, u64, Option<String>, String, Vec<String>),
        std::rc::Rc<Vec<super::wall::ModuleSection>>,
    )>,
    /// The card context menu's folder submenu rows (perf
    /// P2): (folders generation, language priority, rows)
    /// — the chain labels are a pure function of the
    /// folder table and the priority, the same trust the
    /// sections cache places in `folders_gen`, so the wall
    /// stops rebuilding them (and re-deriving the priority
    /// per folder) every frame.
    pub(crate) module_folder_menu_cache:
        Option<(u64, Vec<String>, std::rc::Rc<Vec<(String, String)>>)>,
    /// Picking-session badge numbers (perf P2): the fixed
    /// pick's version number by (module id, version id),
    /// keyed on the change stamp — a renumber is a
    /// committed write and moves the stamp, so the badge
    /// stops paying a detail dispatch per picked card per
    /// frame.
    pub(crate) module_pick_number_cache: Option<(
        (u64, i64),
        std::collections::HashMap<(String, String), Option<String>>,
    )>,
    /// Measured card heights for row virtualization
    /// (perf P2, see widgets::CardHeightCache).
    pub(crate) module_card_heights: CardHeightCache,
    pub(crate) stack: NavStack<ContentFrame>,
}

impl Default for ContentState {
    fn default() -> Self {
        Self {
            folder_filter: None,
            folder_anchor: None,
            scroll_intent: None,
            import_group: String::new(),
            cache_open: false,
            module_selected_id: None,
            module_new_name: String::new(),
            module_pending_create: None,
            sample_page: None,
            module_search: String::new(),
            module_multi: Vec::new(),
            module_rename: None,
            module_name_focus: false,
            refs_cache: std::cell::RefCell::new(None),
            replacement: None,
            replacement_choices: None,
            module_delete_confirm: None,
            merge_review: None,
            module_card_drag: None,
            module_drag_float: None,
            module_wall_cache: None,
            module_sections_cache: None,
            module_folder_menu_cache: None,
            module_pick_number_cache: None,
            module_card_heights: CardHeightCache::default(),
            stack: NavStack::new(ContentFrame::Wall(WallState::default())),
        }
    }
}

/// One in-progress drag of a #30 module card (line WK): the
/// CardPress discipline carried to the canonical wall — the
/// dragged set in display order (the effective selection when
/// the pressed card belongs to it, the pressed card alone
/// otherwise), the pressed card's title for the shared ghost,
/// and its grip / size so the ghost wears the card's own
/// shape. The wall's own state carries the drag (see
/// `module_card_drag`); the DragAndDrop payload
/// (drag::ModuleFolderDrag) rides alongside for the sidebar
/// folder tree, the one outside consumer.
#[derive(Clone)]
pub(crate) struct ModuleCardDrag {
    /// The shared card-drag seat (line B): the dragged
    /// set, the ghost's title / grip / size, and the
    /// site-wide 0.25s long-press gate -- this wall's
    /// drag was movement-armed (drag_started) until the
    /// six-capability convergence put every card wall
    /// on the one seat.
    pub(crate) seat: CardDragSeat,
}

/// The placeholder seat a #30 drag currently shows in
/// its home group (drag-float batch 2026-12-21).
/// `Unset` stands between the press and the arm;
/// `Shown(folder, before)` inserts the placeholder
/// slots in `folder`'s group (None = the folder-less
/// root) in front of `before` (None = the group's
/// end) and removes the dragged cards from every
/// group's display order — the #20 wall's cross-group
/// seat (user ruling 2026-12-21, carried to #30
/// 2026-12-24: the wall landing crosses folders, the
/// source group collapses and the target group opens
/// the slots); `Withdrawn` is the pointer standing
/// outside every landing (the sidebar, off the wall,
/// the dangling bucket) — the dragged cards stand
/// back in place with their armed wash and no
/// placeholder shows.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ModuleDragPlaceholder {
    Unset,
    Shown(Option<String>, Option<String>),
    Withdrawn,
}

/// One #30 drag's floating-face state, beside
/// ModuleCardDrag (see `module_drag_float`): the
/// pressed card's face for the translucent float, the
/// batch's home folder when every dragged card shares
/// one (None = the batch spans folders; it still
/// lands on the wall, rehoming every stray), the
/// placeholder seat
/// the wall currently shows, the pointer position
/// that seat was established at (the anti-oscillation
/// hysteresis anchor — see wall.rs's resolve), and
/// the yield animation the shifted cards ride.
pub(crate) struct ModuleDragFloat {
    pub(crate) face: DragFloatFace,
    pub(crate) home: Option<Option<String>>,
    pub(crate) placeholder: ModuleDragPlaceholder,
    pub(crate) seat_pos: Option<egui::Pos2>,
    pub(crate) shift: DragShiftAnim,
}

/// Content frames: the maintenance wall (prototype wallView) and
/// the block drill-down (prototype drillView).
pub(crate) enum ContentFrame {
    Wall(WallState),
    Unit(UnitState),
}

/// The wall frame's interaction state. The legacy folder-flow
/// wall retired in phase 6 (line R2, ruling D1); what remains
/// is the selection the deck bar and the clipboard wall landing
/// still read/write on this frame (their own retirement is
/// lines R3/R4 business), plus the pinned paste seam the
/// keyboard layer consults.
#[derive(Default)]
pub(crate) struct WallState {
    /// Single-click selection on the wall (the accent ring). The
    /// drill-down itself is the Unit frame, not this field. This
    /// field is also the range-selection anchor: every card click
    /// (plain or Ctrl/⌘) moves it to the clicked card, and a
    /// Shift+click selects the display-order range between it
    /// and the clicked card without moving it.
    pub(crate) selected: Option<String>,
    /// Ctrl/⌘-click multi-selection (组合 / 剪贴板复制·剪切的前置):
    /// unit ids, in click order. `selected` stays the anchor card.
    /// A Shift+click replaces this set with the anchor-to-target
    /// range; Ctrl+Shift+click appends the range to it. A plain
    /// click (no Ctrl/⌘, no Shift) clears the set — it is a fresh
    /// single selection — and a click on the wall's blank
    /// background clears it together with the anchor (user
    /// ruling 2026-11-26).
    pub(crate) multi: Vec<String>,
    /// Card rects of the current frame's folder flow, in
    /// display order: (unit id, home folder — None for the
    /// folder-less lead group, rect). Rebuilt by every
    /// content_wall render; the card drag's seam
    /// resolution reads them after the scroll area, the way the
    /// folder tree reads its row rects. Only real-built cards
    /// appear — a virtualized spacer row has no rect and cannot
    /// be a drop target.
    pub(crate) card_rects: Vec<(String, Option<String>, egui::Rect)>,
    // (empty_selected — the empty-folder placeholder anchor —
    // and pinned_seam — the wall's pinned paste seat — retired
    // with the legacy clipboard domain, phase 6 line R4,
    // ruling D3: both existed only to seat fragment pastes on
    // this wall.)
    /// One-shot scroll target: a unit id left by a jump
    /// (e.g. a message locating its block). The wall render consumes it the
    /// first time the block's row is built — a real card
    /// scrolls its own rect into view (flow_unit_card), a
    /// virtualized spacer row scrolls the row's rect
    /// (flow_grid_virtual) — and content_wall retires it
    /// when the id is no longer among the wall's units.
    /// Event-driven like the sidebar's scroll_intent: a
    /// paste is a gesture on this wall, so it may scroll;
    /// no scroll is ever derived from a selection change.
    pub(crate) scroll_to_unit: Option<String>,
}

impl WallState {
    /// Drop the wall's interaction state for a
    /// content-language preference rebuild (language spec
    /// 2026-12-06 §五, line L3): the card selection (anchor
    /// + multi set) clears. What stays is not interaction
    /// state: the per-frame geometry cache (rebuilt by
    /// every render) and the one-shot scroll intent.
    pub(crate) fn clear_interaction_for_language_rebuild(&mut self) {
        self.selected = None;
        self.multi.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_rebuild_clears_wall_interaction_state() {
        let mut w = WallState {
            selected: Some("u1".to_string()),
            multi: vec!["u1".to_string(), "u2".to_string()],
            scroll_to_unit: Some("u1".to_string()),
            ..Default::default()
        };
        w.clear_interaction_for_language_rebuild();
        assert!(w.selected.is_none());
        assert!(w.multi.is_empty());
        // Not interaction state: the one-shot scroll intent
        // survives.
        assert_eq!(w.scroll_to_unit.as_deref(), Some("u1"));
    }
}

