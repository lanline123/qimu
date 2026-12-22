//! The shared drag system: the long-press gate, the press
//! state types, the drag-ghost / insertion-seam painters, and
//! the deck page-order helpers the drag drop semantics ride on.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// The pages the deck detail displays: the working reorder
/// when one is in progress, else the item's pinned pages.
pub(super) fn deck_display_pages(st: &DeckState) -> Vec<ShowroomPage> {
    st.reorder.clone().unwrap_or_else(|| st.pages.clone())
}

/// Whether the working order actually differs from the pinned
/// order (same pages, different sequence).
pub(super) fn deck_reorder_changed(st: &DeckState) -> bool {
    match &st.reorder {
        Some(order) => {
            order.len() != st.pages.len()
                || order
                    .iter()
                    .zip(st.pages.iter())
                    .any(|(a, b)| a.version_id != b.version_id || a.slot != b.slot)
        }
        None => false,
    }
}

/// Move one page of the working order: `target_insert` is the
/// insertion index in the pre-move sequence (the drag's drop
/// seam; the move buttons pass the adjacent seam). Starts the
/// working order from the pinned pages on the first move;
/// landing back on the pinned sequence retires the working
/// order entirely, so an unchanged arrangement never offers a
/// save. A fresh move also retires the previous save's note.
pub(super) fn deck_move_page(st: &mut DeckState, from: usize, target_insert: usize) {
    let mut order = deck_display_pages(st);
    if from >= order.len() {
        return;
    }
    let page = order.remove(from);
    let mut at = target_insert;
    if at > from {
        at -= 1;
    }
    at = at.min(order.len());
    order.insert(at, page);
    st.selected_page = Some(at);
    st.saved_copy = None;
    let same = order.len() == st.pages.len()
        && order
            .iter()
            .zip(st.pages.iter())
            .all(|(a, b)| a.version_id == b.version_id && a.slot == b.slot);
    st.reorder = if same { None } else { Some(order) };
}

/// Remove one page from the deck's working order (the
/// page-level delete on the deck detail): starts the
/// working order from the pinned pages on the first
/// removal, exactly as deck_move_page starts it on the
/// first move — the pinned order and the item itself
/// are never written; saving materializes the working
/// sequence as a new local deck （另存为我的演示）, and
/// 恢复排序 brings the page back until then.
pub(super) fn deck_remove_page(st: &mut DeckState, at: usize) -> bool {
    let mut order = deck_display_pages(st);
    if at >= order.len() {
        return false;
    }
    order.remove(at);
    st.selected_page = if order.is_empty() {
        None
    } else {
        Some(at.min(order.len() - 1))
    };
    st.saved_copy = None;
    st.reorder = Some(order);
    true
}

/// The insertion seam a drag pointer indicates on the
/// thumbnails wall: the first card whose center the pointer
/// has not passed in reading order (row by row, left to
/// right); a pointer above a row aims at that row's first
/// card, and past the last card the seam is the end.
pub(super) fn deck_drag_target(rects: &[(usize, egui::Rect)], pos: egui::Pos2) -> usize {
    for (idx, r) in rects {
        if pos.y < r.top() {
            return *idx;
        }
        if pos.y <= r.bottom() && pos.x < r.center().x {
            return *idx;
        }
    }
    rects.len()
}

/// Drag-and-drop payload for the sidebar folder tree: the id of
/// the folder being dragged (see `App::folder_tree`).
#[derive(Clone)]
pub(super) struct FolderDrag(pub(super) String);


/// One in-progress press on an index overview card, tracked
/// by `App::index_overview` — the CardPress pattern on the
/// shared LongPressGate: the press must rest for
/// LONG_PRESS_SECS within FOLDER_PRESS_MOVE_TOLERANCE before
/// the drag arms, so plain clicks and scroll starts never
/// become drags. `ids` is the dragged set in display order —
/// the overview's effective selection
/// (OverviewState::targets) when the pressed card belongs to
/// it, the pressed card alone otherwise — restricted to the
/// pressed card's home folder group (`folder`, None for the
/// folder-less root group): seats exist only inside a folder
/// partition, so a cross-folder selection travels as its
/// same-folder members only. `grab` / `size` shape the
/// ghost, as on CardPress.
#[derive(Clone)]
pub(super) struct IndexPress {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    pub(super) folder: Option<String>,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// One in-progress press on a card of the merged 全部
/// showroom wall (#10), tracked by App::showroom_wall's
/// housekeeping — the content wall's CardPress applied to
/// decks (user ruling 2026-12-02: #30's drag is complete,
/// call it directly and wire it to #10 as well). The dragged
/// set lives in the merged wall's own selection space
/// (`sr_entry_sel_id`: a plaza / library entry's `id`, a
/// share's `item_id`), so one press can carry cards of mixed
/// sources — the reason this is its own type and not
/// DeckPress / InboxPress, whose ids each name a single
/// filing channel. The drop is an in-wall reorder: the wall's
/// seat list (App::all_wall_seats) is rewritten, the landing
/// card_drag_move performs for blocks. No DragAndDrop payload rides along — nothing
/// outside the wall consumes this drag (the 全部 sidebar is
/// a zone filter, not a folder tree), so the press state
/// alone carries it, exactly the content wall's own
/// discipline (its payload exists for the folder tree).
#[derive(Clone)]
pub(super) struct DeckOrderPress {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    /// The reorder list the drop lands on (reorder.rs's
    /// list_id): showroom:org / showroom:all on the merged
    /// walls, the personal-seat lists (favorites /
    /// showroom:library / showroom:inbox /
    /// showroom:groups:{gid}) on the home zones.
    pub(super) list: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// Drag-and-drop payload for a showroom wall card dragged out
/// to the sidebar folder tree (user ruling 2026-12-02:
/// move-to-folder is one site-wide feature — #30's blocks,
/// #31's pages, and the showroom's decks alike): the deck ids
/// being carried, in display order, and the filing channel
/// they belong to. `library == false` decks are plaza items,
/// filed through the plaza assignment
/// (App::set_plaza_item_folder — the right-click move menu's
/// own backend) into "showroom"-scope folders;
/// `library == true` decks are this library's own local decks
/// （本地演示）, filed through the library assignment map into
/// "library"-scope folders. A separate payload type from
/// CardDrag / PageFolderDrag, so a deck drag can never be
/// read as a block or page drag; each folder tree consumes
/// only its own channel's drags.
#[derive(Clone)]
pub(super) struct DeckFolderDrag {
    pub(super) ids: Vec<String>,
    pub(super) library: bool,
}

/// One in-progress press on a showroom wall card (plaza item
/// or local deck), tracked by App::showroom_wall's
/// housekeeping — the CardPress pattern applied to decks: the
/// press must rest for LONG_PRESS_SECS within
/// FOLDER_PRESS_MOVE_TOLERANCE before the drag arms, so plain
/// clicks and scroll starts never become drags. `ids` is the
/// dragged set in display order — the showroom's effective
/// selection (ShowroomState::targets) when the pressed card
/// belongs to it, the pressed card alone otherwise. `grab` /
/// `size` shape the ghost, as on CardPress (the showroom
/// card's cover rect is the grip the card fns have at hand).
#[derive(Clone)]
pub(super) struct DeckPress {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    pub(super) library: bool,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// One in-progress press on a #20.1.1 entry card: the
/// pressed card's position plus the whole dragged batch
/// (tail line A: the entry face's multi-selection travels
/// as one block when the pressed card belongs to it, the
/// pressed card alone otherwise -- dragged_set's rule in
/// position coordinates, the entry list's identity).
#[derive(Clone)]
pub(super) struct EntryPress {
    pub(super) pos: usize,
    pub(super) positions: Vec<usize>,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// One in-progress press on a page card of a deck-style page
/// wall — #211's DeckState wall and #101's UnitState wall share
/// the shape: the display slot the press started on, and its
/// long-press gate. Until the gate arms the press is only a
/// candidate: a click or a scroll start kills it without ever
/// becoming a drag. (Both walls were movement-armed until the
/// 2026-11-30 convergence ruling put them under the shared
/// gate; only the trigger changed, never the drop semantics.)
/// `title` / `grab` / `size` ride along in the CardPress
/// discipline (the press records the card's real grip and
/// size at press time), so a wall's drag ghost can wear the
/// shared paint_drag_ghost form — #101's page wall consumes
/// them; the other walls record them by the same discipline
/// for the day their ghosts converge too.
#[derive(Clone)]
pub(super) struct PagePress {
    pub(super) slot: usize,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// One in-progress press on a #101 history (version) card: the
/// card's key ("working" or a version id) and its long-press
/// gate. Same convergence ruling as PagePress — the version
/// card's drag arms on the shared rest, not on movement.
#[derive(Clone)]
pub(super) struct VhPress {
    pub(super) key: String,
    /// The rendition line the pressed card belongs to
    /// (version-wall full display, user ruling 2026-12-03):
    /// with every language line on screen, a bare card key
    /// no longer names a card — "working" exists once per
    /// line — so the press carries its line, and only that
    /// line's drag resolve may arm or click it.
    pub(super) rid: String,
    pub(super) gate: LongPressGate,
}

/// Drag-and-drop payload for an inbox （分享） wall card dragged
/// out to the sidebar folder tree (user ruling 2026-12-02:
/// move-to-folder is one site-wide feature; the inbox wall is
/// its last surface): the shared items' ids being carried, in
/// display order — the wall's own identity space (item_id, the
/// id `selected_card` / `multi` live in). A separate payload
/// type from CardDrag / PageFolderDrag / DeckFolderDrag, so an
/// inbox drag can never be read as a block, page or deck drag:
/// the inbox scope's tree is the third scope tree, and it
/// consumes only this payload, exactly as each deck tree
/// consumes only its own channel's drags. The filing itself is
/// a client-side mapping (App::inbox_folder_of — the library
/// decks' assignment map, one scope over): a share record has
/// no folder home in any model, so the drop writes the mapping
/// and the wall filters by it.
#[derive(Clone)]
pub(super) struct InboxFolderDrag {
    pub(super) ids: Vec<String>,
}

/// One in-progress press on an inbox wall card, tracked by
/// App::showroom_wall's housekeeping — the CardPress /
/// DeckPress pattern applied to shares: the press must rest
/// for LONG_PRESS_SECS within FOLDER_PRESS_MOVE_TOLERANCE
/// before the drag arms, so plain clicks and scroll starts
/// never become drags. `ids` is the dragged set in display
/// order — the showroom's effective selection
/// (ShowroomState::targets) when the pressed card belongs to
/// it, the pressed card alone otherwise. `grab` / `size`
/// shape the ghost, as on CardPress.
#[derive(Clone)]
pub(super) struct InboxPress {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

/// A wall press that drags its cards out to a sidebar
/// folder tree: the deck and inbox presses' shared shape
/// (convergence batch 4, 2026-12-12 — their per-frame
/// housekeeping was one body written twice, a payload
/// type apart). Each press keeps its own payload type, so
/// a tree still consumes only its own channel's drags.
pub(super) trait FolderDragPress {
    type Payload: Clone + Send + Sync + 'static;
    fn gate_mut(&mut self) -> &mut LongPressGate;
    fn armed(&self) -> bool;
    fn payload(&self) -> Self::Payload;
    /// (title, count, grab, size) for the drag ghost.
    fn ghost(&self) -> (&str, usize, egui::Vec2, egui::Vec2);
}

impl FolderDragPress for DeckPress {
    type Payload = DeckFolderDrag;
    fn gate_mut(&mut self) -> &mut LongPressGate {
        &mut self.gate
    }
    fn armed(&self) -> bool {
        self.gate.armed
    }
    fn payload(&self) -> DeckFolderDrag {
        DeckFolderDrag {
            ids: self.ids.clone(),
            library: self.library,
        }
    }
    fn ghost(&self) -> (&str, usize, egui::Vec2, egui::Vec2) {
        (&self.title, self.ids.len(), self.grab, self.size)
    }
}

impl FolderDragPress for InboxPress {
    type Payload = InboxFolderDrag;
    fn gate_mut(&mut self) -> &mut LongPressGate {
        &mut self.gate
    }
    fn armed(&self) -> bool {
        self.gate.armed
    }
    fn payload(&self) -> InboxFolderDrag {
        InboxFolderDrag {
            ids: self.ids.clone(),
        }
    }
    fn ghost(&self) -> (&str, usize, egui::Vec2, egui::Vec2) {
        (&self.title, self.ids.len(), self.grab, self.size)
    }
}

/// Drag-and-drop payload for a #20 overview index card
/// dragged out to the sidebar folder tree (user ruling
/// 2026-12-02: move-to-folder is one site-wide gesture; the
/// overview wall was its last unwired surface): the index
/// ids being carried, in display order. A separate payload
/// type from CardDrag / PageFolderDrag / DeckFolderDrag /
/// InboxFolderDrag, so an index drag can never be read as a
/// block, page, deck or share drag; the index scope's tree
/// consumes only this payload, exactly as each other tree
/// consumes only its own channel's drags. The filing itself
/// rides the existing move_index_to_folder route — the very
/// backend #20.1's move dialog applies.
#[derive(Clone)]
pub(super) struct IndexFolderDrag {
    pub(super) ids: Vec<String>,
}

/// Drag-and-drop payload for a #30 canonical module card
/// dragged out to the sidebar content folder tree (line WK,
/// restoring the landing the canonical shell swap dropped —
/// user ruling 2026-12-02: move-to-folder is one site-wide
/// gesture, kept in the standard drag set by the
/// 2026-12-07 drag model): the module ids being carried, in
/// display order. A separate payload type from CardDrag's
/// successors (DeckFolderDrag / InboxFolderDrag /
/// IndexFolderDrag), so a module drag can never be read as
/// a block, page, deck, share or index drag; the content
/// tree consumes only this payload, exactly as each other
/// tree consumes only its own channel's drags. The filing
/// itself rides the standing POST /v1/modules/:id/folder
/// route — the card menu's own backend.
#[derive(Clone)]
pub(super) struct ModuleFolderDrag {
    pub(super) ids: Vec<String>,
}


/// THE long-press duration of the whole client (user ruling
/// 2026-11-30: one site-wide value — it began as the folder
/// tree's 0.4s, which felt too long on #7c, so every gate now
/// shares 0.25s): folder rows, content-wall cards, #7c entries,
/// insert-order cards, the #211 deck page wall and #101's page
/// and version-card drags all arm their drags through
/// LongPressGate, whose only duration read is this constant.
/// The 2026-11-24 ruling stands: a plain press must never
/// start a drag — the rest is what separates a click (or a
/// scroll start) from a drag. (The deck/#101 drags were
/// movement-armed by prototype design until the 2026-11-30
/// convergence ruling brought them under the same gate; the
/// trigger rhythm is a declared difference from the
/// prototype — every drop semantic is unchanged.)
pub(super) const LONG_PRESS_SECS: f64 = 0.25;

/// How far the pointer may wander from the press point while the
/// long-press is still pending. Beyond this the gesture is a
/// scroll (or a click-drag elsewhere) and the pending press is
/// cancelled, so the sidebar keeps scrolling exactly as before.
pub(super) const FOLDER_PRESS_MOVE_TOLERANCE: f32 = 10.0;

#[derive(Clone, Copy)]
pub(super) struct LongPressGate {
    pub(super) since: f64,
    pub(super) origin: egui::Pos2,
    pub(super) armed: bool,
}

pub(super) enum LongPressStep {
    Keep,
    Cancel,
    Arm,
}

impl LongPressGate {
    pub(super) fn start(now: f64, origin: egui::Pos2) -> Self {
        Self {
            since: now,
            origin,
            armed: false,
        }
    }

