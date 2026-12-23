//! Unified page-reference operation service (page-reference spec
//! 2026-12-06, line S2).
//!
//! Page entities (`module_pages`) and page references
//! (`module_page_references`) are separate objects: a reference is one
//! use of an entity inside one language page group, it owns its own
//! stable ID and its own position, and the same entity may be
//! referenced many times — even several times inside one group
//! (spec §2). Every list-level page operation in the client (copy,
//! cut/paste-move, delete, reorder, from any entry point) must go
//! through this service so the rules live exactly once (spec §8.3,
//! §12).
//!
//! Guarantees provided here:
//! - Operations address references by reference ID only, never by
//!   page entity ID and never by array index (spec §6.2, §13.1/13.7).
//! - Insertion targets are logical anchors: the target page group
//!   plus the neighbouring reference IDs on either side of the seam
//!   (spec §3.3). Copy resolves a degraded anchor leniently; a move
//!   re-validates its anchor strictly (spec §3.4).
//! - Multi-reference operations follow the caller's selection order,
//!   never the source list order (spec §7.1).
//! - Each operation runs in a single database transaction: validate
//!   everything first, then mutate; any failure leaves the database
//!   byte-identical (spec §7.2/§7.3). In particular a move creates the
//!   target references and deletes the sources inside the same
//!   transaction, so "never delete the source before the target
//!   exists" (spec §13.10) holds as an atomicity fact rather than an
//!   ordering hope.
//! - Deleting references never deletes page entities. An entity whose
//!   last reference disappears becomes orphaned data whose lifecycle
//!   belongs to the storage layer, not to this service (spec §2.6).
//! - Every operation returns the bookkeeping the history layer needs
//!   for precise Undo/Redo (spec §9): the created reference IDs, and
//!   full snapshots (ID, entity, group, ordinal position, and the
//!   affected groups' complete pre-operation order) of everything
//!   removed or reordered. Undo/Redo itself lives in the history
//!   layer, not here.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// A logical insertion anchor (spec §3.3): the target page group plus
/// the reference IDs immediately before and after the seam. A `None`
/// side means the seam sits at that edge of the list (head/tail), or
/// the group was empty when the seam was formed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRefAnchor {
    pub group_id: String,
    pub before_ref_id: Option<String>,
    pub after_ref_id: Option<String>,
}

/// One reference created by a copy or a move, with its final position
/// inside the target group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsertedRef {
    pub reference_id: String,
    pub page_id: String,
    pub group_id: String,
    pub position: i64,
}

/// A full snapshot of one removed reference: enough for the history
/// layer to restore exactly this reference (same ID, same entity,
/// same group, same ordinal slot) without touching any other
/// reference (spec §9.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedRef {
    pub reference_id: String,
    pub page_id: String,
    pub group_id: String,
    /// Ordinal index of the reference inside its group before the
    /// operation (0-based, in display order).
    pub position: i64,
}

/// The complete ordered reference IDs of one page group at a point in
/// time, as captured before an operation changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupOrder {
    pub group_id: String,
    pub reference_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyRefsOutcome {
    pub target_group_id: String,
    /// Newly created references, in insertion order.
    pub inserted: Vec<InsertedRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRefsOutcome {
    pub target_group_id: String,
    /// Newly created references in the target group, in insertion
    /// order.
    pub inserted: Vec<InsertedRef>,
    /// Snapshots of the deleted source references, in selection
    /// order.
    pub removed: Vec<RemovedRef>,
    /// Complete pre-move order of every group that lost a reference
    /// (including the target group when it was also a source group).
    pub source_group_orders: Vec<GroupOrder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteRefsOutcome {
    /// Snapshots of the deleted references, in selection order.
    pub removed: Vec<RemovedRef>,
    /// Complete pre-delete order of every affected group.
    pub group_orders: Vec<GroupOrder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReorderRefsOutcome {
    pub group_id: String,
    pub previous_order: Vec<String>,
    pub new_order: Vec<String>,
}

struct RefRow {
    id: String,
    group_id: String,
    page_id: String,
}

fn invalid(message: String) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message)
}

/// A selection must be non-empty and free of duplicates: it is an
/// ordered set of distinct cards, so a repeated ID can only be a
/// caller bug, and silently honouring it would double-create or
/// double-delete references.
fn check_selection(source_ref_ids: &[String]) -> rusqlite::Result<()> {
    if source_ref_ids.is_empty() {
        return Err(invalid("no page references selected".into()));
    }
    let mut seen = std::collections::HashSet::new();
    for id in source_ref_ids {
        if !seen.insert(id) {
            return Err(invalid(format!(
                "duplicate page reference in selection: {id}"
            )));
        }
    }
    Ok(())
}

fn load_ref(conn: &Connection, reference_id: &str) -> rusqlite::Result<Option<RefRow>> {
    conn.query_row(
        "SELECT id,group_id,page_id FROM module_page_references WHERE id=?1",
        params![reference_id],
        |r| {
            Ok(RefRow {
                id: r.get(0)?,
                group_id: r.get(1)?,
                page_id: r.get(2)?,
            })
        },
    )
    .optional()
}

fn load_source_refs(
    conn: &Connection,
    source_ref_ids: &[String],
) -> rusqlite::Result<Vec<RefRow>> {
    let mut rows = Vec::with_capacity(source_ref_ids.len());
    for id in source_ref_ids {
        let row = load_ref(conn, id)?.ok_or_else(|| {
            invalid(format!("source page reference no longer exists: {id}"))
        })?;
        rows.push(row);
    }
    Ok(rows)
}

fn ensure_group_exists(conn: &Connection, group_id: &str) -> rusqlite::Result<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_page_groups WHERE id=?1)",
        params![group_id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(invalid(format!(
            "target page group does not exist: {group_id}"
        )));
    }
    Ok(())
}

