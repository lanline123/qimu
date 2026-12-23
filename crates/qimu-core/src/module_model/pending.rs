//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Whether an index currently sits in the recycle bin
/// (user ruling 2026-12-21). A binned index keeps its row
/// and everything hanging off it, but it is not active
/// stock: it leaves `get_index` / `list_indexes` / search,
/// and every write door refuses it until it is restored.
pub fn is_index_trashed(conn: &Connection, index_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_index_trash WHERE index_id=?1)",
        params![index_id],
        |r| r.get(0),
    )
}

/// The active-stock gate every index write door runs
/// first: a binned index refuses the write whole, naming
/// the bin, so no caller quietly edits, commits to, pins
/// or re-seats an index the user deleted. (Reads by id —
/// branch heads, commits, pin board — deliberately stay
/// open, mirroring `get_module` on a binned module: the
/// history remains inspectable, only activity stops.)
pub(crate) fn ensure_index_active(conn: &Connection, index_id: &str) -> rusqlite::Result<()> {
    if is_index_trashed(conn, index_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "索引已在回收站，请先恢复后再操作".into(),
        ));
    }
    Ok(())
}

/// Remove an index and everything that hangs off it, in
/// cascade order: the entries (they hang off commits), the
/// pin board, the commits themselves, the branches, and
/// finally the index row (the bin row, export ledger,
/// frozen manifest and publish policy cascade off it).
/// This is the PHYSICAL cascade, shared by `purge_index`
/// below and the shell cleanups whose index was created
/// moments earlier by the same build and never carried
/// user content (the auto-index failure cleanup and the
/// presentation-copy failure cleanup) — those shells must
/// leave nothing behind, never a bin entry. The public
/// delete door is `delete_index`, which only bins.
pub(crate) fn delete_index_rows(conn: &mut Connection, index_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    delete_index_rows_in_tx(&tx, index_id)?;
    tx.commit()
}

/// The reference guard, inside the caller's transaction,
/// shared by the bin move (`delete_index`) and the
/// physical cascade (`delete_index_rows_in_tx`, so a purge
/// re-checks references that appeared while the index sat
/// in the bin). Folder Trash bins subtree indexes through
/// the same `bin_index` door (65ee4981).
fn ensure_index_unreferenced(tx: &Connection, index_id: &str) -> rusqlite::Result<()> {
    // Legacy direct anchors still depend on their original
    // workspace: a showroom item anchored straight on this
    // index refuses deletion whole. Every other reference
    // recycles independently (65ee4981): product materials
    // and share rows stand while the index is binned (purge
    // clears its share rows), and a folder main-index seat
    // is vacated into index_folder_links for restore.
    // Tables (and the folders column) are probed first: a
    // module-model-only database may not carry them.
    let has_table = |table: &str| -> rusqlite::Result<bool> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table],
            |r| r.get::<_, bool>(0),
        )
    };
    if has_table("showroom")? {
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM showroom WHERE canon_index_id=?1",
            [index_id],
            |r| r.get(0),
        )?;
        if count > 0 {
            // A showroom row sitting in the recycle bin
            // still anchors the index; name that plainly
            // so the user knows the bin must be cleared
            // (or the item restored and re-pointed) first.
            let trashed: i64 = if has_table("trash_items")? {
                tx.query_row(
                    "SELECT count(*) FROM showroom s JOIN trash_items t \
                     ON t.kind='showroom' AND t.object_id=s.id \
                     WHERE s.canon_index_id=?1",
                    [index_id],
                    |r| r.get(0),
                )?
            } else {
                0
            };
            let hint = if trashed > 0 {
                format!("，其中 {trashed} 个在回收站，请先在回收站彻底删除或恢复后替换引用")
            } else {
                "，请先替换引用".to_string()
            };
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "仍有 {count} 个演示引用本索引{hint}"
            )));
        }
    }
    if has_table("folders")? && tx.prepare("SELECT 1 FROM pragma_table_info('folders') WHERE name='main_index_id'")?.exists([])? {
        tx.execute("INSERT OR IGNORE INTO index_folder_links SELECT ?1,id FROM folders WHERE main_index_id=?1",[index_id])?;
        tx.execute("UPDATE folders SET main_index_id=NULL WHERE main_index_id=?1",[index_id])?;
    }
    Ok(())
}

