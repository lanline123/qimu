//! 模块墙域（#6）：内容墙状态、墙渲染与流式网格、条目打开与元数据编辑（详情面板在 content_detail.rs）。

use super::*;
use crate::content_detail::UnitReloadAcc;


/// Content page state. Only page-level fields live here: the
/// folder filter (driven by the nav frame, covers every frame)
/// and the import group (wall toolbar). The
/// open block's detail and forms — formerly Option-assembled on
/// this struct — live in the frames of `stack` now (drill-down
/// discipline: a frame owns its identity and its drafts, created
/// on push, destroyed on pop).
pub(super) struct ContentState {
    pub(super) folder_filter: Option<String>,
    /// One-shot scroll intent for the content wall, registered
    /// by exactly one action: a sidebar folder click made while
    /// the wall itself is the visible frame (see ct_nav_body).
    /// `Some(None)` = scroll to the top (the 全部 row);
    /// `Some(Some(id))` = scroll to that folder's block. The
    /// wall takes it in the same frame it was registered (the
    /// sidebar renders before the body), so it can never
    /// survive into a drill-down return, a page re-entry or
    /// any other later render — those change the selection
    /// only and never scroll (user ruling 2026-11-26,
    /// direction B: scrolling is event-driven, never derived
    /// from a selection difference).
    pub(super) scroll_intent: Option<Option<String>>,
    pub(super) import_group: String,
    /// Content page mode: the local-cache management view
    /// (prototype #6b) replaces the wall while this is set.
    pub(super) cache_open: bool,
    /// Deferred host-frame restore of the bind session
    /// (user ruling 2026-12-03): the wall entry pops the
    /// unit frame the #105 light was floating over, and the
    /// settle records its unit here instead of reopening it
    /// on the spot — settles fire mid-render, while the top
    /// frame is out of the stack behind a placeholder, and
    /// reopening then would strand the placeholder as the
    /// wall root. ct_main_body's tail consumes it after the
    /// rendered frame is back in place.
    pub(super) bind_host_restore: Option<String>,
    pub(super) stack: NavStack<ContentFrame>,
}

impl Default for ContentState {
    fn default() -> Self {
        Self {
            folder_filter: None,
            scroll_intent: None,
            import_group: String::new(),
            cache_open: false,
            bind_host_restore: None,
            stack: NavStack::new(ContentFrame::Wall(WallState::default())),
        }
    }
}

/// Content frames: the maintenance wall (prototype wallView) and
/// the block drill-down (prototype drillView).
pub(super) enum ContentFrame {
    Wall(WallState),
    Unit(UnitState),
}

/// Which field of a folder-flow block header is being edited in
/// place (content page folder flow, user ruling 2026-11-24).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FlowField {
    Name,
    Note,
}

/// One in-place edit on a folder-flow block header: double-click
/// the folder name or its note to open it; Enter or focus loss
/// commits, Esc cancels.
#[derive(Clone)]
pub(super) struct FlowEdit {
    pub(super) folder_id: String,
    pub(super) field: FlowField,
    pub(super) text: String,
}


#[derive(Default)]
pub(super) struct WallState {
    pub(super) search_text: String,
    pub(super) search_hits: Option<Value>,
    /// Single-click selection on the wall (the accent ring). The
    /// drill-down itself is the Unit frame, not this field. This
    /// field is also the range-selection anchor: every card click
    /// (plain or Ctrl/⌘) moves it to the clicked card, and a
    /// Shift+click selects the display-order range between it
    /// and the clicked card without moving it.
    pub(super) selected: Option<String>,
    /// Ctrl/⌘-click multi-selection (组合 / 剪贴板复制·剪切的前置):
    /// unit ids, in click order. `selected` stays the anchor card.
    /// A Shift+click replaces this set with the anchor-to-target
    /// range; Ctrl+Shift+click appends the range to it. A plain
    /// click (no Ctrl/⌘, no Shift) clears the set — it is a fresh
    /// single selection — and a click on the wall's blank
    /// background clears it together with the anchor (user
    /// ruling 2026-11-26).
    pub(super) multi: Vec<String>,
    /// Folder-flow header edit currently open on a folder block
    /// (name or note), if any.
    pub(super) flow_edit: Option<FlowEdit>,
    /// Focus request for the flow header editor's first frame.
    pub(super) flow_edit_focus: bool,
    /// Measured layout heights for the folder-flow
    /// virtualization (see FlowMetrics).
    pub(super) flow_metrics: FlowMetrics,
    /// The pixels-per-point `flow_metrics` was measured at; a
    /// zoom change rescales every font metric and invalidates
    /// the measurements.
    pub(super) flow_metrics_ppp: f32,
    /// Card rects of the current frame's folder flow, in
    /// display order: (unit id, home folder — None for the
    /// folder-less tail group, rect). Rebuilt by every
    /// content_wall render; the card drag's seam / merge
    /// resolution reads them after the scroll area, the way the
    /// folder tree reads its row rects. Only real-built cards
    /// appear — a virtualized spacer row has no rect and cannot
    /// be a drop target.
    pub(super) card_rects: Vec<(String, Option<String>, egui::Rect)>,
    /// Folder-block regions of the current frame's flow: (home
    /// folder, region from the block's header top to its grid's
    /// end). A drop inside a block but not on a card appends to
    /// that block's folder.
    pub(super) block_rects: Vec<(Option<String>, egui::Rect)>,
    /// Empty-folder placeholder rects of the current frame: an
    /// append drop onto an empty folder paints its feedback
    /// frame on the placeholder itself.
    pub(super) empty_rects: Vec<(Option<String>, egui::Rect)>,
    /// The empty folder whose placeholder carries the wall's
    /// selection anchor (user ruling 2026-12-02): a click on a
    /// placeholder (off its buttons) selects it the way a plain
    /// card click selects a card — it replaces the card anchor
    /// and the multi set, and any card selection replaces it in
    /// turn, so the wall never holds two anchors. It is NOT a
    /// unit selection: the deck bar's unit actions and count
    /// read `selected` / `multi` and stay untouched; what the
    /// anchor buys is the paste seat (wall_paste_seat lands a
    /// pasted batch in this folder) and the placeholder's
    /// accent frame. Retired by a blank click, by any card
    /// selection, by a seam pin, and by the folder filling
    /// up or vanishing (validated against each frame's
    /// empty_rects in content_wall).
    pub(super) empty_selected: Option<String>,
    /// Import-button rects of the current frame's placeholders:
    /// a press on a placeholder's own button belongs to the
    /// button, never to the placeholder-selection press below.
    pub(super) empty_btn_rects: Vec<egui::Rect>,
    /// A primary press that landed on an empty folder's
    /// placeholder (off its buttons), remembered until the
    /// release (the blank_press pattern): a release within
    /// BLANK_CLICK_TRAVEL, still on the same placeholder,
    /// selects it; any other release consumes it silently.
    pub(super) empty_press: Option<(egui::Pos2, String)>,
    /// Folder header-row rects of the current frame (name row +
    /// rule, full flow width), real-built headers only — a
    /// virtualized header spacer sits outside the visible band
    /// and can never be pointed at. The blank-click hit test
    /// reads them: a header row is content, never background.
    pub(super) header_rects: Vec<egui::Rect>,
    /// A primary press that landed on the wall's blank
    /// background (inside the viewport but on no card, header
    /// row or placeholder), remembered until the release: a
    /// release near the press point, still on background, is a
    /// blank click and clears the selection (user ruling
    /// 2026-11-26). Any other release consumes it silently.
    pub(super) blank_press: Option<egui::Pos2>,
    /// The pinned insertion seam: a clean click in a card
    /// gap pins the wall's one paste landing — (home folder,
    /// seat-before unit id; a None id seats at the folder
    /// group's end). The drag's seam and this pin are one
    /// seat shape with two triggers — the same (folder,
    /// before) `card_drag_move` consumes. One-shot: a paste
    /// consumes it; Esc / a blank click / an arming drag / a
    /// page switch clears it. The pin and the selection are
    /// mutually exclusive (user ruling 2026-12-02,
    /// superseding paste plan §2.2's coexistence): pinning
    /// clears the card selection and the placeholder anchor,
    /// and a card click or a placeholder click retires the
    /// pin — the wall holds one activation at a time.
    pub(super) pinned_seam: Option<(Option<String>, Option<String>)>,
    /// A primary press that landed in a seam band, remembered
    /// until the release (the blank_press pattern): a release
    /// within BLANK_CLICK_TRAVEL, still in the same band, pins
    /// the seam; any other release consumes it silently.
    pub(super) seam_press:
        Option<(egui::Pos2, Option<String>, Option<String>)>,
    /// One-shot scroll target left by a button-route wall
    /// paste: the first fresh block's unit id (see
    /// focus_pasted_units). The wall render consumes it the
    /// first time the block's row is built — a real card
    /// scrolls its own rect into view (flow_unit_card), a
    /// virtualized spacer row scrolls the row's rect
    /// (flow_grid_virtual) — and content_wall retires it
    /// when the id is no longer among the wall's units.
    /// Event-driven like the sidebar's scroll_intent: a
    /// paste is a gesture on this wall, so it may scroll;
    /// no scroll is ever derived from a selection change.
    pub(super) scroll_to_unit: Option<String>,
}

/// Card count at which the content wall's folder flow switches
/// to virtualized rendering (see `App::content_wall`).
pub(super) const FLOW_VIRTUALIZE_MIN: usize = 200;

/// A unit row's folder id, borrowed in place: the wall's
/// grouping comparisons run over the full unit list, so they
/// read the field where it sits instead of cloning the row's
/// `unit` sub-object for every comparison (perf line P1).
/// Semantics are exactly `s(&row.unit, "folder_id")` — a
/// missing `unit` or `folder_id` reads as "".
pub(super) fn unit_folder_of(it: &Value) -> &str {
    it.get("unit")
        .and_then(|u| u.get("folder_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// The content wall's derived display structure: the
/// content-scope folders in depth-first tree order, each
/// folder's depth and unit rows, and the folder-less tail
/// group. Built once per data generation and cached on the
/// App (`App::wall_cache`, keyed by folders_gen / units_gen);
/// a steady-state frame reads it verbatim instead of cloning
/// both full lists and re-grouping them folder × unit on
/// every frame (perf line P1 — the virtualization above only
/// ever spared widget building, never this grouping pass).
/// This builder is the single source of the wall's grouping
/// semantics: `wall_display_order` flattens the same
/// structure, so the range-select order cannot drift from
/// the render order.
pub(super) struct WallDerived {
    /// Content-scope folders in display order: depth-first
    /// tree walk over the sort-ordered folder list, with
    /// folders the walk cannot reach (orphans) appended in
    /// that same sorted order.
    pub(super) folders: Vec<Value>,
    /// Tree depth of each folder in `folders` (parallel).
    pub(super) depths: Vec<usize>,
    /// Each folder's unit rows, in units-list order
    /// (parallel to `folders`).
    pub(super) groups: Vec<Vec<Value>>,
    /// Unit rows whose folder id is empty, names a folder
    /// that no longer exists, or names another board's
    /// folder: the one untitled tail group closing the flow.
    pub(super) root: Vec<Value>,
}

impl WallDerived {
    pub(super) fn build(folders_in: &[Value], units: &[Value]) -> WallDerived {
        let mut folders: Vec<Value> = folders_in
            .iter()
            .filter(|f| s(f, "scope") == "content")
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        fn depth_of(folders: &[Value], f: &Value) -> usize {
            let mut d = 0;
            let mut cur = s(f, "parent_id");
            while !cur.is_empty() && d < 8 {
                d += 1;
                match folders.iter().find(|x| s(x, "id") == cur) {
                    Some(p) => cur = s(p, "parent_id"),
                    None => break,
                }
            }
            d
        }
        let mut ordered: Vec<Value> = Vec::new();
        fn walk(folders: &[Value], parent: &str, out: &mut Vec<Value>) {
            for f in folders {
                if s(f, "parent_id") == parent {
                    out.push(f.clone());
                    let id = s(f, "id");
                    walk(folders, &id, out);
                }
            }
        }
        walk(&folders, "", &mut ordered);
        for f in &folders {
            if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
                ordered.push(f.clone());
            }
        }
        let depths: Vec<usize> =
            ordered.iter().map(|f| depth_of(&folders, f)).collect();
        let groups: Vec<Vec<Value>> = ordered
            .iter()
            .map(|f| {
                let fid = s(f, "id");
                units
                    .iter()
                    .filter(|it| unit_folder_of(it) == fid)
                    .cloned()
                    .collect()
            })
            .collect();
        let root: Vec<Value> = units
            .iter()
            .filter(|it| {
                let fid = unit_folder_of(it);
                fid.is_empty() || !folders.iter().any(|f| s(f, "id") == fid)
            })
            .cloned()
            .collect();
        WallDerived {
            folders: ordered,
            depths,
            groups,
            root,
        }
    }
}


/// Layout heights the folder-flow virtualization measured from
/// real widgets. Fonts come from the system provider, so a
/// header's height and a card's body height are runtime facts,
/// not constants the code can hard-code. A metric is only
/// trusted after a real widget produced it; until then the wall
/// builds the real widget (the pre-virtualization path), which
/// is also what keeps the first frames pixel-identical.
#[derive(Default)]
pub(super) struct FlowMetrics {
    /// Total cursor advance of one folder header (name row +
    /// gap + rule, including the layout's trailing item
    /// spacing), by folder id.
    pub(super) header_by_folder: std::collections::HashMap<String, f32>,
    /// The same advance per depth bucket (0 / 1 / 2+), for
    /// folders whose own header has not been measured yet.
    pub(super) header_by_depth: [Option<f32>; 3],
    /// Effective card height minus the cover height, per
    /// [pick-insert mode][lead rendition has a latest version].
    /// A card's height over its cover does not depend on the
    /// card's width (the title truncates to one line and the
    /// meta row is fixed-height), so this one number sizes a
    /// card at any width: height = cover height + this (the
    /// stored value already includes the 89pt body floor of
    /// `card_h`, since it is measured off a real card).
    pub(super) card_body: [[Option<f32>; 2]; 2],
}

impl FlowMetrics {
    pub(super) fn header_adv_for(&self, folder_id: &str, depth: usize) -> Option<f32> {
        self.header_by_folder
            .get(folder_id)
            .copied()
            .or(self.header_by_depth[depth.min(2)])
    }

    pub(super) fn record_header(&mut self, folder_id: &str, depth: usize, adv: f32) {
        self.header_by_folder.insert(folder_id.to_string(), adv);
        self.header_by_depth[depth.min(2)] = Some(adv);
    }

    pub(super) fn card_h(&self, insert: bool, has_version: bool, cover_h: f32) -> Option<f32> {
        self.card_body[insert as usize][has_version as usize].map(|body| cover_h + body)
    }
}

/// The rendition row a #30 wall card displays: the row of
/// the card's cover pair (see `wall_cover_row` — the walk
/// runs on the cover versions' OWN languages, per-version
/// model, user ruling 2026-12-03), or the lead row when no
/// line has a cover version (a draft-only block). Display
/// resolution only.
pub(super) fn wall_display_rendition<'a>(order_codes: &[String], rends: &'a [Value]) -> Option<&'a Value> {
    wall_cover_row(order_codes, rends)
        .map(|(row, _)| row)
        .or_else(|| rends.first())
}

/// The version a #30 wall card may show for one rendition
/// row — its cover, version chip and page count source: the
/// line's IN-USE formal version, by the same three-key
/// derivation as #31's `row_using_version` (user ruling
/// 2026-12-03): among the row's published versions,
/// ① the highest-priority language present (priority =
/// `order_codes`; a version's language is its effective
/// one, `wall_cover_lang_code`), ② the user's use marker
/// (`use_sel`) when it names a published version OF that
/// language (ruling 甲: no cross-language effect), ③ the
/// highest number (payload order is semver-descending).
/// Drafts never qualify (user ruling 2026-12-03: a #31
/// draft must not appear on the #30 card): the unnumbered
/// working draft rides its own `working` field and is never
/// in `versions`, a numbered draft (status "draft") is
/// skipped both in the use-marker match and in the head
/// pick, and the payload `latest` — whose core derivation
/// counts a numbered draft as latest — is not consulted
/// while `versions` is filled. When `versions` is empty
/// (the server REST list face sends []), `latest` is the
/// fallback, still gated on the status the payload carries:
/// a "draft" latest yields no cover version (that face
/// cannot run the derivation — its payload carries no
/// version list to derive over).
pub(super) fn wall_cover_version(row: &Value, order_codes: &[String]) -> Option<Value> {
    let versions = row
        .get("versions")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty());
    if let Some(versions) = versions {
        let rank = |code: &str| {
            order_codes
                .iter()
                .position(|c| c == code)
                .unwrap_or(usize::MAX)
        };
        let mut top: Option<(usize, String)> = None;
        for v in versions.iter().filter(|v| s(v, "status") == "normal") {
            let code = wall_cover_lang_code(row, v);
            let r = rank(&code);
            if top.as_ref().is_none_or(|(tr, _)| r < *tr) {
                top = Some((r, code));
            }
        }
        let (_, top_code) = top?;
        if let Some(sel) = row.get("use_sel").and_then(Value::as_str) {
            if let Some(v) = versions.iter().find(|v| {
                s(v, "id") == sel
                    && s(v, "status") == "normal"
                    && wall_cover_lang_code(row, v) == top_code
            }) {
                return Some(v.clone());
            }
        }
        return versions
            .iter()
            .find(|v| {
                s(v, "status") == "normal" && wall_cover_lang_code(row, v) == top_code
            })
            .cloned();
    }
    let latest = row.get("latest")?;
    if latest.is_object() && s(latest, "status") != "draft" {
        Some(latest.clone())
    } else {
        None
    }
}

/// Every version object one rendition row of a wall list
/// item carries: the numbered `versions`, the `working`
/// draft and the payload `latest`, deduped by version id —
/// the `latest` usually repeats a numbered version on the
/// detail-shaped payload and stands alone on the REST list
/// (whose `versions` is empty). A version with no id cannot
/// be deduped and always rides along.
pub(super) fn wall_item_versions(row: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |v: &Value, out: &mut Vec<Value>, seen: &mut Vec<String>| {
        let id = s(v, "id");
        if !id.is_empty() {
            if seen.iter().any(|x| x == &id) {
                return;
            }
            seen.push(id);
        }
        out.push(v.clone());
    };
    if let Some(versions) = row.get("versions").and_then(Value::as_array) {
        for v in versions {
            take(v, &mut out, &mut seen);
        }
    }
    for key in ["working", "latest"] {
        if let Some(v) = row.get(key) {
            if v.is_object() {
                take(v, &mut out, &mut seen);
            }
        }
    }
    out
}

/// The language a wall cover version wears, as a code: the
/// version's OWN stamped language (per-version model, user
/// ruling 2026-12-03), its row's birth language standing in
/// while the stamp is empty.
fn wall_cover_lang_code(row: &Value, version: &Value) -> String {
    let own = lang_code_of(&s(version, "lang"));
    if !own.is_empty() {
        return own;
    }
    row.get("rendition")
        .map(|rend| lang_code_of(&s(rend, "lang")))
        .unwrap_or_default()
}

