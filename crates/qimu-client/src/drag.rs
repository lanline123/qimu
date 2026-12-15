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

#[derive(Clone)]
pub(super) struct EntryPress {
    pub(super) pos: usize,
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
    let accent = egui::Stroke::new(2.0, palette_color(ACCENT));
    // Inset from the clip edge (user ruling 2026-12-15):
    // the first card's seam line never hugs the wall's
    // left edge, where it was hard to aim at.
    let x = (rect.left() - 6.0).max(clip.left() + 4.0);
    let top = egui::pos2(x, rect.top() + 2.0);
    let bottom = egui::pos2(x, rect.bottom() - 2.0);
    painter.line_segment([top, bottom], accent);
    if located {
        paint_seam_endpoints(painter, top, bottom);
    }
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
    let accent = egui::Stroke::new(2.0, palette_color(ACCENT));
    let (a, b) = if rect.right() + 12.0 < clip.right() {
        let x = rect.right() + 6.0;
        (
            egui::pos2(x, rect.top() + 2.0),
            egui::pos2(x, rect.bottom() - 2.0),
        )
    } else {
        let y = rect.bottom() + 6.0;
        (
            egui::pos2(clip.left() + 4.0, y),
            egui::pos2(clip.right() - 4.0, y),
        )
    };
    painter.line_segment([a, b], accent);
    if located {
        paint_seam_endpoints(painter, a, b);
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
    if !ui.input(|i| i.pointer.primary_released()) {
        return None;
    }
    let origin = ui.input(|i| i.pointer.press_origin())?;
    let release = ui.input(|i| i.pointer.interact_pos())?;
    let clip = ui.clip_rect();
    if !clip.contains(origin) || !clip.contains(release) {
        return None;
    }
    if origin.distance(release) > 6.0 {
        return None;
    }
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
    if !ui.clip_rect().contains(pos) {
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
) {
    if slots.is_empty() {
        empty_seam_seat(ui, empty_area, list, target);
        return;
    }
    let card_rects: Vec<egui::Rect> = slots.iter().map(|(_, r)| *r).collect();
    // The band widens 12px on every side (user ruling
    // 2026-12-15): the first card's left seam and the
    // last card's right seam get the same hit room the
    // card gaps between cards already had.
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
    if let Some(pos) = gap_click_pos(ui, &card_rects) {
        if in_band(pos) {
            if let Some(list) = &list {
                let seam = deck_drag_target(slots, pos);
                target.activate_seam(crate::page_ref_state::SeamAnchor {
                    list: list.clone(),
                    before: seam
                        .checked_sub(1)
                        .and_then(|i| ids.get(i).cloned()),
                    after: ids.get(seam).cloned(),
                });
            }
        }
    }
    let clip = ui.clip_rect();
    let located = match target.current() {
        crate::page_ref_state::ActivationTarget::Seam(anchor)
            if list.as_ref() == Some(&anchor.list) =>
        {
            Some(seam_slot_of(ids, &anchor.before, &anchor.after))
        }
        _ => None,
    };
    if let Some(seam) = located {
        paint_grid_seam(ui.painter(), slots, seam, clip, true);
    } else if let Some(pos) = gap_hover_pos(ui, &card_rects) {
        if in_band(pos) {
            let seam = deck_drag_target(slots, pos);
            paint_grid_seam(ui.painter(), slots, seam, clip, false);
        }
    }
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
) {
    let (Some(area), Some(list)) = (empty_area, list) else {
        return;
    };
    if let Some(pos) = gap_click_pos(ui, &[]) {
        if area.contains(pos) {
            target.activate_seam(crate::page_ref_state::SeamAnchor {
                list: list.clone(),
                before: None,
                after: None,
            });
        }
    }
    let located = matches!(
        target.current(),
        crate::page_ref_state::ActivationTarget::Seam(anchor)
            if anchor.list == list
    );
    let hover = gap_hover_pos(ui, &[]).is_some_and(|pos| area.contains(pos));
    if located || hover {
        let y = area.center().y;
        let a = egui::pos2(area.left() + 4.0, y);
        let b = egui::pos2(area.right() - 4.0, y);
        ui.painter().line_segment(
            [a, b],
            egui::Stroke::new(2.0, palette_color(ACCENT)),
        );
        if located {
            paint_seam_endpoints(ui.painter(), a, b);
        }
    }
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
    painter.line_segment([a, b], egui::Stroke::new(2.0, palette_color(ACCENT)));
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
) {
    if slots.is_empty() {
        empty_seam_seat(ui, empty_area, list, target);
        return;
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
    if let Some(pos) = gap_click_pos(ui, &card_rects) {
        if in_band(pos) {
            if let Some(list) = &list {
                let seam = column_seam_slot(slots, pos);
                target.activate_seam(crate::page_ref_state::SeamAnchor {
                    list: list.clone(),
                    before: seam
                        .checked_sub(1)
                        .and_then(|i| ids.get(i).cloned()),
                    after: ids.get(seam).cloned(),
                });
            }
        }
    }
    let clip = ui.clip_rect();
    let located = match target.current() {
        crate::page_ref_state::ActivationTarget::Seam(anchor)
            if list.as_ref() == Some(&anchor.list) =>
        {
            Some(seam_slot_of(ids, &anchor.before, &anchor.after))
        }
        _ => None,
    };
    if let Some(seam) = located {
        paint_column_seam(ui.painter(), slots, seam, clip, true);
    } else if let Some(pos) = gap_hover_pos(ui, &card_rects) {
        if in_band(pos) {
            let seam = column_seam_slot(slots, pos);
            paint_column_seam(ui.painter(), slots, seam, clip, false);
        }
    }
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