    pub(super) fn update(&mut self, ctx: &egui::Context) -> LongPressStep {
        if self.armed {
            return LongPressStep::Keep;
        }
        let (down, pos, now) = ctx.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
                i.time,
            )
        });
        if !down {
            return LongPressStep::Cancel;
        }
        if pos.is_some_and(|p| p.distance(self.origin) > FOLDER_PRESS_MOVE_TOLERANCE) {
            return LongPressStep::Cancel;
        }
        if now - self.since >= LONG_PRESS_SECS {
            self.armed = true;
            LongPressStep::Arm
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            LongPressStep::Keep
        }
    }
}

/// One in-progress press on a folder row, tracked by
/// `App::folder_tree`. Created on the primary-press frame;
/// `gate.armed` flips when the long-press threshold is reached —
/// only then is the DragAndDrop payload set and the floating row
/// painted. Cleared on release, on an early move (scroll), or
/// when the drag is aborted (Escape clears the payload).
pub(super) struct FolderPress {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) depth: usize,
    pub(super) gate: LongPressGate,
}

/// The old drag ghost: a bare accent frame + title (user
/// ruling 2026-12-21 11:55: 「只有一个卡片框，不优雅」).
/// RETAINED for faces not yet rewired — they keep painting
/// exactly this until their line lands. New / rewired
/// faces paint the card itself, faded and floating, via
/// `App::paint_drag_float` below, with the placeholder
/// slot (paint_drag_placeholder) + shift animation
/// (DragShiftAnim) in the wall. Do not add new callers.
pub(super) fn paint_drag_ghost(ui: &egui::Ui, ghost: egui::Rect, title: &str, count: usize) {
    paint_drag_ghost_on(&ui.painter(), ghost, title, count);
}

/// paint_drag_ghost on a caller-chosen painter: the same
/// ghost inks, for a wall whose ghost must paint on a layer
/// above the body's own painter (the #31 page wall, whose
/// ghost rides the Foreground layer so it survives the trip
/// over the fixed sidebar — the 31ghost layer fix).
pub(super) fn paint_drag_ghost_on(
    painter: &egui::Painter,
    ghost: egui::Rect,
    title: &str,
    count: usize,
) {
    painter.rect_stroke(
        ghost,
        6.0,
        egui::Stroke::new(1.0, palette_color(ACCENT)),
        egui::StrokeKind::Inside,
    );
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let galley = painter.layout_no_wrap(title.to_string(), font.clone(), palette_color(ACCENT));
    painter.galley(ghost.min + egui::vec2(12.0, 10.0), galley, palette_color(ACCENT));
    if count > 1 {
        let galley = painter.layout_no_wrap(
            format!("共 {count} 张"),
            font,
            palette_color(ACCENT),
        );
        painter.galley(
            ghost.min + egui::vec2(12.0, 30.0),
            galley,
            palette_color(ACCENT),
        );
    }
}

/// The insertion seat a card drag's pointer indicates, in
/// the shape every wall's drop consumes: (home folder,
/// seat-before card id) — a before of Some(id) inserts in
/// front of that card, None appends to the folder's group.
/// This is the one shared seat computation of the drag
/// machine (extracted verbatim from the content wall's
/// card_drag_resolve, user ruling 2026-12-02: the #20
/// overview calls the same implementation, never a parallel
/// one): the hovered card's left half seats in front of it,
/// its right half in front of its successor in the same
/// folder group; a pointer inside a folder block but off
/// any card appends to that block's folder; above the first
/// block / below the last, the nearest block's edge seats.
/// `home` restricts the landing to one folder group for
/// walls whose drags cannot rehome (the index overview's
/// reseat): a target outside the home group resolves to
/// None, so no seam is painted for a drop that would not
/// land. The content wall passes None — its drops may
/// rehome, so every group is a landing.
pub(super) fn drag_seam_target(
    card_rects: &[(String, Option<String>, egui::Rect)],
    block_rects: &[(Option<String>, egui::Rect)],
    pos: egui::Pos2,
    home: Option<&Option<String>>,
) -> Option<(Option<String>, Option<String>)> {
    let in_home = |f: &Option<String>| home.map_or(true, |h| h == f);
    if let Some((hid, hfolder, hrect)) = card_rects
        .iter()
        .find(|(_, _, r)| r.contains(pos))
        .map(|(id, f, r)| (id.clone(), f.clone(), *r))
    {
        if !in_home(&hfolder) {
            return None;
        }
        if pos.x < hrect.center().x {
            return Some((hfolder, Some(hid)));
        }
        // After the hovered card: seat in front of its
        // successor in the same folder group, or at the
        // group's end.
        let next = card_rects
            .iter()
            .skip_while(|(id, _, _)| id != &hid)
            .nth(1)
            .filter(|(_, f, _)| *f == hfolder)
            .map(|(id, _, _)| id.clone());
        return Some((hfolder, next));
    }
    if let Some((bfolder, _)) = block_rects
        .iter()
        .find(|(_, r)| r.contains(pos))
        .map(|(f, r)| (f.clone(), *r))
    {
        // Inside a folder's block but not on a card: append
        // to that block's folder.
        if !in_home(&bfolder) {
            return None;
        }
        return Some((bfolder, None));
    }
    if !block_rects.is_empty() {
        // Above the first block / below the last one: seat
        // at the nearest block's edge.
        let first = block_rects[0].clone();
        let last = block_rects[block_rects.len() - 1].clone();
        if pos.y < first.1.top() {
            if !in_home(&first.0) {
                return None;
            }
            let before = card_rects
                .iter()
                .find(|(_, f, _)| *f == first.0)
                .map(|(id, _, _)| id.clone());
            return Some((first.0, before));
        }
        if !in_home(&last.0) {
            return None;
        }
        return Some((last.0, None));
    }
    None
}

/// Paint the insertion seam for a drag seat, in the folder
/// drag's language: a 2pt accent line in the gap at the seat
/// (the painting half of the shared drag machine, extracted
/// verbatim from card_drag_resolve — see drag_seam_target).
/// A seat in front of a card draws at that card's left edge;
/// an append seat draws after the folder's last card on its
/// row, as a horizontal line under a full row, or as the
/// empty placeholder's own frame when the folder holds no
/// cards.
pub(super) fn paint_drag_seam(
    painter: &egui::Painter,
    card_rects: &[(String, Option<String>, egui::Rect)],
    empty_rects: &[(Option<String>, egui::Rect)],
    clip: egui::Rect,
    folder: &Option<String>,
    before: &Option<String>,
    located: bool,
) {
    match before {
        Some(bid) => {
            if let Some((_, _, r)) = card_rects.iter().find(|(id, _, _)| id == bid) {
                paint_seam_line_before(painter, *r, clip, located);
            }
        }
        None => {
            // Append: after the folder's last card on its
            // row, under the last row when the row is full,
            // or the empty placeholder's frame when the
            // folder holds no cards.
            let last_in = card_rects
                .iter()
                .filter(|(_, f, _)| f == folder)
                .last()
                .map(|(id, f, r)| (id.clone(), f.clone(), *r));
            if let Some((_, _, r)) = last_in {
                paint_seam_line_after(painter, r, clip, located);
            } else if let Some((_, r)) = empty_rects.iter().find(|(f, _)| f == folder) {
                painter.rect_stroke(
                    *r,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(ACCENT)),
                    egui::StrokeKind::Inside,
                );
                if located {
                    paint_seam_endpoints(
                        painter,
                        egui::pos2(r.left(), r.top()),
                        egui::pos2(r.right(), r.top()),
                    );
                }
            }
        }
    }
}

/// The drag ghost's rect for a pointer position: the
/// pressed card's size and grip, clamped into the wall's
/// clip (extracted verbatim from card_drag_resolve; the
/// ghost's painting itself is paint_drag_ghost).
pub(super) fn drag_ghost_rect(
    pos: egui::Pos2,
    grab: egui::Vec2,
    size: egui::Vec2,
    clip: egui::Rect,
) -> egui::Rect {
    let mut top_left = pos - grab;
    top_left.x = top_left
        .x
        .clamp(clip.left(), (clip.right() - size.x).max(clip.left()));
    top_left.y = top_left
        .y
        .clamp(clip.top(), (clip.bottom() - size.y).max(clip.top()));
    egui::Rect::from_min_size(top_left, size)
}

pub(super) fn paint_insert_affordance(ui: &egui::Ui, rect: egui::Rect, active: bool) {
    let color = if active {
        palette_color(ACCENT)
    } else {
        palette_color(TEXT_WEAK)
    };
    let line_color = if active {
        palette_color(ACCENT)
    } else {
        palette_color(CARD_BORDER)
    };
    let cy = rect.center().y;
    let cx = rect.center().x;
    let radius = 11.0;
    let stroke = egui::Stroke::new(1.0, line_color);
    ui.painter().line_segment(
        [
            egui::pos2(rect.left() + 2.0, cy),
            egui::pos2(cx - radius - 4.0, cy),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            egui::pos2(cx + radius + 4.0, cy),
            egui::pos2(rect.right() - 2.0, cy),
        ],
        stroke,
    );
    let button = egui::Rect::from_center_size(egui::pos2(cx, cy), egui::vec2(22.0, 22.0));
    ui.painter().rect_filled(button, radius, palette_color(PANEL_BG));
    ui.painter().rect_stroke(
        button,
        radius,
        egui::Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            egui::pos2(cx - 3.5, cy),
            egui::pos2(cx + 3.5, cy),
        ],
        egui::Stroke::new(1.4, color),
    );
    ui.painter().line_segment(
        [
            egui::pos2(cx, cy - 3.5),
            egui::pos2(cx, cy + 3.5),
        ],
        egui::Stroke::new(1.4, color),
    );
}

