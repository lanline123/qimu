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
    pub(crate) module_increment: String,
    pub(crate) module_pending_formalize: Option<String>,
    pub(crate) module_pending_move: Option<(String, String, Vec<String>)>,
    pub(crate) module_merge_source: Option<String>,
    /// Module-level merge source on the canonical wall (line Q):
    /// the module whose versions will transfer into the target
    /// module the user picks next (POST /v1/modules/merge, line
    /// M). Separate from `module_merge_source`, which arms a
    /// VERSION merge inside one module.
    pub(crate) module_merge_module_source: Option<String>,
    pub(crate) module_drag_payload: Option<(String, String)>,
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
            module_increment: "patch".to_string(),
            module_pending_formalize: None,
            module_pending_move: None,
            module_merge_source: None,
            module_merge_module_source: None,
            module_drag_payload: None,
            stack: NavStack::new(ContentFrame::Wall(WallState::default())),
        }
    }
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
    /// folder-less tail group, rect). Rebuilt by every
    /// content_wall render; the card drag's seam / merge
    /// resolution reads them after the scroll area, the way the
    /// folder tree reads its row rects. Only real-built cards
    /// appear — a virtualized spacer row has no rect and cannot
    /// be a drop target.
    pub(crate) card_rects: Vec<(String, Option<String>, egui::Rect)>,
    /// The empty folder whose placeholder carries the wall's
    /// selection anchor (user ruling 2026-12-02): a click on a
    /// placeholder (off its buttons) selects it the way a plain
    /// card click selects a card — it replaces the card anchor
    /// and the multi set, and any card selection replaces it in
    /// turn, so the wall never holds two anchors. It is NOT a
    /// unit selection: the deck bar's unit actions and count
    /// read `selected` / `multi` and stay untouched; what the
    /// anchor buys is the paste seat (wall_paste_seat lands a
    /// pasted batch in this folder) and the placeholder's
    /// accent frame. Retired by a blank click, by any card
    /// selection, by a seam pin, and by the folder filling
    /// up or vanishing (validated against each frame's
    /// empty_rects in content_wall).
    pub(crate) empty_selected: Option<String>,
    /// The pinned insertion seam: a clean click in a card
    /// gap pins the wall's one paste landing — (home folder,
    /// seat-before unit id; a None id seats at the folder
    /// group's end). The drag's seam and this pin are one
    /// seat shape with two triggers — the same (folder,
    /// before) `card_drag_move` consumes. One-shot: a paste
    /// consumes it; Esc / a blank click / an arming drag / a
    /// page switch clears it. The pin and the selection are
    /// mutually exclusive (user ruling 2026-12-02,
    /// superseding paste plan §2.2's coexistence): pinning
    /// clears the card selection and the placeholder anchor,
    /// and a card click or a placeholder click retires the
    /// pin — the wall holds one activation at a time.
    pub(crate) pinned_seam: Option<(Option<String>, Option<String>)>,
    /// One-shot scroll target left by a button-route wall
    /// paste: the first fresh block's unit id (see
    /// focus_pasted_units). The wall render consumes it the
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
    /// + multi set + the placeholder anchor) clears and the
    /// pinned seam is cancelled. What stays is not
    /// interaction state: the per-frame geometry cache
    /// (rebuilt by every render) and the one-shot scroll
    /// intent.
    pub(crate) fn clear_interaction_for_language_rebuild(&mut self) {
        self.selected = None;
        self.multi.clear();
        self.empty_selected = None;
        self.pinned_seam = None;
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
            empty_selected: Some("f1".to_string()),
            pinned_seam: Some((Some("f1".to_string()), Some("u1".to_string()))),
            scroll_to_unit: Some("u1".to_string()),
            ..Default::default()
        };
        w.clear_interaction_for_language_rebuild();
        assert!(w.selected.is_none());
        assert!(w.multi.is_empty());
        assert!(w.empty_selected.is_none());
        assert!(w.pinned_seam.is_none());
        // Not interaction state: the one-shot scroll intent
        // survives.
        assert_eq!(w.scroll_to_unit.as_deref(), Some("u1"));
    }
}

