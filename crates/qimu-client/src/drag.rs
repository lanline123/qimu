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

/// Drag payload for moving a module version onto another version
/// as the explicit merge subject/source gesture in the canonical #31 UI.
#[derive(Clone)]
pub(super) struct ModuleVersionDrag {
    pub(super) module_id: String,
    pub(super) version_id: String,
}

/// Drag-and-drop payload for the content wall's card drag: the
/// unit ids being dragged, in display order (see
/// `App::content_wall`). A separate payload type from
/// FolderDrag, so the two drags can never read each other.
#[derive(Clone)]
pub(super) struct CardDrag {
    pub(super) ids: Vec<String>,
}

/// Drag-and-drop payload for a #31 page wall card dragged out
/// to the sidebar folder tree (user ruling 2026-12-02): the
/// block and shown version the press started in, and the page
/// entity being carried. Set when the wall's long-press drag
/// arms (the PagePress in `App::unit_thumbs_ui`) and consumed
/// by the folder tree, exactly the CardDrag division of labour
/// — a separate payload type from CardDrag, whose ids name
/// whole blocks, so a page drag and a block drag can never
/// read each other. `slot` is the display slot the press
/// started on; it addresses the shown version's sequence at
/// press time and is only used for the source frame's
/// selection fix-up after the move (the move itself names
/// the page by entity id).
#[derive(Clone)]
pub(super) struct PageFolderDrag {
    pub(super) unit_id: String,
    pub(super) version_id: String,
    pub(super) page_id: String,
    pub(super) slot: usize,
}

