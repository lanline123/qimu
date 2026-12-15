//! The shared card-wall selection model: single / Ctrl /
//! Shift selection and the blank-click clear test.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// The shared card-wall selection model (user rulings
/// 2026-11-26 / 2026-11-30): one click semantics for every
/// card wall in the client. The content wall and the index
/// entry wall carry it natively; the id-keyed walls (index
/// overview, the showroom zones) apply it through this
/// helper so the model cannot fork.
/// - plain click: a fresh single selection — the multi
///   set clears and the anchor moves to the clicked card;
/// - Ctrl/⌘+click: toggle the card in the multi set
///   (click order); the anchor moves to it;
/// - Shift+click: the display-order range from the anchor
///   to the clicked card replaces the multi set
///   (Ctrl+Shift appends it); the anchor stays. With no
///   usable anchor — unset, or either end outside the
///   current display order — it falls back to a plain
///   click.
pub(super) fn apply_wall_select(
    anchor: &mut Option<String>,
    multi: &mut Vec<String>,
    order: &[String],
    id: &str,
    mods: egui::Modifiers,
) {
    let multi_key = mods.command || mods.ctrl;
    if mods.shift {
        let range = anchor.as_ref().and_then(|a| {
            let (Some(lo), Some(hi)) = (
                order.iter().position(|x| x == a),
                order.iter().position(|x| x == id),
            ) else {
                return None;
            };
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            Some(order[lo..=hi].to_vec())
        });
        match range {
            Some(range) => {
                if multi_key {
                    for x in range {
                        if !multi.contains(&x) {
                            multi.push(x);
                        }
                    }
                } else {
                    *multi = range;
                }
            }
            None => {
                multi.clear();
                *anchor = Some(id.to_string());
            }
        }
        return;
    }
    if multi_key {
        // Materialize the anchor's implicit membership
        // before toggling: with an empty multi set the
        // selection IS the anchor (see `targets`), and
        // toggling against the bare set would silently
        // drop that card — the first Ctrl+click after a
        // plain click then read as a plain click, clearing
        // the earlier selection (user report 2026-12-01).
        // A stale anchor outside the display order is
        // not seeded.
        if multi.is_empty() {
            if let Some(a) = anchor.clone() {
                if order.iter().any(|x| x == &a) {
                    multi.push(a);
                }
            }
        }
        if let Some(pos) = multi.iter().position(|x| x == id) {
            multi.remove(pos);
        } else {
            multi.push(id.to_string());
        }
        // Toggling the last selected card off empties the
        // selection: the anchor must go too, or the
        // `targets` fallback would resurrect the card.
        if multi.is_empty() {
            *anchor = None;
            return;
        }
    } else {
        multi.clear();
    }
    *anchor = Some(id.to_string());
}

/// The shared selection model's effective set: the multi
/// set when it stands, else the anchor as a one-card set
/// (a plain click clears the multi set and moves only the
/// anchor, so consumers reading the bare multi set would
/// miss every plain-clicked card). Every consumer of an
/// (anchor, multi) pair resolves through here.
pub(super) fn effective_selection(
    anchor: &Option<String>,
    multi: &[String],
) -> Vec<String> {
    if !multi.is_empty() {
        multi.to_vec()
    } else if let Some(id) = anchor {
        vec![id.clone()]
    } else {
        Vec::new()
    }
}

/// Blank-background click test for the id-keyed walls
/// (the #7c entry wall's shape): on a primary release,
/// the press origin and the release point both inside
/// the viewport, neither on any content rect, and no
/// more than BLANK_CLICK_TRAVEL of travel between them.
/// A press that started on content, or a release that
/// ends on content, belongs to that content; a press
/// that travelled is a scroll, never a click.
pub(super) fn blank_click_clear(ui: &egui::Ui, content: &[egui::Rect]) -> bool {
    if !ui.input(|i| i.pointer.primary_released()) {
        return false;
    }
    let origin = ui.input(|i| i.pointer.press_origin());
    let release = ui.input(|i| i.pointer.interact_pos());
    let (Some(o), Some(r)) = (origin, release) else {
        return false;
    };
    let viewport = ui.clip_rect();
    viewport.contains(o)
        && viewport.contains(r)
        && o.distance(r) <= BLANK_CLICK_TRAVEL
        && !content.iter().any(|rect| rect.contains(o))
        && !content.iter().any(|rect| rect.contains(r))
}

/// How far a primary press may travel and still count as a
/// click on the wall's blank background (user ruling
/// 2026-11-26): egui's own click travel — a press that moves
/// further is a scroll or drag gesture, never a click.
pub(super) const BLANK_CLICK_TRAVEL: f32 = 6.0;
