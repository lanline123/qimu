//! Drag-float wiring for the faces outside the #20 / #30
//! walls (drag-float batch, user ruling 2026-12-21: a
//! long-press drag floats the card itself, translucent,
//! and the wall makes room — a placeholder slot stands
//! where the card will land and the other cards shift
//! aside).
//!
//! The shared seat (line A) owns the painting and the
//! arithmetic: `DragFloatFace` /
//! `App::paint_drag_float`, `paint_drag_placeholder`,
//! `DragShiftAnim::offset` and `drag_placeholder_order`.
//! This file owns only the per-face bookkeeping those
//! pieces need and no face should hand-roll again: the
//! previous frame's layout rects (the placeholder's seat
//! is computed from where the cards stood, before this
//! frame's render moves them), the standing `before`
//! seat (kept while the pointer travels outside the
//! group — over the sidebar tree, say — so the wall
//! neither jumps back nor lands a drop it never showed),
//! and the slot allocation that renders a card at its
//! layout rect plus its shift-animation offset.
//!
//! State rides egui's temp data keyed by face, the same
//! seat the version-action confirmation uses; nothing
//! here outlives the drag that wrote it, and a face
//! clears its key when no drag stands.

use crate::*;

/// One face's drag-float bookkeeping: the layout rects
/// the last render left behind (display order; while a
/// placeholder stands, its rect rides under the first
/// dragged id, so hovering the placeholder itself keeps
/// the seat stable) and the standing seat — the
/// `before` id the placeholder precedes, None for the
/// group's end, the outer None for "no placeholder".
#[derive(Clone, Default)]
pub(super) struct DragFloatPrev {
    pub(super) rects: Vec<(String, egui::Rect)>,
    pub(super) before: Option<Option<String>>,
    /// The batch the standing seat belongs to: a seat
    /// left by an earlier drag never seeds a new one.
    pub(super) dragged: Vec<String>,
}

fn dragfloat_id(key: &str) -> egui::Id {
    egui::Id::new(("dragfloat", key.to_string()))
}

pub(super) fn dragfloat_prev(ui: &egui::Ui, key: &str) -> DragFloatPrev {
    ui.data_mut(|d| d.get_temp::<DragFloatPrev>(dragfloat_id(key)))
        .unwrap_or_default()
}

/// Leave this render's layout rects for the next frame's
/// seat computation.
pub(super) fn dragfloat_store_rects(
    ui: &egui::Ui,
    key: &str,
    rects: Vec<(String, egui::Rect)>,
) {
    let mut prev = dragfloat_prev(ui, key);
    prev.rects = rects;
    ui.data_mut(|d| d.insert_temp(dragfloat_id(key), prev));
}

/// The standing seat a face's resolve lands on release:
/// the placeholder the wall is showing is the drop, so
/// the landing reads it instead of recomputing a seam
/// from geometry the placeholder already moved.
pub(super) fn dragfloat_active_before(
    ui: &egui::Ui,
    key: &str,
) -> Option<Option<String>> {
    dragfloat_prev(ui, key).before
}

/// The standing seat, only when it belongs to this
/// drag's batch — a seat an earlier drag left behind
/// (its group left the render before the release) never
/// lands a later drag.
pub(super) fn dragfloat_active_before_for(
    ui: &egui::Ui,
    key: &str,
    dragged: &[String],
) -> Option<Option<String>> {
    let prev = dragfloat_prev(ui, key);
    if prev.dragged == dragged {
        prev.before
    } else {
        None
    }
}

pub(super) fn dragfloat_clear(ui: &egui::Ui, key: &str) {
    ui.data_mut(|d| {
        d.insert_temp(dragfloat_id(key), DragFloatPrev::default())
    });
}

/// The seat the dragged batch stands on before it moves:
/// in front of the first non-dragged card behind it, or
/// the group's end.
fn dragfloat_home_before(group: &[String], dragged: &[String]) -> Option<String> {
    let last = group.iter().rposition(|id| dragged.iter().any(|d| d == id))?;
    group[last + 1..]
        .iter()
        .find(|id| !dragged.iter().any(|d| d == *id))
        .cloned()
}

/// A seat naming a dragged card itself (the pointer over
/// the placeholder, which rides under the first dragged
/// id) reads as the seat behind the batch.
fn dragfloat_normalize(
    group: &[String],
    dragged: &[String],
    before: Option<String>,
) -> Option<String> {
    match before {
        Some(id) if dragged.iter().any(|d| d == &id) => {
            let at = group.iter().position(|g| g == &id).unwrap_or(0);
            group[at + 1..]
                .iter()
                .find(|g| !dragged.iter().any(|d| d == *g))
                .cloned()
        }
        other => other,
    }
}