/// The group's reference IDs in display order.
fn group_order(conn: &Connection, group_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM module_page_references WHERE group_id=?1 ORDER BY position,id",
    )?;
    let rows = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// Rewrite one group's positions to match `ordered_ids` exactly
/// (0..n-1). The whole set is first shifted above every value the new
/// numbering can take, so the UNIQUE(group_id, position) constraint
/// is never violated mid-rewrite (same trick as the canonical
/// model's own reorder/compact paths).
fn rewrite_group_positions(
    conn: &Connection,
    group_id: &str,
    ordered_ids: &[String],
) -> rusqlite::Result<()> {
    let offset = ordered_ids.len() as i64 + 1;
    conn.execute(
        "UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",
        params![group_id, offset],
    )?;
    for (position, id) in ordered_ids.iter().enumerate() {
        conn.execute(
            "UPDATE module_page_references SET position=?2 WHERE id=?1 AND group_id=?3",
            params![id, position as i64, group_id],
        )?;
    }
    Ok(())
}

fn position_of(order: &[String], id: &Option<String>) -> Option<Option<usize>> {
    id.as_ref()
        .map(|x| order.iter().position(|y| y == x))
}

/// Copy-mode anchor resolution (spec §3.4): a vanished side degrades
/// to the surviving side; both sides vanished fails. Returns the
/// insertion index into `order` (the target group's current order).
fn resolve_copy_index(order: &[String], anchor: &PageRefAnchor) -> rusqlite::Result<usize> {
    match (
        position_of(order, &anchor.before_ref_id),
        position_of(order, &anchor.after_ref_id),
    ) {
        (_, Some(Some(after_index))) => Ok(after_index),
        (Some(Some(before_index)), _) => Ok(before_index + 1),
        (None, Some(None)) => Ok(0),
        (Some(None), None) => Ok(order.len()),
        (None, None) => Ok(0),
        (Some(None), Some(None)) => Err(invalid(
            "both insertion anchor pages are gone; choose a new insertion position".into(),
        )),
    }
}

