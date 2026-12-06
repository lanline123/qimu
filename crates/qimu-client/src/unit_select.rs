//! 页选择与视图状态（中性安家，六阶段 R0）：UnitDeckView /
//! UnitVisualSel / VhDrop / 页目标与选中助手。原住 content_detail/
//! select.rs，被 shell、deck_bar、clipboard、content_light、视图槽
//! 等多面共用，故整文件抽出；本体逐字不变。

use super::*;

// 页选择与视图状态：UnitDeckView / VhDrop / 页目标与选中助手。

/// The 31 detail body's active deck view (user ruling
/// 2026-11-30: the views are pages — thumbnails 31.2, notes
/// 31.3, normal 104 — and the page number follows the
/// view). Detail is the block's own face (31); Thumbnails
/// / Notes render natively inside the detail body because
/// the hosted show refuses editor views and the embedded
/// editor's only embeddable entry is hardcoded to the
/// Normal layout (see qimu-101views/DIAGNOSIS.md). Normal
/// has no variant here: a unit target's 普通视图 reroutes
/// to the 大图预览 105 since the 31.1 abolition (the unit
/// view slot itself has been removed).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitDeckView {
    Detail,
    Thumbnails,
    Notes,
}

/// The one card of the 31 detail page that wears the
/// selection frame (visual selection single source, user
/// ruling 2026-12-01, direction 2): whichever card — page
/// tile, working card or numbered version card — was
/// clicked last. The functional selection fields
/// (selected_version / selected_working_card /
/// selected_page) keep their own semantics and are never
/// cleared by clicks in another zone; only this field
/// decides who is lit, so at most one card is framed at
/// any time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UnitVisualSel {
    /// The unnumbered working card in the version wall.
    WorkingCard,
    /// A numbered version card, by version id.
    VersionCard(String),
    /// A page tile of the shown (working head) version,
    /// by slot.
    Page(usize),
}

/// A page drag's drop target on the version face,
/// resolved against the history face's PREVIOUS-frame
/// card rects (st.hist_card_rects — the whole-card
/// right-click layer's precedent): a version card, or a
/// version seam band in hist_seam_resolve's own
/// construction (the 12px strip left of each numbered
/// card, the tail strip right of the last). The rect
/// rides along for the drag's highlight paint: for a
/// card it is the card itself; for a seam it is the
/// numbered card the seam line hugs (the last card at
/// the tail seat).
pub(crate) enum VhDrop {
    Card {
        version_id: String,
        rect: egui::Rect,
    },
    Seam {
        seat: usize,
        tail: bool,
        rect: egui::Rect,
    },
}

pub(crate) fn vh_drop_at(
    st: &UnitState,
    rows: &[RendRow],
    rendition_id: &str,
    pos: egui::Pos2,
) -> Option<VhDrop> {
    // Card first, over EVERY line's rects (version-wall
    // full display, user ruling 2026-12-03): a page drag
    // may land on any language line's card — the landing
    // resolves the language split itself. The seam bands
    // fill the gaps between cards and never overlap one,
    // so the order only matters for the working card,
    // which no seam addresses.
    for (rects_rendition, rects) in &st.hist_card_rects {
        if let Some((key, rect)) = rects.iter().find(|(_, r)| r.contains(pos)) {
            let row = rows.iter().find(|r| &r.rendition_id == rects_rendition)?;
            let version_id = if key == "working" {
                row.working.as_ref().map(|v| s(v, "id"))?
            } else {
                key.clone()
            };
            if version_id.is_empty() {
                return None;
            }
            return Some(VhDrop::Card {
                version_id,
                rect: *rect,
            });
        }
    }
    // Seam bands belong to the SHOWN line only (the page
    // wall's own line): seats index the line's full
    // display order, read off the versions that carry a
    // rect — a binding-collapsed card has none and takes
    // no band, exactly as in hist_seam_resolve.
    let (_, rects) = st
        .hist_card_rects
        .iter()
        .find(|(rid, _)| rid == rendition_id)?;
    let row = rows.iter().find(|r| r.rendition_id == rendition_id)?;
    let versions = display_versions(row);
    let numbered: Vec<(usize, egui::Rect)> = versions
        .iter()
        .enumerate()
        .filter_map(|(idx, v)| {
            rects
                .iter()
                .find(|(k, _)| k == &s(v, "id"))
                .map(|(_, r)| (idx, *r))
        })
        .collect();
    if numbered.is_empty() {
        return None;
    }
    for (seat, r) in &numbered {
        let band = egui::Rect::from_min_max(
            egui::pos2(r.left() - 12.0, r.top()),
            egui::pos2(r.left(), r.bottom()),
        );
        if band.contains(pos) {
            return Some(VhDrop::Seam {
                seat: *seat,
                tail: false,
                rect: *r,
            });
        }
    }
    if let Some((_, r)) = numbered.last() {
        let band = egui::Rect::from_min_max(
            egui::pos2(r.right(), r.top()),
            egui::pos2(r.right() + 12.0, r.bottom()),
        );
        if band.contains(pos) {
            return Some(VhDrop::Seam {
                seat: versions.len(),
                tail: true,
                rect: *r,
            });
        }
    }
    None
}