/// The grid seat under the pointer, over the previous
/// frame's layout rects in display order: the row the
/// pointer stands in (a row owns the band down to the
/// middle of the gap under it), then the first card in
/// that row whose centre is right of the pointer, else
/// the next row's first card, else the group's end.
/// The flat seam's own rule (left half seats in front)
/// read over rows, so a pointer in a row gap keeps the
/// seat its row implies instead of falling to the end.
fn dragfloat_grid_before(
    rects: &[(String, egui::Rect)],
    pos: egui::Pos2,
) -> Option<String> {
    // Rows in display order, grouped by their top edge.
    let mut rows: Vec<Vec<&(String, egui::Rect)>> = Vec::new();
    for entry in rects {
        match rows.last_mut() {
            Some(row) if (row[0].1.top() - entry.1.top()).abs() < 2.0 => {
                row.push(entry)
            }
            _ => rows.push(vec![entry]),
        }
    }
    for (at, row) in rows.iter().enumerate() {
        let bottom = row.iter().map(|(_, r)| r.bottom()).fold(0.0f32, f32::max);
        let next_top = rows
            .get(at + 1)
            .map(|r| r[0].1.top())
            .unwrap_or(bottom + 12.0);
        if pos.y <= (bottom + next_top) / 2.0 {
            for (id, rect) in row {
                if pos.x < rect.center().x {
                    return Some(id.clone());
                }
            }
            return rows.get(at + 1).and_then(|r| r.first().map(|(id, _)| id.clone()));
        }
    }
    None
}

/// The column seat under the pointer (single-column
/// lists — the #20.1.1 entries, the #105 rail): in
/// front of the first card whose centre is below the
/// pointer, else the list's end. The entry wall's own
/// target rule, read as a `before` id.
fn dragfloat_column_before(
    rects: &[(String, egui::Rect)],
    pos: egui::Pos2,
) -> Option<String> {
    rects
        .iter()
        .find(|(_, r)| pos.y < r.center().y)
        .map(|(id, _)| id.clone())
}

/// Begin one group's placeholder render: when an armed
/// drag's batch stands in this group, answer the display
/// order with the placeholder slot inserted
/// (`drag_placeholder_order` — None is the slot) and
/// record the standing seat under `active_key` for the
/// face's resolve. The seat follows the pointer only
/// while it stands over this group's previous geometry
/// inside the wall clip; outside — another group, the
/// sidebar tree — the last seat stands, so the wall
/// holds its shape and a release out there lands
/// nothing the wall did not show. None when no dragged
/// card stands in this group: the caller renders the
/// group as it always has and stores its rects under
/// `rect_key` for the frame a drag does stand here.
pub(super) fn dragfloat_begin(
    ui: &egui::Ui,
    rect_key: &str,
    active_key: &str,
    group: &[String],
    dragged: &[String],
    column: bool,
) -> Option<Vec<Option<String>>> {
    if dragged.is_empty()
        || !group.iter().any(|id| dragged.iter().any(|d| d == id))
    {
        return None;
    }
    let prev = dragfloat_prev(ui, rect_key);
    let rects: Vec<(String, egui::Rect)> = prev
        .rects
        .iter()
        .filter(|(id, _)| group.iter().any(|g| g == id))
        .cloned()
        .collect();
    let active_prev = dragfloat_prev(ui, active_key);
    let mut before = if active_prev.dragged == dragged {
        active_prev
            .before
            .unwrap_or_else(|| dragfloat_home_before(group, dragged))
    } else {
        dragfloat_home_before(group, dragged)
    };
    let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
    if let (Some(pos), Some(bbox)) = (
        pos,
        rects
            .iter()
            .map(|(_, r)| *r)
            .reduce(|a, b| a.union(b)),
    ) {
        if bbox.expand(14.0).contains(pos) && ui.clip_rect().contains(pos) {
            before = if column {
                dragfloat_column_before(&rects, pos)
            } else {
                dragfloat_grid_before(&rects, pos)
            };
        }
    }
    let before = dragfloat_normalize(group, dragged, before);
    let mut active = dragfloat_prev(ui, active_key);
    active.before = Some(before.clone());
    active.dragged = dragged.to_vec();
    ui.data_mut(|d| d.insert_temp(dragfloat_id(active_key), active));
    Some(drag_placeholder_order(group, dragged, before.as_deref()))
}

/// Render one card in its layout slot, shifted by the
/// shared shift animation: the slot allocation is the
/// layout (the row's height, the neighbours' places),
/// the card paints at the slot plus
/// `DragShiftAnim::offset`, gliding from where it stood
/// to where the placeholder order put it. Answers the
/// layout rect — the geometry the next frame's seat
/// computation and the caller's own rect collections
/// read, never the shifted paint rect.
pub(super) fn dragfloat_slot<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    id: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Rect, R) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let now = ui.input(|i| i.time);
    let offset = DragShiftAnim::offset_temp(ui.ctx(), id, rect, now);
    let inner = ui
        .scope_builder(
            egui::UiBuilder::new().max_rect(rect.translate(offset)),
            add,
        )
        .inner;
    (rect, inner)
}

/// The placeholder slot itself: allocated at the card's
/// size in the display order, painted by the shared
/// placeholder painter. Answers its layout rect.
pub(super) fn dragfloat_placeholder_slot(
    ui: &mut egui::Ui,
    size: egui::Vec2,
) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_drag_placeholder(ui, rect);
    rect
}

/// The float's face, assembled in one place: the card's
/// own title / cover / tags as the wall card presents
/// them. `cover_page` / `cover_lang` /
/// `cover_presentation` carry the StdCard cover seats of
/// the same names (the #105 rail's bound page, an
/// unlanded demo's presentation channel).
pub(super) fn drag_float_face(
    title: String,
    cover: String,
    cover_page: usize,
    cover_lang: Option<String>,
    cover_presentation: Option<String>,
    tags: CardTags,
) -> DragFloatFace {
    DragFloatFace {
        title,
        cover,
        cover_page,
        cover_lang,
        cover_presentation,
        tags,
        extra_tags: Vec::new(),
    }
}