/// The drag seam's "in front of this card" line: a 2pt
/// accent segment in the gap at the card's left edge,
/// clipped to the wall — the content wall's seam language,
/// extracted from card_drag_resolve so every wall that
/// seats cards by drag paints the one seam (the #30 wall
/// and the #10 merged showroom wall today).
pub(super) fn paint_seam_line_before(
    painter: &egui::Painter,
    rect: egui::Rect,
    clip: egui::Rect,
    located: bool,
) {
    let accent = seam_stroke();
    let [top, bottom] = seam_line_before_segment(rect, clip);
    painter.line_segment([top, bottom], accent);
    if located {
        paint_seam_endpoints(painter, top, bottom);
    }
}

/// The geometry of paint_seam_line_before, split out so
/// the resolution tests can assert it without a painter
/// (user item 5, 2026-12-23): the line stands 6pt left of
/// the card — the centre of the 12pt grid gap — except
/// at the wall's left edge, where the clip inset below
/// takes over.
pub(super) fn seam_line_before_segment(
    rect: egui::Rect,
    clip: egui::Rect,
) -> [egui::Pos2; 2] {
    // Inset from the clip edge (user ruling 2026-12-15):
    // the first card's seam line never hugs the wall's
    // left edge, where it was hard to aim at.
    let x = (rect.left() - 6.0).max(clip.left() + 4.0);
    [
        egui::pos2(x, rect.top() + 2.0),
        egui::pos2(x, rect.bottom() - 2.0),
    ]
}

/// The located seam's endpoint dots: the mark that tells
/// a located (clicked, paste-landing) seam from the
/// hover preview and the drag seam, which paint the bare
/// line. Without it a click that located the seam under
/// the resting pointer changed nothing on screen (user
/// report 2026-12-13), and the seat read as dead.
fn paint_seam_endpoints(painter: &egui::Painter, a: egui::Pos2, b: egui::Pos2) {
    let color = palette_color(ACCENT);
    painter.circle_filled(a, 3.0, color);
    painter.circle_filled(b, 3.0, color);
}

/// The drag seam's "after this card" line, for a seat at
/// the end of a card group: beside the card when its row
/// still has room, under the row when it is full —
/// extracted from card_drag_resolve beside
/// paint_seam_line_before, in the same seam language.
pub(super) fn paint_seam_line_after(
    painter: &egui::Painter,
    rect: egui::Rect,
    clip: egui::Rect,
    located: bool,
) {
    let accent = seam_stroke();
    let [a, b] = seam_line_after_segment(rect, clip);
    painter.line_segment([a, b], accent);
    if located {
        paint_seam_endpoints(painter, a, b);
    }
}

/// The geometry of paint_seam_line_after, split out for
/// the resolution tests beside seam_line_before_segment:
/// beside the card at the gap centre (6pt right of it)
/// while the row still has room, under the row when the
/// card ends the row.
pub(super) fn seam_line_after_segment(
    rect: egui::Rect,
    clip: egui::Rect,
) -> [egui::Pos2; 2] {
    if rect.right() + 12.0 < clip.right() {
        let x = rect.right() + 6.0;
        [
            egui::pos2(x, rect.top() + 2.0),
            egui::pos2(x, rect.bottom() - 2.0),
        ]
    } else {
        let y = rect.bottom() + 6.0;
        [
            egui::pos2(clip.left() + 4.0, y),
            egui::pos2(clip.right() - 4.0, y),
        ]
    }
}

/// The shared insertion-seam seat for card-grid walls
/// (user rulings 2026-12-11 / 2026-12-12): clicking the
/// gap between two cards shows and locates the seam
/// there — the seam becomes the activation target, its
/// line stays lit, and a later paste lands at that
/// position. One behaviour site-wide: the #20.1.1 entry
/// wall carries it as seam strips between its list
/// cards; the grid walls (#30 module wall, #31 page
/// wall, demo deck page wall) carry it as this gap
/// click over their collected card rects, resolving the
/// seat with the same target functions their drags use
/// and painting the same seam line. This helper is the
/// click half every grid wall shares: a primary click
/// (press and release within click travel) inside the
/// wall's clip. The card/seam boundary is the pair, not
/// either point alone (user report 2026-12-13: aiming
/// at the hover line in the 12px gap, the press easily
/// clips a card edge by a pixel or two, and requiring
/// both points off-card silently refused the click —
/// the card saw no click either, its release being in
/// the gap): press and release both on a card is the
/// card's click (select / drill, untouched); either
/// point in the gap makes it the seam's, so a press
/// clipping the edge still locates on a gap release,
/// and a gap press still locates on an edge release.
/// Returns the release position for the wall's own seam
/// resolution.
pub(super) fn gap_click_pos(
    ui: &egui::Ui,
    content: &[egui::Rect],
) -> Option<egui::Pos2> {
    let (origin, release) = wall_click_points(ui)?;
    let on_card = |pos: egui::Pos2| content.iter().any(|r| r.contains(pos));
    if on_card(origin) && on_card(release) {
        return None;
    }
    Some(release)
}

/// Whether the pointer currently hovers a card-grid gap
/// (the seam seat's hover half): inside the wall's clip,
/// on no card. The wall paints the seam line the hover
/// indicates, so the seam shows before it is clicked.
pub(super) fn gap_hover_pos(
    ui: &egui::Ui,
    content: &[egui::Rect],
) -> Option<egui::Pos2> {
    let pos = ui.input(|i| i.pointer.hover_pos())?;
    if !ui.clip_rect().contains(pos) || ui.ctx().layer_id_at(pos) != Some(ui.layer_id()) {
        return None;
    }
    if content.iter().any(|r| r.contains(pos)) {
        return None;
    }
    Some(pos)
}

/// Paint a grid wall's insertion seam by slot index:
/// in front of the card at `seam`, or after the last
/// card at the list's end — the one seam line every
/// grid wall shows for hover, drag and the located
/// (active) seam, the located form carrying endpoint
/// dots so the click's effect is visible at once.
pub(super) fn paint_grid_seam(
    painter: &egui::Painter,
    slots: &[(usize, egui::Rect)],
    seam: usize,
    clip: egui::Rect,
    located: bool,
) {
    if let Some((_, r)) = slots.get(seam) {
        paint_seam_line_before(painter, *r, clip, located);
    } else if let Some((_, r)) = slots.last() {
        paint_seam_line_after(painter, *r, clip, located);
    }
}

/// The seam slot a located anchor names in a grid
/// wall's current order: the position of its `after`
/// neighbour, else just past its `before` neighbour,
/// else the list head. Lets a wall repaint its located
/// seam from the shared activation target each frame.
pub(super) fn seam_slot_of(
    ids: &[String],
    before: &Option<String>,
    after: &Option<String>,
) -> usize {
    if let Some(a) = after {
        if let Some(p) = ids.iter().position(|id| id == a) {
            return p;
        }
    }
    if let Some(b) = before {
        if let Some(p) = ids.iter().position(|id| id == b) {
            return p + 1;
        }
    }
    if after.is_none() && before.is_some() {
        return ids.len();
    }
    0
}

/// A list has one persistent insertion target. A hover preview never moves it.
#[derive(Default)]
pub(super) struct SeamInteraction {
    pub located_now: bool,
    pub active: Option<usize>,
    pub preview: Option<usize>,
}

pub(super) fn active_seam_slot(
    target: &crate::page_ref_state::TargetManager,
    list: Option<&crate::page_ref_state::ListId>,
    ids: &[String],
) -> Option<usize> {
    match target.current() {
        crate::page_ref_state::ActivationTarget::Seam(anchor)
            if list == Some(&anchor.list) =>
        {
            Some(seam_slot_of(ids, &anchor.before, &anchor.after))
        }
        _ => None,
    }
}

/// Layouts provide only their hit geometry. A menu, keyboard command or
/// embedded button can request the same slot without a background click.
pub(super) fn list_seam_interaction(
    ui: &egui::Ui,
    cards: &[egui::Rect],
    ids: &[String],
    list: Option<&crate::page_ref_state::ListId>,
    target: &mut crate::page_ref_state::TargetManager,
    requested: Option<usize>,
    resolve: impl Fn(egui::Pos2) -> Option<usize>,
) -> SeamInteraction {
    let clicked = gap_click_pos(ui, cards).and_then(&resolve);
    let mut located_now = false;
    if let (Some(list), Some(slot)) = (list, requested.or(clicked).filter(|&i| i <= ids.len())) {
        target.activate_seam(crate::page_ref_state::SeamAnchor {
            list: list.clone(),
            before: slot.checked_sub(1).and_then(|i| ids.get(i).cloned()),
            after: ids.get(slot).cloned(),
        });
        located_now = true;
        ui.ctx().request_repaint();
    }
    let active = active_seam_slot(target, list, ids);
    let preview = if active.is_none() {
        gap_hover_pos(ui, cards).and_then(resolve)
    } else {
        None
    };
    SeamInteraction { located_now, active, preview }
}

/// The grid walls' insertion-seam seat whole (user
/// rulings 2026-12-11 / 2026-12-12; converge batch 6
/// gathered the two hand-rolled copies — the #31 page
/// wall and the demo deck page wall — into this one
/// seat): clicking the gap between two cards shows and
/// locates the seam there — it becomes the activation
/// target, its line stays lit, and a later paste lands
/// at that position; hovering a gap previews the seam
/// line; the located seam repaints from the shared
/// target every frame. The seat resolution is the page
/// drag's own deck_drag_target over the collected
/// slots, inside the wall's band (the first card's top
/// and the last card's bottom, each widened by the grid
/// gap). `list` is the wall's page-list identity; a
/// wall without one (the #31 face before a language
/// group stands) still previews on hover but locates
/// nothing. Callers gate the seat themselves: never
/// while a page drag is armed (the drag owns the seam
/// then), and only over a non-empty wall.
pub(super) fn grid_seam_seat(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    ids: &[String],
    list: Option<crate::page_ref_state::ListId>,
    empty_area: Option<egui::Rect>,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    grid_seam_seat_cfg(ui, slots, ids, &SeamSeatConfig::new(list, empty_area), target)
}

/// Returns true only when this frame's click located a seam.
pub(super) fn grid_seam_seat_cfg(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    ids: &[String],
    cfg: &SeamSeatConfig,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    let list = &cfg.list;
    if slots.is_empty() {
        return empty_seam_seat(ui, cfg.empty_area, list.clone(), target);
    }
    let card_rects: Vec<egui::Rect> = slots.iter().map(|(_, r)| *r).collect();
    // The band widens 12px on every side (user ruling
    // 2026-12-15): the first card's left seam and the
    // last card's right seam get the same hit room the
    // card gaps between cards already had.
    let in_band = |pos| card_rects.iter().any(|r| r.expand(12.0).contains(pos));
    let state = list_seam_interaction(ui, &card_rects, ids, list.as_ref(), target, None, |pos| {
        in_band(pos).then(|| deck_drag_target(slots, pos))
    });
    if let Some(seam) = state.active.or(state.preview) {
        paint_grid_seam(ui.painter(), slots, seam, ui.clip_rect(), state.active.is_some());
    }
    state.located_now
}

/// The empty list's seam seat (user ruling 2026-12-15):
/// an empty wall / group still carries seam 0, the
/// #20.1.1 entry wall's standing form — the caller
/// allocates a strip where the first card would stand,
/// clicking it locates the seam (both neighbours None,
/// a paste lands as the list's first entry), hovering
/// previews the line, and the located seam stays lit
/// with endpoint dots. Shared by grid_seam_seat and
/// column_seam_seat so every empty list seats alike.
fn empty_seam_seat(
    ui: &egui::Ui,
    empty_area: Option<egui::Rect>,
    list: Option<crate::page_ref_state::ListId>,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    let (Some(area), Some(list)) = (empty_area, list) else {
        return false;
    };
    let state = list_seam_interaction(ui, &[], &[], Some(&list), target, None, |pos| {
        area.contains(pos).then_some(0)
    });
    let located = state.active.is_some();
    let hover = state.preview.is_some();
    if located || hover {
        let y = area.center().y;
        let a = egui::pos2(area.left() + 4.0, y);
        let b = egui::pos2(area.right() - 4.0, y);
        ui.painter().line_segment(
            [a, b],
            seam_stroke(),
        );
        if located {
            paint_seam_endpoints(ui.painter(), a, b);
        }
    }
    state.located_now
}

