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

/// Whether `id` stands in the effective set — the card
/// stroke's read, so a face never paints the union of
/// anchor and multi (after a Ctrl toggle-off the anchor
/// names the card just removed; the union would keep it
/// lit while every consumer reads it as unselected).
pub(super) fn selection_contains(
    anchor: &Option<String>,
    multi: &[String],
    id: &str,
) -> bool {
    if multi.is_empty() {
        anchor.as_deref() == Some(id)
    } else {
        multi.iter().any(|x| x == id)
    }
}

/// The modifiers a collected card intent carries when the
/// face captured only the two booleans (the #30 wall's
/// Select act): rebuilds the egui modifiers
/// apply_wall_select reads, so such a face spends the
/// shared model instead of hand-rolling its branches.
pub(super) fn wall_modifiers(ctrl: bool, shift: bool) -> egui::Modifiers {
    egui::Modifiers {
        ctrl,
        command: ctrl,
        shift,
        ..Default::default()
    }
}

/// Drop ids from an (anchor, multi) pair after they left
/// the face (deleted / restored / purged): the multi set
/// sheds them, and an anchor naming a gone id clears —
/// the one cleanup every face's delete landing spends.
pub(super) fn selection_remove(
    anchor: &mut Option<String>,
    multi: &mut Vec<String>,
    gone: &[String],
) {
    multi.retain(|id| !gone.contains(id));
    if anchor.as_ref().is_some_and(|a| gone.contains(a)) {
        *anchor = None;
    }
}

/// The seam and blank-background tests share the same gesture, including
/// its original press position. Both may read it during the release frame.
pub(super) fn wall_click_points(ui: &egui::Ui) -> Option<(egui::Pos2, egui::Pos2)> {
    // egui clears press_origin on release. Keep the press across frames
    // and read the actual button positions even for a single-frame click.
    let key = ui.scope_id().with("wall-primary-origin");
    let (press, release) = ui.input(|i| {
        let mut press = None;
        let mut release = None;
        for event in &i.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = event {
                if *pressed {
                    press = Some(*pos);
                } else if i.pointer.primary_clicked() {
                    release = Some(*pos);
                }
            }
        }
        (press, release)
    });
    if let Some(pos) = press {
        ui.data_mut(|d| d.insert_temp(key, pos));
    }
    let release = release?;
    let origin = ui.data_mut(|d| d.get_temp::<egui::Pos2>(key))?;
    if ui.ctx().layer_id_at(release) != Some(ui.layer_id()) {
        return None;
    }
    let clip = ui.clip_rect();
    if !clip.contains(origin) || !clip.contains(release) {
        return None;
    }
    if origin.distance(release) > BLANK_CLICK_TRAVEL {
        return None;
    }
    Some((origin, release))
}

/// A grid embedded between other controls owns only its own rows.
pub(super) fn grid_blank_click(ui: &egui::Ui, slots: &[(usize, egui::Rect)]) -> bool {
    let (Some((_, first)), Some((_, last))) = (slots.first(), slots.last()) else {
        return false;
    };
    wall_click_points(ui).is_some_and(|(start, end)| {
        [start, end].iter().all(|pos| {
            pos.y >= first.top() && pos.y <= last.bottom()
                && !slots.iter().any(|(_, rect)| rect.contains(*pos))
        })
    })
}

/// Move focus off cards without touching the clipboard or the displayed item.
pub(super) fn clear_wall_selection(
    ui: &egui::Ui,
    anchor: &mut Option<String>,
    multi: &mut Vec<String>,
) {
    *anchor = None;
    multi.clear();
    ui.ctx().request_repaint();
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
    wall_click_points(ui).is_some_and(|(o, r)| {
        !content.iter().any(|rect| rect.contains(o) || rect.contains(r))
    })
}

/// How far a primary press may travel and still count as a
/// click on the wall's blank background (user ruling
/// 2026-11-26): egui's own click travel — a press that moves
/// further is a scroll or drag gesture, never a click.
pub(super) const BLANK_CLICK_TRAVEL: f32 = 6.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Vec<String> {
        ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn first_ctrl_click_keeps_the_anchor() {
        // The #30 defect: plain click a (anchor only),
        // then Ctrl+click b must select both.
        let order = order();
        let (mut anchor, mut multi) = (None, Vec::new());
        apply_wall_select(&mut anchor, &mut multi, &order, "a", wall_modifiers(false, false));
        apply_wall_select(&mut anchor, &mut multi, &order, "b", wall_modifiers(true, false));
        assert_eq!(effective_selection(&anchor, &multi), vec!["a", "b"]);
    }

    #[test]
    fn ctrl_toggle_off_unlights_the_anchor() {
        let order = order();
        let (mut anchor, mut multi) = (None, Vec::new());
        apply_wall_select(&mut anchor, &mut multi, &order, "a", wall_modifiers(false, false));
        apply_wall_select(&mut anchor, &mut multi, &order, "b", wall_modifiers(true, false));
        apply_wall_select(&mut anchor, &mut multi, &order, "b", wall_modifiers(true, false));
        assert_eq!(effective_selection(&anchor, &multi), vec!["a"]);
        assert!(!selection_contains(&anchor, &multi, "b"));
        assert!(selection_contains(&anchor, &multi, "a"));
    }

    #[test]
    fn shift_range_and_remove() {
        let order = order();
        let (mut anchor, mut multi) = (None, Vec::new());
        apply_wall_select(&mut anchor, &mut multi, &order, "b", wall_modifiers(false, false));
        apply_wall_select(&mut anchor, &mut multi, &order, "d", wall_modifiers(false, true));
        assert_eq!(effective_selection(&anchor, &multi), vec!["b", "c", "d"]);
        selection_remove(&mut anchor, &mut multi, &["b".to_string(), "d".to_string()]);
        assert_eq!(effective_selection(&anchor, &multi), vec!["c"]);
        assert_eq!(anchor, None);
    }
}