/// Move-mode anchor resolution (spec §3.4): strict. Every named
/// anchor page must still exist in the target group, two named pages
/// must still be adjacent, and a seam formed on an empty group only
/// survives while the group still holds nothing but the moved
/// selection itself. Returns the insertion index into the target
/// order with the moved references removed.
fn resolve_move_index(
    full_order: &[String],
    source_ids: &std::collections::HashSet<&str>,
    anchor: &PageRefAnchor,
) -> rusqlite::Result<usize> {
    for side in [&anchor.before_ref_id, &anchor.after_ref_id] {
        if let Some(id) = side {
            if source_ids.contains(id.as_str()) {
                return Err(invalid(
                    "insertion anchor is part of the moved selection".into(),
                ));
            }
        }
    }
    let before = position_of(full_order, &anchor.before_ref_id);
    let after = position_of(full_order, &anchor.after_ref_id);
    match (before, after) {
        (Some(None), _) | (_, Some(None)) => {
            return Err(invalid(
                "insertion anchor page no longer exists in the target group".into(),
            ));
        }
        (Some(Some(b)), Some(Some(a))) if a != b + 1 => {
            return Err(invalid(
                "insertion anchor pages are no longer adjacent".into(),
            ));
        }
        _ => {}
    }
    let reduced: Vec<&String> = full_order
        .iter()
        .filter(|id| !source_ids.contains(id.as_str()))
        .collect();
    match (&anchor.before_ref_id, &anchor.after_ref_id) {
        (_, Some(after_id)) => Ok(reduced
            .iter()
            .position(|x| *x == after_id)
            .expect("validated anchor survives source removal")),
        (Some(before_id), None) => Ok(reduced
            .iter()
            .position(|x| *x == before_id)
            .expect("validated anchor survives source removal")
            + 1),
        (None, None) => {
            if !reduced.is_empty() {
                return Err(invalid(
                    "insertion anchor was formed on an empty group that has since gained pages"
                        .into(),
                ));
            }
            Ok(0)
        }
    }
}

/// Snapshot the references about to be removed, together with the
/// complete current order of every group they belong to.
fn snapshot_removals(
    conn: &Connection,
    sources: &[RefRow],
) -> rusqlite::Result<(Vec<RemovedRef>, Vec<GroupOrder>)> {
    let mut group_orders: Vec<GroupOrder> = Vec::new();
    for row in sources {
        if !group_orders.iter().any(|g| g.group_id == row.group_id) {
            group_orders.push(GroupOrder {
                group_id: row.group_id.clone(),
                reference_ids: group_order(conn, &row.group_id)?,
            });
        }
    }
    let mut removed = Vec::with_capacity(sources.len());
    for row in sources {
        let order = &group_orders
            .iter()
            .find(|g| g.group_id == row.group_id)
            .expect("snapshot covers every source group")
            .reference_ids;
        let position = order
            .iter()
            .position(|x| x == &row.id)
            .expect("source reference is in its group order") as i64;
        removed.push(RemovedRef {
            reference_id: row.id.clone(),
            page_id: row.page_id.clone(),
            group_id: row.group_id.clone(),
            position,
        });
    }
    Ok((removed, group_orders))
}

/// Insert fresh references for `page_ids` (in order) into the target
/// group at `insert_index` of its final order, normalize the group's
/// positions, and report the created references with their final
/// positions. New rows are born above the current maximum position
/// so the UNIQUE constraint holds before normalization.
fn insert_new_refs(
    tx: &Connection,
    group_id: &str,
    current_order: &[String],
    insert_index: usize,
    page_ids: &[String],
) -> rusqlite::Result<Vec<InsertedRef>> {
    let now = crate::auth::now_ms();
    let mut base: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group_id],
        |r| r.get(0),
    )?;
    let mut created: Vec<InsertedRef> = Vec::with_capacity(page_ids.len());
    for page_id in page_ids {
        let reference_id = crate::auth::new_id("pref");
        // Every reference this service creates is born of a
        // user gesture (copy / cut-paste / drag placement), so
        // it is stamped 'manual' (design V2 §5, amendment
        // note 4): a later automatic flow must never re-decide
        // its landing as if detection had placed it.
        tx.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
             VALUES(?1,?2,?3,?4,?5,'manual')",
            params![reference_id, group_id, page_id, base, now],
        )?;
        base += 1;
        created.push(InsertedRef {
            reference_id,
            page_id: page_id.clone(),
            group_id: group_id.to_string(),
            position: 0,
        });
    }
    let mut final_order: Vec<String> = Vec::with_capacity(current_order.len() + created.len());
    final_order.extend_from_slice(&current_order[..insert_index]);
    final_order.extend(created.iter().map(|c| c.reference_id.clone()));
    final_order.extend_from_slice(&current_order[insert_index..]);
    rewrite_group_positions(tx, group_id, &final_order)?;
    for (offset, c) in created.iter_mut().enumerate() {
        c.position = (insert_index + offset) as i64;
    }
    Ok(created)
}