/// The physical cascade itself, inside the caller's
/// transaction: the reference guard first (whole, exactly
/// as the bin move runs it), then the rows in cascade
/// order.
pub(crate) fn delete_index_rows_in_tx(
    tx: &Connection,
    index_id: &str,
) -> rusqlite::Result<()> {
    ensure_index_unreferenced(tx, index_id)?;
    for (table,kind,id) in [("shares","item_kind","item_id"),("link_shares","source_kind","source_id")] {
        if tx.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")?.exists([table])? {
            tx.execute(&format!("DELETE FROM {table} WHERE {kind}='module_index' AND {id}=?1"),[index_id])?;
        }
    }
    // The main-index seat memory dies with the index: the
    // guard above just folded any live seat into
    // index_folder_links, and a purge must not leave that
    // row pointing at a vanished index (FK cascade is not
    // guaranteed on every connection).
    if tx.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='index_folder_links'")?.exists([])? {
        tx.execute("DELETE FROM index_folder_links WHERE index_id=?1", [index_id])?;
    }
    // A purged workspace relinquishes its tags. A live or binned
    // presentation still owns the exact same tag and commit.
    tx.execute(
        "DELETE FROM module_index_release_tags WHERE index_id=?1 AND NOT EXISTS
         (SELECT 1 FROM showroom_releases r WHERE r.release_id=module_index_release_tags.id)",
        [index_id],
    )?;
    tx.execute("UPDATE module_index_release_tags SET index_id=NULL WHERE index_id=?1", [index_id])?;
    tx.execute("DELETE FROM module_index_pins WHERE index_id=?1", [index_id])?;
    tx.execute(
        "DELETE FROM module_index_commits WHERE index_id=?1 AND NOT EXISTS
         (SELECT 1 FROM module_index_release_tags t WHERE t.commit_id=module_index_commits.id)",
        [index_id],
    )?;
    tx.execute(
        "DELETE FROM module_index_branches WHERE index_id=?1",
        params![index_id],
    )?;
    tx.execute("DELETE FROM module_indexes WHERE id=?1", params![index_id])?;
    Ok(())
}

/// Delete an index (line DF4, gap G4; bin semantics user
/// ruling 2026-12-21, superseding the old physical
/// delete): the public delete door moves the index into
/// the recycle bin (`module_index_trash`) and nothing
/// else — the index row, its branches, its whole commit
/// history, its pin board and its export ledger all stay,
/// so `restore_index` returns it exactly as it left, and
/// only `purge_index` destroys it. The reference guard
/// runs first and whole, exactly as it guarded the old
/// hard delete: an index still referenced by a showroom
/// item, a product material, a share / link-share record
/// or a folder's main-index seat refuses the bin move, so
/// no live record is left pointing at a vanished index.
/// What is NOT touched: the modules and versions the
/// entries referenced (an index is a referencing view,
/// never an owner of content), and
/// `module_pending_imports.index_id` — that loose column
/// is written only by an import's completion step
/// immediately before the pending row itself is deleted,
/// so no live record resolves through it. Deleting a
/// missing index is an error, and deleting one already
/// in the bin is an error naming the bin (never a silent
/// re-stamp of its trashed time), so a caller never
/// mistakes a no-op for a delete.
pub fn delete_index(conn: &mut Connection, index_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    bin_index(&tx,index_id)?;
    tx.commit()
}