/// The seam slot a pointer indicates in a single-column
/// card list: the first card whose center the pointer has
/// not passed vertically, else the list's end. Born for
/// #105's right rail — its cards stack in one column
/// (user ruling 2026-12-15: 单击选中 / 插入缝 on that
/// rail) — where deck_drag_target's reading-order rule
/// does not fit: its x half-zone would seat a pointer in
/// a card's lower-left quadrant in front of that card
/// even though the pointer is already past its middle.
/// Here y alone decides, so the upper half of a card
/// aims at the seam above it and the lower half at the
/// seam below it. Shared by column_seam_seat's gap click
/// / hover and the rail's drag drop, so both land on the
/// seam the same pointer position paints.
pub(super) fn column_seam_slot(slots: &[(usize, egui::Rect)], pos: egui::Pos2) -> usize {
    slots
        .iter()
        .position(|(_, r)| r.center().y > pos.y)
        .unwrap_or(slots.len())
}

/// Paint a single-column list's insertion seam by slot
/// index (#105's right rail; see column_seam_slot): a
/// horizontal 2pt accent line in the gap the seam names
/// — above the card at `seam`, or below the last card
/// at the list's end — spanning the clip, the located
/// form carrying endpoint dots so the click's effect is
/// visible at once (paint_seam_endpoints, the grid
/// walls' located mark). The one seam line the rail
/// shows for hover, drag feedback and the located
/// (active) seam alike.
pub(super) fn paint_column_seam(
    painter: &egui::Painter,
    slots: &[(usize, egui::Rect)],
    seam: usize,
    clip: egui::Rect,
    located: bool,
) {
    let y = if let Some((_, r)) = slots.get(seam) {
        r.top() - 6.0
    } else if let Some((_, r)) = slots.last() {
        r.bottom() + 6.0
    } else {
        return;
    };
    let a = egui::pos2(clip.left() + 4.0, y);
    let b = egui::pos2(clip.right() - 4.0, y);
    painter.line_segment([a, b], seam_stroke());
    if located {
        paint_seam_endpoints(painter, a, b);
    }
}

/// The single-column list's insertion-seam seat, beside
/// grid_seam_seat: born for #105's right rail, whose
/// cards stack in one column (user ruling 2026-12-15:
/// 单击选中 / 插入缝 on that rail — a card click selects,
/// a gap click locates the seam). The semantics are
/// grid_seam_seat's whole: clicking the gap between two
/// cards shows and locates the seam there — it becomes
/// the activation target, its line stays lit, and a
/// later paste lands at that position; hovering a gap
/// previews the seam line; the located seam repaints
/// from the shared target every frame; the seat resolves
/// inside the column's band (the first card's top and
/// the last card's bottom, each widened by the grid
/// gap). Only the geometry differs: the seat resolves
/// by y alone (column_seam_slot, never deck_drag_target
/// — its x half-zone rule does not fit one column) and
/// the seam paints as a horizontal line in the gap
/// (paint_column_seam). `list` is the column's
/// page-list identity; a column without one still
/// previews on hover but locates nothing. Callers gate
/// the seat themselves, as grid_seam_seat's do: never
/// while a drag is armed (the drag owns the seam then,
/// painting it through paint_column_seam), and only
/// over a non-empty column.
pub(super) fn column_seam_seat(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    ids: &[String],
    list: Option<crate::page_ref_state::ListId>,
    empty_area: Option<egui::Rect>,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    column_seam_seat_cfg(ui, slots, ids, &SeamSeatConfig::new(list, empty_area), target)
}

/// column_seam_seat on the S4 configuration interface.
pub(super) fn column_seam_seat_cfg(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    ids: &[String],
    cfg: &SeamSeatConfig,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    let list = &cfg.list;
    if slots.is_empty() {
        return empty_seam_seat(ui, cfg.empty_area, list.clone(), target);
    }
    let card_rects: Vec<egui::Rect> = slots.iter().map(|(_, r)| *r).collect();
    let band_top = slots.first().map(|(_, r)| r.top() - 12.0);
    let band_bottom = slots.last().map(|(_, r)| r.bottom() + 12.0);
    let band_left = slots.iter().map(|(_, r)| r.left()).fold(f32::MAX, f32::min) - 12.0;
    let band_right = slots.iter().map(|(_, r)| r.right()).fold(f32::MIN, f32::max) + 12.0;
    let in_band = |pos: egui::Pos2| {
        band_top.is_some_and(|t| pos.y >= t)
            && band_bottom.is_some_and(|b| pos.y <= b)
            && pos.x >= band_left
            && pos.x <= band_right
    };
    let state = list_seam_interaction(ui, &card_rects, ids, list.as_ref(), target, None, |pos| {
        in_band(pos).then(|| column_seam_slot(slots, pos))
    });
    if let Some(seam) = state.active.or(state.preview) {
        paint_column_seam(ui.painter(), slots, seam, ui.clip_rect(), state.active.is_some());
    }
    state.located_now
}

/// The flat (single-list, folder-less) wall's drag seam
/// target: Some(id) seats in front of that card, None
/// appends to the wall — the merged showroom walls'
/// order drag, the content wall's block rule flattened
/// to one group. The outer None is "no seat known": an
/// empty wall aims nowhere. A pointer on a card seats
/// by its half (in front of it, or in front of its
/// successor); off a card but inside the wall, above
/// the first card aims at its head seat and anywhere
/// else falls to the wall's end.
pub(super) fn flat_seam_before(
    rects: &[(String, egui::Rect)],
    pos: egui::Pos2,
) -> Option<Option<String>> {
    if let Some((hid, hrect)) = rects
        .iter()
        .find(|(_, r)| r.contains(pos))
        .map(|(id, r)| (id.clone(), *r))
    {
        if pos.x < hrect.center().x {
            return Some(Some(hid));
        }
        // After the hovered card: in front of its
        // successor, or the wall's end.
        return Some(
            rects
                .iter()
                .skip_while(|(id, _)| id != &hid)
                .nth(1)
                .map(|(id, _)| id.clone()),
        );
    }
    if rects.is_empty() {
        return None;
    }
    // Off a card but inside the wall: above the first
    // card aims at its head seat; anywhere else falls
    // to the wall's end (the single group's end, the
    // content wall's block rule).
    let first = rects[0].clone();
    if pos.y < first.1.top() {
        return Some(Some(first.0));
    }
    Some(None)
}

/// Paint a flat wall's drag seam at its seat (see
/// flat_seam_before): in front of the named card, or
/// after the wall's last card at the append seat — the
/// shared seam lines, as every wall paints them.
pub(super) fn paint_flat_seam(
    painter: &egui::Painter,
    rects: &[(String, egui::Rect)],
    before: &Option<String>,
    clip: egui::Rect,
) {
    match before {
        Some(bid) => {
            if let Some((_, r)) = rects.iter().find(|(id, _)| id == bid) {
                paint_seam_line_before(painter, *r, clip, false);
            }
        }
        None => {
            if let Some((_, r)) = rects.last() {
                paint_seam_line_after(painter, *r, clip, false);
            }
        }
    }
}

// ---------------------------------------------------------------------
// S4/S5 shared seats (six-capability foundation, 2026-12-15):
// ONE seam-seat configuration interface and ONE card-drag seat,
// so a card face only wires geometry + list identity + its drop
// callback -- it never hand-rolls press/armed/housekeep/seam
// paint again. Search / messages / recent, selection sessions
// and the home action cards are exempt by ruling and wire
// neither seat.
// ---------------------------------------------------------------------

/// THE insertion-seam line width, site-wide (S5 convergence:
/// the page walls' hand-painted 2.5pt lines retire onto this).
/// Default settled at 2pt (tail line T8, 2026-12-19: the
/// long-pending 2.5pt-vs-2pt call lands on the value every
/// wall already paints through this seat; the folder tree's
/// and the #105 rail's hand-written 2.0 copies retire onto
/// `seam_stroke` with it, so this constant is the one place
/// a future change touches). The #20.1.1 seam strip's
/// insert affordance (paint_insert_affordance, the circled
/// + with its 1pt rule) is that face's standing strip
/// design, not a drag-seam line, and does not ride this.
pub(super) const SEAM_LINE_W: f32 = 2.0;

pub(super) fn seam_stroke() -> egui::Stroke {
    egui::Stroke::new(SEAM_LINE_W, palette_color(ACCENT))
}

/// The centre-drop feedback: the dashed onto frame a card
/// wears while a drag hovers its centre (merge / move-in).
/// One painter for every wall that resolves centre drops.
pub(super) fn paint_onto_frame(painter: &egui::Painter, rect: egui::Rect) {
    let r = rect.shrink(0.5);
    let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
        painter.add(shape);
    }
}

/// The armed-drag wash a carried card wears (one ink, every
/// wall -- the hand copies retire onto this).
pub(super) fn paint_armed_wash(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_filled(
        rect,
        6.0,
        palette_color(APP_BG).gamma_multiply(0.55),
    );
}

/// S4 seam-seat configuration: the list identity a located
/// seam names plus the empty list's seam-0 strip. The
/// identity NEVER depends on a card: an empty group / a
/// group-less wall still seats, and the paste consumer
/// (S3's dispatch table) creates the group on landing when
/// the named list has no rows yet.
#[derive(Clone)]
pub(super) struct SeamSeatConfig {
    pub(super) list: Option<crate::page_ref_state::ListId>,
    pub(super) empty_area: Option<egui::Rect>,
}

impl SeamSeatConfig {
    pub(super) fn new(
        list: Option<crate::page_ref_state::ListId>,
        empty_area: Option<egui::Rect>,
    ) -> Self {
        Self { list, empty_area }
    }
}

/// The partitioned (folder-section) grid wall's seam-seat
/// configuration: every section is one list, named
/// `{key_prefix}{folder_id}` (the folder-less group is the
/// bare prefix) under `kind`. `fallback` is the no-group
/// seat: a wall with no sections at all still seats seam 0
/// on the caller's strip, under a list identity that does
/// not depend on any card or group existing yet.
pub(super) struct PartitionedSeamConfig {
    pub(super) kind: crate::page_ref_state::WorkspaceKind,
    pub(super) key_prefix: String,
    pub(super) fallback: Option<(crate::page_ref_state::ListId, egui::Rect)>,
}

impl PartitionedSeamConfig {
    pub(super) fn list_of(&self, folder: &Option<String>) -> crate::page_ref_state::ListId {
        crate::page_ref_state::ListId::new(
            self.kind,
            format!("{}{}", self.key_prefix, folder.clone().unwrap_or_default()),
        )
    }
    fn folder_of(&self, anchor: &crate::page_ref_state::SeamAnchor) -> Option<Option<String>> {
        if anchor.list.kind != self.kind {
            return None;
        }
        let rest = anchor.list.key.strip_prefix(&self.key_prefix)?;
        Some(if rest.is_empty() {
            None
        } else {
            Some(rest.to_string())
        })
    }
}

/// A click in a card gap belongs to the adjacent edge. The drag resolver
/// intentionally appends on open floor, but a plain click there clears focus.
fn partitioned_click_target(
    cards: &[(String, Option<String>, egui::Rect)],
    blocks: &[(Option<String>, egui::Rect)],
    empty_rects: &[(Option<String>, egui::Rect)],
    pos: egui::Pos2,
) -> Option<(Option<String>, Option<String>)> {
    let (folder, block) = blocks.iter().find(|(_, rect)| rect.contains(pos))?;
    let nearest = cards.iter()
        .filter(|(_, f, _)| f == folder)
        .map(|(_, _, rect)| rect)
        .min_by(|a, b| a.distance_sq_to_pos(pos).total_cmp(&b.distance_sq_to_pos(pos)));
    if let Some(rect) = nearest {
        if !rect.expand(12.0).contains(pos) {
            return None;
        }
        return drag_seam_target(cards, blocks, rect.clamp(pos), Some(folder));
    }
    // An empty group with no placeholder frame seats its
    // append seam over its whole block (header included):
    // shrinking it to a strip at the block's foot made a
    // click on the group header's upper half read as
    // blank floor and clear the selection instead of
    // locating the seam (library / product-materials
    // walls pass no empty rects). A face that hangs a
    // placeholder keeps that frame as the seat.
    let empty_hit = empty_rects.iter().find(|(f, _)| f == folder)
        .map_or(true, |(_, r)| r.contains(pos));
    empty_hit.then(|| (folder.clone(), None))
}

