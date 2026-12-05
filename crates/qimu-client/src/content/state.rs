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
    /// Canonical module/version workspace (PR11 foundation rollout).
    /// Since the phase-4 switch (line Q) this is the #30 wall's
    /// default face: the wall opens on the canonical module list,
    /// and the legacy content-wall frame remains reachable behind
    /// the workspace's back action until phase 6 removes it. Pick
    /// and version-swap sessions still render the legacy wall (the
    /// guard in content_wall) — their switch is line E's.
    pub(crate) module_workspace: bool,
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
    /// Deferred host-frame restore of the bind session
    /// (user ruling 2026-12-03): the wall entry pops the
    /// unit frame the #105 light was floating over, and the
    /// settle records its unit here instead of reopening it
    /// on the spot — settles fire mid-render, while the top
    /// frame is out of the stack behind a placeholder, and
    /// reopening then would strand the placeholder as the
    /// wall root. ct_main_body's tail consumes it after the
    /// rendered frame is back in place.
    pub(crate) bind_host_restore: Option<String>,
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
            module_workspace: true,
            module_selected_id: None,
            module_new_name: String::new(),
            module_increment: "patch".to_string(),
            module_pending_formalize: None,
            module_pending_move: None,
            module_merge_source: None,
            module_merge_module_source: None,
            module_drag_payload: None,
            bind_host_restore: None,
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

/// Which field of a folder-flow block header is being edited in
/// place (content page folder flow, user ruling 2026-11-24).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowField {
    Name,
    Note,
}

/// One in-place edit on a folder-flow block header: double-click
/// the folder name or its note to open it; Enter or focus loss
/// commits, Esc cancels.
#[derive(Clone)]
pub(crate) struct FlowEdit {
    pub(crate) folder_id: String,
    pub(crate) field: FlowField,
    pub(crate) text: String,
}