pub(crate) fn bin_index(tx:&Connection,index_id:&str)->rusqlite::Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_indexes WHERE id=?1)",
        params![index_id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    if is_index_trashed(&tx, index_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "索引已在回收站".into(),
        ));
    }
    ensure_index_unreferenced(tx, index_id)?;
    tx.execute(
        "INSERT INTO module_index_trash(index_id,trashed_ms) VALUES(?1,?2)",
        params![index_id, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Restore a binned index: drop its bin row and it
/// reappears in every active listing with branches,
/// history, pin board and export ledger exactly as they
/// left. Restoring an index that is not in the bin
/// (never deleted, already restored, or already purged)
/// is an error naming the bin, never a silent no-op.
pub fn restore_index(conn: &Connection, index_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_index_trash WHERE index_id=?1",
        params![index_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(
            "索引不在回收站，无法恢复".into(),
        ));
    }
    if conn.prepare("SELECT 1 FROM pragma_table_info('folders') WHERE name='main_index_id'")?.exists([])? {
        conn.execute("UPDATE folders SET main_index_id=?1 WHERE coalesce(main_index_id,'')='' AND id IN
            (SELECT folder_id FROM index_folder_links WHERE index_id=?1)",[index_id])?;
    }
    conn.execute("DELETE FROM index_folder_links WHERE index_id=?1",[index_id])?;
    Ok(())
}

/// Purge a binned index for good: the physical cascade
/// (`delete_index_rows_in_tx`) behind the bin gate. Only
/// an index sitting in the bin may be purged — purging
/// an active (or missing) index is an error, so the
/// destructive door can never be reached without the
/// delete door first. The reference guard re-runs inside
/// the cascade: a reference that appeared while the
/// index sat in the bin still refuses the purge whole,
/// leaving the index binned.
pub fn purge_index(conn: &mut Connection, index_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    if !is_index_trashed(&tx, index_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "索引不在回收站，无法彻底删除".into(),
        ));
    }
    delete_index_rows_in_tx(&tx, index_id)?;
    tx.commit()
}

/// List the indexes currently in the recycle bin, most
/// recently binned first. The bin is a separate listing
/// from `list_indexes`, exactly as the module bin is
/// from `list_modules`.
pub fn list_trashed_indexes(
    conn: &Connection,
) -> rusqlite::Result<Vec<TrashedModuleIndex>> {
    let mut stmt = conn.prepare(
        "SELECT i.id,i.name,i.group_id,i.folder_id,i.note,i.created_ms,i.seat,t.trashed_ms
         FROM module_indexes i
         JOIN module_index_trash t ON t.index_id=i.id
         ORDER BY t.trashed_ms DESC,i.created_ms,i.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TrashedModuleIndex {
            id: r.get(0)?,
            name: r.get(1)?,
            group_id: r.get(2)?,
            folder_id: r.get(3)?,
            note: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
            trashed_ms: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// A durable record of an import whose content landed but
/// whose auto-index build failed (design V2 §4.3, main-chat
/// amendment note 5): the one-shot path's index_failed state.
/// The record survives until a retry builds the index or the
/// user dismisses it, so a failed build is never silently lost
/// with the import that produced it. `blocks` is everything a
/// retry needs — the same anchors the original build would
/// have committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleImportIndexFailure {
    pub id: String,
    pub filename: String,
    pub stem: String,
    pub group_id: String,
    pub index_folder_id: String,
    pub blocks: Vec<ImportAutoIndexBlock>,
    pub error: String,
    pub created_ms: i64,
    pub updated_ms: i64,
}

fn import_index_failure_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<ModuleImportIndexFailure> {
    let blocks_json: String = row.get(5)?;
    let blocks: Vec<ImportAutoIndexBlock> = serde_json::from_str(&blocks_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ModuleImportIndexFailure {
        id: row.get(0)?,
        filename: row.get(1)?,
        stem: row.get(2)?,
        group_id: row.get(3)?,
        index_folder_id: row.get(4)?,
        blocks,
        error: row.get(6)?,
        created_ms: row.get(7)?,
        updated_ms: row.get(8)?,
    })
}

pub fn record_import_index_failure(
    conn: &Connection,
    failure: &ModuleImportIndexFailure,
) -> rusqlite::Result<()> {
    let blocks_json = serde_json::to_string(&failure.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("index failure blocks: {e}"))
    })?;
    conn.execute(
        "INSERT INTO module_import_index_failures
         (id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            failure.id,
            failure.filename,
            failure.stem,
            failure.group_id,
            failure.index_folder_id,
            blocks_json,
            failure.error,
            failure.created_ms,
            failure.updated_ms
        ],
    )?;
    Ok(())
}

