//! Split from the parent file (converge batch 5, pure move).

use super::*;

/// Resolve excerpt tokens to page positions in a version's JSON:
/// page entity ids match the version's page references, legacy
/// numeric tokens match positionally — the client's mirror of
/// qimu_core::store::excerpt_positions (the one compat read).
pub(crate) fn excerpt_positions_json(version: &Value, tokens: &[Value]) -> Vec<usize> {
    let total = i(version, "page_count").max(0) as usize;
    let pages = version.get("pages").and_then(|p| p.as_array());
    let mut out: Vec<usize> = Vec::new();
    for slot in tokens {
        let Some(tok) = slot.as_str() else { continue };
        if tok.starts_with("pg_") {
            if let Some(pages) = pages {
                for (pos, p) in pages.iter().enumerate() {
                    if p.get("id").and_then(|x| x.as_str()) == Some(tok)
                        && pos < total
                        && !out.contains(&pos)
                    {
                        out.push(pos);
                    }
                }
            }
        } else if let Ok(n) = tok.parse::<usize>() {
            if n < total && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

pub(crate) fn showroom_pages(deck: &Value) -> Vec<ShowroomPage> {
    showroom_pages_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// The canonical entries a canon-anchored item carries
/// (line SR1-a): the showroom list — the server handler and
/// its local mirror alike — attaches `canon_entries` to an
/// item anchored on a module index: the index's pin board
/// read through the unified resolution chain, entry for
/// entry the #20.1.3 published face's read. Legacy items
/// carry no such key.
pub(crate) fn showroom_canon_entries(item: &Value) -> Vec<Value> {
    item["canon_entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Whether the item is anchored on a canonical module
/// index (line SR1-a): such an item presents through
/// `canon_entries` and its canonical anchor pair, never
/// through the legacy source/commit fields (both empty by
/// construction).
pub(crate) fn showroom_is_canon(item: &Value) -> bool {
    !s(item, "canon_index_id").is_empty()
}

/// The #211 family's rows of a canonical presentation
/// object (line VY): the flattened page sequence the deck
/// frame stands on — each page addressed by its entry's
/// resolved version and its position in the entry's landed
/// language group, the page's notes_text riding as the
/// row's note — plus the rows' titles and each row's
/// canonical notes save base (line UB's per-page entity
/// ref, now read off the one object instead of per-entry
/// page reads). An entry resolved to no version, and a
/// page with no entity behind it, contribute no rows.
pub(crate) fn canon_presentation_rows(
    pres: &qimu_core::canon_presentation::CanonPresentation,
) -> (
    Vec<ShowroomPage>,
    Vec<String>,
    std::collections::HashMap<(String, usize), CanonNoteRef>,
) {
    let mut pages = Vec::new();
    let mut titles = Vec::new();
    let mut canon: std::collections::HashMap<(String, usize), CanonNoteRef> =
        std::collections::HashMap::new();
    for entry in &pres.entries {
        if entry.version_id.is_empty() {
            continue;
        }
        for page in &entry.pages {
            if page.page_id.is_empty() {
                continue;
            }
            let slot = page.position.max(0) as usize;
            pages.push(ShowroomPage {
                version_id: entry.version_id.clone(),
                slot,
                note: page.notes_text.clone(),
                // The entry's ACTUAL resolved group: the
                // slot addresses a page inside it, and
                // pixel reads resolve there directly.
                lang: entry.language.clone(),
            });
            titles.push(page.title.clone());
            canon.insert(
                (entry.version_id.clone(), slot),
                CanonNoteRef {
                    page_id: page.page_id.clone(),
                    reference_id: page.reference_id.clone(),
                    content_hash: page.content_hash.clone(),
                    title: page.title.clone(),
                    description: page.description.clone(),
                },
            );
        }
    }
    (pages, titles, canon)
}

/// The page count a wall card presents for an item: the
/// count the row itself carries (the P0 channel's rows
/// stamp the presentation's page count on the row, line
/// VX). A row without the stamp presents no count rather
/// than a fabricated zero.
pub(crate) fn showroom_card_pages(item: &Value) -> Option<i64> {
    item["page_count"].as_i64()
}

/// The flattened page sequence over one resolved-entries
/// row set — showroom_pages' core, addressed at the row
/// slice directly so a switched index frame's synthetic
/// rows flatten without cloning the whole detail payload
/// (the view-projection refresh, user ruling 2026-12-04:
/// views re-read the host's current payload per frame).
pub(crate) fn showroom_pages_of_rows(entries: &[Value]) -> Vec<ShowroomPage> {
    let mut pages = Vec::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        pages.extend(slots.into_iter().map(|slot| {
            ShowroomPage {
                version_id: version_id.clone(),
                slot,
                lang: String::new(),
                note: version["scripts"]
                    .get(slot)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }
        }));
    }
    pages
}

/// The deck's own language (lang-switch line C): the first
/// canonical entry's reported language, normalized to a
/// code. A deck's entries ride one source index, so the
/// first entry names the deck; the zh fallback only covers
/// payloads that carry no language at all.
pub(crate) fn deck_own_lang(item: &Value) -> String {
    for entry in item["canon_entries"].as_array().into_iter().flatten() {
        let code = lang_code_of(&s(entry, "language"));
        if !code.is_empty() {
            return code;
        }
    }
    "zh".to_string()
}

/// Whether the page at `index` stayed in the deck's
/// original language under the current switch (line C):
/// Some(scattered) for a missing entry's page — the wall
/// marks it 缺译， or 对偶散居 when `scattered` — and None
/// for switched pages and for the unswitched deck.
pub(crate) fn deck_page_missing(st: &DeckState, index: usize) -> Option<bool> {
    if st.view_lang.is_none() {
        return None;
    }
    let entry = st
        .lang_spans
        .iter()
        .position(|(start, len)| index >= *start && index < start + len)?;
    if st.lang_kept.get(entry).copied().unwrap_or(false) {
        Some(st.lang_scattered.get(entry).copied().unwrap_or(false))
    } else {
        None
    }
}


/// One version's full page sequence as ShowroomPages
/// (the content wall's share resolution, user ruling
/// 2026-11-30): every slot in order, the version's own
/// scripts riding as the pages' notes — the same
/// flattening showroom_pages applies per resolved entry.
pub(crate) fn version_pages(version: &Value) -> Vec<ShowroomPage> {
    let version_id = s(version, "id");
    let total = i(version, "page_count").max(0) as usize;
    (0..total)
        .map(|slot| ShowroomPage {
            version_id: version_id.clone(),
            slot,
            lang: String::new(),
            note: version["scripts"]
                .get(slot)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect()
}

/// Move one page of the 普通视图 frame's working order (the
/// rail drag's drop): deck_move_page's semantics — the seam
/// is an insertion index in the pre-move sequence, the
/// dragged page's landing slot becomes the selection. The
/// frame's `pages` is already a working copy (seeded from
/// the deck's display pages); whether it still matches the
/// deck's pinned order is judged at close, in
/// sync_normal_back.
pub(crate) fn normal_move_page(st: &mut SrNormalState, from: usize, target_insert: usize) {
    if from >= st.pages.len() {
        return;
    }
    let page = st.pages.remove(from);
    let mut at = target_insert;
    if at > from {
        at -= 1;
    }
    at = at.min(st.pages.len());
    if at != from {
        st.order_changed = true;
    }
    st.pages.insert(at, page);
    st.selected_page = at;
}

/// A page's identity for view-projection anchoring (user
/// ruling 2026-12-04: views are a presentation switch over
/// the host's one payload, never an open-time snapshot):
/// (version id, slot) — the same pair every fold in this
/// file already keys on.
pub(crate) fn page_identity(page: &ShowroomPage) -> (String, usize) {
    (page.version_id.clone(), page.slot)
}

/// Whether two page sequences are the same pages in the
/// same order, by identity (notes ride along unchecked —
/// a note-only change is not a sequence change).
pub(crate) fn same_page_identities(a: &[ShowroomPage], b: &[ShowroomPage]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.version_id == y.version_id && x.slot == y.slot)
}

/// Apply a view-local working order (a sequence of page
/// identities collected by an in-view reorder) over a
/// freshly derived host sequence: pages the order names
/// come first in its sequence; pages it does not name
/// (new since the order was collected) follow in host
/// order; identities the host no longer has drop out.
pub(crate) fn permute_pages_by_order(
    pages: Vec<ShowroomPage>,
    order: &[(String, usize)],
) -> Vec<ShowroomPage> {
    let mut rest = pages;
    let mut out: Vec<ShowroomPage> = Vec::with_capacity(rest.len());
    for id in order {
        if let Some(pos) = rest
            .iter()
            .position(|p| p.version_id == id.0 && p.slot == id.1)
        {
            out.push(rest.remove(pos));
        }
    }
    out.extend(rest);
    out
}

/// Write one page's saved note into a detail-shaped
/// payload's resolved entries (the note write-through the
/// projection needs: a note saved inside a view must land
/// in the host document the view re-reads every frame, or
/// the next frame's derivation would revert the display).
/// Returns whether a matching entry was found.
pub(crate) fn set_note_in_rows(rows: &mut [Value], vid: &str, slot: usize, text: &str) -> bool {
    let mut hit = false;
    for entry in rows.iter_mut() {
        let version = &mut entry["resolved"];
        if s(version, "id") != vid {
            continue;
        }
        if let Some(arr) = version.get_mut("scripts").and_then(Value::as_array_mut) {
            if let Some(cell) = arr.get_mut(slot) {
                *cell = json!(text);
                hit = true;
            }
        }
    }
    hit
}

/// Page titles in the same flattened order showroom_pages
/// produces (the 讲稿视图's per-row captions): each resolved
/// version's own page titles at the excerpted slots.
pub(crate) fn showroom_page_titles(deck: &Value) -> Vec<String> {
    showroom_page_titles_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// showroom_page_titles over a resolved-entries row slice
/// directly (the projection refresh's switched-rows path —
/// see showroom_pages_of_rows).
pub(crate) fn showroom_page_titles_of_rows(entries: &[Value]) -> Vec<String> {
    let mut titles = Vec::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        titles.extend(slots.into_iter().map(|slot| {
            version["pages"]
                .get(slot)
                .map(|p| s(p, "title"))
                .unwrap_or_default()
        }));
    }
    titles
}

/// Full scripts arrays per resolved version id, padded to the
/// version's page count — the base a 讲稿视图 save writes back
/// (see SrPresentState.scripts).
pub(crate) fn version_scripts_map(deck: &Value) -> std::collections::HashMap<String, Vec<String>> {
    version_scripts_map_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// version_scripts_map over a resolved-entries row slice
/// directly (the projection refresh's switched-rows path —
/// see showroom_pages_of_rows).
pub(crate) fn version_scripts_map_of_rows(
    entries: &[Value],
) -> std::collections::HashMap<String, Vec<String>> {
    let mut map = std::collections::HashMap::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() || map.contains_key(&version_id) {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let mut scripts: Vec<String> = version["scripts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        scripts.resize(total, String::new());
        map.insert(version_id, scripts);
    }
    map
}