/// The partitioned grid wall's insertion-seam seat whole
/// (S4): gap click locates, hover previews, the located
/// seam repaints from the shared target -- the #30 module
/// wall's hand-rolled seat, generalised so #20 / product /
/// library walls seat identically. Empty groups seat too:
/// their block resolves to the append seat and paints the
/// placeholder frame, or a seam line across the block when
/// the face hangs no placeholder there. Returns true when
/// this frame's click located a seam (the caller then
/// suppresses its blank-click clear). Callers gate the
/// seat: never while a drag is armed, never in a picking
/// session.
pub(super) fn partitioned_seam_seat(
    ui: &egui::Ui,
    cards: &[(String, Option<String>, egui::Rect)],
    blocks: &[(Option<String>, egui::Rect)],
    empty_rects: &[(Option<String>, egui::Rect)],
    cfg: &PartitionedSeamConfig,
    target: &mut crate::page_ref_state::TargetManager,
) -> bool {
    if blocks.is_empty() {
        if let Some((list, area)) = &cfg.fallback {
            return empty_seam_seat(ui, Some(*area), Some(list.clone()), target);
        }
        return false;
    }
    let rects_only: Vec<egui::Rect> = cards.iter().map(|(_, _, r)| *r).collect();
    let resolve = |pos| partitioned_click_target(cards, blocks, empty_rects, pos);
    let mut located_now = false;
    if let Some((folder, before)) = gap_click_pos(ui, &rects_only).and_then(resolve) {
        let prev = match &before {
            Some(bid) => cards
                .iter()
                .take_while(|(id, _, _)| id != bid)
                .filter(|(_, f, _)| *f == folder)
                .last()
                .map(|(id, _, _)| id.clone()),
            None => cards
                .iter()
                .filter(|(_, f, _)| *f == folder)
                .last()
                .map(|(id, _, _)| id.clone()),
        };
        target.activate_seam(crate::page_ref_state::SeamAnchor {
            list: cfg.list_of(&folder),
            before: prev,
            after: before,
        });
        located_now = true;
    }
    let paint = |folder: &Option<String>, before: &Option<String>, located: bool| {
        paint_drag_seam(ui.painter(), cards, empty_rects, ui.clip_rect(), folder, before, located);
        // Empty group with no placeholder frame: the seam
        // line across its block, so the seat is visible.
        let group_empty = !cards.iter().any(|(_, f, _)| f == folder);
        let has_frame = empty_rects.iter().any(|(f, _)| f == folder);
        if group_empty && !has_frame {
            if let Some((_, block)) = blocks.iter().find(|(f, _)| f == folder) {
                let y = block.bottom() - 6.0;
                let a = egui::pos2(block.left() + 4.0, y);
                let b = egui::pos2(block.right() - 4.0, y);
                ui.painter().line_segment([a, b], seam_stroke());
                if located {
                    paint_seam_endpoints(ui.painter(), a, b);
                }
            }
        }
    };
    let located = match target.current() {
        crate::page_ref_state::ActivationTarget::Seam(anchor) => {
            cfg.folder_of(anchor).map(|folder| (folder, anchor.after.clone()))
        }
        _ => None,
    };
    if let Some((folder, before)) = located {
        paint(&folder, &before, true);
    } else if let Some((folder, before)) = gap_hover_pos(ui, &rects_only).and_then(resolve) {
        paint(&folder, &before, false);
    }
    located_now
}

/// The shared seam segment of a card's right-click menu
/// (S4): locate the seam in front of this card, or paste
/// at it. Ids are `base` (locate) and `base + 1` (paste);
/// the caller reads the pick back through seam_menu_pick
/// and spends it on its own list identity -- the segment
/// itself owns no list.
pub(super) fn seam_menu_nodes<'a>(base: usize, can_paste: bool) -> Vec<CardMenuNode<'a>> {
    vec![
        CardMenuNode::Separator,
        CardMenuNode::item(base, tr("定位插入缝（此卡前）")),
        CardMenuNode::item_enabled(base + 1, tr("粘贴到此卡前"), can_paste),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SeamMenuPick {
    Locate,
    Paste,
}

pub(super) fn seam_menu_pick(picked: Option<usize>, base: usize) -> Option<SeamMenuPick> {
    match picked {
        Some(n) if n == base => Some(SeamMenuPick::Locate),
        Some(n) if n == base + 1 => Some(SeamMenuPick::Paste),
        _ => None,
    }
}

/// Locate the seam in front of `id` in `ids` under `list`
/// (the seam menu segment's landing, and any face's
/// programmatic locate): neighbours are the card and its
/// predecessor, None at the list head.
pub(super) fn locate_seam_before(
    target: &mut crate::page_ref_state::TargetManager,
    list: crate::page_ref_state::ListId,
    ids: &[String],
    id: &str,
) {
    let at = ids.iter().position(|x| x == id).unwrap_or(ids.len());
    target.activate_seam(crate::page_ref_state::SeamAnchor {
        list,
        before: at.checked_sub(1).and_then(|i| ids.get(i).cloned()),
        after: ids.get(at).cloned(),
    });
}

/// S5: THE card-drag seat. One press record shape for
/// every card wall: the dragged set in display order
/// (multi-selection travels whole), the ghost's title /
/// grip / size, and the shared long-press gate. Faces keep
/// only their drop callback; press creation, arming,
/// housekeeping and the seam/centre resolution live here.
#[derive(Clone)]
pub(super) struct CardDragSeat {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

impl CardDragSeat {
    pub(super) fn new(
        ids: Vec<String>,
        title: String,
        origin: egui::Pos2,
        card: egui::Rect,
        now: f64,
    ) -> Self {
        Self {
            ids,
            title,
            gate: LongPressGate::start(now, origin),
            grab: origin - card.min,
            size: card.size(),
        }
    }
    pub(super) fn armed(&self) -> bool {
        self.gate.armed
    }
    pub(super) fn carries(&self, id: &str) -> bool {
        self.gate.armed && self.ids.iter().any(|d| d == id)
    }
}

/// The seat's per-frame housekeeping verdict.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DragSeatStep {
    Keep,
    Cancel,
    Arm,
}

/// Run one seat's gate for this frame (the long-press
/// housekeeping every wall hand-rolled): Cancel retires
/// the seat here; Arm is reported so the face can set its
/// payload / commit positional editors exactly once.
pub(super) fn card_drag_housekeep(
    ui: &egui::Ui,
    seat: &mut Option<CardDragSeat>,
) -> DragSeatStep {
    let step = match seat {
        None => DragSeatStep::Keep,
        Some(s) => match s.gate.update(ui.ctx()) {
            LongPressStep::Keep => DragSeatStep::Keep,
            LongPressStep::Cancel => DragSeatStep::Cancel,
            LongPressStep::Arm => DragSeatStep::Arm,
        },
    };
    if step == DragSeatStep::Cancel {
        *seat = None;
    }
    step
}

/// A fresh primary press landing on `rect`: the
/// initiation half every card wall hand-rolled (line B
/// convergence -- the showroom cards wrote it six times).
/// Returns (origin, now) for the caller to seat its press
/// with its own identity fields; the long-press gate the
/// seat starts is the one site-wide 0.25s gate.
pub(super) fn press_hit(ui: &egui::Ui, rect: egui::Rect) -> Option<(egui::Pos2, f64)> {
    if !ui.input(|i| i.pointer.primary_pressed()) {
        return None;
    }
    let origin = ui.input(|i| i.pointer.interact_pos())?;
    if !rect.contains(origin) {
        return None;
    }
    Some((origin, ui.input(|i| i.time)))
}

/// The dragged set for a press on `id`: the effective
/// selection in display order when the pressed card
/// belongs to it, the pressed card alone otherwise --
/// the content wall's CardDrag rule, written once (line
/// B). `order` is the wall's display order; a selection
/// member outside it (another group's card) does not
/// travel.
pub(super) fn dragged_set(
    effective: &[String],
    order: &[String],
    id: &str,
) -> Vec<String> {
    if effective.iter().any(|t| t == id) {
        let ids: Vec<String> = order
            .iter()
            .filter(|t| effective.contains(t))
            .cloned()
            .collect();
        if ids.is_empty() {
            vec![id.to_string()]
        } else {
            ids
        }
    } else {
        vec![id.to_string()]
    }
}

/// The flat-wall drag resolve every order wall shares
/// (line B): while the seat is armed and the pointer
/// stands inside the wall clip, paint the seam and the
/// ghost; on release return the seat's `before` (None =
/// the wall's end). The outer None is "no drop this
/// frame" (unarmed, pointer outside, still held). The
/// caller lands the drop through reorder() and retires
/// its press on release. `ghost` is false when a sibling
/// folder-drag press already paints the one ghost.
pub(super) fn flat_drag_resolve(
    ui: &egui::Ui,
    seat: &CardDragSeat,
    rects: &[(String, egui::Rect)],
    ghost: bool,
) -> Option<Option<String>> {
    if !seat.armed() {
        return None;
    }
    let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))?;
    let clip = ui.clip_rect();
    if !clip.contains(pos) {
        return None;
    }
    let before = flat_seam_before(rects, pos)?;
    paint_flat_seam(ui.painter(), rects, &before, clip);
    if ghost {
        let ghost = drag_ghost_rect(pos, seat.grab, seat.size, clip);
        paint_drag_ghost(ui, ghost, &seat.title, seat.ids.len());
    }
    if ui.input(|i| i.pointer.any_released()) {
        Some(before)
    } else {
        None
    }
}

/// The partitioned-wall drag resolve (line B): the flat
/// resolve's sibling for folder-sectioned walls -- the
/// seam resolves through drag_seam_target restricted to
/// the dragged batch's home partition (`home`), so a
/// reorder never silently refiles; cross-partition
/// filing stays the folder tree's / menu's seat. Same
/// return contract as flat_drag_resolve.
pub(super) fn partitioned_drag_resolve(
    ui: &egui::Ui,
    seat: &CardDragSeat,
    cards: &[(String, Option<String>, egui::Rect)],
    blocks: &[(Option<String>, egui::Rect)],
    empty: &[(Option<String>, egui::Rect)],
    home: &Option<String>,
    ghost: bool,
) -> Option<Option<String>> {
    if !seat.armed() {
        return None;
    }
    let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))?;
    let clip = ui.clip_rect();
    if !clip.contains(pos) {
        return None;
    }
    let (folder, before) = drag_seam_target(cards, blocks, pos, Some(home))?;
    paint_drag_seam(ui.painter(), cards, empty, clip, &folder, &before, false);
    if ghost {
        let ghost = drag_ghost_rect(pos, seat.grab, seat.size, clip);
        paint_drag_ghost(ui, ghost, &seat.title, seat.ids.len());
    }
    if ui.input(|i| i.pointer.any_released()) {
        Some(before)
    } else {
        None
    }
}

/// The folder-drag press housekeeping (moved from the
/// showroom walls, S5): gate, payload keep-warm, ghost,
/// Escape mirror, release retire -- one body for the deck
/// and inbox presses alike.
pub(super) fn folder_drag_housekeep<P: FolderDragPress>(ui: &mut egui::Ui, press: &mut Option<P>) {
    enum Step {
        Keep,
        Cancel,
        Arm,
    }
    let step = match press {
        None => Step::Keep,
        Some(press) => match press.gate_mut().update(ui.ctx()) {
            LongPressStep::Keep => Step::Keep,
            LongPressStep::Cancel => Step::Cancel,
            LongPressStep::Arm => Step::Arm,
        },
    };
    match step {
        Step::Cancel => *press = None,
        Step::Arm => {
            if let Some(press) = press {
                egui::DragAndDrop::set_payload(ui.ctx(), press.payload());
            }
        }
        Step::Keep => {}
    }
    if let Some(press) = press {
        if press.armed() {
            egui::DragAndDrop::set_payload(ui.ctx(), press.payload());
            if let Some(pos) =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
            {
                let (title, count, grab, size) = press.ghost();
                let ghost = egui::Rect::from_min_size(pos - grab, size);
                paint_drag_ghost(ui, ghost, title, count);
            }
        }
    }
    if matches!(press, Some(p) if p.armed())
        && egui::DragAndDrop::payload::<P::Payload>(ui.ctx()).is_none()
        && ui.input(|i| i.pointer.primary_down())
    {
        *press = None;
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        *press = None;
    }
}

/// The drop resolution every card wall shares: the seam
/// sorts, the centre merges / moves in. A lone dragged
/// card over another card's centre half is the centre
/// drop; everything else is the seam the caller resolves
/// with its own geometry (drag_seam_target /
/// deck_drag_target / column_seam_slot). Multi-card drags
/// never centre-drop, so a batch can never merge by
/// accident.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum CardDropTarget {
    Seam,
    Centre(String),
}