pub fn list_import_index_failures(
    conn: &Connection,
) -> rusqlite::Result<Vec<ModuleImportIndexFailure>> {
    let mut stmt = conn.prepare(
        "SELECT id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms
         FROM module_import_index_failures ORDER BY created_ms,id",
    )?;
    let rows = stmt.query_map([], import_index_failure_from_row)?;
    rows.collect()
}

pub fn get_import_index_failure(
    conn: &Connection,
    failure_id: &str,
) -> rusqlite::Result<Option<ModuleImportIndexFailure>> {
    conn.query_row(
        "SELECT id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms
         FROM module_import_index_failures WHERE id=?1",
        params![failure_id],
        import_index_failure_from_row,
    )
    .optional()
}

pub fn update_import_index_failure_error(
    conn: &Connection,
    failure_id: &str,
    error: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_import_index_failures SET error=?2,updated_ms=?3 WHERE id=?1",
        params![failure_id, error, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

pub fn delete_import_index_failure(conn: &Connection, failure_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_import_index_failures WHERE id=?1",
        params![failure_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Insert one reference row into a group at its RANK among
/// the group's references (the lazy import's landing, design
/// §4.2): pages land out of deck order, so an absolute splice
/// index is meaningless mid-flight — what orders the group is
/// each page's deck rank (its slide index). `rank_peers` maps
/// the references already in the group to their ranks (the
/// caller reads them off the pending record's landed marks,
/// keyed by the exact reference ids the landings created);
/// references without a known rank keep their current relative
/// order after the ranked ones. The row is born above the
/// current maximum and the group's positions are then
/// rewritten to the merged rank order, using the same
/// shift-above-then-rewrite trick as the page reference
/// operation service, so the UNIQUE(group_id, position)
/// constraint is never violated mid-rewrite. Runs on the
/// caller's transaction: the reference and the position
/// rewrite commit or roll back with everything else in it.
fn insert_reference_row_at(
    conn: &Connection,
    group_id: &str,
    reference_id: &str,
    page_id: &str,
    new_rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT id FROM module_page_references WHERE group_id=?1 ORDER BY position,id",
    )?;
    let order: Vec<String> = stmt
        .query_map(params![group_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    drop(stmt);
    let above: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group_id],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            reference_id,
            group_id,
            page_id,
            above,
            crate::auth::now_ms(),
            provenance
        ],
    )?;
    let rank_of = |id: &str| -> i64 {
        rank_peers
            .iter()
            .find(|(peer, _)| peer == id)
            .map(|(_, rank)| *rank)
            .unwrap_or(i64::MAX)
    };
    let mut ranked: Vec<(i64, usize, &str)> = order
        .iter()
        .enumerate()
        .map(|(index, id)| (rank_of(id), index, id.as_str()))
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut merged: Vec<&str> = Vec::with_capacity(ranked.len() + 1);
    let mut inserted = false;
    for (rank, _, id) in &ranked {
        if !inserted && *rank > new_rank {
            merged.push(reference_id);
            inserted = true;
        }
        merged.push(id);
    }
    if !inserted {
        merged.push(reference_id);
    }
    let offset = merged.len() as i64 + 1;
    conn.execute(
        "UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",
        params![group_id, offset],
    )?;
    for (position, id) in merged.iter().enumerate() {
        conn.execute(
            "UPDATE module_page_references SET position=?2 WHERE id=?1 AND group_id=?3",
            params![id, position as i64, group_id],
        )?;
    }
    Ok(())
}

/// [`append_reference_prov_tx`] at a planned group position:
/// the lazy import lands a page where the open phase planned
/// it (design §4.2's target_position), not wherever the group
/// happens to end — pages may land out of deck order (a resume
/// picking up mid-deck, a caller choosing its own order) and
/// the group's final order must still be the deck's.
pub fn insert_reference_at_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
    rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<Page> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let reference_id = crate::auth::new_id("pref");
    insert_reference_row_at(
        conn,
        &group.id,
        &reference_id,
        page_id,
        rank,
        rank_peers,
        provenance,
    )?;
    page_by_reference(conn, &reference_id)
}

/// [`append_page_with_content_prov_tx`] at a planned group
/// position (the lazy import's new-entity landing): the entity,
/// its content record and its reference are created on the
/// caller's transaction, the reference spliced into the group
/// at `position`.
pub fn insert_page_with_content_at_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
    rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<Page> {
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let page_id = crate::auth::new_id("page");
    let reference_id = crate::auth::new_id("pref");
    let now = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![page_id, content_hash, title, description, now],
    )?;
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![page_id, content_hash, fingerprint, text_fp, loose_fp, notes_text, now],
    )?;
    insert_reference_row_at(
        conn,
        &group.id,
        &reference_id,
        &page_id,
        rank,
        rank_peers,
        provenance,
    )?;
    page_by_reference(conn, &reference_id)
}

