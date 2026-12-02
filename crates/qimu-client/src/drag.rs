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

/// Drag-and-drop payload for the content wall's card drag: the
/// unit ids being dragged, in display order (see
/// `App::content_wall`). A separate payload type from
/// FolderDrag, so the two drags can never read each other.
#[derive(Clone)]
pub(super) struct CardDrag {
    pub(super) ids: Vec<String>,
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
#[derive(Clone)]
pub(super) struct PagePress {
    pub(super) slot: usize,
    pub(super) gate: LongPressGate,
}

/// One in-progress press on a #101 history (version) card: the
/// card's key ("working" or a version id) and its long-press
/// gate. Same convergence ruling as PagePress — the version
/// card's drag arms on the shared rest, not on movement.
#[derive(Clone)]
pub(super) struct VhPress {
    pub(super) key: String,
    pub(super) gate: LongPressGate,
}

/// One in-progress press on a #105 language-module page card
/// (drag-bind design, 2026-12-01): the press must rest for
/// LONG_PRESS_SECS within the shared tolerance before the drag
/// arms — an unarmed release is the card's ordinary click
/// (point-bind), exactly the #31 wall's press discipline. The
/// anchor (from) is snapshotted at press time: paging is
/// impossible while the pointer is held, and the drop must
/// land on the anchor the drag started from even if the light
/// state is refreshed mid-gesture. `bound` marks a press on an
/// already-bound card — that drag's only live target is the
/// unbind zone at the rail's foot; an unbound card's drag
/// targets the stage and its own language's module. `occupied`
/// rides along so the hover copy can promise a re-bind
/// (改绑) instead of a fresh bind. `grab` / `cover_size` shape
/// the thumbnail ghost, which wears the source cover's size
/// and grip (the #31 wall ghost's form).
#[derive(Clone)]
pub(super) struct BindPress {
    pub(super) from_version_id: String,
    pub(super) from_slot: i64,
    pub(super) to_version_id: String,
    pub(super) to_slot: i64,
    pub(super) lang: String,
    pub(super) bound: bool,
    pub(super) occupied: bool,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) cover_size: egui::Vec2,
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
            paint_press_charge(ctx, self.origin, ((now - self.since) / LONG_PRESS_SECS) as f32);
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            LongPressStep::Keep
        }
    }
}

/// Charge feedback for a pending long-press (discoverability,
/// user ruling 2026-12-02: the trigger stays the silent 0.25s
/// rest, but the rest now shows itself). While a gate is still
/// charging, a small ring floats just below-right of the press
/// point: a faint full circle as the track, and an accent arc
/// that sweeps it over LONG_PRESS_SECS. It is painted from the
/// gate's own update, so every long-press site (folder rows,
/// wall cards, entries, page tiles, version cards, bind cards)
/// gets it with no per-site wiring; the frame the gate arms,
/// the ring is gone and the drag ghost takes over, and a
/// cancelled press (release / drift) simply stops painting it.
/// The ring carries no text, so there is nothing to localize.
fn paint_press_charge(ctx: &egui::Context, origin: egui::Pos2, frac: f32) {
    let frac = frac.clamp(0.0, 1.0);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("qimu_press_charge"),
    ));
    let center = origin + egui::vec2(15.0, 15.0);
    let radius = 9.0;
    painter.circle_stroke(
        center,
        radius,
        egui::Stroke::new(1.5, palette_color(CARD_BORDER)),
    );
    if frac <= 0.0 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let total = std::f32::consts::TAU * frac;
    let steps = (frac * 28.0).ceil() as usize;
    let stroke = egui::Stroke::new(2.0, palette_color(ACCENT));
    for i in 0..steps {
        let a0 = start + total * (i as f32 / steps as f32);
        let a1 = start + total * ((i + 1) as f32 / steps as f32);
        painter.line_segment(
            [
                center + egui::vec2(radius * a0.cos(), radius * a0.sin()),
                center + egui::vec2(radius * a1.cos(), radius * a1.sin()),
            ],
            stroke,
        );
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
    let painter = ui.painter();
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
