//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ---------------------------------------------------------------------------
// Activation target semantics (spec SS3.2/SS3.3/SS3.5, SS5)
// ---------------------------------------------------------------------------

/// This face's list identity in the shared state layer: the
/// index workspace's entry list for one branch.
pub(in crate::index) fn canonical_list_id_for(index_id: &str, branch: &str) -> crate::page_ref_state::ListId {
    crate::page_ref_state::ListId::index_entries(index_id, branch)
}

/// Where a paste into this list would land, composed from the
/// shared layer's paste plan (spec SS5) and anchor resolution
/// (SS3.4, copy side): the seam's resolved position, or right
/// after the active card. No target — or a target belonging to
/// another list — yields None, and the paste fails: never a
/// default append to the end. Position only; executing the
/// paste is the operation service's job (service seam below).
pub(in crate::index) fn canonical_paste_position(
    entries: &[Value],
    target: &crate::page_ref_state::ActivationTarget,
    list: &crate::page_ref_state::ListId,
) -> Option<usize> {
    use crate::page_ref_state::{AnchorResolution, PasteTargetPlan};
    match crate::page_ref_state::resolve_paste_target(target, crate::page_ref_state::WorkspaceKind::Index) {
        PasteTargetPlan::NoTarget => None,
        PasteTargetPlan::AtSeam { anchor, .. } => {
            if anchor.list != *list {
                return None;
            }
            let ids: Vec<String> = entries.iter().map(canonical_entry_id).collect();
            match anchor.resolve_for_copy(&ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => Some(at),
                AnchorResolution::Invalid => None,
            }
        }
        PasteTargetPlan::AfterCard { card, .. } => {
            if card.list != *list {
                return None;
            }
            entries
                .iter()
                .position(|e| canonical_entry_id(e) == card.reference_id)
                .map(|p| p + 1)
        }
    }
}

// ---------------------------------------------------------------------------
// Folder sections of the index list (line DF3, gap G1)
// ---------------------------------------------------------------------------

/// One folder section of the canonical index list: the
/// shared group header's data (the folder's ancestor-chain
/// label, its note slot, its tree depth) over the section's
/// index rows. The pseudo sections mirror the legacy
/// wall's: the folder-less bucket (key "__root__", label
/// 「根目录」) and a bucket whose folder is gone (label
/// 「未分类」) carry no note slot — `note: None` is also
/// what marks a section as having no real folder behind
/// it, so the empty-folder placeholder never paints for
/// them.
pub(in crate::index) type CanonicalIndexSection = index_controls::FolderSection;

/// Group canonical indexes into folder sections for the
/// list (line DF3, gap G1): the legacy wall's partition
/// caliber (index_controls::partition_overview_indexes)
/// carried to this face's rows — the header label / note /
/// depth come from that module's shared helpers, so the
/// two walls cannot drift apart on the header's field
/// caliber. The differences are this model's own: no
/// lifecycle split (a canonical index has no history
/// state) and no overview-controls filtering (this face
/// has no scope / status / search controls); the only
/// admission is `visible`, the filter anchor's subtree set
/// (None admits every folder). An admitted real folder
/// with no index under it still heads a section — empty
/// folders show their group header (user ruling
/// 2026-12-05, the #30 caliber) — and the render hangs
/// the empty-folder placeholder under it. Within a
/// section: the folder's main index first, then seat order
/// (canonical rows carry no seat, so the incoming list
/// order stands) — exactly the legacy sort key. Sections
/// open with the folder-less bucket (the sidebar tree's
/// 未分类 seat — user ruling 2026-12-12), then follow the
/// folder tree; a dangling-folder bucket sits after every
/// known folder.
pub(in crate::index) fn canonical_index_sections(
    indexes: &[Value],
    folders: &[Value],
    priority: &[String],
    visible: Option<&std::collections::HashSet<String>>,
) -> Vec<CanonicalIndexSection> {
    let main_pairs = index_controls::main_index_pairs(folders);
    let admitted: Vec<Value>;
    let rows: &[Value] = match visible {
        Some(set) => {
            admitted = indexes
                .iter()
                .filter(|item| set.contains(&s(item, "folder_id")))
                .cloned()
                .collect();
            &admitted
        }
        None => indexes,
    };
    index_controls::folder_sections(
        rows,
        index_controls::scope_section_heads(folders, "index", priority, visible),
        &index_controls::FolderSectionSpec {
            root_key: "__root__",
            root_label: "根目录",
            admit_empty: true,
            admit_root: true,
            dangling: index_controls::DanglingFolders::Separate,
        },
        |item| s(item, "folder_id"),
        |folder_id| {
            // A bucket whose folder is gone from the table
            // keeps the standing 「未分类」 name; a folder
            // standing under another scope keeps its chain.
            let label = match folders.iter().find(|f| s(f, "id") == folder_id) {
                Some(f) => index_controls::folder_chain_label(folders, f, priority),
                None => "未分类".to_string(),
            };
            let (note, depth) = index_controls::section_header_extras(folders, folder_id);
            (label, note, depth)
        },
        |rows| {
            rows.sort_by_key(|item| {
                let id = s(item, "id");
                let fid = s(item, "folder_id");
                let seat = i(item, "seat");
                (!main_pairs.contains(&(fid, id)), seat == 0, seat)
            });
        },
    )
}