pub(super) fn centre_drop_target(
    cards: &[(String, egui::Rect)],
    pos: egui::Pos2,
    dragged: &[String],
) -> CardDropTarget {
    if dragged.len() == 1 {
        if let Some((hid, hrect)) = cards
            .iter()
            .find(|(_, r)| r.contains(pos))
            .map(|(id, r)| (id.clone(), *r))
        {
            if hid != dragged[0] {
                let centre = egui::Rect::from_center_size(hrect.center(), hrect.size() * 0.5);
                if centre.contains(pos) {
                    return CardDropTarget::Centre(hid);
                }
            }
        }
    }
    CardDropTarget::Seam
}

/// Reseat a dragged batch at a seam in one list order
/// (multi-select batch drag, S5): the batch keeps its
/// display order, lands as one block in front of the
/// seam's card (None = the list end), and the rest keep
/// their relative order. None when nothing would move.
pub(super) fn batch_reseat_order(
    order: &[String],
    dragged: &[String],
    before: Option<&str>,
) -> Option<Vec<String>> {
    let batch: Vec<String> = order
        .iter()
        .filter(|id| dragged.iter().any(|d| d == *id))
        .cloned()
        .collect();
    if batch.is_empty() {
        return None;
    }
    let rest: Vec<String> = order
        .iter()
        .filter(|id| !dragged.iter().any(|d| d == *id))
        .cloned()
        .collect();
    let at = match before {
        Some(bid) => rest.iter().position(|id| id == bid).unwrap_or(rest.len()),
        None => rest.len(),
    };
    let mut out = rest[..at].to_vec();
    out.extend(batch);
    out.extend_from_slice(&rest[at..]);
    if out == order {
        None
    } else {
        Some(out)
    }
}

/// The page walls' drag ghost: the dragged page's
/// thumbnail floating with the pointer, accent-framed --
/// one painter for the deck detail / normal rail /
/// presenter rows / sort wall copies. `tex` is the
/// caller's thumbnail lookup; without one the ghost is
/// the plain ground.
pub(super) fn paint_page_drag_ghost(
    ui: &egui::Ui,
    pos: egui::Pos2,
    width: f32,
    tex: Option<egui::TextureId>,
) {
    let painter = ui.painter();
    let ghost = egui::Rect::from_min_size(
        pos - egui::vec2(width / 2.0, 10.0),
        egui::vec2(width, width * 9.0 / 16.0),
    );
    if let Some(tex) = tex {
        painter.image(
            tex,
            ghost,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
        );
    } else {
        painter.rect_filled(ghost, 0.0, palette_color(HOVER_BG));
    }
    painter.rect_stroke(
        ghost,
        0.0,
        egui::Stroke::new(1.5, palette_color(ACCENT)),
        egui::StrokeKind::Middle,
    );
}

/// Paint a grid page wall's drag seam at its slot (the
/// 2pt shared line; the hand-painted 2.5pt copies retire).
pub(super) fn paint_page_drag_seam(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    seam: usize,
) {
    paint_grid_seam(ui.painter(), slots, seam, ui.clip_rect(), false);
}

/// Paint a single-column page list's drag seam at its
/// slot: the horizontal shared line across the row.
pub(super) fn paint_column_drag_seam(
    ui: &egui::Ui,
    slots: &[(usize, egui::Rect)],
    seam: usize,
) {
    let painter = ui.painter();
    if let Some((_, r)) = slots.get(seam) {
        painter.hline(r.x_range(), r.top() - 4.0, seam_stroke());
    } else if let Some((_, r)) = slots.last() {
        painter.hline(r.x_range(), r.bottom() + 4.0, seam_stroke());
    }
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn list_seam_uses_the_same_anchor_for_click_and_menu() {
        use crate::page_ref_state::{ActivationTarget, ListId, TargetManager};
        let ctx = egui::Context::default();
        let list = ListId::index_entries("index", "main");
        let order = ids(&["a", "b"]);
        let mut target = TargetManager::default();
        target.activate_card(list.clone(), "a");
        let pos = egui::pos2(80.0, 50.0);
        for pressed in [true, false] {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let state = list_seam_interaction(
                    ui, &[], &order, Some(&list), &mut target, None,
                    |p| (p == pos).then_some(1),
                );
                assert_eq!(state.located_now, !pressed);
                assert_eq!(state.active, (!pressed).then_some(1));
            });
            output.textures_delta.clear();
        }
        let clicked = target.clone();
        assert!(matches!(clicked.current(), ActivationTarget::Seam(anchor)
            if anchor.before.as_deref() == Some("a") && anchor.after.as_deref() == Some("b")));
        target.activate_card(list.clone(), "b");
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let state = list_seam_interaction(
                ui, &[], &order, Some(&list), &mut target, Some(1), |_| None,
            );
            assert_eq!(state.active, Some(1));
            assert_eq!(target, clicked);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn partitioned_click_distinguishes_gap_tail_and_blank() {
        let rect = |x, width| egui::Rect::from_min_size(
            egui::pos2(x, 10.0), egui::vec2(width, 80.0),
        );
        let cards = vec![
            ("a".to_string(), None, rect(10.0, 80.0)),
            ("b".to_string(), None, rect(102.0, 80.0)),
        ];
        let blocks = [(None, rect(0.0, 400.0))];
        let at = |x| partitioned_click_target(&cards, &blocks, &[], egui::pos2(x, 50.0));
        assert_eq!(at(5.0), Some((None, Some("a".to_string()))));
        assert_eq!(at(96.0), Some((None, Some("b".to_string()))));
        assert_eq!(at(188.0), Some((None, None)));
        assert_eq!(at(300.0), None);
    }

    #[test]
    fn partitioned_empty_group_seats_over_whole_block() {
        let block = egui::Rect::from_min_size(
            egui::pos2(0.0, 10.0), egui::vec2(400.0, 80.0),
        );
        let blocks = [(None, block)];
        // Header top and block foot alike locate append.
        for y in [12.0, 50.0, 88.0] {
            assert_eq!(
                partitioned_click_target(&[], &blocks, &[], egui::pos2(50.0, y)),
                Some((None, None)),
                "y={y}"
            );
        }
    }

    #[test]
    fn gap_click_keeps_press_across_frames_and_respects_card_edges() {
        let card = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(90.0, 90.0));
        for (start, end, expected) in [
            (96.0, 96.0, true),
            (89.0, 91.0, true),
            (91.0, 89.0, true),
            (89.0, 88.0, false),
            (80.0, 96.0, false),
        ] {
            let ctx = egui::Context::default();
            let mut hit = None;
            for (x, pressed) in [(start, true), (end, false)] {
                let pos = egui::pos2(x, 50.0);
                let input = egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    hit = gap_click_pos(ui, &[card]);
                    assert_eq!(
                        blank_click_clear(ui, &[card]),
                        !pressed && expected && start > 90.0 && end > 90.0,
                    );
                });
                output.textures_delta.clear();
                assert_eq!(hit.is_some(), !pressed && expected, "{start} -> {end}");
            }
        }
    }

    #[test]
    fn seam_line_width_default_is_2pt_site_wide() {
        // Tail line T8: the 2.5pt-vs-2pt call settles on
        // 2pt, carried by this one constant; every seam
        // painter reads it through seam_stroke.
        assert_eq!(SEAM_LINE_W, 2.0);
        assert_eq!(seam_stroke().width, SEAM_LINE_W);
    }

    /// Seam centering across the resolution matrix (user
    /// item 5, 2026-12-23): build one wall row the way
    /// the walls do — showroom_columns_for_width over the
    /// logical width (physical / scaling, less the #30
    /// wall's 40pt frame inset), cards on a constant
    /// width + 12pt gap pitch — and assert every interior
    /// insertion seam stands at its gap's exact centre,
    /// the first card's seam keeps the clip inset, and
    /// the after-last seam stands beside the last card
    /// when the row has room and under the row when the
    /// last card ends it. Geometry only; the painted
    /// result at each resolution is a real-device check.
    #[test]
    fn seam_lines_centre_in_the_gap_across_resolutions() {
        for physical in [1280.0, 1600.0, 1920.0, 2560.0] {
            for scaling in [1.0, 1.25, 1.5] {
                let available = physical / scaling - 40.0;
                let (columns, card_w) = showroom_columns_for_width(available, 280.0);
                let clip = egui::Rect::from_min_size(
                    egui::pos2(20.0, 0.0),
                    egui::vec2(available, 400.0),
                );
                let card = |index: usize| {
                    egui::Rect::from_min_size(
                        egui::pos2(
                            clip.left() + index as f32 * (card_w + 12.0),
                            10.0,
                        ),
                        egui::vec2(card_w, 200.0),
                    )
                };
                // First card: the clip inset, not the gap
                // centre (there is no gap to its left).
                let [top, bottom] = seam_line_before_segment(card(0), clip);
                assert_eq!(top.x, clip.left() + 4.0, "{physical} @ {scaling}");
                assert_eq!((top.y, bottom.y), (12.0, 208.0));
                // Interior seams: exact gap centres, on the
                // constant pitch.
                for index in 1..columns {
                    let [top, _] = seam_line_before_segment(card(index), clip);
                    let centre = (card(index - 1).right() + card(index).left()) / 2.0;
                    assert_eq!(
                        top.x, centre,
                        "{physical} @ {scaling}: seam before card {index} off-centre"
                    );
                }
                // After the last card of a full row: the
                // row ends within a gap of the clip edge,
                // so the seam goes under the row.
                let last = card(columns - 1);
                let [a, b] = seam_line_after_segment(last, clip);
                if last.right() + 12.0 < clip.right() {
                    assert_eq!(a.x, last.right() + 6.0, "{physical} @ {scaling}");
                    assert_eq!(a.x, b.x);
                } else {
                    assert_eq!((a.y, b.y), (216.0, 216.0), "{physical} @ {scaling}");
                    assert_eq!((a.x, b.x), (clip.left() + 4.0, clip.right() - 4.0));
                }
                // After a mid-row card (a group ending
                // early): beside it, at the gap centre —
                // the same x the next card's before-seam
                // would take.
                if columns >= 2 {
                    let [a, _] = seam_line_after_segment(card(0), clip);
                    let [before, _] = seam_line_before_segment(card(1), clip);
                    assert_eq!(a.x, before.x, "{physical} @ {scaling}");
                }
            }
        }
    }

    #[test]
    fn batch_reseat_moves_the_whole_batch_as_one_block() {
        let order = ids(&["a", "b", "c", "d", "e"]);
        assert_eq!(
            batch_reseat_order(&order, &ids(&["b", "d"]), Some("e")),
            Some(ids(&["a", "c", "b", "d", "e"]))
        );
        assert_eq!(
            batch_reseat_order(&order, &ids(&["c", "d"]), None),
            Some(ids(&["a", "b", "e", "c", "d"]))
        );
        // Landing back on the standing order is no move.
        assert_eq!(batch_reseat_order(&order, &ids(&["b"]), Some("c")), None);
        assert_eq!(batch_reseat_order(&order, &ids(&["zz"]), Some("c")), None);
    }

    #[test]
    fn centre_drop_needs_a_lone_dragged_card() {
        let cards = vec![
            ("a".to_string(), egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))),
            ("b".to_string(), egui::Rect::from_min_size(egui::pos2(120.0, 0.0), egui::vec2(100.0, 100.0))),
        ];
        let centre = egui::pos2(170.0, 50.0);
        assert_eq!(
            centre_drop_target(&cards, centre, &ids(&["a"])),
            CardDropTarget::Centre("b".to_string())
        );
        assert_eq!(
            centre_drop_target(&cards, centre, &ids(&["a", "c"])),
            CardDropTarget::Seam
        );
        // The card's edge zone is the seam, not the centre.
        assert_eq!(
            centre_drop_target(&cards, egui::pos2(125.0, 50.0), &ids(&["a"])),
            CardDropTarget::Seam
        );
    }

    #[test]
    fn partitioned_list_identity_survives_an_empty_group() {
        let cfg = PartitionedSeamConfig {
            kind: crate::page_ref_state::WorkspaceKind::Other,
            key_prefix: "product-wall:".to_string(),
            fallback: None,
        };
        assert_eq!(cfg.list_of(&None).key, "product-wall:");
        assert_eq!(cfg.list_of(&Some("f1".to_string())).key, "product-wall:f1");
    }
}

/// A fresh primary press landing on a page card: the
/// press-creation half every page wall hand-rolled.
/// Returns (slot, card rect, origin, now) for the caller
/// to seat its PagePress with its own title lookup.
pub(super) fn page_press_hit(
    ui: &egui::Ui,
    rects: &[(usize, egui::Rect)],
) -> Option<(usize, egui::Rect, egui::Pos2, f64)> {
    if !ui.input(|i| i.pointer.primary_pressed()) {
        return None;
    }
    let origin = ui.input(|i| i.pointer.press_origin())?;
    let (idx, rect) = rects.iter().find(|(_, r)| r.contains(origin))?;
    Some((*idx, *rect, origin, ui.input(|i| i.time)))
}