/// One in-progress press on a content-wall card, tracked by
/// `App::content_wall` — the folder tree's FolderPress pattern
/// applied to cards (user ruling 2026-11-25): the press must
/// rest for LONG_PRESS_SECS within
/// FOLDER_PRESS_MOVE_TOLERANCE before the drag arms, so plain
/// clicks and scroll starts never become drags. `ids` is the
/// dragged set in display order — the deck bar's effective
/// selection (multi when non-empty, else the single selection)
/// when the pressed card belongs to it, the pressed card alone
/// otherwise. `grab` is the pointer's offset from the pressed
/// card's top-left corner, so the ghost keeps the same grip;
/// `size` is the pressed card's size, which the ghost wears.
#[derive(Clone)]
pub(super) struct CardPress {
    pub(super) ids: Vec<String>,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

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
/// card_drag_move performs through /v1/units/move for
/// blocks. No DragAndDrop payload rides along — nothing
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

/// Drag-and-drop payload for a #105 rail card drag: the
/// RailDrag the press carries, in the one-payload-type-per-
/// drag discipline of CardDrag / PageFolderDrag. Nothing
/// outside the light consumes it today — the stage, the
/// language modules, the cross groups and the unbind zone
/// all render inside light_ui, so the resolve there reads
/// the press state itself; the payload exists so the rail
/// drag lives in the same DragAndDrop discipline as every
/// wall drag (set at the arm, kept warm every frame, its
/// presence the armed drag's public fact).
#[derive(Clone)]
pub(super) struct RailCardDrag {
    pub(super) drag: RailDrag,
}

/// What a #105 rail drag carries (user ruling 2026-12-03:
/// the rail's cards run the standard drag program — one
/// press type, the shared gate, the shared ghost — and the
/// bespoke pair of rail-only press types is retired). The two
/// kinds are the rail's two card families; every drop
/// semantic they name is the one the retired presses
/// settled, unchanged.
#[derive(Clone)]
pub(super) enum RailDrag {
    /// A language-module page card (or a cross-source card
    /// pressed on its body): the drag-bind payload — the
    /// anchor (from) page and this card's page, snapshotted
    /// at press time, because paging is impossible while the
    /// pointer is held and the drop must land on the anchor
    /// the drag started from even if the light state is
    /// refreshed mid-gesture. `bound` marks a press on an
    /// already-bound card — that drag's only live target is
    /// the unbind zone at the rail's foot; an unbound card's
    /// drag targets the stage and its own language's module.
    /// `occupied` rides along so the drop can promise a
    /// re-bind （改绑） instead of a fresh bind.
    Bind {
        from_version_id: String,
        from_slot: i64,
        to_version_id: String,
        to_slot: i64,
        lang: String,
        bound: bool,
        occupied: bool,
    },
    /// A cross-source bound card pressed on its cover: the
    /// drag carries ONE binding row between the cross-source
    /// language groups of the rail — a release over another
    /// group (or that language's module) re-binds the row to
    /// that group （换绑： the row's language attribution is
    /// rewritten), a release inside its own group re-orders
    /// it among the group's rows. The anchor cannot change
    /// mid-gesture, so the row id and its group at press time
    /// are the whole payload; the drop is resolved against
    /// the group geometry the frame collected. `group` is
    /// the row's effective group at press time (its
    /// attribution, falling back to the bound page's own
    /// language).
    Cross {
        binding_id: String,
        group: String,
        to_version_id: String,
        to_slot: i64,
    },
}

/// One in-progress press on a #105 rail card, tracked by
/// light_ui — the CardPress pattern on the shared
/// LongPressGate: the press must rest for LONG_PRESS_SECS
/// within FOLDER_PRESS_MOVE_TOLERANCE before the drag arms,
/// so plain clicks and scroll starts never become drags; an
/// unarmed release is the card's ordinary click. `title` /
/// `grab` / `size` record the pressed card's real title,
/// grip and size at press time, so the drag's ghost wears
/// the shared paint_drag_ghost form at the card's own size,
/// exactly as on the walls.
#[derive(Clone)]
pub(super) struct RailPress {
    pub(super) drag: RailDrag,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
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
) {
    let accent = egui::Stroke::new(2.0, palette_color(ACCENT));
    match before {
        Some(bid) => {
            if let Some((_, _, r)) = card_rects.iter().find(|(id, _, _)| id == bid) {
                let x = (r.left() - 6.0).max(clip.left() + 1.0);
                painter.line_segment(
                    [
                        egui::pos2(x, r.top() + 2.0),
                        egui::pos2(x, r.bottom() - 2.0),
                    ],
                    accent,
                );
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
                if r.right() + 12.0 < clip.right() {
                    let x = r.right() + 6.0;
                    painter.line_segment(
                        [
                            egui::pos2(x, r.top() + 2.0),
                            egui::pos2(x, r.bottom() - 2.0),
                        ],
                        accent,
                    );
                } else {
                    let y = r.bottom() + 6.0;
                    painter.line_segment(
                        [
                            egui::pos2(clip.left() + 4.0, y),
                            egui::pos2(clip.right() - 4.0, y),
                        ],
                        accent,
                    );
                }
            } else if let Some((_, r)) = empty_rects.iter().find(|(f, _)| f == folder) {
                painter.rect_stroke(
                    *r,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(ACCENT)),
                    egui::StrokeKind::Inside,
                );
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
) {
    let accent = egui::Stroke::new(2.0, palette_color(ACCENT));
    let x = (rect.left() - 6.0).max(clip.left() + 1.0);
    painter.line_segment(
        [
            egui::pos2(x, rect.top() + 2.0),
            egui::pos2(x, rect.bottom() - 2.0),
        ],
        accent,
    );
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
) {
    let accent = egui::Stroke::new(2.0, palette_color(ACCENT));
    if rect.right() + 12.0 < clip.right() {
        let x = rect.right() + 6.0;
        painter.line_segment(
            [
                egui::pos2(x, rect.top() + 2.0),
                egui::pos2(x, rect.bottom() - 2.0),
            ],
            accent,
        );
    } else {
        let y = rect.bottom() + 6.0;
        painter.line_segment(
            [
                egui::pos2(clip.left() + 4.0, y),
                egui::pos2(clip.right() - 4.0, y),
            ],
            accent,
        );
    }
}
