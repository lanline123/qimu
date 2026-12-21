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
    // The release event itself is the click: no duration gate (egui's
    // primary_clicked() carries a 0.8s cap, which made a slow press on a
    // seam / blank floor silently do nothing). Travel still gates, and
    // the walls' own armed-drag guards keep a long-press drag's release
    // from landing here.
    let key = ui.scope_id().with("wall-primary-origin");
    // Several consumers read the same click in one frame (the seam seat
    // first, the blank test behind it), but the stored origin must die
    // with its release or a later release whose press this wall never
    // saw would pair with the stale origin. The consumed pair is cached
    // under the release frame's time + position for those same-frame
    // re-reads; any fresh press clears the cache.
    let pair_key = ui.scope_id().with("wall-primary-pair");
    let now = ui.input(|i| i.time);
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
                } else {
                    release = Some(*pos);
                }
            }
        }
        (press, release)
    });
    // A press only counts where this wall could take it: on its own
    // layer, inside its clip. A press elsewhere clears any stored
    // origin instead of leaving it to pair with a foreign release.
    let press_here = |pos: egui::Pos2| {
        ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            && ui.clip_rect().contains(pos)
    };
    let Some(release) = release else {
        if let Some(pos) = press {
            // Judge the press before taking the data lock:
            // layer_id_at reads the context, and calling it
            // inside data_mut deadlocks on the ctx RwLock.
            let here = press_here(pos);
            ui.data_mut(|d| {
                d.remove_temp::<(f64, egui::Pos2, egui::Pos2)>(pair_key);
                if here {
                    d.insert_temp(key, pos);
                } else {
                    d.remove_temp::<egui::Pos2>(key);
                }
            });
        }
        return None;
    };
    if let Some((at, origin, cached)) =
        ui.data_mut(|d| d.get_temp::<(f64, egui::Pos2, egui::Pos2)>(pair_key))
    {
        if at == now && cached == release {
            return wall_click_pair(ui, origin, release);
        }
    }
    let origin = match press {
        // Press and release in one frame: the press is the origin,
        // judged here and never stored.
        Some(pos) => press_here(pos).then_some(pos),
        None => ui.data_mut(|d| d.remove_temp::<egui::Pos2>(key)),
    };
    // Whatever the outcome, this release consumes the origin.
    ui.data_mut(|d| d.remove_temp::<egui::Pos2>(key));
    let origin = origin?;
    ui.data_mut(|d| d.insert_temp(pair_key, (now, origin, release)));
    wall_click_pair(ui, origin, release)
}

/// The release half's own gates, shared by the first read and the
/// same-frame cached re-reads of `wall_click_points`.
fn wall_click_pair(
    ui: &egui::Ui,
    origin: egui::Pos2,
    release: egui::Pos2,
) -> Option<(egui::Pos2, egui::Pos2)> {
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
        // An empty wall is all blank floor: a click inside
        // the clip (wall_click_points' own layer/clip/travel
        // gates) clears like any blank click. The x bound
        // question for populated walls is untouched.
        return wall_click_points(ui).is_some();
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
    fn slow_click_counts_and_origin_dies_with_release() {
        // A press held past egui's 0.8s click cap still
        // lands; the same release re-read in its frame
        // answers again (seam seat + blank test), but a
        // later release with no press this wall saw pairs
        // with nothing.
        let ctx = egui::Context::default();
        let pos = egui::pos2(50.0, 50.0);
        let frame = |time: f64, pressed: Option<bool>| egui::RawInput {
            time: Some(time),
            events: pressed
                .map(|pressed| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ]
                })
                .unwrap_or_default(),
            ..Default::default()
        };
        let mut out = ctx.run_ui(frame(0.0, Some(true)), |ui| {
            assert_eq!(wall_click_points(ui), None);
        });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(frame(2.0, Some(false)), |ui| {
            assert_eq!(wall_click_points(ui), Some((pos, pos)));
            assert_eq!(wall_click_points(ui), Some((pos, pos)));
            assert!(grid_blank_click(ui, &[]));
        });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(frame(3.0, Some(false)), |ui| {
            assert_eq!(wall_click_points(ui), None);
        });
        out.textures_delta.clear();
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