/// Run a page press's long-press gate: Some(slot) on the
/// arming frame, the press retired on cancel. The
/// housekeeping detail / normal rail / presenter rows
/// each hand-rolled.
pub(super) fn page_press_step(
    ui: &egui::Ui,
    press: &mut Option<PagePress>,
) -> Option<usize> {
    let mut cancel = false;
    let mut arm = None;
    if let Some(p) = press {
        match p.gate.update(ui.ctx()) {
            LongPressStep::Keep => {}
            LongPressStep::Cancel => cancel = true,
            LongPressStep::Arm => arm = Some(p.slot),
        }
    }
    if cancel {
        *press = None;
    }
    arm
}

/// Press constructors on the one seat (S5): every wall's
/// press creation block collapses to its identity fields
/// plus the pressed card's geometry -- gate/grab/size are
/// the seat's, written once.
impl DeckPress {
    pub(super) fn new(ids: Vec<String>, title: String, library: bool, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(ids, title, origin, card, now);
        Self { ids: seat.ids, title: seat.title, library, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
}
impl InboxPress {
    pub(super) fn new(ids: Vec<String>, title: String, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(ids, title, origin, card, now);
        Self { ids: seat.ids, title: seat.title, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
}
impl DeckOrderPress {
    pub(super) fn new(ids: Vec<String>, title: String, list: String, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(ids, title, origin, card, now);
        Self { ids: seat.ids, title: seat.title, list, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
    /// The press as the shared seat (the resolve helpers
    /// read the seat shape only).
    pub(super) fn seat(&self) -> CardDragSeat {
        CardDragSeat {
            ids: self.ids.clone(),
            title: self.title.clone(),
            gate: self.gate,
            grab: self.grab,
            size: self.size,
        }
    }
}
impl IndexPress {
    pub(super) fn new(ids: Vec<String>, title: String, folder: Option<String>, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(ids, title, origin, card, now);
        Self { ids: seat.ids, title: seat.title, folder, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
}
impl EntryPress {
    pub(super) fn new(pos: usize, positions: Vec<usize>, title: String, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(Vec::new(), title, origin, card, now);
        Self { pos, positions, title: seat.title, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
}
impl PagePress {
    pub(super) fn new(slot: usize, title: String, origin: egui::Pos2, card: egui::Rect, now: f64) -> Self {
        let seat = CardDragSeat::new(Vec::new(), title, origin, card, now);
        Self { slot, title: seat.title, gate: seat.gate, grab: seat.grab, size: seat.size }
    }
}

/// One gate's housekeeping step, for presses that keep
/// their own record shape (entry / index / order): the
/// caller retires its press on Cancel and spends Arm on
/// its payload. The step machine itself lives here once.
pub(super) fn gate_housekeep(ui: &egui::Ui, gate: Option<&mut LongPressGate>) -> DragSeatStep {
    match gate {
        None => DragSeatStep::Keep,
        Some(gate) => match gate.update(ui.ctx()) {
            LongPressStep::Keep => DragSeatStep::Keep,
            LongPressStep::Cancel => DragSeatStep::Cancel,
            LongPressStep::Arm => DragSeatStep::Arm,
        },
    }
}

// ---------------------------------------------------------------------
// Drag-float seats (user ruling 2026-12-21 11:55): the long-press
// drag stops being a bare frame — the card itself floats, faded,
// under the pointer (paint_drag_float), a placeholder slot opens
// where it will land and the other cards shift aside to make room
// (drag_placeholder_order + paint_drag_placeholder + DragShiftAnim).
// One shared seat: a wall only wires its geometry, its dragged set
// and each card's DragFloatFace; it never hand-rolls the float,
// the placeholder or the shift easing again.
//
// Wiring recipe for a wall (lines B/C/D):
//   1. While armed, resolve the seat as today (drag_seam_target /
//      flat_seam_before / deck_drag_target ...) -> (group, before).
//   2. Render each group in drag_placeholder_order(group_ids,
//      dragged_ids, before-if-this-is-the-target-group) order:
//      Some(id) = that card, None = allocate the card-size slot and
//      paint_drag_placeholder into it. ONLY the target group gets
//      the placeholder order; the source group (when the target is
//      another group) renders group-minus-dragged — the dragged
//      cards themselves are not rendered in the wall at all while
//      armed (the float carries them), which is what opens the
//      room the others shift into.
//   3. Shift animation: keep one DragShiftAnim per wall (App-held
//      beside the press, or in the wall state). Each frame, for
//      each rendered card, FIRST allocate its layout slot as usual
//      (the placeholder order already moved it), THEN ask
//      `let off = anim.offset(ui.ctx(), &id, layout_rect, now);`
//      and paint the card translated by `off` — recommended: wrap
//      the card in a child Ui whose painter is translated, i.e.
//      allocate the slot, then
//      `ui.scope_builder(egui::UiBuilder::new().max_rect(layout_rect.translate(off)), |ui| card(ui))`
//      or, where the card fn takes the wall Ui directly, paint it
//      into a translated rect and translate its interact rect the
//      same way. Do NOT feed `off` back into layout / seat
//      resolution: seats resolve on layout rects, the offset is
//      paint-only, or the seam chases its own animation. Call
//      `anim.clear()` when the drag ends (drop or cancel) and when
//      the wall's identity changes; a card first seen mid-drag
//      starts at rest (no fly-in from nowhere).
//   4. Paint the float LAST (topmost), at drag_ghost_rect(pos,
//      grab, size, clip) with the pressed card's DragFloatFace and
//      the dragged count. `size` should be the whole card's size;
//      a cover-only size still paints (cover shrinks to leave the
//      title row), but the whole card is the ruling's form.
// ---------------------------------------------------------------------

/// The floating card's face: everything paint_drag_float
/// needs to paint the pressed card itself, captured at
/// press time (the press records title/grab/size today;
/// the face rides beside them). `cover` / `cover_page` /
/// `cover_lang` / `cover_presentation` carry StdCard's
/// exact semantics — the float paints through the same
/// cover seat (cards.rs paint_std_cover_at), never a
/// second texture path. `tags` is the card's own
/// CardTags (草稿/语言/页数/缺译 with their status
/// colours, painted in card_tags' order); `extra_tags`
/// are the wall's caller chips after them (复核标 and
/// kin), already localized, painted in the gray pair.
#[derive(Clone, Default)]
pub(super) struct DragFloatFace {
    pub(super) title: String,
    pub(super) cover: String,
    pub(super) cover_page: usize,
    pub(super) cover_lang: Option<String>,
    pub(super) cover_presentation: Option<String>,
    pub(super) tags: CardTags,
    pub(super) extra_tags: Vec<String>,
}

/// The float's opacity (user ruling 2026-12-21: 减淡悬浮):
/// the whole card — cover texture, fills, border, title,
/// pills — at ~0.72. Reached per-colour (cards.rs `faded`
/// + the cover's texture tint), never Ui::set_opacity:
/// that mutates the caller's shared Ui and would leak
/// into whatever the wall paints after the float.
pub(super) const DRAG_FLOAT_OPACITY: f32 = 0.72;

impl App {
    /// Paint the dragged card itself, faded and floating,
    /// at `rect` (the whole card's rect — see the wiring
    /// recipe above): soft layered shadow, the stack
    /// outlines + count badge when `count > 1`, card fill,
    /// the real cover through the shared cover seat,
    /// title, tag pills, accent border, radius 6. An empty
    /// cover paints the placeholder ground with the title
    /// centred in the cover area — never a bare frame.
    /// Paint-only: allocates nothing, senses nothing; the
    /// wall paints it last so it rides above the cards it
    /// passes over. The count badge alone stays opaque —
    /// it is the one glyph that must read at a glance.
    pub(super) fn paint_drag_float(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        face: &DragFloatFace,
        count: usize,
    ) {
        let painter = ui.painter();
        let opacity = DRAG_FLOAT_OPACITY;
        // Shadow: egui has no blur on a rect, so three
        // offset rounded rects at falling alpha stand in
        // for one soft shadow — restrained, straight down.
        for (dy, alpha) in [(10.0, 0.10), (6.0, 0.12), (3.0, 0.14)] {
            painter.rect_filled(
                rect.translate(egui::vec2(0.0, dy)),
                CARD_RADIUS as f32,
                faded(egui::Color32::BLACK, alpha),
            );
        }
        // Stack: one or two same-shape outlines peeking out
        // behind the top card (4px / 8px up-right), fainter
        // than the card itself.
        if count > 1 {
            for i in (1..=count.saturating_sub(1).min(2)).rev() {
                let off = 4.0 * i as f32;
                let behind = rect.translate(egui::vec2(off, -off));
                painter.rect_filled(
                    behind,
                    CARD_RADIUS as f32,
                    faded(palette_color(CARD_BG), opacity * 0.55),
                );
                painter.rect_stroke(
                    behind,
                    CARD_RADIUS as f32,
                    egui::Stroke::new(
                        CARD_STROKE_W,
                        faded(palette_color(CARD_BORDER), opacity),
                    ),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // The card body.
        painter.rect_filled(
            rect,
            CARD_RADIUS as f32,
            faded(palette_color(CARD_BG), opacity),
        );
        // Cover: the standard card's 16:9 slot, shrunk
        // only when the rect is too short to leave a title
        // row under it (a cover-only press size).
        let cover_h = (rect.width() * 9.0 / 16.0)
            .min((rect.height() - 46.0).max(rect.height() * 0.45))
            .max(0.0);
        let cover_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), cover_h));
        self.paint_std_cover_at(
            ui,
            cover_rect,
            &face.cover,
            face.cover_page,
            face.cover_lang.as_deref(),
            face.cover_presentation.as_deref(),
            opacity,
            Some(&face.title),
        );
        let painter = ui.painter();
        // Title: the standard card's 13px strong title,
        // one line, clipped to the card's inner width.
        let title_y = rect.top() + cover_h + 11.0;
        let inner_left = rect.left() + 12.0;
        let inner_right = rect.right() - 12.0;
        if title_y + 16.0 <= rect.bottom() && inner_right > inner_left {
            let color = faded(palette_color(TEXT_MAIN), opacity);
            let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
            let g = painter.layout_no_wrap(face.title.clone(), font, color);
            painter
                .with_clip_rect(painter.clip_rect().intersect(egui::Rect::from_min_max(
                    egui::pos2(inner_left, title_y),
                    egui::pos2(inner_right, rect.bottom()),
                )))
                .galley(egui::pos2(inner_left, title_y), g, color);
        }
        // Tag pills: the standard card's chip form (11px
        // text, 2px/7px padding, 4px radius, 20px tall),
        // card_tags' order and status colours, then the
        // wall's extra chips in the gray pair; one row,
        // stopping at the card edge rather than painting
        // a cut pill.
        let tags_y = title_y + 22.0;
        if tags_y + 20.0 <= rect.bottom() - 4.0 {
            let gray = (palette_color(CHIP_GRAY_FG), palette_color(CHIP_GRAY_BG));
            let mut pills: Vec<(String, egui::Color32, egui::Color32)> = Vec::new();
            let t = &face.tags;
            if t.draft && t.show_draft {
                pills.push((
                    tr("草稿").to_string(),
                    palette_color(CHIP_ORANGE_FG),
                    palette_color(CHIP_ORANGE_BG),
                ));
            }
            if !t.lang_pages.is_empty() {
                for (lang, count) in &t.lang_pages {
                    pills.push((lang_display_name(lang), gray.0, gray.1));
                    if t.show_pages {
                        if let Some(n) = count {
                            pills.push((
                                craft_i18n::fmt(tr("{n} 页"), &[("n", &n.to_string())]),
                                gray.0,
                                gray.1,
                            ));
                        }
                    }
                }
            } else {
                if !t.language.is_empty() {
                    pills.push((lang_display_name(&t.language), gray.0, gray.1));
                }
                if t.show_pages {
                    if let Some(n) = t.pages {
                        if n > 0 {
                            pills.push((
                                craft_i18n::fmt(tr("{n} 页"), &[("n", &n.to_string())]),
                                gray.0,
                                gray.1,
                            ));
                        }
                    }
                }
            }
            if t.missing {
                pills.push((tr("备用语言").to_string(), gray.0, gray.1));
            }
            for tag in &face.extra_tags {
                pills.push((tag.clone(), gray.0, gray.1));
            }
            let font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
            let mut x = inner_left;
            for (tag, fg0, bg0) in &pills {
                let fg = faded(*fg0, opacity);
                let g = painter.layout_no_wrap(tag.clone(), font.clone(), fg);
                let w = g.size().x + 14.0;
                if x + w > inner_right {
                    break;
                }
                let pill = egui::Rect::from_min_size(egui::pos2(x, tags_y), egui::vec2(w, 20.0));
                painter.rect_filled(pill, 4.0, faded(*bg0, opacity));
                painter.galley(
                    egui::pos2(pill.min.x + 7.0, pill.center().y - g.size().y / 2.0),
                    g,
                    fg,
                );
                x += w + 8.0;
            }
        }
        // Border last, over the cover's flush edges: the
        // accent at float opacity, the standing 1.5px.
        painter.rect_stroke(
            rect,
            CARD_RADIUS as f32,
            egui::Stroke::new(CARD_STROKE_W, faded(ACCENT, opacity)),
            egui::StrokeKind::Inside,
        );
        // Count badge: accent disc + white N at the top
        // right corner, opaque (see the fn doc).
        if count > 1 {
            let center = rect.right_top() + egui::vec2(-2.0, -2.0);
            let radius = if count < 10 { 11.0 } else { 13.0 };
            painter.circle_filled(center, radius, ACCENT);
            let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
            let g = painter.layout_no_wrap(
                count.to_string(),
                font,
                egui::Color32::WHITE,
            );
            painter.galley(
                center - g.size() / 2.0,
                g,
                egui::Color32::WHITE,
            );
        }
    }
}

/// The placeholder slot a dragged card will land in: the
/// card's own size and radius, a faint hover ground and a
/// dashed accent border — the seat reads as "the card
/// goes here" from the empty slot itself, so no text
/// rides it (a 「放这里」 label would shout over the wall
/// the user is aiming across). Paint-only; the wall
/// allocates the slot in the placeholder order and paints
/// this into the allocated rect.
pub(super) fn paint_drag_placeholder(ui: &mut egui::Ui, rect: egui::Rect) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CARD_RADIUS as f32,
        faded(palette_color(HOVER_BG), 0.6),
    );
    dashed_card_border(
        painter,
        rect,
        CARD_RADIUS as f32,
        faded(ACCENT, 0.55),
        CARD_STROKE_W,
    );
}

/// The display order of one group while a drag hovers it:
/// the dragged cards removed, then `dragged.len()`
/// placeholder slots (None) inserted in front of `before`
/// (None = the group's end) — the room the wall opens for
/// the landing, in the order it renders. `before` naming
/// a dragged card itself, or no card of the group, lands
/// the placeholders at the group's end (the seam resolve
/// can name the dragged card's own successor seat; the
/// end is the honest reading of a seat that no longer
/// stands in the group). Call this for the TARGET group
/// only: the source group, when the target is elsewhere,
/// renders group-minus-dragged with no placeholders (see
/// the wiring recipe above) — one call cannot tell
/// "append here" from "the target is another group", and
/// the wall knows which group it resolved.
pub(super) fn drag_placeholder_order(
    group: &[String],
    dragged: &[String],
    before: Option<&str>,
) -> Vec<Option<String>> {
    let rest: Vec<&String> = group
        .iter()
        .filter(|id| !dragged.iter().any(|d| d == *id))
        .collect();
    let at = match before {
        Some(bid) if !dragged.iter().any(|d| d == bid) => rest
            .iter()
            .position(|id| id.as_str() == bid)
            .unwrap_or(rest.len()),
        _ => rest.len(),
    };
    let mut out: Vec<Option<String>> =
        rest[..at].iter().map(|id| Some((*id).clone())).collect();
    out.extend(std::iter::repeat_with(|| None).take(dragged.len()));
    out.extend(rest[at..].iter().map(|id| Some((*id).clone())));
    out
}

/// How long a shifted card takes to slide into its new
/// slot: ~150ms, ease-out — quick enough to track the
/// pointer's seat changes, slow enough to read as cards
/// making room rather than teleporting.
pub(super) const DRAG_SHIFT_SECS: f64 = 0.150;

/// The shift easing, pure: ease-out cubic over t in
/// [0, 1] (clamped) — fast off the mark, settling into
/// the slot. egui's animate_value_with_time was not used:
/// it keys on an Id and eases a scalar toward a target,
/// while a shift is a 2D slide that must retarget
/// mid-flight from wherever the card currently stands
/// (the seat can change again inside 150ms); owning the
/// from/to/start triple is the smaller, exact mechanism.
pub(super) fn drag_shift_ease(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - (1.0 - t).powi(3)) as f32
}

/// The paint offset of a card sliding from `from` to `to`
/// (layout positions), `start`ed at `start`, read at
/// `now`, pure: at/before the start the card still stands
/// at `from` (offset = from - to), at/after
/// start + DRAG_SHIFT_SECS it has arrived (offset zero),
/// between, the eased remainder.
pub(super) fn drag_shift_offset_at(
    from: egui::Pos2,
    to: egui::Pos2,
    start: f64,
    now: f64,
) -> egui::Vec2 {
    if now >= start + DRAG_SHIFT_SECS {
        return egui::Vec2::ZERO;
    }
    let t = if now <= start {
        0.0
    } else {
        (now - start) / DRAG_SHIFT_SECS
    };
    (from - to) * (1.0 - drag_shift_ease(t))
}

/// The shift-animation seat: remembers each card's layout
/// position, and when the placeholder order moves a card
/// to a new layout rect, slides its painting from where
/// it stood to the new slot over DRAG_SHIFT_SECS. One
/// per wall; `clear` on drag end / wall change. See the
/// wiring recipe at the top of this section for how a
/// wall applies the returned offset (paint-only, never
/// fed back into layout or seat resolution).
#[derive(Clone, Default)]
pub(super) struct DragShiftAnim {
    cards: std::collections::HashMap<String, ShiftSlide>,
}

#[derive(Clone, Copy)]
struct ShiftSlide {
    from: egui::Pos2,
    to: egui::Pos2,
    start: f64,
}

impl DragShiftAnim {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Forget every card: the next sighting of each card
    /// starts at rest in its layout slot.
    pub(super) fn clear(&mut self) {
        self.cards.clear();
    }

    /// The temp-data seat for faces that keep no anim
    /// state of their own (the dragfloat.rs walls): one
    /// shared anim rides egui temp data; ids are the
    /// faces' card ids, unique per wall in practice, and
    /// a stale entry only ever starts a card at rest.
    pub(super) fn offset_temp(
        ctx: &egui::Context,
        id: &str,
        layout_rect: egui::Rect,
        now: f64,
    ) -> egui::Vec2 {
        let key = egui::Id::new("drag-shift-anim");
        let mut anim = ctx
            .data_mut(|d| d.get_temp::<DragShiftAnim>(key))
            .unwrap_or_default();
        let off = anim.offset(ctx, id, layout_rect, now);
        ctx.data_mut(|d| d.insert_temp(key, anim));
        off
    }

    /// The paint offset for card `id` whose layout rect
    /// this frame is `layout_rect`, read at `now` (the
    /// frame time, ui.input(|i| i.time)). First sighting
    /// and an unmoved card return zero. A layout move
    /// starts a slide from the card's current visual
    /// position — mid-slide included, so a seat change
    /// inside the 150ms retargets smoothly instead of
    /// snapping back to the slide's origin. While any
    /// slide this call touches is running, a repaint is
    /// requested so the slide plays out without pointer
    /// movement.
    pub(super) fn offset(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        layout_rect: egui::Rect,
        now: f64,
    ) -> egui::Vec2 {
        let target = layout_rect.min;
        let slide = self.cards.entry(id.to_string()).or_insert(ShiftSlide {
            from: target,
            to: target,
            start: now,
        });
        if slide.to.distance(target) > 0.5 {
            // Retarget from where the card visually stands
            // right now, not from the old slide's origin.
            let visual = slide.to + drag_shift_offset_at(slide.from, slide.to, slide.start, now);
            slide.from = visual;
            slide.to = target;
            slide.start = now;
        }
        let off = drag_shift_offset_at(slide.from, slide.to, slide.start, now);
        if off != egui::Vec2::ZERO {
            ctx.request_repaint();
        } else {
            // Arrived: stand at rest so a later move slides
            // from the slot, not from a stale origin.
            slide.from = slide.to;
        }
        off
    }
}

#[cfg(test)]
mod drag_float_tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn order(v: &[Option<&str>]) -> Vec<Option<String>> {
        v.iter().map(|o| o.map(|s| s.to_string())).collect()
    }

    #[test]
    fn placeholder_order_single_drag_forward_and_back() {
        let group = ids(&["a", "b", "c", "d"]);
        // Dragging b in front of d: b leaves its slot, the
        // placeholder opens before d, c shifts back.
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b"]), Some("d")),
            order(&[Some("a"), Some("c"), None, Some("d")])
        );
        // Dragging c in front of a: placeholder at the head.
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["c"]), Some("a")),
            order(&[None, Some("a"), Some("b"), Some("d")])
        );
        // Hovering its own successor seat: the placeholder
        // stands where the card already stood.
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b"]), Some("c")),
            order(&[Some("a"), None, Some("c"), Some("d")])
        );
    }

    #[test]
    fn placeholder_order_multi_drag_opens_one_slot_each() {
        let group = ids(&["a", "b", "c", "d", "e"]);
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b", "d"]), Some("e")),
            order(&[Some("a"), Some("c"), None, None, Some("e")])
        );
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b", "d"]), None),
            order(&[Some("a"), Some("c"), Some("e"), None, None])
        );
    }

    #[test]
    fn placeholder_order_cross_group_target_and_source() {
        // Target group: the dragged cards are not members,
        // the placeholders still open at the seat.
        let target = ids(&["x", "y", "z"]);
        assert_eq!(
            drag_placeholder_order(&target, &ids(&["b", "d"]), Some("y")),
            order(&[Some("x"), None, None, Some("y"), Some("z")])
        );
        assert_eq!(
            drag_placeholder_order(&target, &ids(&["b"]), None),
            order(&[Some("x"), Some("y"), Some("z"), None])
        );
        // Source group while the target is elsewhere: the
        // wall renders group-minus-dragged only (the
        // documented caller pattern) — no placeholder is
        // opened in a group the drag has left.
        let source = ids(&["a", "b", "c", "d"]);
        let dragged = ids(&["b", "d"]);
        let rendered: Vec<&String> = source
            .iter()
            .filter(|id| !dragged.contains(id))
            .collect();
        assert_eq!(rendered, vec![&"a".to_string(), &"c".to_string()]);
    }

    #[test]
    fn placeholder_order_before_missing_or_dragged_lands_at_end() {
        let group = ids(&["a", "b", "c"]);
        // before names no card of the group.
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b"]), Some("zz")),
            order(&[Some("a"), Some("c"), None])
        );
        // before names the dragged card itself.
        assert_eq!(
            drag_placeholder_order(&group, &ids(&["b"]), Some("b")),
            order(&[Some("a"), Some("c"), None])
        );
        // No drag: the group renders as itself.
        assert_eq!(
            drag_placeholder_order(&group, &[], Some("b")),
            order(&[Some("a"), Some("b"), Some("c")])
        );
    }

    #[test]
    fn shift_ease_endpoints_midpoint_and_clamp() {
        assert_eq!(drag_shift_ease(0.0), 0.0);
        assert_eq!(drag_shift_ease(1.0), 1.0);
        // Ease-out cubic midpoint: 1 - 0.5^3.
        assert!((drag_shift_ease(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(drag_shift_ease(-1.0), 0.0);
        assert_eq!(drag_shift_ease(2.0), 1.0);
    }

    #[test]
    fn shift_offset_start_midpoint_timeout() {
        let from = egui::pos2(0.0, 0.0);
        let to = egui::pos2(120.0, 0.0);
        // At (and before) the start: still standing at from.
        assert_eq!(
            drag_shift_offset_at(from, to, 10.0, 10.0),
            egui::vec2(-120.0, 0.0)
        );
        assert_eq!(
            drag_shift_offset_at(from, to, 10.0, 9.0),
            egui::vec2(-120.0, 0.0)
        );
        // Midpoint of the 150ms: 87.5% of the way there.
        let mid = drag_shift_offset_at(from, to, 10.0, 10.0 + DRAG_SHIFT_SECS / 2.0);
        assert!((mid.x - (-15.0)).abs() < 1e-3, "mid offset {mid:?}");
        assert_eq!(mid.y, 0.0);
        // At and past the timeout: arrived, zero offset.
        assert_eq!(
            drag_shift_offset_at(from, to, 10.0, 10.0 + DRAG_SHIFT_SECS),
            egui::Vec2::ZERO
        );
        assert_eq!(
            drag_shift_offset_at(from, to, 10.0, 11.0),
            egui::Vec2::ZERO
        );
    }
}