#[derive(Default)]
pub(crate) struct WallState {
    pub(crate) search_text: String,
    pub(crate) search_hits: Option<Value>,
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
    /// Folder-flow header edit currently open on a folder block
    /// (name or note), if any.
    pub(crate) flow_edit: Option<FlowEdit>,
    /// Focus request for the flow header editor's first frame.
    pub(crate) flow_edit_focus: bool,
    /// Card rename currently open on a wall card (the #30
    /// context menu's 重命名): the unit id and the editor's
    /// text buffer. The editor is an anchored overlay over
    /// the card's title strip (see flow_unit_card).
    pub(crate) card_rename: Option<(String, String)>,
    /// Focus request for the card rename editor's first frame.
    pub(crate) card_rename_focus: bool,
    /// The card rename editor's last drawn rect: a card press
    /// that starts inside it belongs to the editor (text
    /// selection), never to the card's long-press drag.
    pub(crate) card_rename_rect: Option<egui::Rect>,
    /// Measured layout heights for the folder-flow
    /// virtualization (see FlowMetrics).
    pub(crate) flow_metrics: FlowMetrics,
    /// The pixels-per-point `flow_metrics` was measured at; a
    /// zoom change rescales every font metric and invalidates
    /// the measurements.
    pub(crate) flow_metrics_ppp: f32,
    /// Card rects of the current frame's folder flow, in
    /// display order: (unit id, home folder — None for the
    /// folder-less tail group, rect). Rebuilt by every
    /// content_wall render; the card drag's seam / merge
    /// resolution reads them after the scroll area, the way the
    /// folder tree reads its row rects. Only real-built cards
    /// appear — a virtualized spacer row has no rect and cannot
    /// be a drop target.
    pub(crate) card_rects: Vec<(String, Option<String>, egui::Rect)>,
    /// Folder-block regions of the current frame's flow: (home
    /// folder, region from the block's header top to its grid's
    /// end). A drop inside a block but not on a card appends to
    /// that block's folder.
    pub(crate) block_rects: Vec<(Option<String>, egui::Rect)>,
    /// Empty-folder placeholder rects of the current frame: an
    /// append drop onto an empty folder paints its feedback
    /// frame on the placeholder itself.
    pub(crate) empty_rects: Vec<(Option<String>, egui::Rect)>,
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
    /// Import-button rects of the current frame's placeholders:
    /// a press on a placeholder's own button belongs to the
    /// button, never to the placeholder-selection press below.
    pub(crate) empty_btn_rects: Vec<egui::Rect>,
    /// A primary press that landed on an empty folder's
    /// placeholder (off its buttons), remembered until the
    /// release (the blank_press pattern): a release within
    /// BLANK_CLICK_TRAVEL, still on the same placeholder,
    /// selects it; any other release consumes it silently.
    pub(crate) empty_press: Option<(egui::Pos2, String)>,
    /// Folder header-row rects of the current frame (name row +
    /// rule, full flow width), real-built headers only — a
    /// virtualized header spacer sits outside the visible band
    /// and can never be pointed at. The blank-click hit test
    /// reads them: a header row is content, never background.
    pub(crate) header_rects: Vec<egui::Rect>,
    /// A primary press that landed on the wall's blank
    /// background (inside the viewport but on no card, header
    /// row or placeholder), remembered until the release: a
    /// release near the press point, still on background, is a
    /// blank click and clears the selection (user ruling
    /// 2026-11-26). Any other release consumes it silently.
    pub(crate) blank_press: Option<egui::Pos2>,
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
    /// A primary press that landed in a seam band, remembered
    /// until the release (the blank_press pattern): a release
    /// within BLANK_CLICK_TRAVEL, still in the same band, pins
    /// the seam; any other release consumes it silently.
    pub(crate) seam_press:
        Option<(egui::Pos2, Option<String>, Option<String>)>,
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
    /// + multi set + the placeholder anchor) clears, the
    /// pinned seam and every press candidate (blank / seam
    /// / placeholder) are cancelled — an uncommitted drag
    /// never arms out of a stale press — and the in-place
    /// editors (folder-flow header edit, card rename) close
    /// with their drafts discarded. What stays is not
    /// interaction state: the search text, the per-frame
    /// geometry caches (rebuilt by every render), the
    /// layout metrics, and the one-shot scroll intent.
    pub(crate) fn clear_interaction_for_language_rebuild(&mut self) {
        self.selected = None;
        self.multi.clear();
        self.empty_selected = None;
        self.pinned_seam = None;
        self.seam_press = None;
        self.empty_press = None;
        self.blank_press = None;
        self.flow_edit = None;
        self.flow_edit_focus = false;
        self.card_rename = None;
        self.card_rename_focus = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_rebuild_clears_wall_interaction_state() {
        let mut w = WallState {
            search_text: "电池".to_string(),
            selected: Some("u1".to_string()),
            multi: vec!["u1".to_string(), "u2".to_string()],
            empty_selected: Some("f1".to_string()),
            pinned_seam: Some((Some("f1".to_string()), Some("u1".to_string()))),
            seam_press: Some((egui::Pos2::new(1.0, 2.0), None, None)),
            empty_press: Some((egui::Pos2::new(3.0, 4.0), "f1".to_string())),
            blank_press: Some(egui::Pos2::new(5.0, 6.0)),
            flow_edit: Some(FlowEdit {
                folder_id: "f1".to_string(),
                field: FlowField::Name,
                text: "未保存".to_string(),
            }),
            card_rename: Some(("u1".to_string(), "未保存".to_string())),
            ..Default::default()
        };
        w.clear_interaction_for_language_rebuild();
        assert!(w.selected.is_none());
        assert!(w.multi.is_empty());
        assert!(w.empty_selected.is_none());
        assert!(w.pinned_seam.is_none());
        assert!(w.seam_press.is_none());
        assert!(w.empty_press.is_none());
        assert!(w.blank_press.is_none());
        assert!(w.flow_edit.is_none());
        assert!(w.card_rename.is_none());
        // Not interaction state: the search text survives.
        assert_eq!(w.search_text, "电池");
    }
}