/// The rendition row a #30 wall card takes its face from,
/// with the version it shows: the (row, in-use formal
/// version) pairs walked by the COVER VERSION's own language
/// priority — the global list in order, unlisted languages
/// keeping payload order at the back (the sort is stable) —
/// and the first pair taken (user rulings 2026-12-02 and
/// 2026-12-03: a line holding only drafts must not leave the
/// card coverless while a lower-priority language has a
/// formal version, and the walk must never land on a draft;
/// the draft gate lives in `wall_cover_version`, unchanged).
/// Row and version ride together so the card's cover,
/// version chip and page count stay on one version. None
/// when no line has a formal version in use (a draft-only
/// block: the card keeps its empty cover).
pub(super) fn wall_cover_row<'a>(
    order_codes: &[String],
    rends: &'a [Value],
) -> Option<(&'a Value, Value)> {
    let mut pairs: Vec<(&'a Value, Value)> = rends
        .iter()
        .filter_map(|row| wall_cover_version(row, order_codes).map(|v| (row, v)))
        .collect();
    pairs.sort_by_key(|(row, version)| {
        let code = wall_cover_lang_code(row, version);
        order_codes
            .iter()
            .position(|c| *c == code)
            .unwrap_or(usize::MAX)
    });
    pairs.into_iter().next()
}

/// Whether a wall item's card shows an in-use formal
/// version — the card-variant key of the flow metrics. Must
/// agree with the cover-version resolution in
/// `App::flow_unit_card` (both run the same priority walk,
/// user rulings 2026-12-02 and 2026-12-03).
pub(super) fn flow_item_has_version(item: &Value, order_codes: &[String]) -> bool {
    item.get("renditions")
        .and_then(|r| r.as_array())
        .is_some_and(|a| wall_cover_row(order_codes, a).is_some())
}

/// (version id, language code) of every version a wall list
/// item carries, across all its rendition rows: the
/// version's own stamped language, its row's birth language
/// standing in while the stamp is empty, an unset language
/// read as Chinese by the standing default — the per-version
/// read the #30 marking batch and the menu tick share.
pub(super) fn unit_version_langs(item: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(rends) = item.get("renditions").and_then(Value::as_array) {
        for row in rends {
            let birth = row
                .get("rendition")
                .map(|r| s(r, "lang"))
                .unwrap_or_default();
            for v in wall_item_versions(row) {
                let own = s(&v, "lang");
                let raw = if own.is_empty() { &birth } else { &own };
                let code = lang_code_of(raw);
                out.push((
                    s(&v, "id"),
                    if code.is_empty() {
                        "zh".to_string()
                    } else {
                        code
                    },
                ));
            }
        }
    }
    out
}

/// The #30 single-page test (user ruling 2026-12-03,
/// decision point 3): a block is single-page when the page
/// ENTITIES across ALL its versions are exactly one — every
/// version is that same page's history. `Some(true)` /
/// `Some(false)` when the payload proves it either way;
/// `None` when it cannot (no version objects at all, or a
/// one-page version whose page id the payload does not
/// carry, so identity cannot be proven) — the marking gate
/// treats `None` as not single-page (the strict side). The
/// REST list face (versions empty, latest filled) is judged
/// on the versions it does carry.
pub(super) fn unit_single_page_entity(item: &Value) -> Option<bool> {
    let rends = item.get("renditions")?.as_array()?;
    let mut verified: Vec<String> = Vec::new();
    let mut unverified = 0usize;
    let mut saw = false;
    for row in rends {
        for v in wall_item_versions(row) {
            saw = true;
            let pages = v.get("pages").and_then(Value::as_array);
            let count = match pages {
                Some(pages) if !pages.is_empty() => pages.len(),
                _ => i(&v, "page_count").max(0) as usize,
            };
            if count != 1 {
                return Some(false);
            }
            match pages.and_then(|pages| pages.first()) {
                Some(page) => {
                    let pid = s(page, "id");
                    if pid.is_empty() {
                        unverified += 1;
                    } else if !verified.contains(&pid) {
                        verified.push(pid);
                    }
                }
                None => unverified += 1,
            }
        }
    }
    if !saw || verified.len() > 1 {
        return if saw { Some(false) } else { None };
    }
    if unverified > 0 && (verified.len() + unverified) > 1 {
        // More than one one-page version and at least one of
        // them cannot prove it is the same page as the rest.
        return None;
    }
    Some(true)
}

/// The one language every version of a block wears, when
/// they all agree — the #30 marking menu's tick source.
/// None when the block has no versions to read or its
/// versions disagree.
pub(super) fn unit_uniform_lang(item: &Value) -> Option<String> {
    let langs = unit_version_langs(item);
    let first = langs.first()?.1.clone();
    if langs.iter().all(|(_, l)| *l == first) {
        Some(first)
    } else {
        None
    }
}

/// A wall block's candidate-version count for the bind
/// session (user ruling 2026-12-03): every rendition
/// line's distinct version ids — the working draft, the
/// numbered versions, and the line's latest when its id is
/// not already among them (the list payload's shape: while
/// `versions` is filled the payload latest duplicates one
/// of them; an empty `versions` leaves the latest as the
/// line's only candidate). The wall's bind click reads it:
/// exactly one candidate across the whole block makes the
/// block takable whole (its pages route per language at
/// confirm); more than one leaves WHICH version ambiguous,
/// so the card refuses the click and the double-click dive
/// into its #31 decides instead; zero means there is
/// nothing to take. The confirm's expansion
/// (bind_block_pages) rebuilds the same set from the
/// detail payload and contributes nothing when the count
/// has moved off one since the click.
pub(super) fn bind_block_version_count(item: &Value) -> usize {
    let rends = item
        .get("renditions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut count = 0usize;
    for row in &rends {
        let mut ids: Vec<String> = Vec::new();
        if let Some(w) = row.get("working") {
            if w.is_object() {
                ids.push(s(w, "id"));
            }
        }
        if let Some(vs) = row.get("versions").and_then(Value::as_array) {
            for v in vs {
                let id = s(v, "id");
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        if let Some(l) = row.get("latest") {
            if l.is_object() {
                let id = s(l, "id");
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        count += ids.len();
    }
    count
}

/// Which header meta field the inline editor is standing in
/// for (prototype data-dbl-edit on the detail header).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MetaField {
    Name,
    Description,
}

/// One open content block: its detail payload plus every
/// detail-period form (publish, per-page language bindings,
/// scripts editor, AI translation target). Drafts die with the
/// frame — what used to leak from one block into the next through
/// ContentState now cannot.
/// The version policy of the index entry this block detail was
/// opened THROUGH (audit R1): the #101 header's third hint
/// segment is entry data （锁定版本 / 跟随最新）, and the same
/// block can sit in several indexes under different policies —
/// so the policy travels with the entry path that opened the
/// detail, never with the block itself. Set only by the index
/// entry path (`start_pick_pages`); every other entry point
/// leaves it None and the header renders the prototype's
/// default form (a block's policy defaults to follow — the
/// segment reads 跟随最新）.
#[derive(Clone)]
pub(super) enum EntryPolicyView {
    FollowLatest,
    Locked { semver: String },
}

/// The header view of one index entry's stored policy
/// (`"follow_latest"` | `{"locked": {"version_id": …}}`). The
/// locked display number prefers the entry's captured
/// `locked_semver`; the resolved version (which for a locked
/// entry IS the locked version) backs it up.
pub(super) fn entry_policy_view(entry: &Value, resolved: &Value) -> EntryPolicyView {
    if entry.get("policy").and_then(|p| p.get("locked")).is_some() {
        let semver = entry
            .get("locked_semver")
            .and_then(|x| x.as_str())
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string())
            .unwrap_or_else(|| s(resolved, "semver"));
        EntryPolicyView::Locked { semver }
    } else {
        EntryPolicyView::FollowLatest
    }
}
impl App {
    pub(super) fn open_unit_detail(&mut self, unit_id: &str) {
        self.open_unit_detail_with_stack(unit_id, false);
    }

    /// Drill into an embedded child unit without clearing the parent
    /// #101 frame so the bottom bar back button / Esc returns step by step.
    pub(super) fn push_unit_detail(&mut self, unit_id: &str) {
        self.open_unit_detail_with_stack(unit_id, true);
    }

    pub(super) fn open_unit_detail_with_stack(&mut self, unit_id: &str, push: bool) {
        // Any fresh drill into a block ends a version-dive
        // session that is not this opening (the dive sets
        // its target only after its own open returns).
        self.pick_version_for = None;
        // Lazy import: an unsplit page is unusable — every entry
        // that would open it (wall, home, search, history…) lands
        // here, so the guard lives here: the click just boosts
        // the page's split instead.
        if let Some((pid, idx)) = self.lazy_unit_page.get(unit_id).cloned() {
            self.lazy_boost(&pid, idx);
            return;
        }
        // A staged import's one-page wrappers are about to be
        // absorbed by grouping (audit N1): opening one now would
        // leave the detail frame pointing at a permanently
        // deleted id, and any edit made in it would be silently
        // discarded. Refuse until the import settles.
        if self.importing.is_some() && self.import_open_units.iter().any(|u| u == unit_id) {
            self.say("该页正在导入成块，完成后再打开");
            return;
        }
        if push
            && matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id)
        {
            return;
        }
        // The wall ring follows the open block when entered from top level.
        if !push {
            if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
                w.selected = Some(unit_id.to_string());
                w.empty_selected = None;
            }
        }
        // Async P1-B (DESIGN §1.4 A class): the open's reads
        // ride the TaskManager — the frame is pushed at once
        // over an empty detail (the detail page's own empty
        // state is the loading face) and the fill-ins in
        // `on_unit_open_landed` land the payload. A failed
        // detail read pops the frame back off and reports
        // exactly as the synchronous open did; the outcome set
        // (frame + data, or no frame + 打开失败） is unchanged.
        let mut st = UnitState::new(unit_id, json!({}));
        st.open_in_flight = true;
        if !push {
            self.content.stack.pop_to(0);
        }
        self.content.stack.push(ContentFrame::Unit(st));
        self.load_attachments(unit_id);
        match self.remote_submit_work_get(
            RemoteKind::UnitOpenDetail,
            unit_id,
            format!("/v1/units/{unit_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_open_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitOpenDetail,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
                return;
            }
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitOpenBindings,
            unit_id,
            format!("/v1/units/{unit_id}/page-bindings"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_open_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitOpenBindings,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Fill-in for the #31 open's two reads (async P1-B): the
    /// detail leg completes the frame the open pushed (or
    /// retires it, on failure), the bindings leg fills the
    /// frame's binding rows. A frame that has since closed or
    /// been replaced makes both legs no-ops — the synchronous
    /// open had no such window, the checks are what keep the
    /// asynchronous one honest.
    pub(super) fn on_unit_open_landed(&mut self, ev: RemoteEvent) {
        let unit_id = ev.res_key.clone();
        match ev.kind {
            RemoteKind::UnitOpenDetail => match ev.outcome {
                Ok(v) => {
                    let mut landed = false;
                    for frame in self.content.stack.iter_mut() {
                        if let ContentFrame::Unit(st) = frame {
                            if st.unit_id == unit_id && st.open_in_flight {
                                st.detail = v.clone();
                                // default the publish target to
                                // the unit's first rendition
                                if let Some(first) = v
                                    .get("renditions")
                                    .and_then(|r| r.as_array())
                                    .and_then(|a| a.first())
                                    .and_then(|r| r.get("rendition"))
                                {
                                    st.publish_form = s(first, "form");
                                    st.publish_lang = s(first, "lang");
                                }
                                st.open_in_flight = false;
                                landed = true;
                            }
                        }
                    }
                    if landed {
                        if let Some(u) = v.get("unit") {
                            let rev = i(u, "current_revision");
                            let ver = if rev > 0 {
                                format!("r{rev}")
                            } else {
                                String::new()
                            };
                            self.note_recent("unit", &unit_id, &s(u, "name"), &ver);
                        }
                    }
                }
                Err(e) => {
                    // Retire the pending frame and report,
                    // exactly the synchronous open's failure
                    // shape. The frame is popped when it is the
                    // stack top; a pending frame somehow covered
                    // by a later push is marked dead instead
                    // (its empty detail never fills, and the
                    // user's current page is not yanked away).
                    let mut retired = false;
                    if matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id && st.open_in_flight)
                    {
                        self.content.stack.pop();
                        retired = true;
                    } else {
                        for frame in self.content.stack.iter_mut() {
                            if let ContentFrame::Unit(st) = frame {
                                if st.unit_id == unit_id && st.open_in_flight {
                                    st.open_in_flight = false;
                                    retired = true;
                                }
                            }
                        }
                    }
                    if retired {
                        self.msg = format!("打开失败：{}", e.into_string());
                    }
                }
            },
            RemoteKind::UnitOpenBindings => {
                if let Ok(b) = ev.outcome {
                    let rows = b
                        .get("bindings")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for frame in self.content.stack.iter_mut() {
                        if let ContentFrame::Unit(st) = frame {
                            if st.unit_id == unit_id {
                                st.bindings = rows.clone();
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn reload_unit_detail(&mut self, unit_id: &str) {
        if self.rendering_unit.as_deref() == Some(unit_id) {
            self.pending_unit_reload = Some(unit_id.to_string());
            return;
        }
        let same_unit = matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id);
        if !same_unit {
            self.open_unit_detail(unit_id);
            return;
        }
        // Async P1-B: both reads ride the TM; the pair is
        // applied together by `on_unit_reload_landed` when
        // both legs have landed — the synchronous version
        // applied nothing unless both reads succeeded, and
        // the asynchronous one keeps that all-or-nothing
        // shape (a failed leg reports and discards the pair).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.reload_acc = Some(UnitReloadAcc {
                detail: None,
                bindings: None,
            });
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitReloadDetail,
            unit_id,
            format!("/v1/units/{unit_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_reload_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitReloadDetail,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
                return;
            }
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitReloadBindings,
            unit_id,
            format!("/v1/units/{unit_id}/page-bindings"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_reload_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitReloadBindings,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Fill-in for the #31 reload's two reads (async P1-B):
    /// legs accumulate in the frame's `reload_acc`; the pair
    /// applies together, or the first failure reports with
    /// the synchronous version's own wording and discards
    /// the pair. Legs that arrive after the frame has closed
    /// or changed are dropped.
    pub(super) fn on_unit_reload_landed(&mut self, ev: RemoteEvent) {
        let unit_id = ev.res_key.clone();
        let is_detail = ev.kind == RemoteKind::UnitReloadDetail;
        // Stage the leg into the accumulator.
        let mut failed: Option<String> = None;
        let mut ready: Option<(Value, Vec<Value>)> = None;
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id != unit_id {
                return;
            }
            if st.reload_acc.is_none() {
                return;
            }
            match ev.outcome {
                Ok(v) => {
                    let acc = st.reload_acc.as_mut().unwrap();
                    if is_detail {
                        acc.detail = Some(v);
                    } else {
                        acc.bindings = Some(
                            v.get("bindings")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                    if acc.detail.is_some() && acc.bindings.is_some() {
                        let acc = st.reload_acc.take().unwrap();
                        ready = Some((acc.detail.unwrap(), acc.bindings.unwrap()));
                    }
                }
                Err(e) => {
                    st.reload_acc = None;
                    failed = Some(
                        if is_detail {
                            format!("刷新失败：{}", e.into_string())
                        } else {
                            format!("刷新绑定失败：{}", e.into_string())
                        },
                    );
                }
            }
        } else {
            return;
        }
        if let Some(msg) = failed {
            self.msg = msg;
            return;
        }
        if let Some((detail, bindings)) = ready {
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.detail = detail.clone();
                st.bindings = bindings.clone();
                st.bind_pick = None;
            }
            for overlay in &mut self.overlays {
                if let Overlay::Light(light) = overlay {
                    if light.unit_id == unit_id {
                        light.bindings = bindings.clone();
                        light.targets = binding_targets(&detail, &s(&light.version, "id"));
                    }
                }
            }
        }
    }

    /// reload_unit_detail for callers whose unit frame may not
    /// be open at all — the page-binding writes exercised from
    /// a #105 light floating over another page (language module
    /// phase 1): when the block's own detail frame is not the
    /// stack top, a plain reload would NAVIGATE the content
    /// stack to that block (open_unit_detail), resetting the
    /// user's drill path behind the light. Those callers
    /// refresh their own surface instead (the light re-reads
    /// its bindings directly), so this variant simply stands
    /// down. Frame-open callers see reload_unit_detail verbatim.
    pub(super) fn reload_unit_detail_if_open(&mut self, unit_id: &str) {
        if self.rendering_unit.as_deref() == Some(unit_id) {
            self.pending_unit_reload = Some(unit_id.to_string());
            return;
        }
        let same_unit =
            matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id);
        if same_unit {
            self.reload_unit_detail(unit_id);
        }
    }

    /// Close the block drill-down (the former detail = None):
    /// pop the content stack back to the wall and clear the wall
    /// selection, exactly what the old field pair did.
    pub(super) fn close_unit_detail(&mut self) {
        self.index_maintenance_return = None;
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        self.content.stack.pop_to(0);
        if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
            w.selected = None;
            w.empty_selected = None;
        }
    }

    pub(super) fn return_from_index_maintenance(&mut self) -> bool {
        let Some(ret) = self.index_maintenance_return.take() else {
            return false;
        };
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        self.content.stack.pop_to(0);
        self.page = Page::Index;
        self.open_index_detail_as(&ret.index_id, ret.branch);
        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
            st.entry_sel.clear();
            st.entry_anchor = Some(ret.entry_pos);
        }
        true
    }

    pub(super) fn load_attachments(&mut self, parent_id: &str) {
        // Async P1-B: a pure cache fill — the synchronous
        // version's failure shape was silence (the cache
        // simply stayed unfilled), so the TM flight is
        // fire-and-forget and `on_attachments_landed` keeps
        // the same silence. Repeated opens of the same parent
        // merge into the one in-flight GET (TM dedup).
        let _ = self.remote_submit_work_get(
            RemoteKind::Attachments,
            parent_id,
            format!("/v1/attachments?parent_id={parent_id}"),
        );
    }

    /// Fill-in for the attachment list read (async P1-B).
    pub(super) fn on_attachments_landed(&mut self, ev: RemoteEvent) {
        if let Ok(v) = ev.outcome {
            let arr = v
                .get("attachments")
                .and_then(|a| a.as_array())
                .cloned()
                .unwrap_or_default();
            self.att_cache.insert(ev.res_key.clone(), arr);
        }
    }

    /// Open the in-client PDF preview for an attachment: download it on a
    /// worker thread, render page 0 with PdfCraft, keep the bytes for flips.
    pub(super) fn pdf_open(&mut self, att: &Value) {
        let att_id = s(att, "id");
        let filename = s(att, "filename");
        self.pdf_seq += 1;
        let seq = self.pdf_seq;
        self.pdf_view = Some(PdfView {
            att_id: att_id.clone(),
            filename,
            bytes: None,
            page: 0,
            pages: 0,
            tex: None,
            note: "正在加载…".into(),
            seq,
        });
        let (server, token, tx) = (self.server.clone(), self.token.clone(), self.pdf_tx.clone());
        // Local-first P4: an attachment held by the local library
        // is read from its CAS first (the T0 thumbnail pattern);
        // anything else keeps the server download below, unchanged.
        let local = self.local.clone();
        std::thread::spawn(move || {
            let out = match local
                .as_deref()
                .and_then(|store| store.attachment_bytes(&att_id))
            {
                Some(bytes) => {
                    let bytes = std::sync::Arc::new(bytes);
                    render_pdf_page(&bytes, 0).map(|img| (bytes, img))
                }
                None => raw_call(
                    &server,
                    token.as_deref(),
                    "GET",
                    &format!("/v1/attachments/{att_id}/download"),
                    None,
                    false,
                )
                .and_then(|v| {
                    v.get("data_base64")
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                        .ok_or_else(|| "附件下载响应异常".to_string())
                })
                .and_then(|b| b64d(&b))
                .map(std::sync::Arc::new)
                .and_then(|bytes| render_pdf_page(&bytes, 0).map(|img| (bytes, img))),
            };
            match out {
                Ok((bytes, img)) => {
                    let _ = tx.send((att_id, seq, 0, Some(bytes), Ok(img)));
                }
                Err(e) => {
                    let _ = tx.send((att_id, seq, 0, None, Err(e)));
                }
            }
        });
    }

    /// Grid-end add card on the content page: blank block, or a block
    /// whose first version is pasted in from PowerPoint or WPS.
    pub(super) fn content_add_card(&mut self, ui: &mut egui::Ui, card_w: f32, card_h: f32) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());
        ui.painter().rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, palette_color(CARD_BORDER)),
            egui::StrokeKind::Middle,
        );
        let mut blank = resp.clicked();
        let mut paste = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(64.0);
                ui.label(
                    egui::RichText::new("+")
                        .size(34.0)
                        .color(palette_color(TEXT_FAINT)),
                );
                ui.label(
                    egui::RichText::new("新建模块")
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let w = ui.available_width();
                    ui.add_space((w - 196.0).max(0.0) / 2.0);
                    if ui
                        .add_sized(
                            [92.0, 28.0],
                            egui::Button::new(egui::RichText::new("新建空白块").size(11.5))
                                .fill(palette_color(BTN_BG))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        blank = true;
                    }
                    if ui
                        .add_sized(
                            [104.0, 28.0],
                            egui::Button::new(egui::RichText::new("粘贴 PPT 页新建").size(11.5))
                                .fill(palette_color(BTN_BG))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        paste = true;
                    }
                });
            });
        });
        // Same re-assertion as the empty-folder placeholder:
        // the scope above ends by assigning the parent cursor
        // from the child's min_rect, which is shorter than this
        // card — without this the flow would resume inside the
        // card's frame. (This function currently has no call
        // sites; the guard stays so the trap does not revive
        // with it.)
        ui.advance_cursor_after_rect(rect);
        if paste {
            self.create_unit_from_paste();
        } else if blank {
            self.create_blank_unit();
        }
    }

    pub(super) fn create_blank_unit(&mut self) {
        if !self.need_identity_local("新建模块") {
            return;
        }
        let r = self.call_work(
            "POST",
            "/v1/units",
            Some(json!({
                "name": "未命名模块",
                "group_id": self.content.import_group,
                // The uncategorized sidebar row carries the
                // Some("") sentinel; normalize it to None here
                // (same rule as the import funnel) so no
                // empty-string folder id ever goes down.
                "folder_id": self.content.folder_filter.clone().filter(|f| !f.is_empty()),
            })),
        );
        match r {
            Ok(v) => {
                let id = if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                };
                // Phase-1 (design §3.1 point 7): read-after-
                // write — the detail open below navigates from
                // the refreshed list, so consume at once.
                self.changed_now(Change::Units);
                if !id.is_empty() {
                    self.open_unit_detail(&id);
                }
            }
            Err(e) => self.msg = format!("新建失败：{e}"),
        }
    }

    /// Paste path: capture the slides copied in PowerPoint or WPS
    /// through the bridge, create a block and publish the fragment
    /// as its first version. QIMU_PASTE_FRAGMENT points at a prepared
    /// fragment file and stands in for the bridge capture in
    /// headless verification.
    pub(super) fn create_unit_from_paste(&mut self) {
        if !self.need_identity_local("粘贴新建") {
            return;
        }
        let mut from_bridge = false;
        // The bridge leg goes through the capture gate (paste
        // hardening 2026-12-02): this button used to call the
        // bridge synchronously on the UI thread — the same
        // freeze class as the paste buttons. The headless
        // fixture stays synchronous (it is a plain file read,
        // no COM). The gate's detailed outcome maps onto this
        // path's plain-capture contract: Captured is the pair,
        // NoHost / NoSlides are the old Ok(None), Err is Err —
        // and an Err now returns with its own message instead
        // of falling through to the "copy something first"
        // line, which used to overwrite it (a real capture
        // error misreported as "you copied nothing").
        let fixture: Option<std::path::PathBuf> = std::env::var("QIMU_PASTE_FRAGMENT")
            .ok()
            .map(std::path::PathBuf::from)
            .filter(|p| p.exists());
        let frag: Option<std::path::PathBuf> = match fixture {
            Some(p) => Some(p),
            None => match self.capture_gate(Some(ClipResume::PasteNew)) {
                CaptureGate::Pending => return,
                CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::Captured(
                    path,
                    _host,
                ))) => {
                    from_bridge = true;
                    Some(path)
                }
                CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::NoHost))
                | CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::NoSlides(_))) => {
                    None
                }
                CaptureGate::Outcome(Err(e)) => {
                    self.msg = craft_i18n::fmt(
                        tr("无法读取 PowerPoint / WPS 剪贴板：{e}"),
                        &[("e", &e)],
                    );
                    return;
                }
            },
        };
        let Some(path) = frag else {
            self.msg = tr("先在 PowerPoint 或 WPS 里复制页面，再点「粘贴 PPT 页新建」").into();
            return;
        };
        let read = std::fs::read(&path);
        if from_bridge {
            // Audit2 E-L2: bridge captures are one-shot temps (the
            // QIMU_PASTE_FRAGMENT fixture file is the caller's own
            // and is never deleted).
            let _ = std::fs::remove_file(&path);
        }
        let Ok(bytes) = read else {
            self.msg = "读取粘贴片段失败".into();
            return;
        };
        // Duplicate guard (paste dedup, DESIGN §6 + ruling
        // 2026-12-02 10:39): this entry is a whole-form
        // landing — the fragment publishes filtered of its
        // duplicate pages, and an all-duplicate fragment
        // creates nothing at all.
        let mut dup_note: Option<String> = None;
        let bytes = match self.group_paste_plan(&bytes) {
            GroupPastePlan::AsIs => bytes,
            GroupPastePlan::Filtered {
                bytes: kept,
                hits,
                total,
            } => {
                dup_note = Some(paste_group_dup_say(total, hits.len()));
                kept
            }
            GroupPastePlan::AllDuplicate { hits, total } => {
                self.say(paste_group_dup_say(total, hits.len()));
                return;
            }
        };
        if let Some(uid) = self.publish_bytes_as_unit(&bytes, "未命名模块", "剪贴板粘贴新建")
        {
            // Undo (Ctrl+Z): the pasted block files into the
            // trash (see UndoAction::CreatedUnits).
            self.push_undo(
                "粘贴新建模块".to_string(),
                UndoAction::CreatedUnits { ids: vec![uid.clone()] },
            );
            self.msg = dup_note.unwrap_or_else(|| "已粘贴新建模块".to_string());
            // Phase-1 (design §3.1 point 8): same read-after-
            // write shape as point 7.
            self.changed_now(Change::Units);
            self.open_unit_detail(&uid);
        }
    }

    /// Create a content block from raw PPTX bytes and publish them
    /// as its first version. Shared by 粘贴新建 and every clipboard
    /// paste path. Returns the new unit id; failures land in
    /// `self.msg`.
    pub(super) fn publish_bytes_as_unit(&mut self, bytes: &[u8], name: &str, note: &str) -> Option<String> {
        let folder = self
            .content
            .folder_filter
            .clone()
            .filter(|f| !f.is_empty());
        self.publish_bytes_as_unit_to(bytes, name, note, folder)
    }

    /// publish_bytes_as_unit with an explicit home folder
    /// (None = the library root): 解除组合 lands the split
    /// single-page blocks in the original block's own folder,
    /// not in whatever folder the wall happens to target.
    pub(super) fn publish_bytes_as_unit_to(
        &mut self,
        bytes: &[u8],
        name: &str,
        note: &str,
        folder_id: Option<String>,
    ) -> Option<String> {
        let created = self.call_work(
            "POST",
            "/v1/units",
            Some(json!({
                "name": name,
                "group_id": self.content.import_group,
                "folder_id": folder_id,
            })),
        );
        let uid = match created {
            Ok(v) => {
                if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                }
            }
            Err(e) => {
                // Paste log + voice (pastefix2b): the
                // publish choke point's failures were bare
                // msg writes — on the paste routes an
                // identical repeat would never re-display.
                // They go through say() now; the text (and
                // so the msg every caller reads afterwards)
                // is unchanged.
                paste_log("publish", &format!("create unit failed: {e}"));
                self.say(format!("新建失败：{e}"));
                return None;
            }
        };
        if uid.is_empty() {
            paste_log("publish", "create unit failed: no id in response");
            self.say("新建失败：服务器未返回模块");
            return None;
        }
        match self.call_work(
            "POST",
            &format!("/v1/units/{uid}/publish"),
            Some(json!({
                "data_base64": b64e(bytes),
                "form": "标准",
                "lang": "zh",
                "bump": "minor",
                "note": note,
            })),
        ) {
            Ok(_) => Some(uid),
            Err(e) => {
                paste_log("publish", &format!("publish unit failed: {e}"));
                self.say(format!("发布失败：{e}"));
                None
            }
        }
    }

    // ---------------- PPT clipboard (PPT 剪贴板) ----------------
    //
    // The clipboard holds ONE fragment .pptx on disk plus a JSON
    // sidecar. Host interop goes through the bridge both ways:
    // capture (already shipped) reads slides the running host
    // (PowerPoint or WPS) put on the system clipboard; publish
    // (qimu-bridge) lets the host itself render the fragment onto
    // the system clipboard, because its slide format is a private
    // serialization. Copy/cut always fill the in-app clipboard;
    // the host leg is best-effort and the status message says
    // honestly whether it happened.

    pub(super) fn unit_name(&self, uid: &str) -> String {
        for item in &self.units {
            if let Some(unit) = item.get("unit") {
                if s(unit, "id") == uid {
                    return s(unit, "name");
                }
            }
        }
        uid.to_string()
    }

    pub(super) fn unit_latest_version(&self, uid: &str) -> Option<Value> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let latest = rends.first()?.get("latest")?;
            if !latest.is_object() || s(latest, "id").is_empty() {
                return None;
            }
            return Some(latest.clone());
        }
        None
    }

    pub(super) fn unit_latest_version_id(&self, uid: &str) -> Option<String> {
        self.unit_latest_version(uid).map(|v| s(&v, "id"))
    }

    /// Page count of a block's lead rendition's latest version,
    /// from the wall list payload (the same `latest.page_count`
    /// the wall cards print). None when the block or its version
    /// is unknown.
    pub(super) fn unit_latest_page_count(&self, uid: &str) -> Option<i64> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let latest = rends.first()?.get("latest")?;
            if !latest.is_object() {
                return None;
            }
            return Some(i(latest, "page_count"));
        }
        None
    }

    pub(super) fn unit_lead_rendition(&self, uid: &str) -> Option<String> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let id = s(rends.first()?.get("rendition")?, "id");
            if id.is_empty() {
                return None;
            }
            return Some(id);
        }
        None
    }

    pub(super) fn version_fragment_bytes(&mut self, vid: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .call_work("GET", &format!("/v1/versions/{vid}/fragment"), None)
            .map_err(|e| format!("{e}"))?;
        let data = resp
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or("服务器未返回片段数据")?;
        b64d(data).map_err(|_| "片段数据损坏".to_string())
    }

    pub(super) fn ct_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row with the new-folder button at its right
        // end (user ruling 2026-11-24, correcting the same-day
        // removal): the button moved here from the tree's 全部 row.
        self.sr_folder_header(ui, "content");
        let mut selected = self.content.folder_filter.clone();
        // 未分类 entry (user ruling 2026-12-02): the content
        // tree carries the sentinel row like the index tree —
        // it is the explicit "no folder" target for imports
        // (selected == Some(""), read as folder_id None by the
        // import entries; see act_import_ppt). The wall never
        // display-filters on folder_filter (folder flow ruling
        // 2026-11-24), so the row changes create / import
        // targets only, never what renders.
        self.folder_tree(ui, &mut selected, true, "content");
        let changed = self.content.folder_filter != selected;
        if changed && self.content.stack.depth() == 1 {
            // The wall itself is the visible frame and the user
            // just clicked a sidebar folder: the one action
            // allowed to scroll the wall (user ruling
            // 2026-11-26, direction B). Register the one-shot
            // intent; content_wall takes it later in this same
            // frame (the sidebar renders before the body).
            self.content.scroll_intent = Some(selected.clone());
        }
        if changed && self.pick.is_none() && self.content.stack.depth() > 1 {
            // A folder click inside a drill-down pops back to
            // the wall and changes the selection, but registers
            // no scroll intent — the wall keeps the position it
            // had when the drill-down was opened.
            self.close_unit_detail();
        }
        self.content.folder_filter = selected;
    }

    pub(super) fn ct_main_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out: a frame's form state is rendered
        // alongside &mut self, which borrowing the stack would
        // forbid. A placeholder wall frame sits in the taken
        // frame's place meanwhile — it is never rendered; the
        // taken frame is what gets drawn.
        let depth = self.content.stack.depth();
        let mut frame = self
            .content
            .stack
            .replace_top(ContentFrame::Wall(WallState::default()));
        let closed = match &mut frame {
            ContentFrame::Unit(st) => {
                self.rendering_unit = Some(st.unit_id.clone());
                if let Some(light_pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    let modal_above = light_pos + 1 < self.overlays.len();
                    let light_unit = st.unit_id.clone();
                    // Keep the Unit frame back on the stack while light_ui
                    // runs so light_ui and binding callbacks can inspect it.
                    self.content.stack.replace_top(frame);
                    if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                        let next = ui
                            .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                            .inner;
                        if let Some(back) = next {
                            let at = light_pos.min(self.overlays.len());
                            self.overlays.insert(at, back);
                        }
                    }
                    self.rendering_unit = None;
                    let _ = light_unit;
                    if let Some(unit_id) = self.pending_unit_reload.take() {
                        self.reload_unit_detail(&unit_id);
                    }
                    return;
                }
                // #101 mount (user ruling 2026-11-30): only the
                // vertical page padding comes from the body
                // frame, sides zeroed. The title box's horizontal
                // 22px is its own style definition, applied by
                // the title box itself (UNIT_HEADER_SIDE_INSET);
                // the pick bar rides the page side inset — two
                // 22px lines, numerically equal, independently
                // sourced.
                body_frame()
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 20,
                        bottom: 14,
                    })
                    .show(ui, |ui| {
                        if self.pick.is_some() {
                            page_side_frame().show(ui, |ui| self.pick_bar(ui));
                        }
                        // The bind session (user ruling
                        // 2026-12-03) renders the frame's own
                        // detail under the floating bar — the
                        // retired pick face that used to cover
                        // the frame is gone; the detail's bind
                        // mode lives in its faces (the version
                        // cards' double-click dive, the
                        // thumbnails face's page picks).
                        self.unit_detail(ui, st);
                    });
                self.rendering_unit = None;
                st.closed
            }
            ContentFrame::Wall(w) => {
                self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
                if self.content.cache_open && self.pick.is_none() {
                    // The cache view replaces the wall this
                    // frame, so a scroll intent registered from
                    // the sidebar has nowhere to land: drop it
                    // rather than letting it fire when the wall
                    // comes back (direction B: only the click
                    // made while the wall shows may scroll it).
                    self.content.scroll_intent = None;
                    self.content_cache_body(ui);
                } else {
                    self.content_wall(ui, w);
                }
                false
            }
        };
        if self.content.stack.depth() == depth {
            if closed {
                if !self.return_from_index_maintenance() {
                    self.content.stack.pop();
                }
            } else {
                self.content.stack.replace_top(frame);
            }
        }
        if let Some(unit_id) = self.pending_unit_reload.take() {
            self.reload_unit_detail(&unit_id);
        }
        if let Some(unit_id) = self.content.bind_host_restore.take() {
            // The bind session's deferred host restore (user
            // ruling 2026-12-03): the wall entry popped the
            // unit frame the #105 light was floating over;
            // reopen it now that the rendered frame is back
            // in place, so the restored light has its unit
            // host again. Only a settled session leaves this
            // behind (the flag is written by the settle
            // itself, after the pick is taken).
            if self.pick.is_none() {
                self.open_unit_detail(&unit_id);
            }
        }
    }

    /// The maintenance wall (root frame body): the block card
    /// grid (plus the deep-jump back link when arriving from Home).
    /// Whether `p` is blank wall background: inside the scroll
    /// viewport but on no card, folder header row or
    /// empty-folder placeholder of the current frame. Gaps
    /// between cards, the tail of a card row and the space
    /// below the last block are background; everything the
    /// flow built as content is not.
    pub(super) fn wall_blank_hit(w: &WallState, viewport: egui::Rect, p: egui::Pos2) -> bool {
        viewport.contains(p)
            && !w.card_rects.iter().any(|(_, _, r)| r.contains(p))
            && !w.header_rects.iter().any(|r| r.contains(p))
            && !w.empty_rects.iter().any(|(_, r)| r.contains(p))
    }

    /// The wall's clickable seam bands for this frame (paste
    /// plan §2.2), from the frame's card geometry: for every
    /// card the gap band at its left edge (seat = in front of
    /// that card); the trailing band after each row's last
    /// card (seat = the next row's first card of the same
    /// folder, else the folder group's end); and the band
    /// between two rows of one folder (seat = the lower row's
    /// first card). An empty folder's placeholder stands in as
    /// the folder's lone card (user ruling 2026-12-02): a band
    /// on each of its sides, both seating at the group's end —
    /// the only seat an empty folder has. Bands live inside
    /// the gaps only — they never overlap a card rect — and
    /// the blank-click hit test yields them.
    pub(super) fn wall_seam_bands(
        w: &WallState,
    ) -> Vec<(egui::Rect, Option<String>, Option<String>)> {
        let mut bands = Vec::new();
        let rects = &w.card_rects;
        let mut row_start = 0;
        while row_start < rects.len() {
            let mut row_end = row_start + 1;
            while row_end < rects.len()
                && (rects[row_end].2.top() - rects[row_start].2.top()).abs()
                    <= 1.0
                && rects[row_end].1 == rects[row_start].1
            {
                row_end += 1;
            }
            let folder = rects[row_start].1.clone();
            // The row's inter-card gap (for the edge bands);
            // the flow's own spacing when the row holds one
            // card.
            let gap = if row_end - row_start > 1 {
                rects[row_start + 1].2.left() - rects[row_start].2.right()
            } else {
                12.0
            };
            for i in row_start..row_end {
                let r = rects[i].2;
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(r.left() - gap, r.top()),
                        egui::pos2(r.left(), r.bottom()),
                    ),
                    folder.clone(),
                    Some(rects[i].0.clone()),
                ));
            }
            // Trailing band after the row's last card.
            let last = rects[row_end - 1].2;
            let seat = if row_end < rects.len()
                && rects[row_end].1 == folder
            {
                Some(rects[row_end].0.clone())
            } else {
                None
            };
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(last.right(), last.top()),
                    egui::pos2(last.right() + gap, last.bottom()),
                ),
                folder.clone(),
                seat,
            ));
            // Horizontal band between this row and the next
            // (same folder only — between folder blocks the
            // header owns the space).
            if row_end < rects.len() && rects[row_end].1 == folder {
                let lower = rects[row_end].2;
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(rects[row_start].2.left() - gap, last.bottom()),
                        egui::pos2(last.right() + gap, lower.top()),
                    ),
                    folder.clone(),
                    Some(rects[row_end].0.clone()),
                ));
            }
            row_start = row_end;
        }
        // Empty folders hold no cards, so the loop above gives
        // them no bands; their placeholder's two side bands
        // (the lone-card gap, the same 12pt the single-card
        // rows above fall back to) seat at the folder group's
        // end. The pinned seam paints the placeholder's own
        // frame for that seat (paint_wall_seam's no-cards
        // branch) — the feedback an append drop already paints.
        for (folder, r) in &w.empty_rects {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top()),
                    egui::pos2(r.left(), r.bottom()),
                ),
                folder.clone(),
                None,
            ));
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.right(), r.top()),
                    egui::pos2(r.right() + 12.0, r.bottom()),
                ),
                folder.clone(),
                None,
            ));
        }
        bands
    }

    /// The seam band under `p`, as its (folder, before) seat.
    pub(super) fn wall_seam_at(
        bands: &[(egui::Rect, Option<String>, Option<String>)],
        p: egui::Pos2,
    ) -> Option<(Option<String>, Option<String>)> {
        bands
            .iter()
            .find(|(r, _, _)| r.contains(p))
            .map(|(_, f, b)| (f.clone(), b.clone()))
    }

    /// Paint one wall seam in the drag seam's own geometry
    /// (card_drag_resolve's paint, shared with the click-pin):
    /// a 2pt line in the gap in front of the seat card; after
    /// the folder's last card for an end seat — under the row
    /// when the row is full; the empty placeholder's frame
    /// when the folder holds no cards.
    pub(super) fn paint_wall_seam(
        ui: &mut egui::Ui,
        w: &WallState,
        clip: egui::Rect,
        folder: &Option<String>,
        before: &Option<String>,
        stroke: egui::Stroke,
    ) {
        match before {
            Some(bid) => {
                if let Some((_, _, r)) =
                    w.card_rects.iter().find(|(id, _, _)| id == bid)
                {
                    let x = (r.left() - 6.0).max(clip.left() + 1.0);
                    ui.painter().line_segment(
                        [
                            egui::pos2(x, r.top() + 2.0),
                            egui::pos2(x, r.bottom() - 2.0),
                        ],
                        stroke,
                    );
                }
            }
            None => {
                let last_in = w
                    .card_rects
                    .iter()
                    .filter(|(_, f, _)| f == folder)
                    .last();
                if let Some((_, _, r)) = last_in {
                    if r.right() + 12.0 < clip.right() {
                        let x = r.right() + 6.0;
                        ui.painter().line_segment(
                            [
                                egui::pos2(x, r.top() + 2.0),
                                egui::pos2(x, r.bottom() - 2.0),
                            ],
                            stroke,
                        );
                    } else {
                        let y = r.bottom() + 6.0;
                        ui.painter().line_segment(
                            [
                                egui::pos2(clip.left() + 4.0, y),
                                egui::pos2(clip.right() - 4.0, y),
                            ],
                            stroke,
                        );
                    }
                } else if let Some((_, r)) =
                    w.empty_rects.iter().find(|(f, _)| f == folder)
                {
                    ui.painter().rect_stroke(
                        *r,
                        6.0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }

    pub(super) fn content_wall(&mut self, ui: &mut egui::Ui, w: &mut WallState) {
        // Card drag long-press gate (user ruling 2026-11-25):
        // the folder tree's gate in the same shape — a press on
        // a card arms only after it has rested
        // LONG_PRESS_SECS within
        // FOLDER_PRESS_MOVE_TOLERANCE; until then the card is a
        // plain click target and the wall scrolls exactly as
        // before. The press itself is created in flow_unit_card;
        // the drop is resolved after the render
        // (card_drag_resolve), when every card rect is known.
        enum CardPressStep {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut self.card_press {
            None => CardPressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => CardPressStep::Keep,
                LongPressStep::Cancel => CardPressStep::Cancel,
                LongPressStep::Arm => CardPressStep::Arm,
            },
        };
        match step {
            CardPressStep::Cancel => self.card_press = None,
            CardPressStep::Arm => {
                if let Some(press) = &self.card_press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        CardDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            CardPressStep::Keep => {}
        }
        if let Some(press) = &self.card_press {
            if press.gate.armed {
                // Keep the payload warm every frame, the way
                // dnd_drag_source does for its own drags.
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    CardDrag {
                        ids: press.ids.clone(),
                    },
                );
            }
        }
        // Escape aborts a drag at the plugin level (the payload
        // is cleared at pass start): mirror that in the press
        // state so the ghost disappears too.
        if matches!(&self.card_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<CardDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.card_press = None;
        }
        // This page's mount narrows the shared frame's right
        // margin to 12 (user ruling 2026-11-30): the other 10 of
        // the page's 22px right line is the wall scroll area's
        // right reserve (see the ScrollArea below), which parks
        // the floating scroll bar inside the gap instead of over
        // the last column. body_frame() itself — and every other
        // page's 22 — is untouched.
        body_frame()
            .inner_margin(egui::Margin {
                left: PAGE_PAD_L as i8,
                right: 12,
                top: 20,
                bottom: 14,
            })
            .show(ui, |ui| {
            if self.pick.is_some() {
                // The pick bar is frame content, not scroll
                // content: hand the reserve back so the bar
                // keeps the page's 22px right line unchanged.
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 10,
                        top: 0,
                        bottom: 0,
                    })
                    .show(ui, |ui| self.pick_bar(ui));
            }
            if matches!(self.pick, Some(PickState::Bind { .. }))
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                // The bind session's Esc on the wall (user
                // ruling 2026-12-03): cancel back to the
                // stashed #105 light. The app-level back key
                // stands down for the session
                // (esc_interaction_active), so the wall
                // consumes the key in its own render pass —
                // the retired pick face's discipline, kept.
                // Everything below is the wall's own render,
                // unchanged: the session only re-reads the
                // card clicks (flow_unit_card's bind arm).
                self.cancel_bind_pick();
                return;
            }
            // The toolbar row renders ONLY when it has content —
            // the home deep-jump's back link (user ruling
            // 2026-11-30: an always-rendered but empty row still
            // eats 19px of solid canvas above the wall and reads
            // as part of the top cover layer; the showroom wall
            // and the index overview already guard the row this
            // way). No search box, no import actions and no
            // import-group picker on the wall (user ruling
            // 2026-11-24): the wall is the block grid only.
            // Imports stay on the home / sidebar entries
            // (act_import_ppt is wired there).
            if self.pick.is_none() && self.deep_source == Some(Page::Home) {
                ui.horizontal(|ui| {
                    if text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0) {
                        self.deep_source = None;
                        self.page = Page::Home;
                    }
                });
            } // pick.is_none() toolbar block
            // No spacer under the toolbar row (top-height
            // unification, user ruling 2026-11-28): the first
            // folder head follows the frame's 20pt top directly,
            // the prototype's mod-band position.
            if let Some(hits) = w.search_hits.clone() {
                ui.label(egui::RichText::new("搜索结果").strong());
                if let Some(arr) = hits.get("hits").and_then(|h| h.as_array()) {
                    for h in arr {
                        let u = h.get("unit").cloned().unwrap_or(json!({}));
                        let v = h.get("version").cloned().unwrap_or(json!({}));
                        if ui
                            .button(format!("{} · v{}", s(&u, "name"), s(&v, "semver")))
                            .clicked()
                        {
                            self.open_unit_detail(&s(&u, "id"));
                        }
                    }
                }
                ui.add_space(8.0);
            }
            let my_name = self
                .user
                .as_ref()
                .map(|u| s(u, "display_name"))
                .unwrap_or_default();
            // The scroll viewport, stashed from inside the
            // closure for the blank-click hit test after the
            // render (NOTHING until the closure first runs).
            let mut wall_viewport = egui::Rect::NOTHING;
            egui::ScrollArea::vertical()
                .id_salt("content-wall")
                // Right reserve (user ruling 2026-11-30): the
                // floating scroll bar allocates no layout width
                // (ScrollStyle::floating_allocated_width is 0) and
                // paints over the content's right edge — 4pt at
                // rest, up to the 10pt bar_width over the bar
                // area — so the last column's visible right gap
                // grew past the page's 22 whenever the bar
                // showed. This 10pt right content margin parks
                // the bar in the gap: the grid's right edge now
                // sits at 12 (frame, at this page's mount) + 10
                // (this reserve) = 22 from the content column's
                // right edge, bar or no bar.
                .content_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    // Card grid (prototype .grid): fluid columns,
                    // 12px gaps. Column rule = the #211 standard
                    // (user ruling 2026-11-30: the #6 and #7 card
                    // widths take #211 as the standard):
                    // showroom_columns with a 280 minimum decides
                    // the count and the floored equal-stretch
                    // width. That width is a painted footprint --
                    // a #211 tile allocates it exactly, stroke
                    // inside the allocation -- while a wall card's
                    // frame claims its content width plus the
                    // 2x1.5 stroke ring (the index overview's
                    // back-out), so the content width backs the
                    // ring out and the painted card lands on the
                    // #211 width.
                    let (columns, grid_w) = showroom_columns(ui, 280.0);
                    let per_row = columns as f32;
                    let card_w = (grid_w - 3.0).max(3.0);
                    let cover_h = card_w * 9.0 / 16.0;
                    let card_h = cover_h + CARD_BODY_H;
                    // Folder flow (user ruling 2026-11-24): the wall
                    // does NOT filter to the sidebar's folder any
                    // more. Every folder renders as one continuous
                    // block — header row (folder name + its note in
                    // small type), a rule under the header, then the
                    // folder's cards — in depth-first tree order;
                    // a folder with no blocks keeps a one-card-high
                    // placeholder so its section still shows.
                    // Folder-less blocks close the flow as one
                    // untitled group (no fake folder name). The
                    // sidebar selection only scrolls the matching
                    // block into view; it stays the create / import
                    // target folder, never a display filter.
                    // Scope isolation (user ruling 2026-11-25): the
                    // flow shows the content board's own folders
                    // only — the same set as the page's left
                    // sidebar tree (scope "content"). Other boards'
                    // folders (showroom plaza, index, …) never
                    // render as blocks here.
                    // Derived wall structure (perf line P1):
                    // the folder flow's grouping — the
                    // content-scope folders in tree order, their
                    // depths, each folder's unit rows, the
                    // folder-less tail — is precomputed once per
                    // data generation and cached on the App
                    // (wall_cache, keyed by folders_gen /
                    // units_gen). A steady-state frame takes the
                    // cached structure out, reads it verbatim and
                    // hands it back at the end of this closure,
                    // instead of cloning both full lists and
                    // re-grouping them folder × unit on every
                    // frame. The cache is taken (not borrowed)
                    // because the folder loop below calls &mut
                    // self renderers; it is restored under the
                    // generation key it was taken with, so a
                    // mid-frame data landing (which moves a
                    // generation) simply misses the key next
                    // frame and rebuilds.
                    let wall_gens = (self.folders_gen, self.units_gen);
                    let derived = match self.wall_cache.take() {
                        Some((gf, gu, d)) if (gf, gu) == wall_gens => d,
                        _ => WallDerived::build(&self.folders, &self.units),
                    };
                    let ordered = &derived.folders;
                    // A paste scroll target whose block has
                    // left the wall before its row ever
                    // rendered (the paste undone, the block
                    // deleted) retires here; a live target
                    // survives until its row builds below.
                    let scroll_target_alive =
                        w.scroll_to_unit.as_ref().map(|target| {
                            self.units.iter().any(|it| {
                                it.get("unit").map(|u| s(u, "id")).unwrap_or_default()
                                    == *target
                            })
                        });
                    if scroll_target_alive == Some(false) {
                        w.scroll_to_unit = None;
                    }
                    // Scroll positioning is event-driven (user
                    // ruling 2026-11-26, direction B): take the
                    // one-shot intent a sidebar folder click
                    // registered while this wall was showing, and
                    // act on it exactly once. Every other change
                    // of `folder_filter` — drill-down returns,
                    // page re-entry resets, deep-jump presets,
                    // folder-delete drains — reaches this render
                    // with no intent pending and leaves the
                    // scroll position exactly where the user
                    // left it.
                    let scroll_intent = self.content.scroll_intent.take();
                    if matches!(scroll_intent, Some(None)) {
                        ui.scroll_to_cursor(Some(egui::Align::TOP));
                    }
                    // Folder-flow virtualization (2026-11-25): once
                    // the wall holds FLOW_VIRTUALIZE_MIN blocks or
                    // more, a folder header or a card row whose rect
                    // misses the visible band (the scroll viewport,
                    // widened by one screenful above and below) is
                    // replaced by an equal-height spacer instead of
                    // built widgets. Positions, the total content
                    // height and the scrollbar are unchanged: every
                    // spacer advances the cursor by exactly the
                    // amount the real widgets would have (see
                    // FlowMetrics for where the heights come from,
                    // and flow_grid_virtual for the row geometry).
                    // Anything not yet measured builds for real, so
                    // the first frames render exactly like the
                    // un-virtualized wall; below the threshold the
                    // wall takes the original path verbatim.
                    let virt = self.units.len() >= FLOW_VIRTUALIZE_MIN;
                    let clip = ui.clip_rect();
                    wall_viewport = clip;
                    let band = egui::Rect::from_min_max(
                        egui::pos2(clip.min.x, clip.min.y - clip.height()),
                        egui::pos2(clip.max.x, clip.max.y + clip.height()),
                    );
                    if (w.flow_metrics_ppp - ui.ctx().pixels_per_point()).abs() > 0.001 {
                        w.flow_metrics = FlowMetrics::default();
                        w.flow_metrics_ppp = ui.ctx().pixels_per_point();
                    }
                    // This frame's card geometry for the card
                    // drag's drop resolution — filled by the
                    // folder loop below, read after the render.
                    w.card_rects.clear();
                    w.block_rects.clear();
                    w.empty_rects.clear();
                    w.empty_btn_rects.clear();
                    w.header_rects.clear();
                    let per_row_n = (per_row as usize).max(1);
                    let mut first_block = true;
                    for (fi, f) in ordered.iter().enumerate() {
                        let fid = s(f, "id");
                        let depth = derived.depths[fi];
                        let items = &derived.groups[fi];
                        if !first_block {
                            ui.add_space(14.0);
                        }
                        first_block = false;
                        // The block's drop region for the card
                        // drag starts at its header (registered
                        // after the block's grid, below).
                        let block_top = ui.cursor().min.y;
                        let is_anchor = matches!(
                            &scroll_intent,
                            Some(Some(want)) if want == &fid
                        );
                        let editing_this =
                            matches!(&w.flow_edit, Some(e) if e.folder_id == fid);
                        // On the virtualized path a header fully
                        // outside the band becomes one spacer
                        // allocation whose advance equals the
                        // header's measured advance (a single
                        // allocation advances by its height plus
                        // the layout's trailing item spacing,
                        // hence the −12). The scroll-anchor target
                        // and the folder under edit always build
                        // for real: the anchor needs the header's
                        // rect, and the editor must not be dropped.
                        let header_spacer = if virt && !is_anchor && !editing_this {
                            let top = ui.cursor().min.y;
                            w.flow_metrics.header_adv_for(&fid, depth).filter(|adv| {
                                !band.intersects(egui::Rect::from_min_size(
                                    egui::pos2(band.min.x, top),
                                    egui::vec2(band.width(), *adv),
                                ))
                            })
                        } else {
                            None
                        };
                        if let Some(adv) = header_spacer {
                            ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), (adv - 12.0).max(0.0)),
                                egui::Sense::hover(),
                            );
                        } else {
                            let y0 = ui.cursor().min.y;
                            self.flow_folder_header(ui, w, f, depth, is_anchor);
                            // The header row is content for
                            // the blank-click hit test (its
                            // double-click rename must never
                            // read as a background click).
                            w.header_rects.push(egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, y0),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ));
                            if !editing_this {
                                let adv = ui.cursor().min.y - y0;
                                w.flow_metrics.record_header(&fid, depth, adv);
                            }
                        }
                        if items.is_empty() {
                            // Empty folder: a one-card-high frame
                            // where its cards would be (the
                            // content_add_card placeholder's frame),
                            // carrying the two import entries (user
                            // ruling 2026-11-25): 导入 PPT opens the
                            // picker and files the deck into THIS
                            // folder (act_import_ppt_into), and 智能
                            // 分块导入 renders in the greyed
                            // placeholder form until the AI proposer
                            // lands. The buttons live inside the
                            // frame's allocation; the flow's geometry
                            // (and FlowMetrics, which never measured
                            // this frame) keys off that allocation
                            // alone — which is why the cursor is
                            // re-asserted past the frame right after
                            // the button scope below (see there). The
                            // placeholder shows exactly while the
                            // folder holds no unit rows: lazy-open
                            // wrapper units are unit rows, so it
                            // disappears the moment an import starts
                            // landing, and returns if the folder is
                            // emptied again.
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(card_w, card_h),
                                egui::Sense::hover(),
                            );
                            w.empty_rects.push((Some(fid.clone()), rect));
                            // A selected placeholder wears the
                            // wall cards' selection caliber
                            // (accent at 1.5): the frame is
                            // hand-painted over a fixed
                            // allocation, so the wider stroke
                            // moves nothing — color and weight
                            // only, never geometry.
                            let ph_stroke = if w.empty_selected.as_deref()
                                == Some(fid.as_str())
                            {
                                egui::Stroke::new(1.5, palette_color(ACCENT))
                            } else {
                                egui::Stroke::new(
                                    1.0,
                                    palette_color(CARD_BORDER),
                                )
                            };
                            ui.painter().rect_stroke(
                                rect,
                                6.0,
                                ph_stroke,
                                egui::StrokeKind::Middle,
                            );
                            let mut do_import = false;
                            // The import button's rect, handed
                            // out of the button scope below (the
                            // do_import pattern) for the
                            // placeholder-select press shield.
                            let mut import_btn_rect: Option<egui::Rect> = None;
                            // The placeholder's import button
                            // takes the same right-click as the
                            // toolbar's (user ruling 2026-12-01):
                            // 导入为{语言} for the one folder this
                            // placeholder stands in.
                            let mut import_lang: Option<String> = None;
                            let lang_options = self.mark_lang_options();
                            ui.scope_builder(
                                egui::UiBuilder::new().max_rect(rect),
                                |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add_space((rect.height() - 28.0) / 2.0);
                                        // The smart-import button
                                        // is hand-painted (the
                                        // placeholder doctrine of
                                        // tool_slot_placeholder /
                                        // deckbar_placeholder: a
                                        // disabled widget swallows
                                        // its hover text), so both
                                        // widths are measured up
                                        // front to centre the pair.
                                        let smart_label = tr("智能分块导入");
                                        let smart_galley = ui.painter().layout_no_wrap(
                                            smart_label.to_string(),
                                            egui::FontId::proportional(12.5),
                                            palette_color(TEXT_WEAK).gamma_multiply(0.5),
                                        );
                                        let smart_w = smart_galley.size().x + 24.0;
                                        let import_label = tr("导入 PPT");
                                        let import_galley = ui.painter().layout_no_wrap(
                                            import_label.to_string(),
                                            egui::FontId::proportional(12.5),
                                            egui::Color32::WHITE,
                                        );
                                        let import_w = import_galley.size().x + 32.0;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let w = ui.available_width();
                                            ui.add_space(
                                                (w - import_w - 8.0 - smart_w).max(0.0)
                                                    / 2.0,
                                            );
                                            // The primary form,
                                            // identical to
                                            // btn_primary's
                                            // construction (accent
                                            // fill, white 12.5 label,
                                            // radius 6, 28 high) at
                                            // the measured width.
                                            let import_resp = ui.add_sized(
                                                [import_w, 28.0],
                                                egui::Button::new(
                                                    egui::RichText::new(import_label)
                                                        .size(12.5)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(ACCENT)
                                                .corner_radius(6),
                                            );
                                            // The button's own rect,
                                            // handed out through the
                                            // local (the wall state
                                            // is shadowed by the row
                                            // width in this closure):
                                            // a press here belongs
                                            // to the button, never to
                                            // the placeholder-select
                                            // press in the epilogue.
                                            import_btn_rect =
                                                Some(import_resp.rect);
                                            if import_resp.clicked() {
                                                do_import = true;
                                            }
                                            import_resp.context_menu(|ui| {
                                                ui.set_min_width(140.0);
                                                for (code, label) in &lang_options {
                                                    if ui
                                                        .button(format!(
                                                            "导入为{label}"
                                                        ))
                                                        .clicked()
                                                    {
                                                        import_lang =
                                                            Some(code.clone());
                                                        ui.close();
                                                    }
                                                }
                                            });
                                            ui.add_space(8.0);
                                            let (srect, sresp) = ui.allocate_exact_size(
                                                egui::vec2(smart_w, 28.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                srect,
                                                6.0,
                                                palette_color(BTN_BG).gamma_multiply(0.5),
                                            );
                                            let spos =
                                                srect.center() - smart_galley.size() / 2.0;
                                            ui.painter().galley(
                                                spos,
                                                smart_galley,
                                                palette_color(TEXT_WEAK).gamma_multiply(0.5),
                                            );
                                            sresp.on_hover_text(tr(
                                                "智能分块导入（AI 即将上线）",
                                            ));
                                        });
                                    });
                                },
                            );
                            if let Some(br) = import_btn_rect {
                                w.empty_btn_rects.push(br);
                            }
                            // The button scope above must not size
                            // this block: scope_builder closes by
                            // advancing the parent cursor past the
                            // child Ui's min_rect, and the placer's
                            // advance ASSIGNS the cursor
                            // (Layout::advance_after_rects), so the
                            // centred button row — whose min_rect is
                            // only about half the frame — pulls the
                            // cursor back up into the frame just
                            // allocated, and the next folder's header
                            // renders inside the placeholder (the
                            // collapsed-placeholder bug, user report
                            // 2026-11-25). Re-assert the frame's own
                            // advance so the placeholder occupies
                            // exactly one card height in the flow, on
                            // the plain and virtualized paths alike
                            // (this branch always builds for real).
                            ui.advance_cursor_after_rect(rect);
                            if let Some(code) = import_lang {
                                self.act_import_ppt_into_lang(
                                    Some(fid.clone()),
                                    Some(code),
                                );
                            } else if do_import {
                                self.act_import_ppt_into(Some(fid.clone()));
                            }
                        } else if virt {
                            self.flow_grid_virtual(
                                ui,
                                w,
                                items,
                                card_w,
                                card_h,
                                cover_h,
                                per_row_n,
                                Some(&fid),
                                &my_name,
                                band,
                                is_anchor,
                            );
                        } else {
                            self.flow_grid_plain(
                                ui,
                                w,
                                items,
                                card_w,
                                card_h,
                                per_row_n,
                                Some(&fid),
                                &my_name,
                            );
                        }
                        w.block_rects.push((
                            Some(fid.clone()),
                            egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, block_top),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ),
                        ));
                        ui.add_space(12.0);
                    }
                    // Folder-less blocks (and blocks whose folder
                    // no longer exists — or whose folder id names
                    // another board's folder, which this flow never
                    // renders as a block): one untitled card group
                    // closing the flow. Units live only on this
                    // board, so a block filed under a foreign folder
                    // has no other home surface; it joins the loose
                    // group instead of vanishing (orphan check
                    // 2026-11-30).
                    let root_items = &derived.root;
                    if !root_items.is_empty() {
                        if !first_block {
                            ui.add_space(14.0);
                        }
                        let root_top = ui.cursor().min.y;
                        if virt {
                            self.flow_grid_virtual(
                                ui,
                                w,
                                root_items,
                                card_w,
                                card_h,
                                cover_h,
                                per_row_n,
                                None,
                                &my_name,
                                band,
                                false,
                            );
                        } else {
                            self.flow_grid_plain(
                                ui,
                                w,
                                root_items,
                                card_w,
                                card_h,
                                per_row_n,
                                None,
                                &my_name,
                            );
                        }
                        w.block_rects.push((
                            None,
                            egui::Rect::from_min_max(
                                egui::pos2(clip.min.x, root_top),
                                egui::pos2(clip.max.x, ui.cursor().min.y),
                            ),
                        ));
                    }
                    // Hand the derived structure back under the
                    // generation key it was taken with (see the
                    // take at the top of this closure).
                    self.wall_cache = Some((wall_gens.0, wall_gens.1, derived));
                });
            // Card drag: resolve the drop against this frame's
            // card geometry and paint the seam / ghost (see the
            // gate at the top of this function). A drop on a
            // sidebar folder has already been consumed by the
            // folder tree, which renders before this panel and
            // cleared the press.
            self.card_drag_resolve(ui, w);
            // Click-to-pin seam: the drag's seam, pinned by a
            // clean click in a card gap. The bands come from
            // this frame's card geometry; the blank-click
            // handling below yields them (its hit test
            // subtracts the bands). The pin and the selection
            // are mutually exclusive (user ruling 2026-12-02):
            // a landed pin clears the card selection and the
            // placeholder anchor, a card click retires the
            // pin, and a blank click anywhere else retires
            // both together. A press that travels is a
            // scroll: no pin, exactly the blank click's rule.
            // Pick mode, an open dialog and an arming drag
            // all stand the seam down — the drag's own seam
            // takes over the gesture, and Esc retires the pin
            // (the app-level back key stands down for it:
            // esc_interaction_active).
            let seam_bands = Self::wall_seam_bands(w);
            let drag_armed =
                matches!(&self.card_press, Some(p) if p.gate.armed);
            if drag_armed {
                w.pinned_seam = None;
                w.seam_press = None;
            }
            let seam_live = self.pick.is_none()
                && !self.delete_key_dialog_open()
                && !drag_armed;
            if seam_live
                && w.pinned_seam.is_some()
                && ui.ctx().memory(|m| m.focused().is_none())
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                w.pinned_seam = None;
                w.seam_press = None;
            }
            if seam_live {
                let (sm_pressed, sm_released, sm_pos) = ui.input(|i| {
                    (
                        i.pointer.primary_pressed(),
                        i.pointer.primary_released(),
                        i.pointer.interact_pos(),
                    )
                });
                if sm_pressed {
                    w.seam_press = sm_pos.and_then(|p| {
                        Self::wall_seam_at(&seam_bands, p)
                            .map(|(f, b)| (p, f, b))
                    });
                }
                if sm_released {
                    if let Some((origin, f, b)) = w.seam_press.take() {
                        let still = sm_pos.is_some_and(|p| {
                            p.distance(origin) <= BLANK_CLICK_TRAVEL
                                && Self::wall_seam_at(&seam_bands, p)
                                    .is_some_and(|(f2, b2)| f2 == f && b2 == b)
                        });
                        if still {
                            // The pin takes the wall's one
                            // activation (user ruling
                            // 2026-12-02): the card selection
                            // and the placeholder anchor clear
                            // as the pin lands.
                            w.selected = None;
                            w.multi.clear();
                            w.empty_selected = None;
                            w.pinned_seam = Some((f, b));
                        }
                    }
                }
                // Hover affordance: the seam in the band under
                // the pointer, weak — the drag seam's line in
                // its inactive state.
                if let Some(p) = sm_pos {
                    if let Some((f, b)) = Self::wall_seam_at(&seam_bands, p) {
                        if w.pinned_seam.as_ref() != Some(&(f.clone(), b.clone())) {
                            Self::paint_wall_seam(
                                ui,
                                w,
                                wall_viewport,
                                &f,
                                &b,
                                egui::Stroke::new(
                                    2.0,
                                    palette_color(TEXT_WEAK),
                                ),
                            );
                        }
                    }
                }
            } else {
                w.seam_press = None;
            }
            // The pinned seam paints in the drag seam's own
            // geometry, accent-strong.
            if let Some((f, b)) = w.pinned_seam.clone() {
                Self::paint_wall_seam(
                    ui,
                    w,
                    wall_viewport,
                    &f,
                    &b,
                    egui::Stroke::new(2.0, palette_color(ACCENT)),
                );
            }
            // Pin validation: a seat whose before-card no
            // longer exists (deleted / dissolved) retires
            // rather than pasting into a stale seat. The unit
            // list is the test, not the frame's rects — a
            // scrolled-out card keeps its pin.
            if let Some((_, Some(b))) = &w.pinned_seam {
                let alive = self.units.iter().any(|it| {
                    it.get("unit")
                        .and_then(|u| u.get("id"))
                        .and_then(|v| v.as_str())
                        == Some(b.as_str())
                });
                if !alive {
                    w.pinned_seam = None;
                }
            }
            // Blank-background click clears the selection (user
            // ruling 2026-11-26): a primary press inside the
            // viewport that lands on background is remembered in
            // `w.blank_press`; a release within
            // BLANK_CLICK_TRAVEL of it, still on background,
            // drops the anchor and the multi-selection together,
            // and the deck bar's count and greying follow on
            // their own (they read these two fields every frame —
            // no refresh path is involved). A press that travels
            // is a scroll, not a click; a press that starts or
            // ends on content belongs to that content — a card
            // press never records a candidate, so a drag's
            // release over background cannot clear the set it is
            // moving. Pick mode and open dialogs shield the
            // selection, the same shield the keyboard shortcuts
            // use (`delete_key_dialog_open`). One pick is the
            // exception (user ruling 2026-12-02): the create
            // pick's selection lives in the pick state, not in
            // the wall's fields, and its blank click clears
            // THAT selection — the shared wall model's blank
            // rule applied to the pick's own set; the wall's
            // own selection underneath is never the pick's to
            // touch.
            let (bg_pressed, bg_released, bg_pos) = ui.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.pointer.primary_released(),
                    i.pointer.interact_pos(),
                )
            });
            if bg_pressed {
                // Seam bands are not background: a press in a
                // gap belongs to the seam machine above, never
                // to the blank click (paste plan §2.2).
                let hit = bg_pos.is_some_and(|p| {
                    Self::wall_blank_hit(w, wall_viewport, p)
                        && Self::wall_seam_at(&seam_bands, p).is_none()
                });
                let blank_live = self.pick.is_none()
                    || matches!(self.pick, Some(PickState::CreateIndex { .. }));
                w.blank_press = if hit && blank_live && !self.delete_key_dialog_open() {
                    bg_pos
                } else {
                    None
                };
            }
            if bg_released {
                if let Some(origin) = w.blank_press.take() {
                    let on_blank = bg_pos.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && Self::wall_blank_hit(w, wall_viewport, p)
                            && Self::wall_seam_at(&seam_bands, p).is_none()
                    });
                    if on_blank && !self.delete_key_dialog_open() {
                        if let Some(PickState::CreateIndex {
                            anchor,
                            selected,
                            versions,
                            ..
                        }) = &mut self.pick
                        {
                            *anchor = None;
                            selected.clear();
                            versions.clear();
                        } else if self.pick.is_none() {
                            w.selected = None;
                            w.multi.clear();
                            w.empty_selected = None;
                            w.pinned_seam = None;
                        }
                    }
                }
            }
            // Empty-placeholder click selects the placeholder
            // (user ruling 2026-12-02): the blank click's
            // press/release discipline transplanted onto the
            // placeholder's rect — a primary press on the
            // placeholder (off its import button: the button's
            // click stays the button's) is remembered in
            // `w.empty_press`; a release within
            // BLANK_CLICK_TRAVEL, still on the same placeholder,
            // makes it the wall's selection anchor: the card
            // anchor and the multi set clear and the seam pin
            // retires, exactly what a plain card click does
            // to a stale anchor. Pick mode
            // and open dialogs shield it — the blank click's own
            // shield. A press that travels is a scroll; a
            // release elsewhere consumes it silently. The seam
            // bands beside the placeholder are a separate
            // gesture (the seam machine above owns them), and a
            // press on the placeholder itself is never blank
            // background (wall_blank_hit subtracts it), so the
            // three click machines cannot steal each other's
            // gestures.
            if bg_pressed {
                w.empty_press =
                    if self.pick.is_none() && !self.delete_key_dialog_open() {
                        bg_pos.and_then(|p| {
                            w.empty_rects
                                .iter()
                                .find(|(_, r)| {
                                    r.contains(p)
                                        && !w.empty_btn_rects
                                            .iter()
                                            .any(|b| b.contains(p))
                                })
                                .and_then(|(f, _)| {
                                    f.clone().map(|fid| (p, fid))
                                })
                        })
                    } else {
                        None
                    };
            }
            if bg_released {
                if let Some((origin, fid)) = w.empty_press.take() {
                    let on_same = bg_pos.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && w.empty_rects.iter().any(|(f, r)| {
                                f.as_deref() == Some(fid.as_str())
                                    && r.contains(p)
                            })
                    });
                    if on_same
                        && self.pick.is_none()
                        && !self.delete_key_dialog_open()
                    {
                        w.selected = None;
                        w.multi.clear();
                        w.pinned_seam = None;
                        w.empty_selected = Some(fid);
                    }
                }
            }
            // Placeholder-anchor validation: the anchor retires
            // when its folder fills up (the placeholder is gone)
            // or the folder itself vanishes. This frame's
            // empty_rects are the test — the empty branch always
            // builds for real, so a live empty folder always has
            // a rect here.
            if let Some(fid) = &w.empty_selected {
                if !w.empty_rects
                    .iter()
                    .any(|(f, _)| f.as_deref() == Some(fid.as_str()))
                {
                    w.empty_selected = None;
                }
            }
            // The press watch ends with the gesture.
            if !ui.input(|i| i.pointer.primary_down()) {
                self.card_press = None;
            }
        });
    }

    /// The page count of a unit's latest version, from the wall
    /// payload (None when the unit is unknown or has no latest
    /// version). The card drag reads it for the merge gate:
    /// source and target must each hold at least one page.
    pub(super) fn unit_page_count(&self, uid: &str) -> Option<i64> {
        let item = self.units.iter().find(|it| {
            it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                == Some(uid)
        })?;
        let latest = item.get("renditions")?.as_array()?.first()?.get("latest")?;
        if !latest.is_object() {
            return None;
        }
        Some(i(latest, "page_count"))
    }

    /// The card drag's drop resolution, run after the wall's
    /// render with this frame's card geometry — the folder
    /// tree's post-loop shape. While the drag is armed it paints
    /// the insertion seam (or the merge target's dashed frame)
    /// and the ghost; on release it performs the drop. Sidebar
    /// drops are consumed by the folder tree, which renders
    /// before the wall, so a release over the sidebar never
    /// reaches this code with a live press.
    pub(super) fn card_drag_resolve(&mut self, ui: &mut egui::Ui, w: &mut WallState) {
        let Some(press) = self.card_press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        let Some(pos) = pos else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        // The drop target under the pointer: Seam(home folder,
        // seat) — a seat of Some(id) inserts in front of that
        // card, None appends to the folder's group — or a merge
        // target card. The seam half of the resolution is the
        // shared drag machine (drag::drag_seam_target — the
        // index overview's drag calls the same function); the
        // merge target is this wall's own and is checked first,
        // against the hovered card.
        enum Drop {
            Seam(Option<String>, Option<String>),
            Merge(String),
        }
        let mut target: Option<Drop> = None;
        if let Some((hid, hrect)) = w
            .card_rects
            .iter()
            .find(|(_, _, r)| r.contains(pos))
            .map(|(id, _, r)| (id.clone(), *r))
        {
            // Merge eligibility (user ruling 2026-11-25,
            // widened 2026-12-02): a lone, fully split source
            // of ANY page count dropped on a different, fully
            // split target — the whole card becomes a new
            // draft of the target, so the old single-page
            // limit no longer applies. Anything else — a
            // multi-select drag, an unsplit side — falls
            // through to the plain seam, so a mistaken merge
            // can never happen. The hit geometry is unchanged:
            // the card's centre is the merge, the gaps are
            // the seam.
            let merge_ok = press.ids.len() == 1
                && press.ids[0] != hid
                && self.unit_page_count(&press.ids[0]).is_some_and(|n| n >= 1)
                && !self.lazy_unit_page.contains_key(&hid)
                && self.unit_page_count(&hid).is_some_and(|n| n >= 1);
            let centre = egui::Rect::from_center_size(hrect.center(), hrect.size() * 0.5);
            if merge_ok && centre.contains(pos) {
                // ONTO feedback: the folder tree's dashed frame.
                let r = hrect.shrink(0.5);
                let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ];
                for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                    ui.painter().add(shape);
                }
                target = Some(Drop::Merge(hid));
            }
        }
        if target.is_none() {
            target = drag_seam_target(&w.card_rects, &w.block_rects, pos, None)
                .map(|(folder, before)| Drop::Seam(folder, before));
        }
        // Seam feedback, in the folder drag's language: a 2pt
        // accent line in the gap at the seat (the shared
        // drag::paint_drag_seam).
        if let Some(Drop::Seam(folder, before)) = &target {
            paint_drag_seam(
                ui.painter(),
                &w.card_rects,
                &w.empty_rects,
                clip,
                folder,
                before,
            );
        }
        // The ghost, painted last so it floats over the wall —
        // the folder ghost's language: transparent, accent
        // outline and text only, wearing the pressed card's
        // size and grip, clamped into the wall. A multi-card
        // drag says how many cards are travelling.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if ui.input(|i| i.pointer.any_released()) {
            match target {
                Some(Drop::Merge(tid)) => {
                    let src = press.ids[0].clone();
                    self.card_drag_merge(&src, &tid, w);
                }
                Some(Drop::Seam(folder, before)) => {
                    self.card_drag_move(press.ids.clone(), folder, before);
                }
                None => {}
            }
        }
    }

    /// The content wall's paste seat (paste plan §2.4):
    /// (home folder, seat-before unit id) — the pinned seam
    /// first (the read consumes it: a pin is a one-shot
    /// landing), then just after the anchor card in display
    /// order, then a selected empty folder's placeholder (its
    /// folder's end — the only seat an empty folder has), then
    /// the current folder filter's end. An end seat needs no
    /// move after creation: a fresh unit's seat already orders
    /// it last inside its home folder's group.
    pub(super) fn wall_paste_seat(&mut self) -> (Option<String>, Option<String>) {
        let ContentFrame::Wall(w) = self.content.stack.top_mut() else {
            return (self.content.folder_filter.clone().filter(|f| !f.is_empty()), None);
        };
        if let Some(seat) = w.pinned_seam.take() {
            return seat;
        }
        if let Some(anchor) = &w.selected {
            if let Some(pos) =
                w.card_rects.iter().position(|(id, _, _)| id == anchor)
            {
                let folder = w.card_rects[pos].1.clone();
                let next = w
                    .card_rects
                    .iter()
                    .skip(pos + 1)
                    .find(|(_, f, _)| *f == folder)
                    .map(|(id, _, _)| id.clone());
                return (folder, next);
            }
        }
        if let Some(fid) = &w.empty_selected {
            return (Some(fid.clone()), None);
        }
        (self.content.folder_filter.clone().filter(|f| !f.is_empty()), None)
    }

    /// Ctrl+V landing on the content wall (paste plan §3 #6):
    /// every clipboard page becomes its own block, seated by
    /// the wall's paste seat. Creation homes the blocks in the
    /// seat's folder; a seat in front of an existing card then
    /// lands through the drag's own move channel, so a pasted
    /// batch orders exactly like a dragged one. The summary
    /// keeps clip_paste's {made}/{total} accounting. Returns
    /// the created unit ids in page order — the deck-bar
    /// button route lands here too (clip_paste's wall divert)
    /// and reads them for its visibility step; the keyboard
    /// caller ignores them.
    pub(super) fn paste_into_content_wall(&mut self, bytes: &[u8]) -> Vec<String> {
        let (folder, before) = self.wall_paste_seat();
        let (created, total, failed, hits) =
            self.paste_pages_as_blocks(bytes, folder.clone());
        // Paste log P7: the landing's exit triple, whichever
        // way the summary below goes.
        paste_log(
            "paste_into_content_wall",
            &format!(
                "exit created={} total={total} failed={failed} duplicates={}",
                created.len(),
                hits.len()
            ),
        );
        if created.is_empty() {
            if let Some(line) =
                paste_page_dup_say(0, hits.len(), failed, total)
            {
                // Nothing was created because pages were
                // duplicates (or duplicates plus failures) —
                // the guard's summary, not a failure line.
                self.say(line);
            } else if total > 0 {
                self.say(format!("粘贴失败：{total} 页均未能成块"));
            } else {
                // Paste hardening (2026-12-02): total == 0 is
                // the fragment-parse-failure case (paste_pages_
                // as_blocks returns (0, 0, 1) when the package
                // cannot be loaded or split) — it used to
                // return in silence on the Ctrl+V route. It
                // speaks now, like every other failure.
                self.say("粘贴失败：片段没能解析出页面".to_string());
            }
            return Vec::new();
        }
        let move_failed = self.seat_created_units(&created, &folder, &before);
        let made = created.len();
        let label = if made == 1 {
            "粘贴成块".to_string()
        } else {
            format!("粘贴成块（{made} 个）")
        };
        self.push_undo(label, UndoAction::CreatedUnits { ids: created.clone() });
        self.changed(Change::Units);
        match paste_page_dup_say(made, hits.len(), failed, total) {
            Some(line) if move_failed => {
                self.say(format!("{line}（落座失败，已留在文件夹末尾）"));
            }
            Some(line) => self.say(line),
            None if move_failed => {
                self.say(format!(
                    "已逐页成块：新建 {made} 个模块（落座失败，已留在文件夹末尾）"
                ));
            }
            None if failed == 0 => {
                self.say(format!("已逐页成块：新建 {made} 个模块"));
            }
            None => {
                self.say(format!(
                    "逐页成块未全部完成：新建 {made}/{total} 个模块，{failed} 页失败"
                ));
            }
        }
        created
    }

    /// Seat freshly created units in front of `before`
    /// inside `folder` through the drag's own move channel —
    /// the landing step the wall paste seat's contract ends
    /// with. An end seat (before = None) needs no move: a
    /// fresh unit already orders last inside its home
    /// folder's group. Returns true when a move was needed
    /// and failed; the batch then stays at the folder's end,
    /// which the caller's summary names. Shared by both wall
    /// paste forms so a pasted batch orders exactly like a
    /// dragged one, whichever gesture created it.
    pub(super) fn seat_created_units(
        &mut self,
        ids: &[String],
        folder: &Option<String>,
        before: &Option<String>,
    ) -> bool {
        if before.is_none() {
            return false;
        }
        self.call_work(
            "POST",
            "/v1/units/move",
            Some(json!({
                "ids": ids,
                "folder_id": folder,
                "before_id": before,
            })),
        )
        .is_err()
    }

    /// The whole-form landing on the content wall (the deck
    /// bar's PasteGroup button): the whole fragment becomes
    /// ONE block, seated by the same wall_paste_seat the
    /// per-page form and Ctrl+V share — creation homes it in
    /// the seat's folder, a seat in front of an existing
    /// card lands through seat_created_units — so all three
    /// gestures order a pasted block identically. The
    /// summary keeps the button route's own wording,
    /// extended with the per-page form's move-failure
    /// qualifier. Returns the created unit id (the publish
    /// step itself speaks its failures and yields None).
    pub(super) fn paste_group_into_content_wall(
        &mut self,
        bytes: &[u8],
        name: &str,
    ) -> Option<String> {
        let (folder, before) = self.wall_paste_seat();
        // Duplicate guard (paste dedup, DESIGN §6 + ruling
        // 2026-12-02 10:39): the group lands filtered of its
        // duplicate pages — the plan has already persisted
        // the hit pages' notices — and an all-duplicate
        // group creates nothing (no empty block, no empty
        // version).
        let (bytes, dup_note) = match self.group_paste_plan(bytes) {
            GroupPastePlan::AsIs => (bytes.to_vec(), None),
            GroupPastePlan::Filtered {
                bytes: kept,
                hits,
                total,
            } => (kept, Some((total, hits.len()))),
            GroupPastePlan::AllDuplicate { hits, total } => {
                paste_log(
                    "paste_group_into_content_wall",
                    &format!(
                        "exit created=0 duplicates={} total={total}",
                        hits.len()
                    ),
                );
                self.say(paste_group_dup_say(total, hits.len()));
                return None;
            }
        };
        let uid = self.publish_bytes_as_unit_to(
            &bytes,
            name,
            "剪贴板整组成块",
            folder.clone(),
        )?;
        let created = vec![uid.clone()];
        let move_failed = self.seat_created_units(&created, &folder, &before);
        // Paste log: the group landing's exit, read against
        // paste_into_content_wall's own exit line.
        paste_log(
            "paste_group_into_content_wall",
            &format!("exit created=1 move_failed={move_failed}"),
        );
        self.push_undo(
            "粘贴成块".to_string(),
            UndoAction::CreatedUnits { ids: created },
        );
        self.changed(Change::Units);
        if let Some((total, dup)) = dup_note {
            let line = paste_group_dup_say(total, dup);
            if move_failed {
                self.say(format!("{line}（落座失败，已留在文件夹末尾）"));
            } else {
                self.say(line);
            }
        } else if move_failed {
            self.say("已整组成块：新建 1 个模块（落座失败，已留在文件夹末尾）");
        } else {
            self.say("已整组成块：新建 1 个模块");
        }
        Some(uid)
    }

    /// The button paste's visibility step (user ruling
    /// 2026-12-02): the blocks a wall paste just created
    /// take the wall's selection — the first as the anchor,
    /// the whole batch as the multi set when there are
    /// several (the effective-set rule the cards render
    /// by) — and the first is left as the render's one-shot
    /// scroll target, so the paste is seen where it lands
    /// instead of announced from the wall's far end. The
    /// keyboard landing does not take this step; its own
    /// caliber is unchanged.
    pub(super) fn focus_pasted_units(&mut self, created: &[String]) {
        let Some(first) = created.first() else {
            return;
        };
        let ContentFrame::Wall(w) = self.content.stack.top_mut() else {
            return;
        };
        w.selected = Some(first.clone());
        w.multi = if created.len() > 1 {
            created.to_vec()
        } else {
            Vec::new()
        };
        w.empty_selected = None;
        w.scroll_to_unit = Some(first.clone());
    }

    /// Perform a card drag's move: rehome the batch into
    /// `folder` (None = the folder-less tail group) seated in
    /// front of `before` (None = the group's end). Dropping the
    /// batch in front of one of its own members, or exactly
    /// where it already sits, is a quiet no-op — the folder
    /// drag's caliber. Used by the wall's own resolution and by
    /// the sidebar folder tree's card drop.
    pub(super) fn card_drag_move(
        &mut self,
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        // Already exactly there? Only a same-folder drop can
        // be: simulate it on the display order and compare.
        let cur_folder = |id: &str| -> Option<String> {
            let f = self
                .units
                .iter()
                .find(|it| {
                    it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                        == Some(id)
                })
                .map(|it| {
                    it.get("unit")
                        .and_then(|u| u.get("folder_id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .unwrap_or_default();
            if !f.is_empty() && self.folders.iter().any(|x| s(x, "id") == f) {
                Some(f)
            } else {
                None
            }
        };
        if ids.iter().all(|id| cur_folder(id) == folder) {
            let order = self.wall_display_order();
            let mut next: Vec<String> = order
                .iter()
                .filter(|id| !ids.contains(id))
                .cloned()
                .collect();
            let at = match &before {
                Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
                None => {
                    // The target group's end in display order:
                    // just past its last remaining member.
                    let mut end = next.len();
                    for (idx, id) in next.iter().enumerate() {
                        if cur_folder(id) == folder {
                            end = idx + 1;
                        }
                    }
                    end
                }
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == order {
                return;
            }
        }
        if !self.need_identity_local("移动模块") {
            return;
        }
        // Undo snapshot (Ctrl+Z): move_units renumbers the
        // whole library's seats, so the pre-image is every
        // unit's home + seat, taken before the call.
        let undo_positions = self
            .local
            .as_ref()
            .map(|l| l.undo_snapshot_unit_positions());
        let moved = ids.len();
        match self.call_work(
            "POST",
            "/v1/units/move",
            Some(json!({
                "ids": ids,
                "folder_id": folder,
                "before_id": before,
            })),
        ) {
            Ok(_) => {
                self.msg = format!("已移动 {} 个模块", moved);
                if let Some(positions) = undo_positions {
                    // Post-image (multi-open §4.5): every unit's
                    // home + seat with the move in effect — the
                    // undo entry's guard image, so the restore
                    // can refuse when another window reorders
                    // the library in between.
                    let post = self
                        .local
                        .as_ref()
                        .map(|l| l.undo_snapshot_unit_positions())
                        .unwrap_or_default();
                    let label = if moved == 1 {
                        "移动模块".to_string()
                    } else {
                        format!("移动 {moved} 个模块")
                    };
                    self.push_undo(label, UndoAction::MoveUnits { positions, post });
                }
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("移动失败：{e}"),
        }
    }

    /// Perform a card drag's merge, dual-route form
    /// (user ruling 2026-12-03; see
    /// Store::merge_unit_dual_route): each source language
    /// line is judged against the target's languages — a
    /// colliding line is born as a NEW unnumbered draft
    /// of the target, stamped with its own line's
    /// language (an unpublished line in a language the
    /// target DOES speak likewise), while a line in a
    /// language the target does not speak is born whole
    /// as a formal version of the target — a published
    /// one keeping its number, an unpublished one
    /// formalized by the drag and numbered through the
    /// binding same-number channel (user ruling
    /// 2026-12-03 18:51) — standing as the block's
    /// counterpart version of that language. The source
    /// dissolves
    /// (the source does NOT go to the trash; what moved
    /// was the reference layer, and its page entities stay
    /// in the page store). Nothing the target already
    /// holds is touched: its displayed version keeps
    /// exactly the pages it had, and the dragged pages
    /// arrive as separate version cards in its line.
    pub(super) fn card_drag_merge(&mut self, source: &str, target: &str, w: &mut WallState) {
        if !self.need_identity_local("并入页面") {
            return;
        }
        let target_name = self
            .units
            .iter()
            .find(|it| {
                it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                    == Some(target)
            })
            .map(|it| it.get("unit").map(|u| s(u, "name")).unwrap_or_default())
            .unwrap_or_default();
        // Undo snapshot (Ctrl+Z): the source unit's full
        // pre-image (the merge dissolves it). No target
        // pre-image is taken — the merge touches no target
        // row, so the undo's target side is the created
        // versions' own post-images (one per source
        // language line since 2026-12-03) plus the
        // renditions the absorb route created, grabbed
        // after the call. If any snapshot is unavailable
        // the merge still runs — it simply records no
        // undo entry.
        let undo_snap = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_unit(source));
        let merge_resp = self.call_work(
            "POST",
            &format!("/v1/units/{target}/merge-dual-route"),
            Some(json!({ "source_id": source })),
        );
        match merge_resp {
            Ok(v) => {
                // A created row at formal status means a
                // foreign line was absorbed as a published
                // version, not born as a draft — the
                // confirmation message says which happened.
                let absorbed = v
                    .get("versions")
                    .and_then(|vs| vs.as_array())
                    .map(|arr| arr.iter().any(|ver| s(ver, "status") == "normal"))
                    .unwrap_or(false);
                if let (Some(local), Some(src_snap)) = (self.local.clone(), undo_snap) {
                    let created_ids: Vec<String> = v
                        .get("versions")
                        .and_then(|vs| vs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|ver| s(ver, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let created_snaps: Vec<_> = created_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_version(id))
                        .collect();
                    let created_rend_ids: Vec<String> = v
                        .get("renditions")
                        .and_then(|rs| rs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|rend| s(rend, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let created_rends: Vec<_> = created_rend_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_rendition(id))
                        .collect();
                    // The absorb route's reference rebinds
                    // (the store migrated every reference
                    // pinned to an absorbed version onto
                    // the surviving module): the undo entry
                    // carries them so the one Ctrl+Z rolls
                    // the migration back with the merge.
                    let rebinds: MergeRebinds = v
                        .get("rebinds")
                        .and_then(|r| serde_json::from_value(r.clone()).ok())
                        .unwrap_or_default();
                    if !created_ids.is_empty()
                        && created_snaps.len() == created_ids.len()
                        && created_rends.len() == created_rend_ids.len()
                    {
                        self.push_undo(
                            format!("并入页面到《{target_name}》"),
                            UndoAction::MergeDualRoute {
                                target_id: target.to_string(),
                                source: src_snap,
                                created: created_snaps,
                                created_renditions: created_rends,
                                rebinds,
                            },
                        );
                    }
                }
                self.msg = if absorbed {
                    craft_i18n::fmt(tr("已并入《{target}》"), &[("target", &target_name)])
                } else {
                    craft_i18n::fmt(
                        tr("已并入《{target}》，并生成新草稿"),
                        &[("target", &target_name)],
                    )
                };
                // The source unit is gone: prune it from the
                // selection so the deck bar never counts a
                // dissolved card.
                w.multi.retain(|id| id != source);
                if w.selected.as_deref() == Some(source) {
                    w.selected = None;
                }
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("并入失败：{e}"),
        }
    }

    /// The folder-flow card grid on the plain (below-threshold)
    /// path: rows of `per_row` cards chunked by hand and built
    /// with plain `ui.horizontal` — the exact row geometry
    /// `flow_grid_virtual` spacers for, so the wall looks the
    /// same on both sides of FLOW_VIRTUALIZE_MIN. Do NOT
    /// "simplify" this back to `ui.horizontal_wrapped`: a wall
    /// card is an `egui::Frame`, and a Frame allocates in its
    /// parent by exact rect (`Frame::end` →
    /// `Ui::allocate_rect`), which never passes through the
    /// placer's wrap check (`Layout::next_frame`) — in a
    /// wrapping layout the cards march right in a single row
    /// past the clip edge and the overflow is unreachable (the
    /// 2026-11-25 33-card folder: one visible row of ~6,
    /// deleting the front cards surfaced the next ones).
    /// Size-first widgets (buttons, labels) wrap fine; Frame
    /// cards never do, so every card grid in this client chunks
    /// its rows itself (see also `showroom_cards` and
    /// `index_overview`).
    pub(super) fn flow_grid_plain(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        items: &[Value],
        card_w: f32,
        card_h: f32,
        per_row: usize,
        folder: Option<&str>,
        my_name: &str,
    ) {
        for row in items.chunks(per_row.max(1)) {
            ui.horizontal(|ui| {
                for item in row {
                    self.flow_unit_card(ui, w, item, card_w, card_h, folder, my_name);
                }
            });
        }
    }

    /// The folder-flow card grid on the virtualized path: the
    /// same rows `flow_grid_plain` forms — fluid columns
    /// of `card_w` with 12pt gaps, a row's height the tallest
    /// card in it, cards centred within their row (`ui.horizontal`
    /// is the row's own layout) — but a
    /// row whose rect misses `band` is one equal-height spacer
    /// allocation instead of built cards. A spacer row advances
    /// the cursor by its height plus the layout's trailing item
    /// spacing, exactly the advance of the real row widget, so
    /// rows below it land at the same positions either way. Row
    /// heights come from the measured per-variant card heights
    /// (FlowMetrics); a row holding an unmeasured variant builds
    /// for real, as does every row of the scroll-anchor target
    /// block (`force_real`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn flow_grid_virtual(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        items: &[Value],
        card_w: f32,
        card_h: f32,
        cover_h: f32,
        per_row: usize,
        folder: Option<&str>,
        my_name: &str,
        band: egui::Rect,
        force_real: bool,
    ) {
        let insert = matches!(self.pick, Some(PickState::Insert { .. }));
        let order_codes = self.lang_priority_codes();
        for row in items.chunks(per_row) {
            let row_h: Option<f32> = if force_real {
                None
            } else {
                let mut acc = 0.0f32;
                let mut measured = true;
                for item in row {
                    match w
                        .flow_metrics
                        .card_h(insert, flow_item_has_version(item, &order_codes), cover_h)
                    {
                        Some(h) => acc = acc.max(h),
                        None => {
                            measured = false;
                            break;
                        }
                    }
                }
                if measured {
                    Some(acc)
                } else {
                    None
                }
            };
            let top = ui.cursor().min.y;
            let spacer = match row_h {
                Some(h)
                    if !band.intersects(egui::Rect::from_min_size(
                        egui::pos2(band.min.x, top),
                        egui::vec2(band.width(), h),
                    )) =>
                {
                    Some(h)
                }
                _ => None,
            };
            if let Some(h) = spacer {
                // The paste scroll target can sit in a spacer
                // row: the row's rect is exact even though its
                // cards are not built, so scroll to the row
                // and retire the target — the next frame
                // builds the row for real inside the band.
                if let Some(target) = w.scroll_to_unit.clone() {
                    let hit = row.iter().any(|it| {
                        s(&it.get("unit").cloned().unwrap_or(json!({})), "id")
                            == target
                    });
                    if hit {
                        w.scroll_to_unit = None;
                        ui.scroll_to_rect(
                            egui::Rect::from_min_size(
                                egui::pos2(band.min.x, top),
                                egui::vec2(band.width(), h),
                            ),
                            Some(egui::Align::TOP),
                        );
                    }
                }
                ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), h),
                    egui::Sense::hover(),
                );
            } else {
                ui.horizontal(|ui| {
                    for item in row {
                        self.flow_unit_card(ui, w, item, card_w, card_h, folder, my_name);
                    }
                });
            }
        }
    }

    /// One folder block header in the content wall's folder flow:
    /// the folder name on the left (strong; its size steps down
    /// with tree depth) with the folder's note in small type
    /// beside it, and a solid rule underneath. Both texts edit in
    /// place on double-click (FlowEdit). `scroll_here` positions
    /// this block at the top of the wall (sidebar selection).
    pub(super) fn flow_folder_header(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        f: &Value,
        depth: usize,
        scroll_here: bool,
    ) {
        let fid = s(f, "id");
        let name = s(f, "name");
        let note = s(f, "note");
        let name_size = match depth {
            0 => 15.0,
            1 => 13.5,
            _ => 12.5,
        };
        let editing_name = matches!(
            &w.flow_edit,
            Some(e) if e.folder_id == fid && e.field == FlowField::Name
        );
        let editing_note = matches!(
            &w.flow_edit,
            Some(e) if e.folder_id == fid && e.field == FlowField::Note
        );
        let row = ui.horizontal(|ui| {
            if depth > 0 {
                ui.add_space(depth as f32 * 16.0);
            }
            if editing_name {
                self.flow_edit_field(ui, w, name_size);
            } else {
                let resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&name)
                            .strong()
                            .size(name_size)
                            .color(palette_color(TEXT_MAIN)),
                    )
                    .sense(egui::Sense::click()),
                );
                if resp.double_clicked() {
                    w.flow_edit = Some(FlowEdit {
                        folder_id: fid.clone(),
                        field: FlowField::Name,
                        text: name.clone(),
                    });
                    w.flow_edit_focus = true;
                }
            }
            ui.add_space(4.0);
            if editing_note {
                self.flow_edit_field(ui, w, 12.0);
            } else if note.is_empty() {
                // An empty note still needs its double-click
                // target: a faint hint inside the control (a
                // control placeholder, not a wall empty-state
                // text — the distinction the 2026-11-24
                // empty-text ruling keeps).
                let resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr("添加备注"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK).gamma_multiply(0.55)),
                    )
                    .sense(egui::Sense::click()),
                );
                if resp.double_clicked() {
                    w.flow_edit = Some(FlowEdit {
                        folder_id: fid.clone(),
                        field: FlowField::Note,
                        text: String::new(),
                    });
                    w.flow_edit_focus = true;
                }
            } else {
                let resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&note)
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    )
                    .sense(egui::Sense::click()),
                );
                if resp.double_clicked() {
                    w.flow_edit = Some(FlowEdit {
                        folder_id: fid.clone(),
                        field: FlowField::Note,
                        text: note.clone(),
                    });
                    w.flow_edit_focus = true;
                }
            }
        });
        if scroll_here {
            ui.scroll_to_rect(row.response.rect, Some(egui::Align::TOP));
        }
        ui.add_space(6.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, palette_color(SEPARATOR));
    }

    /// The in-place text field of a folder-flow header edit.
    /// Losing focus commits (Enter surrenders focus, so it
    /// commits too — the unit-detail header editor's contract);
    /// Esc cancels. Sizing follows the display state, like
    /// idx_edit_field's (2026-11-30 fix): the caller passes
    /// the display font size (folder name by depth / note 12),
    /// the width is measured from the current text, and the
    /// height is the 28px row height — the old caller-fixed
    /// 240/300×26 box in the default Body font shrank depth-0
    /// names from 15px to 13.5 and clipped long names.
    /// The index backbar's in-place editor (name / note),
    /// mirroring flow_edit_field's contract exactly: LEFT_CENTER
    /// galley alignment, focus requested once, Esc cancels,
    /// focus loss (incl. Enter) commits. Returns (commit,
    /// cancel); the caller commits after the frame closes so
    /// the state borrow is free. Sizing follows the display
    /// state (2026-11-30 fix): per-kind font (name 17 / note
    /// 12.5 — TextEdit has no weight channel, so the name's
    /// strong face is a declared approximation while editing),
    /// content-measured width, and the bar's 28px row height;
    /// the old fixed 240×26 Body-font box shrank the text it
    /// was editing and clipped anything wider than 240.
    pub(super) fn idx_edit_field(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
    ) -> (bool, bool) {
        let mut commit = false;
        let mut cancel = false;
        if let Some((kind, text)) = &mut st.idx_edit {
            let font = egui::FontId::new(
                match *kind {
                    IdxEditKind::Name => 13.5,
                    IdxEditKind::Note => 12.5,
                },
                egui::FontFamily::Proportional,
            );
            // Content-measured width (chip()'s layout_no_wrap
            // measure) + the TextEdit's chrome and cursor
            // allowance, clamped to [160, available minus the
            // right tab cluster's reserve], re-measured every
            // frame so the field grows with the text but never
            // eats the tabs / repick button.
            let measured = ui
                .painter()
                .layout_no_wrap(text.clone(), font.clone(), palette_color(TEXT_MAIN))
                .size()
                .x;
            let cap = (ui.available_width() - IDX_BAR_CLUSTER_RESERVE).max(160.0);
            let width = (measured + 28.0).clamp(160.0, cap);
            let resp = ui.add_sized(
                [width, 28.0],
                egui::TextEdit::singleline(text)
                    .font(font)
                    .align(egui::Align2::LEFT_CENTER),
            );
            if st.idx_edit_focus {
                resp.request_focus();
                st.idx_edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            } else if resp.lost_focus() {
                commit = true;
            }
        }
        (commit, cancel)
    }

    /// Commit a backbar edit: the name goes through the rename
    /// endpoint, the note through the note endpoint (core store
    /// on the local dispatch and the server alike — the
    /// endpoints were added with this feature, mirroring the
    /// folder pair). An emptied name is refused; an emptied
    /// note simply clears the note. Returns true when the edit
    /// landed and the detail should reload.
    pub(super) fn idx_edit_commit(&mut self, st: &mut IndexDetailState) -> bool {
        let Some((kind, text)) = st.idx_edit.take() else {
            return false;
        };
        let id = st.index_id.clone();
        match kind {
            IdxEditKind::Name => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.msg = "索引名不能为空".into();
                    return false;
                }
                match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{id}/rename"),
                    Some(json!({ "name": name })),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        true
                    }
                    Err(e) => {
                        self.msg = format!("重命名失败：{e}");
                        false
                    }
                }
            }
            IdxEditKind::Note => {
                let note = text.trim().to_string();
                match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{id}/note"),
                    Some(json!({ "note": note })),
                ) {
                    Ok(_) => {
                        self.msg = "已保存备注".into();
                        true
                    }
                    Err(e) => {
                        self.msg = format!("备注保存失败：{e}");
                        false
                    }
                }
            }
        }
    }

    pub(super) fn flow_edit_field(&mut self, ui: &mut egui::Ui, w: &mut WallState, font_size: f32) {
        let mut commit = false;
        let mut cancel = false;
        if let Some(edit) = &mut w.flow_edit {
            // LEFT_CENTER align (the folder_edit_row fix's rule:
            // the builder align outranks every other placement
            // input) — without it the single-line galley anchors
            // to the top of the box and the text rides high.
            let font = egui::FontId::new(font_size, egui::FontFamily::Proportional);
            let measured = ui
                .painter()
                .layout_no_wrap(edit.text.clone(), font.clone(), palette_color(TEXT_MAIN))
                .size()
                .x;
            let width = (measured + 28.0).clamp(160.0, ui.available_width().max(160.0));
            let resp = ui.add_sized(
                [width, 28.0],
                egui::TextEdit::singleline(&mut edit.text)
                    .font(font)
                    .align(egui::Align2::LEFT_CENTER),
            );
            if w.flow_edit_focus {
                resp.request_focus();
                w.flow_edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            } else if resp.lost_focus() {
                commit = true;
            }
        }
        if commit {
            self.flow_edit_commit(w);
        }
        if cancel {
            w.flow_edit = None;
        }
    }

    /// Commit a folder-flow header edit: the name goes through
    /// the rename endpoint, the note through the note endpoint —
    /// both served by the core store on the local dispatch and
    /// the server alike. An emptied name is refused (folder names
    /// are never blank); an emptied note simply clears the note.
    pub(super) fn flow_edit_commit(&mut self, w: &mut WallState) {
        if !self.need_identity_local("编辑文件夹") {
            return;
        }
        let Some(edit) = w.flow_edit.take() else {
            return;
        };
        // Undo (Ctrl+Z): the pre-image is the folder's current
        // name / note in the loaded folder list.
        let old_folder = self
            .folders
            .iter()
            .find(|f| s(f, "id") == edit.folder_id)
            .cloned()
            .unwrap_or(json!({}));
        match edit.field {
            FlowField::Name => {
                let name = edit.text.trim().to_string();
                if name.is_empty() {
                    self.msg = "文件夹名不能为空".into();
                    return;
                }
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{}/rename", edit.folder_id),
                    Some(json!({ "name": name })),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        let old = s(&old_folder, "name");
                        if !old.is_empty() {
                            self.push_undo(
                                format!("重命名文件夹「{old}」"),
                                UndoAction::FolderRenamed {
                                    id: edit.folder_id.clone(),
                                    old_name: old,
                                },
                            );
                        }
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("重命名失败：{e}"),
                }
            }
            FlowField::Note => {
                let note = edit.text.trim().to_string();
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{}/note", edit.folder_id),
                    Some(json!({ "note": note })),
                ) {
                    Ok(_) => {
                        self.msg = "已保存备注".into();
                        self.push_undo(
                            "修改文件夹备注".to_string(),
                            UndoAction::FolderNote {
                                id: edit.folder_id.clone(),
                                old_note: s(&old_folder, "note"),
                            },
                        );
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("备注保存失败：{e}"),
                }
            }
        }
    }

    /// One block card inside a folder-flow section (or the
    /// folder-less tail group): the standard wall card and its
    /// click contract, unchanged from the filtered wall — single
    /// click selects, Ctrl/⌘-click toggles the multi-selection,
    /// double-click opens the block's drill-down.
    pub(super) fn flow_unit_card(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        item: &Value,
        card_w: f32,
        card_h: f32,
        folder: Option<&str>,
        my_name: &str,
    ) {
        let unit = item.get("unit").cloned().unwrap_or(json!({}));
        let uid = s(&unit, "id");
        let rends = item
            .get("renditions")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        // The card displays the priority rendition's line
        // (language priority, user ruling 2026-12-02): the
        // highest-priority language the block has, the lead
        // row only as the fallback. Cover, version chip,
        // language chip and page count below all read this
        // one row, so the card never mixes lines.
        let order_codes = self.lang_priority_codes();
        // The version the card's face reads: the displayed
        // line's IN-USE formal version, never a draft (user
        // ruling 2026-12-03, see wall_cover_version). When
        // the priority line has no formal version in use,
        // the face drops to the next line down the priority
        // walk that has one (wall_cover_row) — the display
        // row follows the version, so the face still reads
        // one line. A block with no formal version anywhere
        // keeps the plain priority row and an empty cover.
        let cover_pick = wall_cover_row(&order_codes, &rends);
        let cover_ver = cover_pick.map(|(_, v)| v).unwrap_or(Value::Null);
        let title = s(&unit, "name");
        let cover = s(&cover_ver, "id");
        // Lazy import: a wrapper whose page has not split yet is
        // display-only — it renders (its cover comes from the
        // backing deck) but is not usable: no selection ring, no
        // open, no insert; clicking it boosts its split.
        let lazy_page = self.lazy_unit_page.get(&uid).cloned();
        let unsplit = lazy_page.is_some();
        let outer = self.std_card(
            ui,
            StdCard {
                width: card_w,
                min_height: card_h,
                title: &title,
                cover: &cover,
                cover_page: 0,
                selected: !unsplit
                    && if matches!(self.pick, Some(PickState::Insert { .. })) {
                        self.insert_pick_selected(&uid)
                    } else if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
                        self.create_index_pick_selected(&uid)
                    } else if let Some(PickState::Bind { blocks, .. }) = &self.pick {
                        // The bind session's whole-block take
                        // (user ruling 2026-12-03): the ring
                        // reads the session's block set, not
                        // the wall's own selection.
                        blocks.contains(&uid)
                    } else {
                        // The effective-set rule, rendered:
                        // the multi set decides when it holds
                        // anything, else the anchor alone (a
                        // Ctrl-toggled-off anchor must not
                        // keep its ring while out of the set).
                        if w.multi.is_empty() {
                            w.selected.as_deref() == Some(uid.as_str())
                        } else {
                            w.multi.contains(&uid)
                        }
                    },
                scope: None,
                variant: if !my_name.is_empty() && s(&unit, "maintainer") == my_name {
                    CardVariant::Mine
                } else {
                    CardVariant::Normal
                },
            },
            |app, ui| {
                ui.horizontal(|ui| {
                    if unsplit {
                        chip(
                            ui,
                            tr("待拆分"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    }
                    if cover_ver.is_object() {
                        chip(
                            ui,
                            &format!("v{}", s(&cover_ver, "semver")),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                        // Language labels (user rulings
                        // 2026-12-01, 2026-12-02 and
                        // 2026-12-03): the block-wide UNION —
                        // every version card's label set in
                        // #31 (its own language plus the
                        // languages bound to it), unioned over
                        // ALL the block's versions: the own
                        // languages off the version objects
                        // themselves, the bound languages off
                        // the unit payload's bound_langs
                        // digest (every version's entry, not
                        // just the cover version's). Deduped
                        // by code and ordered by the global
                        // language priority list. A language
                        // with nothing in it wears no label,
                        // and unbinding takes the label away.
                        // Plain display chips (chip() takes no
                        // clicks), so a marking / binding shows
                        // on the card as soon as the wall
                        // reloads.
                        let mut union: Vec<String> = Vec::new();
                        let mut push_lang = |union: &mut Vec<String>, raw: &str| {
                            let code = lang_code_of(raw);
                            if !code.is_empty() && !union.contains(&code) {
                                union.push(code);
                            }
                        };
                        for row in &rends {
                            let birth = row
                                .get("rendition")
                                .map(|r| s(r, "lang"))
                                .unwrap_or_default();
                            for v in wall_item_versions(row) {
                                let own = s(&v, "lang");
                                push_lang(
                                    &mut union,
                                    if own.is_empty() { &birth } else { &own },
                                );
                            }
                        }
                        if let Some(map) =
                            item.get("bound_langs").and_then(Value::as_object)
                        {
                            for arr in map.values() {
                                if let Some(arr) = arr.as_array() {
                                    for code in arr.iter().filter_map(Value::as_str) {
                                        push_lang(&mut union, code);
                                    }
                                }
                            }
                        }
                        sort_langs_by_priority(&mut union, &order_codes);
                        for code in &union {
                            chip(
                                ui,
                                &lang_display_name(code),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            );
                        }
                        // Page count only on multi-page cards
                        // (user ruling 2026-12-01): a 1-page
                        // block's card shows no "{n} 页" text.
                        if i(&cover_ver, "page_count") > 1 {
                            let count = i(&cover_ver, "page_count").to_string();
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("{n} 页"),
                                    &[("n", &count)],
                                ))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(tr("暂无版本"))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
                if !unsplit
                    && matches!(
                        app.pick,
                        Some(PickState::Insert { .. }) | Some(PickState::CreateIndex { .. })
                    )
                {
                    // The version-dive's mark (user ruling
                    // 2026-12-02): this block's entry will
                    // take the version confirmed in its #31,
                    // not the default latest resolution.
                    if let Some(ver) = app.pick_version(&uid) {
                        ui.add_space(8.0);
                        chip(
                            ui,
                            &craft_i18n::fmt(
                                tr("已指定 v{semver}"),
                                &[("semver", ver.semver.as_str())],
                            ),
                            palette_color(CHIP_GREEN_FG),
                            CHIP_GREEN_BG,
                        );
                    }
                }
                if !unsplit && matches!(app.pick, Some(PickState::Insert { .. })) {
                    ui.add_space(8.0);
                    if let Some(PickState::Insert { selected, .. }) = &app.pick {
                        if let Some(order) = selected
                            .iter()
                            .position(|pick| pick.unit_id == uid)
                        {
                            chip(
                                ui,
                                &craft_i18n::fmt(
                                    tr("第 {n} 个插入"),
                                    &[("n", &(order + 1).to_string())],
                                ),
                                palette_color(CHIP_GREEN_FG),
                                CHIP_GREEN_BG,
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(tr("单击选择 · 再点取消"))
                                    .small()
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                }
            },
        );
        // Feed the folder-flow virtualization's card metric:
        // this card's height over its cover, filed under its
        // variant (pick-insert mode × has a cover version).
        let insert = matches!(self.pick, Some(PickState::Insert { .. }));
        w.flow_metrics.card_body[insert as usize][cover_ver.is_object() as usize] =
            Some(outer.response.rect.height() - card_w * 9.0 / 16.0);
        // Card drag bookkeeping: register this card's rect for
        // the drop resolution after the render, and dim the
        // dragged set's own slots the way the folder tree dims
        // its lifted row (the ghost floats over the wall).
        w.card_rects.push((
            uid.clone(),
            folder.map(|f| f.to_string()),
            outer.response.rect,
        ));
        // The paste scroll target (button route, one-shot):
        // the first render that builds this card after its
        // paste landed scrolls it into view and retires the
        // target. A row the virtualization spacers never
        // builds the card — flow_grid_virtual answers for
        // those rows itself.
        if w.scroll_to_unit.as_deref() == Some(uid.as_str()) {
            w.scroll_to_unit = None;
            ui.scroll_to_rect(outer.response.rect, Some(egui::Align::TOP));
        }
        let drag_armed = matches!(&self.card_press, Some(p) if p.gate.armed);
        if drag_armed
            && self
                .card_press
                .as_ref()
                .is_some_and(|p| p.ids.iter().any(|id| id == &uid))
        {
            ui.painter().rect_filled(
                outer.response.rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        // Click handling rides on an explicit interact over
        // the card rect: allocate_ui's own response carries no
        // click sense, which is why double-click never fired
        // (James 2026-11-15). Single click selects, double
        // click opens the maintenance drill-down — the same
        // contract as the web prototype.
        if unsplit {
            // Viewport priority feed: this card was just
            // rendered, i.e. it sits in (or near) the visible
            // band — its page is queued ahead of the background
            // order at the next drain, and its thumbnail was
            // already requested by the cover draw above.
            self.lazy_visible_boost.insert(uid.clone());
        }
        let click = ui.interact(
            outer.response.rect,
            egui::Id::unique(("unit_card", &uid)),
            egui::Sense::click(),
        );
        let import_locked =
            self.importing.is_some() && self.import_open_units.iter().any(|u| u == &uid);
        // A fresh primary press on this card starts the card
        // drag's long-press watch (the gate at content_wall's
        // top arms it). Unsplit and import-locked cards never
        // start one — their clicks are spoken for (boost / a
        // toast) — and neither do cards while a pick is running
        // or another press is already live.
        if self.card_press.is_none()
            && self.pick.is_none()
            && !unsplit
            && !import_locked
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| outer.response.rect.contains(p))
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(outer.response.rect.center());
            // The dragged set: the deck bar's effective
            // selection when the pressed card belongs to it —
            // `multi` when non-empty, else the single selection
            // — re-ordered into display order; the pressed card
            // alone otherwise. Unsplit members are dropped
            // defensively (they cannot be dragged).
            let effective: Vec<String> = if !w.multi.is_empty() {
                w.multi.clone()
            } else if let Some(sel) = &w.selected {
                vec![sel.clone()]
            } else {
                Vec::new()
            };
            let mut ids: Vec<String> = if effective.iter().any(|id| id == &uid) {
                self.wall_display_order()
                    .into_iter()
                    .filter(|id| effective.contains(id))
                    .collect()
            } else {
                vec![uid.clone()]
            };
            ids.retain(|id| !self.lazy_unit_page.contains_key(id));
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.card_press = Some(CardPress {
                    ids,
                    title: title.clone(),
                    gate: LongPressGate::start(now, origin),
                    grab: origin - outer.response.rect.min,
                    size: outer.response.rect.size(),
                });
            }
        }
        // Mutual exclusion (user ruling 2026-12-02): a card
        // click that lands retires the pinned seam, whichever
        // branch below takes it — plain / Ctrl / Shift clicks
        // write the selection in this same frame, and a
        // double-click leaves for the block. One release at
        // this chokepoint, not one per branch. Pick-mode
        // clicks are exempt: they feed the pick's own
        // selection, the wall's pin is not theirs to move,
        // and the seam machine already stands down there.
        if self.pick.is_none() && (click.clicked() || click.double_clicked()) {
            w.pinned_seam = None;
        }
        if drag_armed {
            // An armed drag owns this gesture: no select, no
            // open — content_wall resolves the drop after the
            // render.
        } else if let Some((pid, idx)) = &lazy_page {
            // Unsplit page: any click only moves the page to the
            // front of the split queue (the user's one explicit
            // priority entry) and says so. No selection, no open.
            if click.clicked() || click.double_clicked() {
                let (pid, idx) = (pid.clone(), *idx);
                self.lazy_boost(&pid, idx);
            }
        } else if import_locked && (click.clicked() || click.double_clicked()) {
            self.say("该页正在导入成块，完成后再操作");
        } else if matches!(
            self.pick,
            Some(PickState::CreateIndex { .. }) | Some(PickState::Insert { .. })
        ) && (click.clicked() || click.double_clicked())
        {
            // The two wall picks share the version-dive
            // (user ruling 2026-12-02): a double-click dives
            // into the block's #31 to choose the version its
            // entry will take; a plain click feeds the pick's
            // own selection (the create pick's shared wall
            // model over its own anchor / multi set / the
            // insert pick's toggle — the card's plain-click
            // branch below serves the wall's own selection,
            // which is not the pick's to move). The pick is
            // snapshotted before the feed: if the click
            // turns out to be the first half of a
            // double-click, the dive restores the snapshot,
            // so diving never converges the set.
            if click.double_clicked() {
                let now = ui.input(|i| i.time);
                self.pick_version_dive(item, now);
            } else {
                self.pick_click_snap = Some((
                    uid.clone(),
                    ui.input(|i| i.time),
                    self.pick.clone().unwrap(),
                ));
                if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
                    let mods = ui.ctx().input(|inp| inp.modifiers);
                    self.feed_create_index_pick(item, mods);
                } else {
                    self.toggle_insert_pick_item(item);
                }
            }
        } else if matches!(self.pick, Some(PickState::Bind { .. }))
            && (click.clicked() || click.double_clicked())
        {
            // The bind session's block-grained click (user
            // ruling 2026-12-03): the wall's own selection is
            // not the session's to move. A double-click dives
            // into the block's #31 (the session and its bar
            // follow; a multi-version block's version choice
            // happens there, on its version cards). A plain
            // click takes the block whole only when it has
            // exactly one candidate version
            // (bind_block_version_count): its pages route per
            // language at confirm. A multi-version block
            // refuses with the dive hint; a versionless block
            // says there is nothing to take.
            if click.double_clicked() {
                self.bind_dive_into_block(&uid);
            } else {
                match bind_block_version_count(item) {
                    1 => {
                        if let Some(PickState::Bind { blocks, .. }) = &mut self.pick {
                            if let Some(pos) = blocks.iter().position(|u| u == &uid) {
                                blocks.remove(pos);
                            } else {
                                blocks.push(uid.clone());
                            }
                        }
                    }
                    0 => self.say(tr("该模块暂无版本，无法整块选择")),
                    _ => self.say(tr("有多个版本，双击进入选择")),
                }
            }
        } else if click.double_clicked() {
            if self.pick.is_none() {
                self.open_unit_detail(&uid);
            }
        } else if click.clicked() {
            // Any card click that lands a selection retires a
            // selected placeholder: the wall holds one anchor.
            w.empty_selected = None;
            // Ctrl/⌘-click toggles the card in the
            // multi-selection （组合 / 剪贴板的前置）;
            // a plain click is a fresh single selection: it
            // clears the multi-selection and moves the range
            // anchor (`w.selected`) to the clicked card.
            // Shift+click instead selects the display-order
            // range from the anchor to this card (Ctrl+Shift
            // appends the range) and leaves the anchor where
            // it is; with no usable anchor it falls back to a
            // plain click.
            let mods = ui.ctx().input(|inp| inp.modifiers);
            let multi_key = mods.command || mods.ctrl;
            if mods.shift && self.wall_range_select(w, &uid, multi_key) {
                // Range applied; the anchor stays put.
            } else {
                if multi_key {
                    // Seed the set with the anchor's implicit
                    // membership before toggling: a plain
                    // click leaves the selection in the anchor
                    // alone (multi empty), and toggling
                    // against the bare set dropped that card
                    // from the effective selection — a
                    // Ctrl+click read as a plain click
                    // (user report 2026-12-01). The shared
                    // helper (select.rs) carries the same
                    // fix. A stale anchor outside the display
                    // order is not seeded.
                    if w.multi.is_empty() {
                        if let Some(a) = w.selected.clone() {
                            if self.wall_display_order().iter().any(|x| x == &a) {
                                w.multi.push(a);
                            }
                        }
                    }
                    if let Some(pos) = w.multi.iter().position(|u| u == &uid) {
                        w.multi.remove(pos);
                    } else {
                        w.multi.push(uid.clone());
                    }
                    // Toggling the last selected card off
                    // empties the selection — the anchor
                    // goes too, or the effective-set
                    // fallback would resurrect the card.
                    w.selected = if w.multi.is_empty() {
                        None
                    } else {
                        Some(uid.clone())
                    };
                } else {
                    // A plain click drops the multi-selection
                    // (user ruling 2026-11-26): until now only
                    // the anchor moved and the deck bar kept
                    // acting on the old set, so the click read
                    // as a no-op. This runs at the click — the
                    // release — never at the press: the press
                    // above already captured the set it would
                    // drag from the pre-click selection, and an
                    // armed drag never reaches this branch, so
                    // a batch drag keeps its set intact and only
                    // a true click converges to one card.
                    w.multi.clear();
                    w.selected = Some(uid.clone());
                }
            }
        }
        // Right-click on the wall card (user ruling
        // 2026-12-01): the context menu carries the
        // page-merge entry (fingerprint dedup phase 2, design
        // §5.5 — the bottom bar's action set is a settled
        // ruling and stays untouched) and the 标记语言 group.
        // Selection follows the Explorer discipline: a
        // secondary click on a card OUTSIDE the effective
        // selection converges the selection onto this card
        // before the menu reads it; on a card inside the
        // selection the multi-selection stands, and the
        // marking lands on every selected block.
        if !unsplit && !import_locked && self.pick.is_none() {
            if click.secondary_clicked() {
                let in_selection = if !w.multi.is_empty() {
                    w.multi.iter().any(|id| id == &uid)
                } else {
                    w.selected.as_deref() == Some(uid.as_str())
                };
                if !in_selection {
                    w.multi.clear();
                    w.selected = Some(uid.clone());
                    w.empty_selected = None;
                    // Mutual exclusion (user ruling 2026-12-02,
                    // main-chat addition on the same ruling):
                    // a right-click that rewrites the selection
                    // is a card-side activation too, so the seam
                    // pin retires with it.
                    w.pinned_seam = None;
                }
            }
            let effective: Vec<String> = if !w.multi.is_empty() {
                w.multi.clone()
            } else if let Some(sel) = &w.selected {
                vec![sel.clone()]
            } else {
                Vec::new()
            };
            // The merge item exists only when the effective
            // selection is exactly two single-page,
            // entity-backed units with this card among them;
            // anything else is not a mergeable pair.
            let merge_pair: Option<(String, String)> =
                if effective.len() == 2 && effective.iter().any(|id| id == &uid) {
                    let page_of = |unit_id: &str| -> Option<String> {
                        let it = self.units.iter().find(|it| {
                            it.get("unit")
                                .map(|u| s(u, "id") == unit_id)
                                .unwrap_or(false)
                        })?;
                        let latest = it
                            .get("renditions")
                            .and_then(|r| r.get(0))
                            .and_then(|r| r.get("latest"))?;
                        if i(latest, "page_count") != 1 {
                            return None;
                        }
                        let pid = latest
                            .get("pages")
                            .and_then(|p| p.get(0))
                            .map(|p| s(p, "id"))
                            .unwrap_or_default();
                        if pid.is_empty() {
                            None
                        } else {
                            Some(pid)
                        }
                    };
                    match (page_of(&effective[0]), page_of(&effective[1])) {
                        (Some(pa), Some(pb)) if pa != pb => Some((pa, pb)),
                        _ => None,
                    }
                } else {
                    None
                };
            // The marking group's current-language tick: the
            // language every version of every selected block
            // wears, when they all agree (per-version read —
            // a block whose versions disagree ticks nothing);
            // a mixed selection ticks nothing (the pick still
            // applies to all of them).
            let uniform_lang: Option<String> = {
                let mut it = effective.iter().filter_map(|id| {
                    self.wall_unit_item(id)
                        .and_then(|item| unit_uniform_lang(&item))
                });
                match it.next() {
                    Some(first) if it.all(|l| l == first) => Some(first),
                    _ => None,
                }
            };
            // #30 marking gate (user ruling 2026-12-03): only
            // single-page blocks may be marked on the wall.
            // When nothing in the effective selection is
            // markable, the menu group explains instead of
            // offering languages; a mixed selection stays
            // live and the batch reports the multi-page
            // refusals in its toast.
            let any_markable = effective.iter().any(|id| {
                self.wall_unit_item(id)
                    .map(|item| unit_single_page_entity(&item) == Some(true))
                    .unwrap_or(false)
            });
            let lang_options = self.mark_lang_options();
            click.context_menu(|ui| {
                if let Some((pa, pb)) = &merge_pair {
                    if ui.button(tr("将所选两页合并为同一页")).clicked() {
                        self.open_page_merge(pa, pb);
                        ui.close();
                    }
                    ui.separator();
                }
                ui.menu_button(tr("标记语言"), |ui| {
                    ui.set_min_width(140.0);
                    if !any_markable {
                        ui.add_enabled(
                            false,
                            egui::Button::new(
                                "多页模块请在模块内按页 / 按卡标记",
                            ),
                        );
                        return;
                    }
                    for (code, label) in &lang_options {
                        let current = uniform_lang.as_deref() == Some(code.as_str());
                        let text = if current {
                            format!("✓ {label}")
                        } else {
                            label.clone()
                        };
                        if ui
                            .add_enabled(!current, egui::Button::new(text))
                            .clicked()
                        {
                            self.mark_wall_units_lang(&effective, code);
                            ui.close();
                        }
                    }
                });
            });
        }
    }

    /// The wall list item of one block, by unit id.
    fn wall_unit_item(&self, uid: &str) -> Option<Value> {
        self.units
            .iter()
            .find(|item| {
                item.get("unit")
                    .map(|u| s(u, "id") == uid)
                    .unwrap_or(false)
            })
            .cloned()
    }

    /// 标记语言 on the #30 wall (user rulings 2026-12-01 and
    /// 2026-12-03): only SINGLE-PAGE blocks may be marked
    /// here — a block whose every version is the same one
    /// page entity (see `unit_single_page_entity`); a
    /// multi-page block refuses (its marking lives inside
    /// #31, per page / per version card), and a block the
    /// payload cannot prove single-page refuses with it (the
    /// strict side). A single-page block relabels ALL its
    /// versions together through the per-version write port
    /// — the page's language is one fact across its history,
    /// and the #30 card's union display would otherwise wear
    /// two languages for one page. No collision refusal
    /// exists anymore: same-language sibling cards coexist
    /// under the per-version model. The batch lands on the
    /// undo stack as ONE entry (a relabel is its own
    /// inverse), and the outcome is summarized in a single
    /// toast of counts.
    pub(super) fn mark_wall_units_lang(&mut self, unit_ids: &[String], lang: &str) {
        let label = lang_display_name(lang);
        let target = lang_code_of(lang);
        let mut snaps: Vec<VersionLangSnap> = Vec::new();
        let mut changed_blocks = 0usize;
        let mut already = 0usize;
        let mut refused = 0usize;
        let mut failed = 0usize;
        for uid in unit_ids {
            let Some(item) = self.wall_unit_item(uid) else {
                failed += 1;
                continue;
            };
            if unit_single_page_entity(&item) != Some(true) {
                refused += 1;
                continue;
            }
            let pending: Vec<(String, String)> = unit_version_langs(&item)
                .into_iter()
                .filter(|(_, cur)| *cur != target)
                .collect();
            if pending.is_empty() {
                already += 1;
                continue;
            }
            let mut block_failed = false;
            for (version_id, from_lang) in pending {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/language"),
                    Some(json!({ "lang": lang })),
                ) {
                    Ok(_) => snaps.push(VersionLangSnap {
                        unit_id: uid.clone(),
                        version_id,
                        from_lang,
                        to_lang: target.clone(),
                    }),
                    Err(_) => block_failed = true,
                }
            }
            if block_failed {
                failed += 1;
            } else {
                changed_blocks += 1;
            }
        }
        if !snaps.is_empty() {
            self.push_undo(
                format!("标记语言为{label}"),
                UndoAction::VersionLang {
                    entries: snaps.clone(),
                },
            );
            self.changed(Change::Units);
        }
        let mut parts: Vec<String> = Vec::new();
        if changed_blocks > 0 {
            parts.push(format!("已标记 {changed_blocks} 个为{label}"));
        }
        if already > 0 {
            parts.push(format!("{already} 个已是{label}"));
        }
        if refused > 0 {
            parts.push(format!(
                "{refused} 个不是单页模块，未改（请在模块内按页 / 按卡标记）"
            ));
        }
        if failed > 0 {
            parts.push(format!("{failed} 个未成功"));
        }
        if parts.is_empty() {
            parts.push("没有可标记的模块".to_string());
        }
        self.say(parts.join("；"));
    }

    /// The content wall's card ids in display order: the
    /// folder flow flattened — each content-scope folder's
    /// blocks in depth-first tree order (a folder's own blocks
    /// keep the units list order), then the folder-less tail
    /// group. This must match the order `content_wall` renders
    /// in; it is computed on demand (only a Shift+click needs
    /// it), so the render path itself is untouched.
    pub(super) fn wall_display_order(&self) -> Vec<String> {
        // Flatten the same derived structure the wall renders
        // (WallDerived::build), so this order matches the
        // render order by construction. (The retired hand-rolled
        // copy keyed its tail group on the all-scope folder
        // list, which dropped blocks filed under a foreign
        // folder from the range-select order while the wall
        // shows them in its tail group; the shared builder
        // closes that drift.)
        let derived = WallDerived::build(&self.folders, &self.units);
        let mut out: Vec<String> = Vec::new();
        for group in derived.groups.iter().chain(std::iter::once(&derived.root)) {
            for it in group {
                out.push(
                    it.get("unit")
                        .map(|u| s(u, "id"))
                        .unwrap_or_default(),
                );
            }
        }
        out
    }

    /// Shift+click on a wall card: select the display-order
    /// range between the anchor (`w.selected`, moved by the
    /// last plain / Ctrl click) and `target`. Without Ctrl the
    /// range replaces the multi-selection; with Ctrl it is
    /// appended to it (ids already present keep their place).
    /// Unsplit (not-yet-usable) cards inside the range are
    /// skipped, matching their click exclusion — they can
    /// never be selected. The anchor itself does not move.
    /// Returns false when there is no usable anchor — none
    /// set, or either end is outside the current display
    /// order (a stale anchor after the wall's contents
    /// changed) — and the caller falls back to a plain click.
    pub(super) fn wall_range_select(&self, w: &mut WallState, target: &str, append: bool) -> bool {
        let Some(anchor) = w.selected.clone() else {
            return false;
        };
        let order = self.wall_display_order();
        let (Some(a), Some(t)) = (
            order.iter().position(|id| id == &anchor),
            order.iter().position(|id| id == target),
        ) else {
            return false;
        };
        let (lo, hi) = if a <= t { (a, t) } else { (t, a) };
        let range: Vec<String> = order[lo..=hi]
            .iter()
            .filter(|id| !self.lazy_unit_page.contains_key(*id))
            .cloned()
            .collect();
        if append {
            for id in range {
                if !w.multi.contains(&id) {
                    w.multi.push(id);
                }
            }
        } else {
            w.multi = range;
        }
        true
    }

    /// Content page · local cache management (prototype #6b
    /// wallCacheView): the same on-device cache the showroom 我的
    /// zone lists as cards, here as management rows — stats hero,
    /// capacity bar, and per-entry 打开 / 常驻 / 移除 actions on
    /// the existing cache machinery (open_cache / remove_cache /
    /// the persisted cache index). Pinning persists a flag on the
    /// entry; the client cache has no eviction pass yet, so today
    /// the flag is state (shown in the stats and the row badge),
    /// not yet a behavior difference.
    pub(super) fn content_cache_body(&mut self, ui: &mut egui::Ui) {
        body_frame().show(ui, |ui| {
            ui.label(
                egui::RichText::new(tr("本地缓存"))
                    .strong()
                    .size(16.0)
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            let entries = self.cache_entries.clone();
            let used_bytes: i64 = entries.iter().map(|e| i(e, "bytes")).sum();
            let cap_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            let pinned = entries
                .iter()
                .filter(|e| e.get("pinned").and_then(|v| v.as_bool()) == Some(true))
                .count();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("已缓存条目 · {}", entries.len()))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!(
                        "总占用 {:.1} MB / 上限 {} MB",
                        used_bytes as f64 / 1_048_576.0,
                        cap_mb
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!("常驻条数 · {}", pinned))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
            ui.add_space(10.0);
            let pct = if cap_mb > 0 {
                (used_bytes as f64 / (cap_mb as f64 * 1024.0 * 1024.0)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let bar_w = ui.available_width().min(560.0);
            let (track, _) = ui.allocate_exact_size(egui::vec2(bar_w, 6.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(track, 3.0, palette_color(HOVER_BG));
            if pct > 0.0 {
                let fill_rect =
                    egui::Rect::from_min_size(track.min, egui::vec2(track.width() * pct, 6.0));
                ui.painter().rect_filled(fill_rect, 3.0, ACCENT);
            }
            ui.label(
                egui::RichText::new(format!(
                    "本地已用 {:.1} MB / 上限 {} MB",
                    used_bytes as f64 / 1_048_576.0,
                    cap_mb
                ))
                .size(11.5)
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(14.0);
            if entries.is_empty() {
                return;
            }
            // 0 open · 1 toggle pin · 2 remove — applied after the
            // render pass, like the review queue's action locals.
            let mut act: Option<(String, u8)> = None;
            egui::ScrollArea::vertical()
                .id_salt("content_cache")
                .show(ui, |ui| {
                    for e in &entries {
                        let key = s(e, "key");
                        let is_pinned = e.get("pinned").and_then(|v| v.as_bool()) == Some(true);
                        egui::Frame::NONE
                            .fill(palette_color(PANEL_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(s(e, "title"))
                                                .size(13.0)
                                                .strong()
                                                .color(palette_color(TEXT_MAIN)),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} 页 · {:.1} MB · 缓存于 {}{}",
                                                i(e, "page_count"),
                                                i(e, "bytes") as f64 / 1_048_576.0,
                                                fmt_time(i(e, "cached_ms")),
                                                match e
                                                    .get("blocks")
                                                    .and_then(|b| b.as_array())
                                                {
                                                    Some(b) if !b.is_empty() => {
                                                        format!(" · {} 个模块", b.len())
                                                    }
                                                    _ => String::new(),
                                                }
                                            ))
                                            .size(11.5)
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if btn_default(ui, tr("移除缓存")).clicked() {
                                                act = Some((key.clone(), 2));
                                            }
                                            if btn_default(
                                                ui,
                                                if is_pinned {
                                                    tr("取消常驻")
                                                } else {
                                                    tr("设为常驻")
                                                },
                                            )
                                            .clicked()
                                            {
                                                act = Some((key.clone(), 1));
                                            }
                                            if btn_default(ui, tr("打开")).clicked() {
                                                act = Some((key.clone(), 0));
                                            }
                                        },
                                    );
                                });
                                ui.add_space(6.0);
                                if is_pinned {
                                    chip(
                                        ui,
                                        tr("已缓存 · 常驻本地"),
                                        palette_color(ACCENT_DEEP),
                                        CHIP_BLUE_BG,
                                    );
                                } else {
                                    chip(
                                        ui,
                                        tr("已缓存"),
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                }
                            });
                        ui.add_space(8.0);
                    }
                });
            if let Some((key, what)) = act {
                match what {
                    0 => self.open_cache(&key),
                    2 => self.remove_cache(&key),
                    _ => {
                        if let Some(e) = self.cache_entries.iter_mut().find(|e| s(e, "key") == key)
                        {
                            let now = e.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
                            e["pinned"] = json!(!now);
                        }
                        save_cache_index(&self.cache_entries);
                    }
                }
            }
        });
    }

    /// Inline header meta editor (prototype data-dbl-edit): a
    /// single-line field standing in for the header text while
    /// editing. Focus loss commits (the prototype's focusout
    /// save); Esc cancels. Empty or unchanged text saves
    /// nothing, exactly as saveDrillMeta treats it.
    pub(super) fn meta_edit_ui(&mut self, ui: &mut egui::Ui, st: &mut UnitState, field: MetaField) {
        let mut commit = false;
        let mut cancel = false;
        if let Some((f, text)) = &mut st.meta_edit {
            if *f == field {
                // SPEC 差 33: the prototype sizes the inline
                // editor to the text (name ~min(560, max(160,
                // len×12.4+32)); description the same family at
                // a smaller per-char advance). egui has no
                // content-sized singleline input, so the width
                // is computed from the current text — declared
                // approximation.
                let chars = text.chars().count() as f32;
                let width = match field {
                    MetaField::Name => (chars * 12.4 + 32.0).clamp(160.0, 560.0),
                    MetaField::Description => (chars * 8.0 + 32.0).clamp(120.0, 560.0),
                };
                // Font follows the display state (2026-11-30
                // fix): the field used to fall back to the
                // 13.5px Body font, so the header name visibly
                // shrank on double-click. The name's display
                // size is the std_title caliber, 18 (user
                // ruling 2026-12-01). Declared approximation,
                // same as idx_edit_field: no weight channel,
                // so the name edits in regular weight at the
                // display size.
                let font = egui::FontId::new(
                    match field {
                        MetaField::Name => 18.0,
                        MetaField::Description => 13.0,
                    },
                    egui::FontFamily::Proportional,
                );
                let resp = ui.add(
                    egui::TextEdit::singleline(text).desired_width(width).font(font),
                );
                if st.meta_edit_focus {
                    resp.request_focus();
                    st.meta_edit_focus = false;
                }
                if resp.lost_focus() {
                    commit = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            }
        }
        if cancel {
            st.meta_edit = None;
        } else if commit {
            self.commit_meta_edit(st);
        }
    }

    pub(super) fn commit_meta_edit(&mut self, st: &mut UnitState) {
        let Some((field, text)) = st.meta_edit.take() else {
            return;
        };
        let text = text.trim().to_string();
        let unit = st.detail.get("unit").cloned().unwrap_or(json!({}));
        let current = match field {
            MetaField::Name => s(&unit, "name"),
            MetaField::Description => s(&unit, "description"),
        };
        if text.is_empty() || text == current {
            return;
        }
        let body = match field {
            MetaField::Name => json!({ "name": text }),
            MetaField::Description => json!({ "description": text }),
        };
        let uid = st.unit_id.clone();
        // The org-copy gate (the #31 funnels' locality rule,
        // 2026-12-03): a server-owned block's header edit
        // lands on its materialized copy, never the server
        // original. The copy is established through any of
        // the versions the open detail carries; when none
        // resolves, the edit fails with the honest reason
        // and nothing is written anywhere.
        let mut candidates: Vec<String> = Vec::new();
        for row in rendition_rows(&st.detail) {
            for v in &row.versions {
                candidates.push(s(v, "id"));
            }
            if let Some(w) = &row.working {
                candidates.push(s(w, "id"));
            }
            if let Some(l) = &row.latest {
                candidates.push(s(l, "id"));
            }
        }
        candidates.retain(|x| !x.is_empty());
        let uid = match self.org_resolve_unit(&uid, &candidates) {
            Ok(uid) => uid,
            Err(e) => {
                self.msg = format!("保存失败：{e}");
                return;
            }
        };
        match self.call_work("PATCH", &format!("/v1/units/{uid}"), Some(body)) {
            Ok(_) => {
                self.reload_unit_detail(&uid);
                // The wall card carries the name and the intro
                // line: mark Units so the rename shows on return
                // (this used to ride on the return path's
                // refresh_all, removed 2026-11-25).
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("保存失败：{e}"),
        }
    }

    pub(super) fn unit_detail(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            if st.deck_view != UnitDeckView::Detail {
                // Esc folds a native deck view (缩略 / 备注)
                // back to the detail face, one level at a
                // time. The notes view
                // commits on the way out. (This branch reads
                // `st` directly: the frame is out of the
                // stack while the body renders, so the
                // stack-side close helper must not run here.)
                self.commit_unit_notes(st);
                st.deck_view = UnitDeckView::Detail;
            } else if st.bind_pick.is_some() {
                st.bind_pick = None;
                self.msg = "已取消页面挑选".into();
            } else if let Some(PickState::Bind {
                restore_len,
                entry_pushed,
                ..
            }) = &self.pick
            {
                // The bind session's Esc on a detail frame
                // (user ruling 2026-12-03): a frame dived
                // deeper than the entry frame steps back one
                // level, session intact; the entry frame
                // itself (the stack at the session's restore
                // depth, plus its own frame when the entry
                // pushed it) cancels the session back to the
                // stashed #105 light.
                let entry_depth = *restore_len + usize::from(*entry_pushed);
                if self.content.stack.depth() > entry_depth {
                    st.closed = true;
                } else {
                    self.cancel_bind_pick();
                }
            }
        }
        if st.deck_view != UnitDeckView::Detail {
            // The version seam lives on the detail face
            // (user ruling 2026-12-02): leaving the face
            // destroys the pin and its presses, so a stale
            // pin can never meet a paste aimed at another
            // face.
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        let detail = st.detail.clone();
        let unit = detail.get("unit").cloned().unwrap_or(json!({}));
        // Prototype #101 removes the top breadcrumb/back row and starts
        // directly with the unit header; back navigation rides on the
        // bottom bar back button and Esc (stack pop one level at a time).
        self.unit_header_ui(ui, st, &unit);
        // Below the std_title row the body rides the page
        // side inset (22px): the embedded editor frame and
        // the scroll area (thumbnails / kids / version wall)
        // keep the page line, while the title row above
        // carries the same 22px by its own spec (its style
        // definition — UNIT_HEADER_SIDE_INSET). This frame is
        // the detail's last statement, so the editor branch's
        // returns end the detail exactly as the old bare
        // returns did.
        page_side_frame().show(ui, |ui| {
            // (The content block's view is the unit slot now,
            // not a state this body renders — view slots
            // phase 4. The workspace dispatch renders the
            // slot over this page, so this body never runs
            // under it.)
            egui::ScrollArea::vertical().show(ui, |ui| {
                // pick-pages mode: the entry's currently resolved version,
                // page by page with checkboxes (initial state = the entry's
                // existing excerpt, all pages when there is none)
                let pick_vid = match &self.pick {
                    Some(PickState::Pages {
                        unit_id,
                        version_id,
                        ..
                    }) if *unit_id == s(&unit, "id") => Some(version_id.clone()),
                    _ => None,
                };
                let pick_none = pick_vid.is_none();
                if let Some(vid) = pick_vid {
                    let total = detail
                        .get("renditions")
                        .and_then(|r| r.as_array())
                        .and_then(|arr| {
                            arr.iter().find_map(|r| {
                                r.get("versions").and_then(|v| v.as_array()).and_then(|vs| {
                                    vs.iter()
                                        .find(|v| s(v, "id") == vid)
                                        .map(|v| i(v, "page_count") as usize)
                                })
                            })
                        })
                        .unwrap_or(0);
                    ui.label(
                        egui::RichText::new("当前解析版本 · 逐页勾选")
                            .strong()
                            .size(16.0),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for p in 0..total {
                            ui.vertical(|ui| {
                                self.thumb_ui(ui, &vid, p, 200.0);
                                if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                    if p < sel.len() {
                                        ui.checkbox(&mut sel[p], format!("第 {} 页", p + 1));
                                    }
                                }
                            });
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("全选").clicked() {
                            if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                for b in sel.iter_mut() {
                                    *b = true;
                                }
                            }
                        }
                        if ui.small_button("清空").clicked() {
                            if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                for b in sel.iter_mut() {
                                    *b = false;
                                }
                            }
                        }
                    });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                }
                if pick_none && st.deck_view != UnitDeckView::Detail {
                    // A native deck view (缩略 #211 / 备注
                    // #212) replaces the detail face inside
                    // this same scroll area, under the unit
                    // header — the header, the bottom bar and
                    // the Esc/back order stay the detail's
                    // own. Pick mode never carries a deck
                    // view (it is entered from other pages),
                    // so the pick face keeps the detail body.
                    self.unit_deck_view_body(ui, st);
                } else {
                    self.unit_101_body(ui, st);
                }
            });
        });
    }
}

#[cfg(test)]
mod wall_cover_tests {
    use super::*;

    fn wc_ver(id: &str, semver: &str, status: &str, lang: &str) -> Value {
        json!({
            "id": id,
            "semver": semver,
            "status": status,
            "lang": lang,
            "page_count": 1,
        })
    }

    fn wc_row(versions: Vec<Value>, use_sel: Option<&str>) -> Value {
        json!({
            "rendition": { "id": "r1", "form": "标准版", "lang": "zh" },
            "versions": versions,
            "use_sel": use_sel,
            "working": null,
            "latest": null,
        })
    }

    fn wc_order() -> Vec<String> {
        vec!["zh".to_string(), "en".to_string(), "ja".to_string()]
    }

    // The #30 cover runs the same three-key derivation as
    // #31 (user ruling 2026-12-03): a higher foreign number
    // does not take the cover from the priority language.
    #[test]
    fn cover_prefers_priority_language_over_foreign_height() {
        let row = wc_row(
            vec![
                wc_ver("en9", "9.0.0", "normal", "en"),
                wc_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let cover = wall_cover_version(&row, &wc_order()).expect("a cover");
        assert_eq!(s(&cover, "id"), "zh1");
    }

    // Ruling 甲 on the cover face: a marker on a foreign
    // version is inert across languages; within the top
    // language the marker beats the higher number.
    #[test]
    fn cover_marker_stays_within_its_language() {
        let row = wc_row(
            vec![
                wc_ver("en9", "9.0.0", "normal", "en"),
                wc_ver("en1", "1.0.0", "normal", "en"),
                wc_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("en1"),
        );
        let cover = wall_cover_version(&row, &wc_order()).expect("a cover");
        assert_eq!(s(&cover, "id"), "zh1");
        let en_first = vec!["en".to_string(), "zh".to_string(), "ja".to_string()];
        let cover = wall_cover_version(&row, &en_first).expect("a cover");
        assert_eq!(s(&cover, "id"), "en1");
    }
}