/// Copy references (spec §4.3): the sources stay untouched, the
/// target group gains one fresh reference per selected source — in
/// the caller's selection order — each pointing at the same page
/// entity. No page entity is ever created or copied.
pub fn copy_refs(
    conn: &mut Connection,
    source_ref_ids: &[String],
    anchor: &PageRefAnchor,
) -> rusqlite::Result<CopyRefsOutcome> {
    check_selection(source_ref_ids)?;
    let tx = conn.transaction()?;
    let sources = load_source_refs(&tx, source_ref_ids)?;
    ensure_group_exists(&tx, &anchor.group_id)?;
    let order = group_order(&tx, &anchor.group_id)?;
    let insert_index = resolve_copy_index(&order, anchor)?;
    let page_ids: Vec<String> = sources.iter().map(|s| s.page_id.clone()).collect();
    let inserted = insert_new_refs(&tx, &anchor.group_id, &order, insert_index, &page_ids)?;
    tx.commit()?;
    Ok(CopyRefsOutcome {
        target_group_id: anchor.group_id.clone(),
        inserted,
    })
}

/// Move references (spec §4.4/§6): every source is re-validated by
/// reference ID (unrelated reordering elsewhere cannot invalidate a
/// source, spec §6.2), the anchor is re-validated strictly, and only
/// then — inside the same transaction — are the target references
/// created and the source references deleted. Any failure rolls the
/// whole move back: sources, target and clipboard state are exactly
/// as before (spec §7.2).
pub fn move_refs(
    conn: &mut Connection,
    source_ref_ids: &[String],
    anchor: &PageRefAnchor,
) -> rusqlite::Result<MoveRefsOutcome> {
    check_selection(source_ref_ids)?;
    let tx = conn.transaction()?;
    crate::module_model::guard_single_page_sources(&tx, None, None, source_ref_ids)?;
    let sources = load_source_refs(&tx, source_ref_ids)?;
    ensure_group_exists(&tx, &anchor.group_id)?;
    let (removed, source_group_orders) = snapshot_removals(&tx, &sources)?;
    let full_order = group_order(&tx, &anchor.group_id)?;
    let source_ids: std::collections::HashSet<&str> =
        source_ref_ids.iter().map(String::as_str).collect();
    let insert_index = resolve_move_index(&full_order, &source_ids, anchor)?;
    let reduced_order: Vec<String> = full_order
        .iter()
        .filter(|id| !source_ids.contains(id.as_str()))
        .cloned()
        .collect();
    let page_ids: Vec<String> = sources.iter().map(|s| s.page_id.clone()).collect();
    let inserted = insert_new_refs(&tx, &anchor.group_id, &reduced_order, insert_index, &page_ids)?;
    for row in &sources {
        tx.execute(
            "DELETE FROM module_page_references WHERE id=?1",
            params![row.id],
        )?;
    }
    // Compact every source group that is not the target group (the
    // target group's positions were already normalized by the
    // insertion rewrite).
    let mut compacted: Vec<&str> = Vec::new();
    for row in &sources {
        if row.group_id != anchor.group_id && !compacted.contains(&row.group_id.as_str()) {
            compacted.push(row.group_id.as_str());
            let remaining = group_order(&tx, &row.group_id)?;
            rewrite_group_positions(&tx, &row.group_id, &remaining)?;
        }
    }
    tx.commit()?;
    Ok(MoveRefsOutcome {
        target_group_id: anchor.group_id.clone(),
        inserted,
        removed,
        source_group_orders,
    })
}

/// Delete references by ID (spec §2.6): only the reference rows go.
/// Page entities are never deleted here, not even when their last
/// reference disappears — orphan lifecycle belongs to the storage
/// layer.
pub fn delete_refs(
    conn: &mut Connection,
    reference_ids: &[String],
) -> rusqlite::Result<DeleteRefsOutcome> {
    check_selection(reference_ids)?;
    let tx = conn.transaction()?;
    crate::module_model::guard_single_page_sources(&tx, None, None, reference_ids)?;
    let sources = load_source_refs(&tx, reference_ids)?;
    let (removed, group_orders) = snapshot_removals(&tx, &sources)?;
    for row in &sources {
        tx.execute(
            "DELETE FROM module_page_references WHERE id=?1",
            params![row.id],
        )?;
    }
    // Orphan grace starts now (ruling 2026-12-21): stamp
    // any entity this deletion left unreferenced, in the
    // same transaction, so the automatic sweep deletes it
    // 30s after its last reference disappeared — not 30s
    // after a later sweep first notices. The entity itself
    // is never deleted here (spec §2.6 stands).
    {
        let page_ids: Vec<String> =
            sources.iter().map(|row| row.page_id.clone()).collect();
        crate::module_model::stamp_orphan_candidates(
            &tx,
            &page_ids,
            crate::auth::now_ms(),
        )?;
    }
    let mut compacted: Vec<&str> = Vec::new();
    for order in &group_orders {
        if !compacted.contains(&order.group_id.as_str()) {
            compacted.push(order.group_id.as_str());
            let remaining = group_order(&tx, &order.group_id)?;
            rewrite_group_positions(&tx, &order.group_id, &remaining)?;
        }
    }
    tx.commit()?;
    Ok(DeleteRefsOutcome {
        removed,
        group_orders,
    })
}