/// One plan block of a lazy pending import: the module and the
/// placeholder draft the open created for it, whether the
/// module itself is the import's own creation (a duplicate
/// abandon deletes only what the import created), and the
/// language the block's first page actually landed in — None
/// until a page lands; the completion step's auto-index entry
/// language (design §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImportBlock {
    pub module_id: String,
    pub version_id: String,
    #[serde(default)]
    pub created_module: bool,
    /// The pending import owns neither the carrier nor its references.
    #[serde(default)]
    pub reused_version: bool,
    #[serde(default)]
    pub page_order: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_page: Option<SinglePageRef>,
    #[serde(default)]
    pub first_language: Option<String>,
}

/// One page of a lazy pending import (design §4.2): what the
/// open phase planned for the slide — its fingerprint, its
/// planned landing (block, group position, placeholder draft)
/// — and where the split pipeline stands with it. `page_id` is
/// filled when the page lands: the entity the landing created
/// or reused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImportPage {
    pub slide_index: i64,
    pub fingerprint: String,
    pub title: String,
    pub description: String,
    /// The language the open phase planned this page to land
    /// in. The split re-decides the actual landing through the
    /// standing landing logic (recheck included); this is the
    /// plan the target position was computed from.
    pub language: String,
    pub block_ordinal: i64,
    /// The position this page's reference takes in its
    /// (block, planned language) group, counted in plan order
    /// at open: out-of-order landings splice in here so the
    /// group's final order is the deck's.
    pub target_position: i64,
    /// The placeholder draft this page lands into.
    pub version_id: String,
    /// pending / landed / failed / gone.
    pub state: String,
    pub page_id: String,
    /// The reference the landing created (landed pages only):
    /// the exact handle the group-order repair reads back, so
    /// ranking stays unambiguous even when one deck repeats a
    /// page.
    #[serde(default)]
    pub reference_id: String,
}