/// The wall drag's reseat arithmetic (line WJ), pure: the
/// dragged batch seats in front of `before` inside its
/// home folder group (None appends to the group) — the
/// legacy overview's no-op simulation, carried to this
/// face. Returns the group's FULL new order, or None when
/// the drop changes nothing (a drop that changes nothing
/// makes no call) or when the seam names a dragged card
/// itself. `group` is the home group's index ids in
/// display order.
pub(in crate::index) fn canonical_wall_reseat_order(
    group: &[String],
    dragged: &[String],
    before: Option<&str>,
) -> Option<Vec<String>> {
    if let Some(b) = before {
        if dragged.iter().any(|id| id == b) {
            return None;
        }
    }
    let mut next: Vec<String> = group
        .iter()
        .filter(|id| !dragged.contains(id))
        .cloned()
        .collect();
    let at = match before {
        Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
        None => next.len(),
    };
    for (k, id) in dragged.iter().enumerate() {
        next.insert(at + k, id.clone());
    }
    if next == group {
        None
    } else {
        Some(next)
    }
}

/// The cross-folder wall drop's target order (user ruling
/// 2026-12-21: the #20 wall's right-hand content column
/// drags across folder groups, not only within one), pure:
/// the dragged batch — in its own relative order, wherever
/// its members were homed before — seats as one block in
/// front of `before` inside the TARGET folder group (None
/// appends to the group). `group` is the target group's
/// full display order before the drop; members of the
/// batch already homed there leave their old seats and
/// travel with the block. A seam naming a dragged card
/// already homed in the group seats the block where that
/// card stood; a seam naming no card of the group (it left
/// the wall mid-drag) appends. Unlike the same-group
/// reseat above this never answers None: a cross-folder
/// drop always writes (the rehome PUTs, then this order
/// through the reseat route).
pub(in crate::index) fn canonical_wall_drop_order(
    group: &[String],
    dragged: &[String],
    before: Option<&str>,
) -> Vec<String> {
    let mut next: Vec<String> = group
        .iter()
        .filter(|id| !dragged.contains(id))
        .cloned()
        .collect();
    let at = match before {
        Some(b) => match next.iter().position(|id| id == b) {
            Some(at) => at,
            None => match group.iter().position(|id| id == b) {
                // The seam names a dragged card homed in
                // this group: the block takes the seat
                // that card held among the cards staying.
                Some(pos) => group[..pos]
                    .iter()
                    .filter(|id| !dragged.contains(id))
                    .count(),
                None => next.len(),
            },
        },
        None => next.len(),
    };
    for (k, id) in dragged.iter().enumerate() {
        next.insert(at + k, id.clone());
    }
    next
}

