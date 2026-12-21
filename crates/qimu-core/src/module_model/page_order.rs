//! Entry-local presentation order. Slots address the source language group,
//! so two references to the same page remain independently movable.
use super::*;

pub fn valid_page_order(order: &[usize], count: usize) -> bool {
    if order.len() != count { return false; }
    let mut seen = vec![false; count];
    for &slot in order {
        if slot >= count || seen[slot] { return false; }
        seen[slot] = true;
    }
    true
}

/// A different translation or a later revision can have a different
/// length. In that case show all its pages in their native order.
pub fn entry_page_order(json: &str, count: usize) -> Vec<usize> {
    #[derive(Deserialize)]
    struct Payload { page_order: Vec<usize> }
    if let Ok(payload) = serde_json::from_str::<Payload>(json) {
        if valid_page_order(&payload.page_order, count) {
            return payload.page_order;
        }
    }
    (0..count).collect()
}

/// The cover slot an entry's page order presents first,
/// validated against the RESOLVED version's page count: an
/// order authored against a longer group (a later revision
/// or another language landed shorter) is not a permutation
/// of `count`, so the cover falls back to slot 0 instead of
/// naming a page the resolved version does not have.
pub fn entry_cover_slot(json: &str, count: usize) -> usize {
    #[derive(Deserialize)]
    struct Payload { page_order: Vec<usize> }
    serde_json::from_str::<Payload>(json).ok()
        .filter(|p| valid_page_order(&p.page_order, count))
        .and_then(|p| p.page_order.first().copied()).unwrap_or_default()
}

pub fn ordered_entry_pages(conn: &Connection, entry: &ModuleIndexEntry) -> rusqlite::Result<Vec<Page>> {
    let pages = list_pages(conn, &entry.version_id, &entry.language)?;
    let order = entry_page_order(&entry.entry_json, pages.len());
    if order.iter().copied().eq(0..pages.len()) { return Ok(pages); }
    // Preserve Page.position: it is the source slot for thumbnails and notes.
    let mut slots: Vec<_> = pages.into_iter().map(Some).collect();
    Ok(order.into_iter().map(|i| slots[i].take().expect("validated permutation")).collect())
}

pub(super) fn pin_orders(conn: &Connection, commit: &str) -> rusqlite::Result<Vec<Option<serde_json::Value>>> {
    let mut stmt = conn.prepare("SELECT entry_json FROM module_index_entries WHERE commit_id=?1 ORDER BY position")?;
    let rows = stmt.query_map([commit], |row| {
        let raw: String = row.get(0)?;
        Ok(serde_json::from_str::<serde_json::Value>(&raw).ok()
            .and_then(|mut obj| obj.get_mut("page_order").map(serde_json::Value::take)))
    })?;
    rows.collect()
}