/// Set one group's reference order (spec §8.2: in-list drag
/// reorder). The requested sequence must be a complete permutation of
/// the group's current references — a partial sequence would leave
/// the unlisted references' relative order to chance. Returns the
/// previous order so the history layer can restore it exactly.
pub fn reorder_refs(
    conn: &mut Connection,
    group_id: &str,
    ordered_ref_ids: &[String],
) -> rusqlite::Result<ReorderRefsOutcome> {
    let tx = conn.transaction()?;
    ensure_group_exists(&tx, group_id)?;
    let previous_order = group_order(&tx, group_id)?;
    let mut requested = ordered_ref_ids.to_vec();
    requested.sort();
    let mut expected = previous_order.clone();
    expected.sort();
    if requested != expected {
        return Err(invalid(
            "reference order must be a complete permutation of this page group".into(),
        ));
    }
    rewrite_group_positions(&tx, group_id, ordered_ref_ids)?;
    tx.commit()?;
    Ok(ReorderRefsOutcome {
        group_id: group_id.to_string(),
        previous_order,
        new_order: ordered_ref_ids.to_vec(),
    })
}

/// Read-only lookup of the page group owned by one version language.
pub fn page_group_id(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<Option<String>> {
    let normalized = language.trim().to_ascii_lowercase();
    conn.query_row(
        "SELECT g.id FROM module_page_groups g
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2",
        params![version_id, normalized],
        |r| r.get(0),
    )
    .optional()
}

impl crate::store::Store {
    pub fn page_ref_group_id(
        &self,
        version_id: &str,
        language: &str,
    ) -> Result<Option<String>, String> {
        page_group_id(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn copy_page_refs(
        &mut self,
        source_ref_ids: &[String],
        anchor: &PageRefAnchor,
    ) -> Result<CopyRefsOutcome, String> {
        // Cache gate (line C): pasting INTO a frozen page
        // group edits the cache; copying OUT of it is a
        // read and stays open.
        self.ensure_group_not_org_cache(&anchor.group_id)?;
        copy_refs(&mut self.conn, source_ref_ids, anchor).map_err(|e| e.to_string())
    }

    pub fn move_page_refs(
        &mut self,
        source_ref_ids: &[String],
        anchor: &PageRefAnchor,
    ) -> Result<MoveRefsOutcome, String> {
        self.ensure_group_not_org_cache(&anchor.group_id)?;
        for reference_id in source_ref_ids {
            self.ensure_reference_not_org_cache(reference_id)?;
        }
        move_refs(&mut self.conn, source_ref_ids, anchor).map_err(|e| e.to_string())
    }

    pub fn delete_page_refs(
        &mut self,
        reference_ids: &[String],
    ) -> Result<DeleteRefsOutcome, String> {
        for reference_id in reference_ids {
            self.ensure_reference_not_org_cache(reference_id)?;
        }
        delete_refs(&mut self.conn, reference_ids).map_err(|e| e.to_string())
    }

    pub fn reorder_page_refs(
        &mut self,
        group_id: &str,
        ordered_ref_ids: &[String],
    ) -> Result<ReorderRefsOutcome, String> {
        self.ensure_group_not_org_cache(group_id)?;
        reorder_refs(&mut self.conn, group_id, ordered_ref_ids).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_model::{append_page, install, list_pages, reference_page, Page};

    fn fixture() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('v1','m','draft',NULL,1,0),('v2','m','draft',NULL,2,1)",
            [],
        )
        .unwrap();
        conn
    }

    fn seed_pages(conn: &mut Connection, version: &str, titles: &[&str]) -> Vec<Page> {
        titles
            .iter()
            .map(|t| {
                append_page(conn, version, "en", &format!("hash-{t}"), t, "").unwrap()
            })
            .collect()
    }

    fn titles(conn: &Connection, version: &str) -> Vec<String> {
        list_pages(conn, version, "en")
            .unwrap()
            .iter()
            .map(|p| p.title.clone())
            .collect()
    }

    fn ref_ids(conn: &Connection, version: &str) -> Vec<String> {
        list_pages(conn, version, "en")
            .unwrap()
            .iter()
            .map(|p| p.reference_id.clone())
            .collect()
    }

    fn entity_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM module_pages", [], |r| r.get(0))
            .unwrap()
    }

    fn reference_count(conn: &Connection, page_id: &str) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM module_page_references WHERE page_id=?1",
            params![page_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn anchor(group_id: &str, before: Option<&String>, after: Option<&String>) -> PageRefAnchor {
        PageRefAnchor {
            group_id: group_id.to_string(),
            before_ref_id: before.cloned(),
            after_ref_id: after.cloned(),
        }
    }

    #[test]
    fn copy_keeps_selection_order_and_shares_entities() {
        let mut conn = fixture();
        // Source list order is C, A, B; the user selects A, B, C.
        let src = seed_pages(&mut conn, "v1", &["C", "A", "B"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        let entities_before = entity_count(&conn);
        let selection = vec![
            src[1].reference_id.clone(),
            src[2].reference_id.clone(),
            src[0].reference_id.clone(),
        ];
        let outcome = copy_refs(
            &mut conn,
            &selection,
            &anchor(&dst[0].group_id, Some(&dst[0].reference_id), None),
        )
        .unwrap();
        assert_eq!(titles(&conn, "v2"), vec!["X", "A", "B", "C"]);
        assert_eq!(titles(&conn, "v1"), vec!["C", "A", "B"], "sources stay untouched");
        assert_eq!(entity_count(&conn), entities_before, "copy creates no entity");
        let source_ids: Vec<&str> = src.iter().map(|p| p.reference_id.as_str()).collect();
        for inserted in &outcome.inserted {
            assert!(
                !source_ids.contains(&inserted.reference_id.as_str()),
                "every copy is a fresh reference"
            );
        }
        let positions: Vec<i64> = outcome.inserted.iter().map(|i| i.position).collect();
        assert_eq!(positions, vec![1, 2, 3]);
    }

    #[test]
    fn copy_twice_mints_independent_reference_ids() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        let target = anchor(&dst[0].group_id, Some(&dst[0].reference_id), None);
        let first = copy_refs(&mut conn, &[src[0].reference_id.clone()], &target).unwrap();
        let second = copy_refs(&mut conn, &[src[0].reference_id.clone()], &target).unwrap();
        assert_ne!(
            first.inserted[0].reference_id, second.inserted[0].reference_id,
            "repeated paste creates an independent reference each time"
        );
        assert_eq!(reference_count(&conn, &src[0].id), 3);
        assert_eq!(entity_count(&conn), 2, "still only the A and X entities");
    }

    #[test]
    fn copy_anchor_degrades_when_before_disappears() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dst = seed_pages(&mut conn, "v2", &["X", "Y"]);
        let seam = anchor(
            &dst[0].group_id,
            Some(&dst[0].reference_id),
            Some(&dst[1].reference_id),
        );
        delete_refs(&mut conn, &[dst[0].reference_id.clone()]).unwrap();
        copy_refs(&mut conn, &[src[0].reference_id.clone()], &seam).unwrap();
        assert_eq!(titles(&conn, "v2"), vec!["A", "Y"], "degrades to before-the-survivor");
    }

    #[test]
    fn copy_anchor_degrades_when_after_disappears() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dst = seed_pages(&mut conn, "v2", &["X", "Y"]);
        let seam = anchor(
            &dst[0].group_id,
            Some(&dst[0].reference_id),
            Some(&dst[1].reference_id),
        );
        delete_refs(&mut conn, &[dst[1].reference_id.clone()]).unwrap();
        copy_refs(&mut conn, &[src[0].reference_id.clone()], &seam).unwrap();
        assert_eq!(titles(&conn, "v2"), vec!["X", "A"], "degrades to after-the-survivor");
    }

    #[test]
    fn copy_anchor_fails_when_both_sides_disappear() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dst = seed_pages(&mut conn, "v2", &["X", "Y"]);
        let seam = anchor(
            &dst[0].group_id,
            Some(&dst[0].reference_id),
            Some(&dst[1].reference_id),
        );
        delete_refs(
            &mut conn,
            &[dst[0].reference_id.clone(), dst[1].reference_id.clone()],
        )
        .unwrap();
        assert!(copy_refs(&mut conn, &[src[0].reference_id.clone()], &seam).is_err());
        assert!(titles(&conn, "v2").is_empty(), "a failed copy inserts nothing");
    }

    #[test]
    fn copy_with_a_missing_source_fails_atomically() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        let selection = vec![src[0].reference_id.clone(), "pref-missing".to_string()];
        assert!(copy_refs(
            &mut conn,
            &selection,
            &anchor(&dst[0].group_id, Some(&dst[0].reference_id), None),
        )
        .is_err());
        assert_eq!(titles(&conn, "v2"), vec!["X"], "no partial insertion");
        assert_eq!(titles(&conn, "v1"), vec!["A", "B"]);
    }

    #[test]
    fn move_cross_version_relocates_references_and_keeps_entities() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B", "C"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        // Entity A is also referenced from v2 through an independent
        // reference; the move must not disturb it (spec §6.3).
        let preexisting = reference_page(&mut conn, "v2", "en", &src[0].id).unwrap();
        let entities_before = entity_count(&conn);
        let outcome = move_refs(
            &mut conn,
            &[src[0].reference_id.clone(), src[1].reference_id.clone()],
            &anchor(&dst[0].group_id, Some(&preexisting.reference_id), None),
        )
        .unwrap();
        assert_eq!(titles(&conn, "v1"), vec!["C"]);
        assert_eq!(
            ref_ids(&conn, "v2"),
            vec![
                dst[0].reference_id.clone(),
                preexisting.reference_id.clone(),
                outcome.inserted[0].reference_id.clone(),
                outcome.inserted[1].reference_id.clone(),
            ]
        );
        assert_eq!(entity_count(&conn), entities_before, "move never deletes entities");
        assert_eq!(reference_count(&conn, &src[0].id), 2, "both v2 references to A survive");
        // History bookkeeping: removed snapshots carry the original
        // group and ordinal positions; the source group order is whole.
        assert_eq!(outcome.removed.len(), 2);
        assert_eq!(outcome.removed[0].reference_id, src[0].reference_id);
        assert_eq!(outcome.removed[0].position, 0);
        assert_eq!(outcome.removed[1].position, 1);
        assert_eq!(outcome.source_group_orders.len(), 1);
        assert_eq!(
            outcome.source_group_orders[0].reference_ids,
            vec![
                src[0].reference_id.clone(),
                src[1].reference_id.clone(),
                src[2].reference_id.clone(),
            ]
        );
    }

    #[test]
    fn move_within_one_group_reorders_by_cut_and_paste() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B", "C"]);
        let outcome = move_refs(
            &mut conn,
            &[src[0].reference_id.clone()],
            &anchor(&src[0].group_id, Some(&src[2].reference_id), None),
        )
        .unwrap();
        assert_eq!(titles(&conn, "v1"), vec!["B", "C", "A"]);
        assert_eq!(ref_ids(&conn, "v1")[2], outcome.inserted[0].reference_id);
        assert_eq!(outcome.removed[0].reference_id, src[0].reference_id);
    }

    #[test]
    fn move_source_validation_survives_unrelated_reorder() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B", "C", "D"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        // Unrelated pages are reordered after the cut; the source is
        // addressed by reference ID, so the move still lands (spec §6.2).
        let current = ref_ids(&conn, "v1");
        reorder_refs(
            &mut conn,
            &src[0].group_id,
            &[current[3].clone(), current[2].clone(), current[0].clone(), current[1].clone()],
        )
        .unwrap();
        move_refs(
            &mut conn,
            &[src[1].reference_id.clone()],
            &anchor(&dst[0].group_id, Some(&dst[0].reference_id), None),
        )
        .unwrap();
        assert_eq!(titles(&conn, "v1"), vec!["D", "C", "A"]);
        assert_eq!(titles(&conn, "v2"), vec!["X", "B"]);
    }

    #[test]
    fn move_with_a_deleted_source_fails_and_rolls_back() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B", "C"]);
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        delete_refs(&mut conn, &[src[1].reference_id.clone()]).unwrap();
        assert!(move_refs(
            &mut conn,
            &[src[0].reference_id.clone(), src[1].reference_id.clone()],
            &anchor(&dst[0].group_id, Some(&dst[0].reference_id), None),
        )
        .is_err());
        assert_eq!(titles(&conn, "v1"), vec!["A", "C"], "surviving sources stay put");
        assert_eq!(titles(&conn, "v2"), vec!["X"], "target unchanged");
    }

    #[test]
    fn move_anchor_is_strict_and_never_degrades() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dst = seed_pages(&mut conn, "v2", &["X", "Y", "Z"]);
        // Non-adjacent anchor pages: a move must refuse, not adjust.
        assert!(move_refs(
            &mut conn,
            &[src[0].reference_id.clone()],
            &anchor(
                &dst[0].group_id,
                Some(&dst[0].reference_id),
                Some(&dst[2].reference_id),
            ),
        )
        .is_err());
        // A vanished anchor page: also a hard failure, source intact.
        let seam = anchor(
            &dst[0].group_id,
            Some(&dst[0].reference_id),
            Some(&dst[1].reference_id),
        );
        delete_refs(&mut conn, &[dst[1].reference_id.clone()]).unwrap();
        assert!(move_refs(&mut conn, &[src[0].reference_id.clone()], &seam).is_err());
        assert_eq!(titles(&conn, "v1"), vec!["A"], "source is never touched on failure");
        assert_eq!(titles(&conn, "v2"), vec!["X", "Z"]);
    }

    #[test]
    fn delete_refs_never_deletes_the_page_entity() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        // A second reference to the same entity in the same group.
        let dup = reference_page(&mut conn, "v1", "en", &src[0].id).unwrap();
        let entities_before = entity_count(&conn);
        let outcome = delete_refs(&mut conn, &[src[0].reference_id.clone()]).unwrap();
        assert_eq!(ref_ids(&conn, "v1"), vec![dup.reference_id.clone()]);
        assert_eq!(outcome.removed[0].reference_id, src[0].reference_id);
        // Deleting the very last reference still leaves the entity:
        // it is orphaned data whose lifecycle is the storage layer's
        // decision, not this service's (spec §2.6).
        delete_refs(&mut conn, &[dup.reference_id.clone()]).unwrap();
        assert!(titles(&conn, "v1").is_empty());
        assert_eq!(entity_count(&conn), entities_before, "entity survives its last reference");
    }

    #[test]
    fn delete_refs_with_a_missing_id_is_atomic() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B"]);
        assert!(delete_refs(
            &mut conn,
            &[src[0].reference_id.clone(), "pref-missing".to_string()],
        )
        .is_err());
        assert_eq!(titles(&conn, "v1"), vec!["A", "B"], "nothing was deleted");
    }

    #[test]
    fn reorder_refs_returns_previous_order_and_scopes_to_one_group() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A", "B", "C"]);
        // The same entities referenced from v2 in the same order.
        for page in &src {
            reference_page(&mut conn, "v2", "en", &page.id).unwrap();
        }
        let v2_before = ref_ids(&conn, "v2");
        let current = ref_ids(&conn, "v1");
        let outcome = reorder_refs(
            &mut conn,
            &src[0].group_id,
            &[current[2].clone(), current[0].clone(), current[1].clone()],
        )
        .unwrap();
        assert_eq!(outcome.previous_order, current);
        assert_eq!(titles(&conn, "v1"), vec!["C", "A", "B"]);
        assert_eq!(
            ref_ids(&conn, "v2"),
            v2_before,
            "order belongs to references: the other group's order is independent"
        );
        // A partial sequence is not a permutation and is refused.
        assert!(reorder_refs(&mut conn, &src[0].group_id, &[current[0].clone()]).is_err());
        assert_eq!(titles(&conn, "v1"), vec!["C", "A", "B"]);
    }

    #[test]
    fn duplicate_references_in_one_group_operate_independently() {
        let mut conn = fixture();
        let src = seed_pages(&mut conn, "v1", &["A"]);
        let dup = reference_page(&mut conn, "v1", "en", &src[0].id).unwrap();
        assert_ne!(src[0].reference_id, dup.reference_id);
        assert_eq!(titles(&conn, "v1"), vec!["A", "A"], "duplicate references coexist");
        // Copying one of them copies the entity reference, not the pair.
        let dst = seed_pages(&mut conn, "v2", &["X"]);
        copy_refs(
            &mut conn,
            &[dup.reference_id.clone()],
            &anchor(&dst[0].group_id, Some(&dst[0].reference_id), None),
        )
        .unwrap();
        assert_eq!(titles(&conn, "v2"), vec!["X", "A"]);
        assert_eq!(reference_count(&conn, &src[0].id), 3);
    }
}