/// The #31 page faces' effective page targets, mirroring
/// the index entry wall's entry_targets (20.1.1): the
/// multi-selection when it holds anything, else the anchor
/// alone; validated against the version's page count,
/// sorted and deduplicated.
pub(crate) fn unit_page_targets(st: &UnitState, page_count: usize) -> Vec<usize> {
    let mut out: Vec<usize> = if st.page_sel.is_empty() {
        st.page_anchor.into_iter().collect()
    } else {
        st.page_sel.clone()
    };
    out.retain(|&slot| slot < page_count);
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether a page slot carries the #31 multi-selection on
/// either face: in the set, or the anchor while the set is
/// empty (entry_is_selected's shape).
pub(crate) fn unit_page_is_selected(st: &UnitState, slot: usize) -> bool {
    if st.page_sel.is_empty() {
        st.page_anchor == Some(slot)
    } else {
        st.page_sel.contains(&slot)
    }
}

/// One page-face click under the wall selection model
/// (#6's model, the entry wall's inline semantics): a
/// plain click re-anchors and clears the set, Ctrl toggles
/// the slot in the set and re-anchors, Shift replaces the
/// set with the anchor-to-slot range (Ctrl+Shift appends
/// instead), Shift never moves the anchor, and Shift with
/// no live anchor falls back to a plain click.
pub(crate) fn unit_page_note_click(st: &mut UnitState, slot: usize, ctrl: bool, shift: bool) {
    if shift {
        match st.page_anchor {
            Some(anchor) => {
                let (lo, hi) = if anchor <= slot {
                    (anchor, slot)
                } else {
                    (slot, anchor)
                };
                if !ctrl {
                    st.page_sel.clear();
                }
                for s in lo..=hi {
                    if !st.page_sel.contains(&s) {
                        st.page_sel.push(s);
                    }
                }
            }
            None => {
                st.page_sel.clear();
                st.page_anchor = Some(slot);
            }
        }
    } else if ctrl {
        // Seed the set with the anchor's implicit membership
        // before toggling: a plain click leaves the selection
        // in the anchor alone (set empty), and toggling
        // against the bare set dropped that page from the
        // effective selection — a Ctrl+click read as a plain
        // click (user report 2026-12-01; same fix as
        // select.rs).
        if st.page_sel.is_empty() {
            if let Some(a) = st.page_anchor {
                st.page_sel.push(a);
            }
        }
        if let Some(pos) = st.page_sel.iter().position(|&s| s == slot) {
            st.page_sel.remove(pos);
        } else {
            st.page_sel.push(slot);
        }
        // Toggling the last selected page off empties the
        // selection — the anchor goes too, or the
        // unit_page_targets fallback would resurrect it.
        st.page_anchor = if st.page_sel.is_empty() {
            None
        } else {
            Some(slot)
        };
    } else {
        st.page_sel.clear();
        st.page_anchor = Some(slot);
    }
}

/// The #31 reload's accumulator (async P1-B): the detail
/// read stages here and applies on landing, or not at all
/// (content.rs `on_unit_reload_landed`). It carried a
/// page-bindings leg until the binding model retired
/// (line R1).
pub(crate) struct UnitReloadAcc {
    pub(crate) detail: Option<Value>,
}