/// Splice a presented subset's new order back into its
/// folder group's full display order (line XW): the wall
/// drag's reseat arithmetic runs over the cards the wall
/// presents, and while the toolbar search narrows the
/// wall that set is a subset of the group — but the
/// reseat route takes the group's FULL order (a partial
/// write would leave the unpresented indexes holding
/// seats the presented ones were just renumbered onto).
/// The presented ids, in their new order, take the slots
/// the presented ids held in the full order; every other
/// id keeps its slot. `presented` must be a permutation
/// of the presented ids within `full` (the resolve's
/// group is drawn from the same partition).
pub(in crate::index) fn canonical_wall_splice_order(full: &[String], presented: &[String]) -> Vec<String> {
    let presented_set: std::collections::HashSet<&String> = presented.iter().collect();
    let mut next = presented.iter();
    full.iter()
        .map(|id| {
            if presented_set.contains(id) {
                next.next().unwrap_or(id).clone()
            } else {
                id.clone()
            }
        })
        .collect()
}

/// The entry drag's target seam (line WJ), pure: the
/// first card whose vertical center the pointer has not
/// passed; past the last card, the trailing seam. Seam
/// indices are pre-move coordinates — seam k sits in
/// front of card k — the same convention the painted
/// seams and MoveEntriesTo speak.
pub(in crate::index) fn canonical_entry_drag_target(
    card_rects: &[(usize, egui::Rect)],
    pos: egui::Pos2,
) -> usize {
    for (idx, r) in card_rects {
        if pos.y < r.center().y {
            return *idx;
        }
    }
    card_rects.len()
}

/// The original detail page's backbar button form (line YD):
/// 12.5px text, corner radius 5, 26px tall — the pill the
/// face tabs and the backbar's far-right seats are built
/// from. Active paints ACCENT with white text; inactive is
/// transparent with weak text. Returns true on click.
pub(in crate::index) fn canonical_pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(if active {
        egui::Color32::WHITE
    } else {
        palette_color(TEXT_WEAK)
    }))
    .fill(if active {
        ACCENT
    } else {
        egui::Color32::TRANSPARENT
    })
    .corner_radius(5)
    .min_size(egui::vec2(0.0, 26.0));
    ui.add(btn).clicked()
}

/// One C28 mainline dot (prototype `.rg-dot`, line YZ2): a
/// 14px node — the node's color as a 4px-radius core, a 3px
/// panel ring (stroke radius 5.5), and a 2px halo in the
/// node's own color (stroke radius 8). `panel` is the
/// surrounding fill the ring must cut against.
fn paint_repo_dot(
    ui: &mut egui::Ui,
    center: egui::Pos2,
    color: egui::Color32,
    panel: egui::Color32,
) {
    let painter = ui.painter();
    painter.circle_filled(center, 4.0, color);
    painter.circle_stroke(center, 5.5, egui::Stroke::new(3.0, panel));
    painter.circle_stroke(center, 8.0, egui::Stroke::new(2.0, color));
}

/// One C28 mainline node (prototype `.rg-node` + `.rg-tag`,
/// line YZ2): a 14px dot on top, the tag pill below (11px
/// 800 ink-on-TEXT_MAIN pill, 15px tall), the column at
/// least 56 wide. Returns the column rect so the caller can
/// paint the link and wire the click.
pub(super) fn paint_repo_node(
    ui: &mut egui::Ui,
    name: &str,
    dot_color: egui::Color32,
    panel: egui::Color32,
) -> egui::Rect {
    let tag_font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let tag_w = ui
        .painter()
        .layout_no_wrap(name.to_string(), tag_font, panel)
        .size()
        .x
        + 14.0;
    let col_w = tag_w.max(56.0);
    let col_rect = ui
        .allocate_exact_size(egui::vec2(col_w, 33.0), egui::Sense::hover())
        .0;
    let dot_center = egui::pos2(col_rect.center().x, col_rect.top() + 7.0);
    paint_repo_dot(ui, dot_center, dot_color, panel);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
            egui::pos2(col_rect.left(), col_rect.top() + 18.0),
            egui::vec2(col_w, 15.0),
        )),
        |ui| {
            ui.horizontal_centered(|ui| {
                chip_h(ui, name, panel, TEXT_MAIN, 15.0);
            });
        },
    );
    col_rect
}

/// Keep the next action visible even when the index has no rows yet.
pub(super) fn index_notice(ui: &mut egui::Ui, title: &str, detail: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin::same(16))
        .corner_radius(6)
        .fill(palette_color(PANEL_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(title).size(15.0).strong());
            ui.add_space(3.0);
            ui.label(egui::RichText::new(detail).size(13.0).color(palette_color(TEXT_WEAK)));
        });
}
