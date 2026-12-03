use super::*;

// 墙数据派生：WallDerived 预计算、封面版本与语言助手（纯函数）。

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