/// A lazy import's durable record (design §4.2): the deck in
/// the file store (deck_hash), the plan it executes, the
/// placeholder blocks it created, and its state machine —
/// splitting (pages landing), dup_hold (the whole-deck
/// duplicate gate holds it before any page lands), failed
/// (terminal; the record and everything landed stay until the
/// user dismisses it). Completion deletes the row; see the
/// table's comment for how the index outcome survives that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImport {
    pub id: String,
    pub filename: String,
    pub stem: String,
    pub deck_hash: String,
    /// The module the import lands into, for the
    /// into-existing-module carrier; empty when the import
    /// creates one module per block.
    pub target_module_id: String,
    pub group_id: String,
    pub folder_id: String,
    pub index_folder_id: String,
    /// The confirmed plan, serialized (the record must be able
    /// to re-derive everything a resume needs after the
    /// process that opened it is gone).
    pub plan_json: String,
    /// The opened state, serialized: a resume re-derives each
    /// page's landing (title, notes, language standing) from
    /// it, exactly as the process that opened the deck saw it.
    pub opened_json: String,
    pub blocks: Vec<ModulePendingImportBlock>,
    /// The whole-deck duplicate match (serialized
    /// ModuleIndexSeqMatch), when the open hit one.
    pub duplicate_json: String,
    pub state: String,
    pub error: String,
    pub index_id: String,
    pub index_failure_id: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub pages: Vec<ModulePendingImportPage>,
}

fn pending_import_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModulePendingImport> {
    let blocks_json: String = row.get(11)?;
    let blocks: Vec<ModulePendingImportBlock> = serde_json::from_str(&blocks_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(11, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ModulePendingImport {
        id: row.get(0)?,
        filename: row.get(1)?,
        stem: row.get(2)?,
        deck_hash: row.get(3)?,
        target_module_id: row.get(4)?,
        group_id: row.get(5)?,
        folder_id: row.get(6)?,
        index_folder_id: row.get(7)?,
        plan_json: row.get(8)?,
        opened_json: row.get(9)?,
        blocks,
        duplicate_json: row.get(12)?,
        state: row.get(10)?,
        error: row.get(13)?,
        index_id: row.get(14)?,
        index_failure_id: row.get(15)?,
        created_ms: row.get(16)?,
        updated_ms: row.get(17)?,
        pages: Vec::new(),
    })
}

const PENDING_IMPORT_COLUMNS: &str = "id,filename,stem,deck_hash,target_module_id,group_id,\
    folder_id,index_folder_id,plan_json,opened_json,state,blocks_json,duplicate_json,error,\
    index_id,index_failure_id,created_ms,updated_ms";

fn load_pending_import_pages(
    conn: &Connection,
    pending_id: &str,
) -> rusqlite::Result<Vec<ModulePendingImportPage>> {
    let mut stmt = conn.prepare(
        "SELECT slide_index,fingerprint,title,description,language,block_ordinal,\
         target_position,version_id,state,page_id,reference_id FROM module_pending_import_pages \
         WHERE pending_id=?1 ORDER BY slide_index",
    )?;
    let rows = stmt.query_map(params![pending_id], |r| {
        Ok(ModulePendingImportPage {
            slide_index: r.get(0)?,
            fingerprint: r.get(1)?,
            title: r.get(2)?,
            description: r.get(3)?,
            language: r.get(4)?,
            block_ordinal: r.get(5)?,
            target_position: r.get(6)?,
            version_id: r.get(7)?,
            state: r.get(8)?,
            page_id: r.get(9)?,
            reference_id: r.get(10)?,
        })
    })?;
    rows.collect()
}

pub fn get_pending_import(
    conn: &Connection,
    pending_id: &str,
) -> rusqlite::Result<Option<ModulePendingImport>> {
    let found = conn
        .query_row(
            &format!("SELECT {PENDING_IMPORT_COLUMNS} FROM module_pending_imports WHERE id=?1"),
            params![pending_id],
            pending_import_from_row,
        )
        .optional()?;
    match found {
        None => Ok(None),
        Some(mut rec) => {
            rec.pages = load_pending_import_pages(conn, pending_id)?;
            Ok(Some(rec))
        }
    }
}

pub fn list_pending_imports(conn: &Connection) -> rusqlite::Result<Vec<ModulePendingImport>> {
    let mut stmt =
        conn.prepare(&format!("SELECT {PENDING_IMPORT_COLUMNS} FROM module_pending_imports ORDER BY created_ms,id"))?;
    let rows = stmt.query_map([], pending_import_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut rec = row?;
        rec.pages = load_pending_import_pages(conn, &rec.id)?;
        out.push(rec);
    }
    Ok(out)
}

/// Insert a pending import record with its page rows, on the
/// caller's transaction (the lazy open creates the placeholder
/// modules/drafts and this record atomically — design V2
/// §4.2: no placeholder without a record, no record without
/// its placeholders).
pub fn insert_pending_import(
    conn: &Connection,
    rec: &ModulePendingImport,
) -> rusqlite::Result<()> {
    let blocks_json = serde_json::to_string(&rec.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("pending import blocks: {e}"))
    })?;
    conn.execute(
        "INSERT INTO module_pending_imports
         (id,filename,stem,deck_hash,target_module_id,group_id,folder_id,index_folder_id,\
          plan_json,opened_json,blocks_json,duplicate_json,state,error,index_id,\
          index_failure_id,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
        params![
            rec.id,
            rec.filename,
            rec.stem,
            rec.deck_hash,
            rec.target_module_id,
            rec.group_id,
            rec.folder_id,
            rec.index_folder_id,
            rec.plan_json,
            rec.opened_json,
            blocks_json,
            rec.duplicate_json,
            rec.state,
            rec.error,
            rec.index_id,
            rec.index_failure_id,
            rec.created_ms,
            rec.updated_ms
        ],
    )?;
    for page in &rec.pages {
        conn.execute(
            "INSERT INTO module_pending_import_pages
             (pending_id,slide_index,fingerprint,title,description,language,block_ordinal,\
              target_position,version_id,state,page_id,reference_id)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                rec.id,
                page.slide_index,
                page.fingerprint,
                page.title,
                page.description,
                page.language,
                page.block_ordinal,
                page.target_position,
                page.version_id,
                page.state,
                page.page_id,
                page.reference_id
            ],
        )?;
    }
    Ok(())
}

/// Mark one pending page landed, with the entity it landed as
/// — called INSIDE the landing transaction (design V2 §4.1:
/// the entity, the reference and this mark commit or roll back
/// together, so a landed mark never exists without the landing
/// and a landing never exists without its mark).
pub fn mark_pending_page_landed(
    conn: &Connection,
    pending_id: &str,
    slide_index: i64,
    page_id: &str,
    reference_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_import_pages SET state='landed',page_id=?3,reference_id=?4 \
         WHERE pending_id=?1 AND slide_index=?2",
        params![pending_id, slide_index, page_id, reference_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Set one pending page's state (failed / gone), outside any
/// landing: these marks record that a landing will NOT happen
/// for the page, so they carry no atomicity duty toward one.
pub fn set_pending_page_state(
    conn: &Connection,
    pending_id: &str,
    slide_index: i64,
    state: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_import_pages SET state=?3 \
         WHERE pending_id=?1 AND slide_index=?2",
        params![pending_id, slide_index, state],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Move the main record's state machine (splitting / dup_hold
/// / failed) and its error text.
pub fn set_pending_import_state(
    conn: &Connection,
    pending_id: &str,
    state: &str,
    error: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_imports SET state=?2,error=?3,updated_ms=?4 WHERE id=?1",
        params![pending_id, state, error, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Record the language a block's first page actually landed
/// in (the completion step's auto-index entry language).
pub fn set_pending_import_block_language(
    conn: &Connection,
    pending_id: &str,
    block_ordinal: usize,
    language: &str,
) -> rusqlite::Result<()> {
    let mut rec = get_pending_import(conn, pending_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let block = rec
        .blocks
        .get_mut(block_ordinal)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if block.first_language.is_some() {
        return Ok(());
    }
    block.first_language = Some(language.to_string());
    let blocks_json = serde_json::to_string(&rec.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("pending import blocks: {e}"))
    })?;
    conn.execute(
        "UPDATE module_pending_imports SET blocks_json=?2,updated_ms=?3 WHERE id=?1",
        params![pending_id, blocks_json, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Replace one pending block's carrier (and its page row's
/// landing) inside the caller's transaction: the completion
/// step's fallback for a reused single-page block whose
/// source changed mid-import lands a fresh one-page module
/// from the pending deck and rewrites the block to name it,
/// in the same transaction as the landing itself. A crash
/// after that commit re-drives completion against the new
/// carrier -- an ordinary freshly landed block -- instead
/// of landing a second fallback module.
pub fn replace_pending_import_block(
    conn: &Connection,
    pending_id: &str,
    block_ordinal: usize,
    block: ModulePendingImportBlock,
    slide_index: i64,
    page_id: &str,
    reference_id: &str,
) -> rusqlite::Result<()> {
    let mut rec = get_pending_import(conn, pending_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let slot = rec
        .blocks
        .get_mut(block_ordinal)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    *slot = block;
    let blocks_json = serde_json::to_string(&rec.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("pending import blocks: {e}"))
    })?;
    conn.execute(
        "UPDATE module_pending_imports SET blocks_json=?2,updated_ms=?3 WHERE id=?1",
        params![pending_id, blocks_json, crate::auth::now_ms()],
    )?;
    let version_id = rec.blocks[block_ordinal].version_id.clone();
    let changed = conn.execute(
        "UPDATE module_pending_import_pages \
         SET state='landed',version_id=?3,page_id=?4,reference_id=?5 \
         WHERE pending_id=?1 AND slide_index=?2",
        params![pending_id, slide_index, version_id, page_id, reference_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Record the completion step's index outcome on the pending
/// record BEFORE the record is deleted (legacy discipline:
/// the id is durable the moment the index exists, so a crash
/// between the build and the deletion cannot build twice).
pub fn set_pending_import_index_outcome(
    conn: &Connection,
    pending_id: &str,
    index_id: &str,
    index_failure_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_imports SET index_id=?2,index_failure_id=?3,updated_ms=?4 \
         WHERE id=?1",
        params![pending_id, index_id, index_failure_id, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Delete a pending import record and its page rows (the
/// import completed, or the user dismissed it — dismissal
/// touches nothing else: placeholders and landed pages are the
/// user's content by then).
pub fn delete_pending_import(conn: &mut Connection, pending_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM module_pending_import_pages WHERE pending_id=?1",
        params![pending_id],
    )?;
    let changed = tx.execute(
        "DELETE FROM module_pending_imports WHERE id=?1",
        params![pending_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.commit()
}

/// Delete a pending import's PLACEHOLDER drafts (and the
/// modules the import itself created, once their only version
/// is gone): the duplicate-abandon path of design §4.4. The
/// placeholders are guaranteed empty — the dup_hold gate holds
/// the import before any page lands, so no reference can exist
/// in them yet. A module the import did not create (the
/// into-existing-module carrier's target) is never deleted;
/// only its placeholder draft is.
pub fn delete_pending_import_placeholders(
    conn: &mut Connection,
    rec: &ModulePendingImport,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for block in &rec.blocks {
        if block.reused_version { continue; }
        tx.execute(
            "DELETE FROM module_page_references WHERE group_id IN \
             (SELECT g.id FROM module_page_groups g \
              JOIN module_language_contents l ON l.id=g.language_content_id \
              WHERE l.version_id=?1)",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_page_groups WHERE language_content_id IN \
             (SELECT id FROM module_language_contents WHERE version_id=?1)",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_language_contents WHERE version_id=?1",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_versions WHERE id=?1",
            params![block.version_id],
        )?;
        if block.created_module {
            tx.execute(
                "DELETE FROM modules WHERE id=?1 AND NOT EXISTS \
                 (SELECT 1 FROM module_versions WHERE module_id=?1)",
                params![block.module_id],
            )?;
        }
    }
    tx.commit()
}
