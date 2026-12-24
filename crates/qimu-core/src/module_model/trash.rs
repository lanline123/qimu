//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// When versions move into the recycle bin, every fixed (non-latest)
/// entry in an active branch head that points at one of them converts
/// to the follow-latest policy inside the same transaction (ruling
/// 2026-12-06 00:11, replacing the 2026-12-05 23:38 repoint rule): a
/// fixed entry may only point at a live formal version, so the entry
/// keeps its payload (and with it its entry ID), its module and its
/// stored version ID - only the policy changes, and the stored version
/// ID stops being the resolution basis. Follow-latest entries and
/// entries pointing at other versions are copied unchanged, and a
/// branch head only advances when at least one entry converts. The
/// new head is a system commit whose message records the conversion
/// (trigger=version_trashed); stored history commits are never
/// rewritten.
pub(crate) fn convert_fixed_head_entries_to_latest_on_trash(
    tx: &Connection,
    trashed_version_ids: &[String],
) -> rusqlite::Result<usize> {
    convert_fixed_head_entries_to_latest(
        tx,
        trashed_version_ids,
        "版本移入回收站：固定条目转为保持最新（trigger=version_trashed）",
    )
}

/// The conversion itself, shared by every path where a fixed
/// entry's target stops being a live formal version of its
/// module (trash above; a cross-module transfer demoting the
/// version to a draft in `transfer_version`): fixed head
/// entries naming one of `version_ids` convert to
/// follow-latest in place, entry identity kept, one system
/// commit per changed branch carrying `message` as the trace.
pub(crate) fn convert_fixed_head_entries_to_latest(
    tx: &Connection,
    trashed_version_ids: &[String],
    message: &str,
) -> rusqlite::Result<usize> {
    // Binned indexes are skipped whole (user ruling
    // 2026-12-21): a deleted index takes no system
    // commits, so a restore returns its head exactly as
    // it left; resolution of a since-trashed fixed
    // target falls back through the standing chain.
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM module_index_trash t
                           WHERE t.index_id=module_index_branches.index_id)
         ORDER BY index_id,name"
    )?;
    let branches = stmt.query_map([], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut changed_branches = 0usize;
    for (index_id, branch, head_id) in branches {
        let mut entry_stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position"
        )?;
        let rows = entry_stmt.query_map(params![head_id], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(entry_stmt);

        // Line B2c: a frozen index's fixed entries never
        // convert to follow-latest on deletion — conversion
        // is a non-frozen rule only.
        let conversion_allowed =
            fixed_conversion_allowed(index_publish_strategy_tier(tx, &index_id)?);
        let converts = |version_id: &str, policy_json: &str| {
            conversion_allowed
                && trashed_version_ids.iter().any(|id| id == version_id)
                && !entry_policy_is_latest(policy_json)
        };
        if !rows.iter().any(|row| converts(&row.2, &row.4)) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system',?5,?6)",
            params![commit_id, index_id, branch, head_id, message, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let new_policy = if converts(&version_id, &policy_json) {
                if message.contains("version_trashed") {
                    tx.execute("INSERT OR REPLACE INTO version_relock VALUES(?1,'branch',?2,?3,?4,?5,?6)",
                        params![version_id,index_id,branch,commit_id,position,policy_json])?;
                }
                "{\"mode\":\"latest\"}".to_string()
            } else { policy_json };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, module_id, version_id, language, new_policy, entry_json],
            )?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id, branch, commit_id],
        )?;
        changed_branches += 1;
    }
    Ok(changed_branches)
}

/// Move a set of active versions into the recycle bin as one atomic
/// operation (rulings 2026-12-05 23:37-23:48). Deletion is a state
/// change, not physical removal: the version rows, their language
/// groups and page references all stay intact so the versions can be
/// restored later. The request must belong to one module and contain
/// no duplicate IDs; removing the last active formal version is
/// allowed and leaves an empty module (65ee4981). Fixed
/// index entries in live branch heads that point at a trashed version
/// convert to the follow-latest policy in the same transaction, with
/// a system commit as the trace (ruling 2026-12-06 00:11); stored
/// history commits are never rewritten.
pub fn delete_versions(conn: &mut Connection, version_ids: &[String]) -> rusqlite::Result<()> {
    if version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("version deletion requires at least one version".into()));
    }
    let tx = conn.transaction()?;
    let mut unique = std::collections::HashSet::new();
    let mut versions = Vec::with_capacity(version_ids.len());
    let mut module_id: Option<String >= None;
    for id in version_ids {
        guard_single_page_sources(&tx, Some(id), None, &[])?;
        if !unique.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate version in deletion request".into()));
        }
        if resolve_version_id(&tx, id)? != id.as_str() {
            return Err(rusqlite::Error::InvalidParameterName("consumed versions cannot be deleted independently".into()));
        }
        let version = get_version(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if version.trashed_ms.is_some() {
            return Err(rusqlite::Error::InvalidParameterName("version is already in the recycle bin".into()));
        }
        if module_id.as_deref().is_some_and(|module| module != version.module_id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("versions from different modules cannot be deleted together".into()));
        }
        module_id=Some(version.module_id.clone());
        versions.push(version);
    }
    let module_id = module_id.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let trashed_ms = crate::auth::now_ms();
    for version in &versions {
        tx.execute(
            "INSERT INTO module_version_trash(version_id,trashed_ms) VALUES(?1,?2)",
            params![version.id, trashed_ms]
        )?;
    }
    let from = versions.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
    convert_fixed_head_entries_to_latest_on_trash(&tx, &from)?;
    convert_release_locks(&tx, &from)?;
    if tx.prepare("SELECT 1 FROM sqlite_master WHERE name='product_materials'")?.exists([])? {
        for id in &from {
            tx.execute("INSERT OR REPLACE INTO product_version_fallback(material_id,module_id,version_id)
                SELECT id,?1,?2 FROM product_materials WHERE ref_kind='module_version' AND ref_id=?2",
                params![module_id,id])?;
        }
    }
    // A trashed pinned version ends the pin in the same
    // transaction (line YC pin purity).
    refresh_in_use_pin_tx(&tx, &module_id)?;
    tx.commit()
}

/// Single-version deletion shares the exact same invariants and
/// transaction path as batch deletion.
pub fn delete_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<()> {
    delete_versions(conn, &[version_id.to_string()])
}

/// List a module's versions currently in the recycle bin, most recently
/// trashed first. The bin is a separate listing from `list_versions`
/// (ruling 2026-12-05 23:46).
pub fn list_trashed_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1
         ORDER BY t.trashed_ms DESC,v.created_ms,v.id"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
            position: r.get(5)?,
            trashed_ms: r.get(6)?,
            name: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// Restore a version from the recycle bin (rulings 2026-12-05
/// 23:46-23:48). Index entries converted to follow-latest when the
/// version was trashed regain their locked policy (65ee4981; the
/// client door can decline via `restore_with_locks`). A formal version keeps its
/// original number unless another active formal version took that
/// number while it was in the bin; then a fresh number is generated
/// from the module's current greatest active formal number with the
/// smallest (patch) increment, and the outcome reports the change.
pub fn restore_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<VersionRestoreOutcome> {
    let tx = conn.transaction()?;
    let outcome = restore_version_in_tx(&tx, version_id)?;
    restore_locks(&tx,version_id,true)?;
    tx.commit()?;
    Ok(outcome)
}

/// The restore of one binned version inside a transaction the
/// caller owns — the single road both `restore_version` and the
/// whole-module restore (`restore_module`) travel, so the
/// number-conflict rule can never drift between them.
fn restore_version_in_tx(conn: &Connection, version_id: &str) -> rusqlite::Result<VersionRestoreOutcome> {
    let version = get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.trashed_ms.is_none() {
        return Err(rusqlite::Error::InvalidParameterName("version is not in the recycle bin".into()));
    }
    let original_number = version.number.clone();
    let mut renumbered = false;
    if version.kind == VersionKind::Formal {
        // Occupancy is semantic (parse_lenient caliber): a
        // binned "1.0" and an active "1.0.0" are the same
        // number, so the restore renumbers instead of
        // landing a semantic duplicate. Text equality only
        // stands for labels neither side can parse.
        let wanted = original_number.as_deref().and_then(SemVer::parse_lenient);
        let taken = active_formal_versions(conn, &version.module_id)?
            .iter()
            .any(|v| {
                v.id != version_id
                    && match wanted {
                        Some(w) => {
                            v.number.as_deref().and_then(SemVer::parse_lenient) == Some(w)
                        }
                        None => v.number == original_number,
                    }
            });
        if taken {
            let new_number = next_module_number(conn, &version.module_id, Increment::Patch)?;
            conn.execute(
                "UPDATE module_versions SET number=?2 WHERE id=?1",
                params![version_id, new_number],
            )?;
            renumbered = true;
        }
    }
    conn.execute("DELETE FROM module_version_trash WHERE version_id=?1", params![version_id])?;
    let restored = get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(VersionRestoreOutcome { version: restored, renumbered, original_number })
}

/// How long a page entity must stand continuously
/// unreferenced before the automatic sweep may delete it:
/// 30 seconds (user ruling 2026-12-21 17:36: a page with
/// no reference at all starts deletion after 30s, no
/// longer waiting 7 days). The 7 days that ruling retires
/// for pages was never a page-entity rule: page entities
/// had no automatic reclamation at all (only the explicit
/// `collect_orphaned_pages` entry, which nothing in
/// production called), and the standing 7-day window was
/// the file store's blob grace (`FILE_GC_GRACE_MS` in
/// store_gc.rs) — itself cut to the same 30 seconds by
/// the 2026-12-21 21:20 ruling. The entity's exclusive
/// content blob leaves through the file GC once no row
/// marks its hash (shared blobs stay marked by their
/// surviving references), roughly one grace after the
/// entity itself.
pub const ORPHAN_PAGE_GRACE_MS: i64 = 30_000;

/// Most entities one automatic sweep deletes. A mass
/// orphaning (a purged library corner, a huge language
/// removal) drains over successive sweeps instead of
/// holding one long write transaction against the UI.
pub const ORPHAN_PAGE_SWEEP_BATCH: usize = 500;

/// Outcome of one automatic orphan-page sweep.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanPageGcReport {
    /// Entities found unreferenced in this pass.
    pub orphans: usize,
    /// Entities newly stamped as candidates in this pass.
    pub new_candidates: usize,
    /// Candidates still tracked after this pass.
    pub candidates: usize,
    /// Entities physically deleted in this pass.
    pub deleted: usize,
    /// Candidates dropped because a reference reappeared
    /// (or the entity vanished by other means).
    pub rescued: usize,
}

/// The candidate ledger: when each currently-unreferenced
/// entity was first observed orphaned. Additive table
/// only, created IF NOT EXISTS on first use — deliberately
/// NO SCHEMA_VERSION bump and no schema.rs change, exactly
/// like `module_index_trash`: a stored library grows this
/// empty table on its first sweep. No foreign key: a row
/// whose entity was collected explicitly or resurrected
/// and re-orphaned is reconciled by the next sweep.
fn ensure_orphan_candidate_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS module_page_orphan_candidates (
            page_id TEXT PRIMARY KEY,
            orphaned_since_ms INTEGER NOT NULL
         );",
    )
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |r| r.get(0),
    )
}

/// The one "still referenced" guard every orphan decision
/// shares, as a SQL fragment over `module_pages` aliased
/// by the caller (`{alias}.id`). An entity is deletable
/// only when NO source below names it; missing one source
/// is data loss, so the list is exhaustive over the
/// schema and each entry states why it protects:
///
/// * `module_page_references.page_id` — every version's
///   use: active formal, draft, recycle-bin version and
///   consumed tombstone alike (their rows all stay, so
///   trashed/draft references protect exactly like live
///   ones). Index entries, pins, showroom and product
///   faces resolve through version rows into these
///   references, and an entry's `entry_json` page order
///   holds slot numbers, never page ids — so no separate
///   index/share term is needed or correct.
/// * `module_assembly_pages.page_id` — a 手工拼装 holds
///   page entities directly (RESTRICT foreign key; the
///   pre-2026-12-21 guard omitted it and a collect over
///   an assembled orphan would have failed the delete).
/// * `module_page_merges.loser_id` / `winner_id` — the
///   merge record is the traceable variant pair; undoing
///   the merge repoints references at the loser, and the
///   winner is the record's other half (design V2 §2.2).
/// * `module_index_frozen_pages.page_id` — a complete-
///   freeze manifest names the page it froze; the frozen
///   face presents by content hash, but the manifest is
///   a standing reference to the entity's identity.
/// * `module_pending_import_pages.page_id` — a lazy
///   import that landed this page may still resume and
///   build its index from the recorded landing.
/// * `module_page_translation_links` either side — a
///   user-declared translation association; deleting the
///   entity would cascade the declaration away silently.
/// * `module_page_revisions` with `pending_publish` — a
///   saved edit no reference presents yet; the entity is
///   the edit's only home until a publish applies it.
///   (Current/history revisions are the entity's own
///   ledger and die with it by cascade, as does
///   `module_page_contents`.)
/// * `param_bindings.page_id` (kind='page') — a product
///   parameter anchored on this page. Store-level table,
///   absent in module-model-only databases, hence the
///   existence check.
/// * `org_module_source_pages.landed_page_id` — the
///   organization-source mapping that landed this entity
///   locally; sync/adoption reads it back. (The
///   `source_page_id` side names a remote library's page
///   and never protects a local entity.) Store-level.
/// * `edit_locks.entry_page_id` — a page open in an
///   editor right now. Store-level.
///
/// Share snapshots, library entries and link-share
/// deliveries carry self-contained snapshot blobs, not
/// page ids, so they protect blobs (file GC) but never
/// pin a local entity.
fn page_unreferenced_guard(conn: &Connection, alias: &str) -> rusqlite::Result<String> {
    let mut guard = format!(
        "NOT EXISTS(SELECT 1 FROM module_page_references WHERE page_id={alias}.id)
         AND NOT EXISTS(SELECT 1 FROM module_assembly_pages WHERE page_id={alias}.id)
         AND NOT EXISTS(SELECT 1 FROM module_page_merges
                        WHERE loser_id={alias}.id OR winner_id={alias}.id)
         AND NOT EXISTS(SELECT 1 FROM module_index_frozen_pages WHERE page_id={alias}.id)
         AND NOT EXISTS(SELECT 1 FROM module_pending_import_pages
                        WHERE page_id={alias}.id AND page_id<>'')
         AND NOT EXISTS(SELECT 1 FROM module_page_translation_links
                        WHERE source_page_id={alias}.id OR target_page_id={alias}.id)
         AND NOT EXISTS(SELECT 1 FROM module_page_revisions
                        WHERE page_id={alias}.id AND status='pending_publish')"
    );
    if table_exists(conn, "param_bindings")? {
        guard.push_str(&format!(
            " AND NOT EXISTS(SELECT 1 FROM param_bindings
                             WHERE kind='page' AND page_id={alias}.id)"
        ));
    }
    if table_exists(conn, "org_module_source_pages")? {
        guard.push_str(&format!(
            " AND NOT EXISTS(SELECT 1 FROM org_module_source_pages
                             WHERE landed_page_id={alias}.id)"
        ));
    }
    if table_exists(conn, "edit_locks")? {
        guard.push_str(&format!(
            " AND NOT EXISTS(SELECT 1 FROM edit_locks
                             WHERE entry_page_id={alias}.id AND entry_page_id<>'')"
        ));
    }
    Ok(guard)
}

/// Stamp the given entities as orphan candidates at `now`
/// if — rechecked here, inside the caller's transaction —
/// they truly stand unreferenced. The reference-deletion
/// doors call this so the 30-second grace runs from the
/// moment the last reference disappeared, not from the
/// next sweep's observation; orphanings through any other
/// door are stamped by the sweep itself. An entity that
/// is referenced again simply keeps its stamp until the
/// sweep rescues it, and a later re-orphaning re-stamps
/// fresh (the sweep deletes rescued stamps, so a stale
/// stamp can never shorten a later grace).
pub fn stamp_orphan_candidates(
    conn: &Connection,
    page_ids: &[String],
    now: i64,
) -> rusqlite::Result<()> {
    if page_ids.is_empty() {
        return Ok(());
    }
    ensure_orphan_candidate_table(conn)?;
    let guard = page_unreferenced_guard(conn, "p")?;
    for page_id in page_ids {
        conn.execute(
            &format!(
                "INSERT INTO module_page_orphan_candidates(page_id,orphaned_since_ms)
                 SELECT p.id,?2 FROM module_pages p WHERE p.id=?1 AND {guard}
                 ON CONFLICT(page_id) DO UPDATE
                 SET orphaned_since_ms=excluded.orphaned_since_ms"
            ),
            params![page_id, now],
        )?;
    }
    Ok(())
}

/// Storage-layer reclamation step (page reference spec §2.6,
/// 2026-12-06): delete the candidate page entities that no longer
/// have any reference anywhere in the database (the full guard
/// in `page_unreferenced_guard`; references held by versions in
/// the recycle bin are still rows in module_page_references, so
/// they count and protect the entity). A reclaimed entity's
/// canonical content record (module_page_contents) and revision
/// ledger die with it in the same transaction via ON DELETE
/// CASCADE. This scoped step is the recycle-bin purge's explicit
/// permanent-delete path and stays immediate: the purge itself
/// is the operator's decision, so no grace applies. Reference
/// deletion (`delete_page`, `delete_language`) never calls it;
/// those orphans wait out `ORPHAN_PAGE_GRACE_MS` under
/// `sweep_orphaned_pages_at`.
fn collect_unreferenced_pages(
    tx: &rusqlite::Transaction<'_>,
    candidate_page_ids: &std::collections::HashSet<String>,
) -> rusqlite::Result<usize> {
    let guard = page_unreferenced_guard(tx, "module_pages")?;
    let mut collected = 0usize;
    for page_id in candidate_page_ids {
        collected += tx.execute(
            &format!("DELETE FROM module_pages WHERE id=?1 AND {guard}"),
            params![page_id],
        )?;
    }
    if collected > 0 && table_exists(tx, "module_page_orphan_candidates")? {
        for page_id in candidate_page_ids {
            tx.execute(
                "DELETE FROM module_page_orphan_candidates WHERE page_id=?1",
                params![page_id],
            )?;
        }
    }
    Ok(collected)
}

/// The storage layer's explicit orphan-reclamation entry (page
/// reference spec §2.6, 2026-12-06): reclaim every entity with
/// zero references anywhere (the full guard; references held by
/// trashed versions count), together with its canonical content
/// record, in one transaction, and return how many entities were
/// reclaimed. This explicit entry stays immediate — it is an
/// operator/storage decision, and the standing tests pin that.
/// Automatic reclamation is `sweep_orphaned_pages_at`, which
/// applies the 30-second grace (ruling 2026-12-21); nothing in
/// the reference-deletion doors calls either entry implicitly.
pub fn collect_orphaned_pages(conn: &mut Connection) -> rusqlite::Result<usize> {
    ensure_orphan_candidate_table(conn)?;
    let tx = conn.transaction()?;
    let guard = page_unreferenced_guard(&tx, "module_pages")?;
    let collected = tx.execute(
        &format!("DELETE FROM module_pages WHERE {guard}"),
        [],
    )?;
    tx.execute(
        "DELETE FROM module_page_orphan_candidates
         WHERE NOT EXISTS(SELECT 1 FROM module_pages
                          WHERE module_pages.id=module_page_orphan_candidates.page_id)",
        [],
    )?;
    tx.commit()?;
    Ok(collected)
}

/// The automatic orphan-page sweep (user ruling
/// 2026-12-21 17:36): a page entity with no reference at
/// all is deleted once it has stood unreferenced for
/// `ORPHAN_PAGE_GRACE_MS` (30 seconds). One pass, at an
/// explicit clock (the open-time trigger and the client
/// patrol use the real clock; tests drive this):
///
/// 1. Rescue: candidate stamps whose entity is referenced
///    again (or already gone) are dropped — being
///    re-referenced inside the grace cancels deletion,
///    and a later re-orphaning starts a fresh grace.
/// 2. Stamp: every currently-unreferenced entity without
///    a stamp gets one at `now` (orphanings the deletion
///    doors did not stamp — assembly removal, merge
///    repoints, other clients — start their grace at
///    first observation, exactly like the file GC's
///    candidate ledger).
/// 3. Delete: candidates whose stamp is at least the
///    grace old are deleted, at most
///    `ORPHAN_PAGE_SWEEP_BATCH` per pass, with the full
///    reference guard rechecked inside the same
///    transaction at delete time — a reference another
///    client landed after the stamp rescues the entity
///    instead of losing to a stale mark. The content
///    record and revision ledger cascade; the content
///    blob leaves through the existing file GC once
///    unmarked (a blob shared with a surviving page
///    stays marked and is never swept).
///
/// Actual deletion moment = grace + patrol interval: the
/// entity goes at the first sweep at or after
/// orphaned_since + 30s. `Store::open` runs one pass;
/// while the app stays open the client patrol must call
/// this periodically (coordination item — core owns no
/// timer). Cut/copy payloads live in client memory and
/// hold no database reference, so they do not pin an
/// entity past the grace; pasting one afterwards fails
/// at the reference door with an explicit error, and an
/// undo snapshot resurrects the entity from its recorded
/// fields (see `restore_page_references`).
pub fn sweep_orphaned_pages_at(
    conn: &mut Connection,
    now: i64,
) -> rusqlite::Result<OrphanPageGcReport> {
    sweep_orphaned_pages_limited(conn, now, ORPHAN_PAGE_SWEEP_BATCH)
}

/// `sweep_orphaned_pages_at` with an explicit per-pass
/// deletion cap (tests drive the batching with a small
/// cap; production uses `ORPHAN_PAGE_SWEEP_BATCH`).
pub fn sweep_orphaned_pages_limited(
    conn: &mut Connection,
    now: i64,
    limit: usize,
) -> rusqlite::Result<OrphanPageGcReport> {
    ensure_orphan_candidate_table(conn)?;
    let tx = conn.transaction()?;
    let guard = page_unreferenced_guard(&tx, "p")?;
    let mut report = OrphanPageGcReport::default();

    // 1. Rescue stamps that no longer describe an orphan.
    report.rescued = tx.execute(
        &format!(
            "DELETE FROM module_page_orphan_candidates
             WHERE NOT EXISTS(SELECT 1 FROM module_pages p
                              WHERE p.id=module_page_orphan_candidates.page_id
                                AND {guard})"
        ),
        [],
    )?;

    // 2. Stamp newly observed orphans.
    report.new_candidates = tx.execute(
        &format!(
            "INSERT OR IGNORE INTO module_page_orphan_candidates(page_id,orphaned_since_ms)
             SELECT p.id,?1 FROM module_pages p WHERE {guard}"
        ),
        params![now],
    )?;
    report.orphans = tx.query_row(
        "SELECT COUNT(*) FROM module_page_orphan_candidates",
        [],
        |r| r.get::<_, i64>(0),
    )? as usize;

    // 3. Delete expired candidates, guard rechecked in
    // the DELETE itself, oldest first, capped per pass.
    let expired: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT page_id FROM module_page_orphan_candidates
             WHERE orphaned_since_ms<=?1
             ORDER BY orphaned_since_ms,page_id LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![now - ORPHAN_PAGE_GRACE_MS, limit as i64],
            |r| r.get::<_, String>(0),
        )?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let delete_guard = page_unreferenced_guard(&tx, "module_pages")?;
    for page_id in &expired {
        let deleted = tx.execute(
            &format!("DELETE FROM module_pages WHERE id=?1 AND {delete_guard}"),
            params![page_id],
        )?;
        if deleted > 0 {
            report.deleted += 1;
            tx.execute(
                "DELETE FROM module_page_orphan_candidates WHERE page_id=?1",
                params![page_id],
            )?;
        }
    }
    report.candidates = tx.query_row(
        "SELECT COUNT(*) FROM module_page_orphan_candidates",
        [],
        |r| r.get::<_, i64>(0),
    )? as usize;
    tx.commit()?;
    Ok(report)
}

/// Permanently remove trashed versions (recycle-bin purge). There is
/// no automatic expiry: only this explicit operation destroys content
/// (ruling 2026-12-05 23:48). The operation has two distinct steps:
/// first the version rows are removed (cascading their language
/// groups and page references); then, as a separate storage-layer
/// reclamation step, page entities the purge left without any
/// reference anywhere are collected - references held by other
/// trashed versions still count, so a shared page survives until its
/// last referencing version is purged too (page reference spec §2.6,
/// 2026-12-06: reference deletion alone never collects an entity).
/// Index history commits and version consumption rows keep the
/// removed version's ID on purpose; read-time resolution falls back
/// to the module's latest active formal version.
pub fn purge_versions(conn: &mut Connection, version_ids: &[String]) -> rusqlite::Result<()> {
    if version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("version purge requires at least one version".into()));
    }
    let tx = conn.transaction()?;
    let mut unique = std::collections::HashSet::new();
    let mut versions = Vec::with_capacity(version_ids.len());
    let mut module_id: Option<String >= None;
    for id in version_ids {
        if !unique.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate version in purge request".into()));
        }
        let version = get_version(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if version.trashed_ms.is_none() {
            return Err(rusqlite::Error::InvalidParameterName("only versions in the recycle bin can be purged".into()));
        }
        if module_id.as_deref().is_some_and(|module| module != version.module_id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("versions from different modules cannot be purged together".into()));
        }
        module_id=Some(version.module_id.clone());
        versions.push(version);
    }
    // Purge is the irreversible step: a single page still
    // held by a branch head / pin / release tag / showroom
    // anchor (trashed indexes included) blocks it (H1).
    for version in &versions {
        guard_single_page_sources(&tx, Some(&version.id), None, &[])?;
    }
    let mut page_ids = std::collections::HashSet::new();
    for version in &versions {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1"
        )?;
        let rows = stmt.query_map(params![version.id], |r| r.get::<_, String>(0))?;
        for page_id in rows { page_ids.insert(page_id?); }
    }
    for version in &versions {
        let changed = tx.execute("DELETE FROM module_versions WHERE id=?1", params![version.id])?;
        if changed == 0 {return Err(rusqlite::Error::QueryReturnedNoRows); }
    }
    // Storage-layer reclamation step, distinct from the version
    // removal above: collect the entities this purge orphaned.
    collect_unreferenced_pages(&tx, &page_ids)?;
    // The pin was already cleared when the version was
    // trashed; refresh anyway so the purge road keeps the
    // same invariant as every other version-set mutation
    // (line YC).
    if let Some(module_id) = &module_id {
        refresh_in_use_pin_tx(&tx, module_id)?;
    }
    tx.commit()
}

/// Single-version purge shares the batch path.
pub fn purge_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<()> {
    purge_versions(conn, &[version_id.to_string()])
}

/// One module sitting in the recycle bin (line XT-1, gap G5):
/// the module record itself, flattened, plus the moment it
/// went in. The recycle-bin face reads these rows; the module
/// record's own fields are unchanged by the stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashedModule {
    #[serde(flatten)]
    pub module: Module,
    pub trashed_ms: i64,
}

/// The outcome of restoring a whole module from the recycle
/// bin: the module record plus the per-version outcomes of
/// exactly the versions its trash batch carried in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleRestoreOutcome {
    pub module: Module,
    pub versions: Vec<VersionRestoreOutcome>,
}

/// Whether a module currently sits in the recycle bin. A
/// trashed module keeps its row and all its versions, but it
/// is not active stock: it leaves module listings, and its
/// versions are all in the version bin, so index resolution
/// treats it as gone.
pub fn is_module_trashed(conn: &Connection, module_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_trash WHERE module_id=?1)",
        params![module_id],
        |r| r.get(0),
    )
}

/// List the modules currently in the recycle bin, most
/// recently trashed first. The bin is a separate listing from
/// `list_modules`, exactly as the version bin is from
/// `list_versions`.
pub fn list_trashed_modules(conn: &Connection) -> rusqlite::Result<Vec<TrashedModule>> {
    let mut stmt = conn.prepare(
        "SELECT m.id,m.name,m.description,m.group_id,m.folder_id,m.created_ms,m.seat,m.pinned_in_use_version_id,t.trashed_ms
         FROM modules m
         JOIN module_trash t ON t.module_id=m.id
         ORDER BY t.trashed_ms DESC,m.created_ms,m.id"
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TrashedModule {
            module: Module {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                group_id: r.get(3)?,
                folder_id: r.get(4)?,
                created_ms: r.get(5)?,
                seat: r.get(6)?,
                pinned_in_use_version_id: r.get(7)?,
            },
            trashed_ms: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// Move a whole module into the recycle bin as one atomic
/// operation (line XT-1, gap G5; the module-level counterpart
/// of `delete_versions`). The module row stays; every active
/// version of the module moves into the version bin in the
/// same transaction, stamped with this move's batch ID. Fixed
/// index entries pointing at those versions keep their locked
/// policy as placeholders (65ee4981), so restoring the module
/// restores the lock with it.
/// Versions already in the bin on their own keep their empty
/// batch stamp and are not the module batch's to restore;
/// consumed version identities are historical tombstones and
/// stay untouched, as everywhere else. Index entries are not
/// rewritten: read-time resolution runs them through the
/// unified chain, where a module whose versions are all in
/// the bin resolves exactly like a module whose versions were
/// trashed one by one.
pub fn delete_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    delete_module_in_tx(&tx, module_id)?;
    tx.commit()
}

/// The module-bin move itself, inside the caller's
/// transaction — `delete_folder`'s trash arm bins canonical
/// modules in the same transaction as the folder rows
/// (retire batch 5). The caller decides the already-binned
/// case: this refuses it, exactly as `delete_module` does.
pub(crate) fn delete_module_in_tx(
    tx: &Connection,
    module_id: &str,
) -> rusqlite::Result<()> {
    get_module(tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(tx, module_id)? {
        return Err(rusqlite::Error::InvalidParameterName("module is already in the recycle bin".into()));
    }
    let mut stmt = tx.prepare(
        "SELECT id FROM module_versions
         WHERE module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)
         ORDER BY position,created_ms,id"
    )?;
    let version_ids = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for id in &version_ids { guard_single_page_sources(tx, Some(id), None, &[])?; }
    let batch_id = crate::auth::new_id("mtb");
    let trashed_ms = crate::auth::now_ms();
    tx.execute(
        "INSERT INTO module_trash(module_id,batch_id,trashed_ms) VALUES(?1,?2,?3)",
        params![module_id, batch_id, trashed_ms],
    )?;
    for version_id in &version_ids {
        tx.execute(
            "INSERT INTO module_version_trash(version_id,trashed_ms,batch_id) VALUES(?1,?2,?3)",
            params![version_id, trashed_ms, batch_id],
        )?;
    }
    // A whole-module removal preserves the original policy for restoration.
    // Every version of the module just went into the bin,
    // the pinned one with them: the pin clears here (line
    // YC), and a later module restore does not pull it
    // back.
    refresh_in_use_pin_tx(tx, module_id)?;
    Ok(())
}

/// Restore a whole module from the recycle bin. Exactly the
/// versions the module's own trash batch carried in come
/// back, each through the same in-transaction restore road
/// (and the same number-conflict rule) as a single-version
/// restore; versions that were binned individually before the
/// module went in stay in the bin. The module record itself
/// never changed, so it returns exactly as it left.
pub fn restore_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<ModuleRestoreOutcome> {
    let tx = conn.transaction()?;
    let outcome = restore_module_in_tx(&tx, module_id)?;
    tx.commit()?;
    Ok(outcome)
}

/// The module-bin restore itself, inside the caller's
/// transaction — the folder-delete undo restores binned
/// modules in the same transaction as the folder rows
/// (retire batch 5).
pub(crate) fn restore_module_in_tx(
    tx: &Connection,
    module_id: &str,
) -> rusqlite::Result<ModuleRestoreOutcome> {
    let batch_id: Option<String> = tx.query_row(
        "SELECT batch_id FROM module_trash WHERE module_id=?1",
        params![module_id],
        |r| r.get(0),
    ).optional()?;
    let batch_id = match batch_id {
        Some(batch_id) => batch_id,
        None => return Err(rusqlite::Error::InvalidParameterName("module is not in the recycle bin".into())),
    };
    let mut stmt = tx.prepare(
        "SELECT t.version_id FROM module_version_trash t
         JOIN module_versions v ON v.id=t.version_id
         WHERE t.batch_id=?1 AND v.module_id=?2
         ORDER BY v.position,v.created_ms,v.id"
    )?;
    let version_ids = stmt.query_map(params![batch_id, module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut versions = Vec::with_capacity(version_ids.len());
    for version_id in &version_ids {
        versions.push(restore_version_in_tx(tx, version_id)?);
    }
    tx.execute("DELETE FROM module_trash WHERE module_id=?1", params![module_id])?;
    let module = get_module(tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(ModuleRestoreOutcome { module, versions })
}

/// Permanently remove a module that sits in the recycle bin,
/// with everything it owns. There is no automatic expiry:
/// only this explicit operation destroys content (ruling
/// 2026-12-05 23:48). Every version row of the module is
/// removed — binned versions exactly as `purge_versions`
/// removes them, and consumed tombstone rows with them (a
/// consumed identity carries no content of its own: the merge
/// that consumed it deleted its language contents, and the
/// consumption record keeps the identity resolvable to its
/// survivor) — cascading their language groups and page
/// references; then, as the same distinct storage-layer
/// reclamation step the version purge runs, page entities the
/// removal left without any reference anywhere are collected
/// (references held by other modules' versions, binned or
/// not, still count). A module holding an active version —
/// one restored out of the bin individually while the module
/// stayed in — refuses the purge whole rather than destroying
/// live stock silently. Index history commits keep the
/// removed versions' IDs on purpose; read-time resolution
/// falls back through the unified chain.
pub fn purge_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if !is_module_trashed(&tx, module_id)? {
        return Err(rusqlite::Error::InvalidParameterName("only a module in the recycle bin can be purged".into()));
    }
    let active: i64 = tx.query_row(
        "SELECT COUNT(*) FROM module_versions
         WHERE module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)",
        params![module_id],
        |r| r.get(0),
    )?;
    if active > 0 {
        return Err(rusqlite::Error::InvalidParameterName(
            "module has active versions; restore the module before purging it".into()
        ));
    }
    let mut stmt = tx.prepare("SELECT id FROM module_versions WHERE module_id=?1")?;
    let version_ids = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for version_id in &version_ids {
        guard_single_page_sources(&tx, Some(version_id), None, &[])?;
    }
    let mut page_ids = std::collections::HashSet::new();
    for version_id in &version_ids {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1"
        )?;
        let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
        for page_id in rows { page_ids.insert(page_id?); }
    }
    for version_id in &version_ids {
        tx.execute("DELETE FROM module_versions WHERE id=?1", params![version_id])?;
    }
    // Storage-layer reclamation step, distinct from the
    // version removal above: collect the entities this purge
    // orphaned.
    collect_unreferenced_pages(&tx, &page_ids)?;
    tx.execute("DELETE FROM module_trash WHERE module_id=?1", params![module_id])?;
    tx.execute(
        "INSERT OR REPLACE INTO purged_module_names(module_id,name)
         SELECT id,name FROM modules WHERE id=?1 AND (
            EXISTS(SELECT 1 FROM module_index_entries WHERE module_id=?1)
            OR EXISTS(SELECT 1 FROM module_index_pins WHERE module_id=?1))",
        [module_id],
    )?;
    tx.execute("DELETE FROM modules WHERE id=?1", params![module_id])?;
    tx.commit()
}

/// How [`create_modules_from_refs`] shapes its output
/// (line XT-2, gaps G1/G2): one single-page module per
/// selected reference, or one module whose version holds
/// every selected page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefsModuleMode {
    PerPage,
    Group,
}

/// One module built by [`create_modules_from_refs`]: the
/// module record plus the version that carries the built
/// content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltModule {
    pub module: Module,
    pub version: ModuleVersion,
}

/// The outcome of [`create_modules_from_refs`]: the built
/// modules in build order — the caller's selection order in
/// PerPage mode, exactly one entry in Group mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateModulesFromRefsOutcome {
    pub modules: Vec<BuiltModule>,
}

/// The outcome of [`combine_modules_into_new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombineModulesOutcome {
    pub module: Module,
    pub version: ModuleVersion,
    /// The source modules, in the caller's order. Every one
    /// of them survives the combination untouched.
    pub source_module_ids: Vec<String>,
}

/// Where one page reference stands: the entity it uses, the
/// language group it sits in, and the version and module
/// that own that group. The build-from-references operations
/// resolve every source through this one lookup before any
/// mutation happens, so a bad source fails the whole build
/// with the database untouched.
struct RefSource {
    page_id: String,
    page_title: String,
    language: String,
    version: ModuleVersion,
    module_name: String,
}

fn ref_source(conn: &Connection, reference_id: &str) -> rusqlite::Result<RefSource> {
    let (page_id, page_title, language, version_id): (String, String, String, String) = conn
        .query_row(
            "SELECT r.page_id, p.title, l.language, l.version_id
             FROM module_page_references r
             JOIN module_pages p ON p.id = r.page_id
             JOIN module_page_groups g ON g.id = r.group_id
             JOIN module_language_contents l ON l.id = g.language_content_id
             WHERE r.id = ?1",
            params![reference_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let version = get_version(conn, &version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose version is in the recycle bin".into(),
        ));
    }
    if resolve_version_id(conn, &version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose version was consumed".into(),
        ));
    }
    let module =
        get_module(conn, &version.module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(conn, &version.module_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose module is in the recycle bin".into(),
        ));
    }
    Ok(RefSource {
        page_id,
        page_title,
        language,
        version,
        module_name: module.name,
    })
}

/// Create a module inside the caller's transaction, in the
/// caller's authorization group when one is named — the
/// same branching the import landing chains use for their
/// fresh modules.
fn create_module_tx(
    conn: &Connection,
    name: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<Module> {
    if group_id.trim().is_empty() {
        create_module(conn, name, "")
    } else {
        create_module_in_group(conn, name, "", group_id, folder_id)
    }
}

/// Build new modules out of existing page references
/// (line XT-2, gaps G1/G2 — the canonical landing of the
/// bottom bar's per-page-block and whole-group-block seats).
/// The references are addressed by reference ID and consumed
/// in the caller's order; every source is validated before
/// anything is created, and the whole build is one
/// transaction.
///
/// PerPage mode builds one module per reference: the module
/// is named after the page (falling back to the source
/// module's name for an untitled page), and its version
/// holds exactly one new reference to the same page entity,
/// in the group of the page's source language. Group mode
/// builds a single module whose version holds one new
/// reference per selected page, each landing in the group
/// of its own source language, in selection order within
/// the group (the canonical grouped landing; the legacy
/// byte-spliced original could only ever carry one
/// language — original feature, our landing differs).
///
/// No page entity is ever created or copied: the build is
/// references all the way down, so there is nothing to
/// deduplicate — one entity may stand in any number of
/// modules, which is the reference model's nature (the same
/// stance as `copy_version`). The byte-carrying paste path
/// keeps its own fingerprint reuse inside
/// `land_paste_fragment`.
///
/// A built version's kind follows its source (the standing
/// paste-kind ruling of 2026-12-07): a page out of a formal
/// version lands in a formal version — the fresh module's
/// first formal number, 1.0.0 — and a page out of a draft
/// lands in a draft. In Group mode the built version is
/// formal only when every source version is formal, the
/// all-or-nothing rule `combine_modules_into_new` also
/// applies. New references are born 'manual': the build is
/// a user gesture (design V2 section 5).
pub fn create_modules_from_refs(
    conn: &mut Connection,
    reference_ids: &[String],
    mode: RefsModuleMode,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<CreateModulesFromRefsOutcome> {
    if reference_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "no page references selected".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for id in reference_ids {
        if !seen.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName(
                "duplicate page reference in selection".into(),
            ));
        }
    }
    let tx = conn.transaction()?;
    let mut sources = Vec::with_capacity(reference_ids.len());
    for id in reference_ids {
        sources.push(ref_source(&tx, id)?);
    }
    let mut built: Vec<BuiltModule> = Vec::new();
    match mode {
        RefsModuleMode::PerPage => {
            for source in &sources {
                let name = if source.page_title.trim().is_empty() {
                    source.module_name.clone()
                } else {
                    source.page_title.clone()
                };
                let module = create_module_tx(&tx, &name, group_id, folder_id)?;
                let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
                append_reference_prov_tx(
                    &tx,
                    &draft.id,
                    &source.language,
                    &source.page_id,
                    "manual",
                )?;
                let version = if source.version.kind == VersionKind::Formal {
                    formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
                } else {
                    draft
                };
                built.push(BuiltModule { module, version });
            }
        }
        RefsModuleMode::Group => {
            let first = &sources[0];
            let name = if first.page_title.trim().is_empty() {
                first.module_name.clone()
            } else {
                first.page_title.clone()
            };
            let module = create_module_tx(&tx, &name, group_id, folder_id)?;
            let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
            for source in &sources {
                append_reference_prov_tx(
                    &tx,
                    &draft.id,
                    &source.language,
                    &source.page_id,
                    "manual",
                )?;
            }
            let all_formal = sources
                .iter()
                .all(|s| s.version.kind == VersionKind::Formal);
            let version = if all_formal {
                formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
            } else {
                draft
            };
            built.push(BuiltModule { module, version });
        }
    }
    tx.commit()?;
    Ok(CreateModulesFromRefsOutcome { modules: built })
}

/// The version a module's wall card presents — the seat a
/// combination reads: the latest active formal version, or,
/// for a module with no formal version yet, its last active
/// draft in version order. `None` when the module holds no
/// active version at all.
fn wall_seat_version(
    conn: &Connection,
    module_id: &str,
) -> rusqlite::Result<Option<ModuleVersion>> {
    if let Some(formal) = latest_active_formal_version(conn, module_id)? {
        return Ok(Some(formal));
    }
    let versions = list_versions(conn, module_id)?;
    Ok(versions
        .into_iter()
        .filter(|v| v.kind == VersionKind::Draft)
        .last())
}

/// Combine whole modules into one NEW module (line XT-2,
/// gap G3 — the canonical landing of the bottom bar's
/// combine-into-module seat). Each source contributes the
/// version its wall card presents (see `wall_seat_version`),
/// in the caller's order: every language group of that
/// version is replayed into the new version's group of the
/// same language, page references in group order, all
/// pointing at the same page entities. The new module is
/// named after the first source with the original's
/// "{first} and N modules combined" formula and is filed
/// where the first source lives.
///
/// The sources survive untouched. This is the exact
/// opposite of `merge_modules`, which dissolves the source
/// module into the target; the two operations must never
/// be substituted for one another. The new version is
/// formal (1.0.0) when every contributing version is
/// formal, and a draft when any of them is a draft (the
/// standing kind-follows-source ruling of 2026-12-07).
pub fn combine_modules_into_new(
    conn: &mut Connection,
    source_module_ids: &[String],
) -> rusqlite::Result<CombineModulesOutcome> {
    if source_module_ids.len() < 2 {
        return Err(rusqlite::Error::InvalidParameterName(
            "combining modules takes at least two source modules".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for id in source_module_ids {
        if !seen.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName(
                "duplicate source module in combination".into(),
            ));
        }
    }
    let tx = conn.transaction()?;
    let mut modules = Vec::with_capacity(source_module_ids.len());
    let mut seats = Vec::with_capacity(source_module_ids.len());
    for id in source_module_ids {
        let module = get_module(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if is_module_trashed(&tx, id)? {
            return Err(rusqlite::Error::InvalidParameterName(
                "cannot combine a module in the recycle bin".into(),
            ));
        }
        let seat = wall_seat_version(&tx, id)?.ok_or_else(|| {
            rusqlite::Error::InvalidParameterName(
                "a source module holds no active version to combine".into(),
            )
        })?;
        modules.push(module);
        seats.push(seat);
    }
    let first = modules[0].clone();
    let name = format!("{} 等 {} 个模块组合", first.name, modules.len());
    let module = create_module_tx(&tx, &name, &first.group_id, &first.folder_id)?;
    let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
    for seat in &seats {
        for language in list_languages(&tx, &seat.id)? {
            for page in list_pages(&tx, &seat.id, &language.language)? {
                append_reference_prov_tx(&tx, &draft.id, &language.language, &page.id, "manual")?;
            }
        }
    }
    let all_formal = seats.iter().all(|v| v.kind == VersionKind::Formal);
    let version = if all_formal {
        formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
    } else {
        draft
    };
    tx.commit()?;
    Ok(CombineModulesOutcome {
        module,
        version,
        source_module_ids: source_module_ids.to_vec(),
    })
}

// The release and the workspace can start on the same commit. Move each
// pointer independently so historical commits always retain their entries.
fn revise_policies(tx:&Connection,kind:&str,owner:&str,branch:&str,old:&str,changes:&[(i64,String)]) -> rusqlite::Result<String> {
    let new=crate::auth::new_id("ic");
    let now=crate::auth::now_ms();
    tx.execute("INSERT INTO module_index_commits SELECT ?1,index_id,branch,id,'system','调整版本引用策略',?2
        FROM module_index_commits WHERE id=?3",params![new,now,old])?;
    tx.execute("INSERT INTO module_index_entries SELECT ?1,position,module_id,version_id,language,policy_json,entry_json
        FROM module_index_entries WHERE commit_id=?2",params![new,old])?;
    for (position,policy) in changes {
        tx.execute("UPDATE module_index_entries SET policy_json=?3 WHERE commit_id=?1 AND position=?2",
            params![new,position,policy])?;
    }
    if kind=="branch" {
        tx.execute("UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2 AND head_commit_id=?4",
            params![owner,branch,new,old])?;
    } else {
        tx.execute("INSERT OR IGNORE INTO release_repair_log VALUES(?1,?2,?3)",params![owner,old,now])?;
        tx.execute("UPDATE module_index_release_tags SET commit_id=?2 WHERE id=?1 AND commit_id=?3",params![owner,new,old])?;
        if tx.prepare("SELECT 1 FROM sqlite_master WHERE name='showroom'")?.exists([])? {
            tx.execute("UPDATE showroom SET canon_commit_id=?2 WHERE canon_index_id=?1",params![owner,new])?;
        }
    }
    tx.execute("UPDATE version_relock SET converted_commit=?4 WHERE owner_kind=?1 AND owner_id=?2 AND branch=?3 AND converted_commit=?5",
        params![kind,owner,branch,new,old])?;
    Ok(new)
}

fn convert_release_locks(tx:&Connection,versions:&[String])->rusqlite::Result<()>{
    let mut stmt=tx.prepare("SELECT t.id,t.branch,t.commit_id,e.position,e.policy_json,e.version_id
        FROM module_index_release_tags t JOIN module_index_entries e ON e.commit_id=t.commit_id
        WHERE e.version_id=?1")?;
    for version in versions {
        let rows=stmt.query_map([version],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
            r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,String>(4)?)))?.collect::<Result<Vec<_>,_>>()?;
        let mut grouped=std::collections::BTreeMap::new();
        for (id,branch,commit,pos,policy) in rows {
            if !entry_policy_is_latest(&policy) {
                grouped.entry((id,branch,commit)).or_insert_with(Vec::new).push((pos,policy));
            }
        }
        for ((id,branch,old),locks) in grouped {
            let changed=locks.iter().map(|(p,_)|(*p,r#"{"mode":"latest"}"#.to_string())).collect::<Vec<_>>();
            let new=revise_policies(tx,"release",&id,&branch,&old,&changed)?;
            for (pos,policy) in locks {
                tx.execute("INSERT OR REPLACE INTO version_relock VALUES(?1,'release',?2,?3,?4,?5,?6)",
                    params![version,id,branch,new,pos,policy])?;
            }
        }
    }
    Ok(())
}

fn restore_locks(tx:&Connection,id:&str,relock:bool)->rusqlite::Result<()>{
    if relock {
        // "未手动调整" is judged on the entry itself, not on
        // the owner pointer standing still: an unrelated edit
        // moving the branch head (or a repair moving the
        // release tag) must not forfeit the lock, while an
        // entry the user replaced, re-locked elsewhere or
        // removed no longer reads as the converted seat and
        // is left exactly as they left it.
        let mut stmt=tx.prepare("SELECT owner_kind,owner_id,branch,position,previous_policy
            FROM version_relock WHERE version_id=?1")?;
        let mut groups=std::collections::BTreeMap::new();
        let mut rows=stmt.query([id])?;
        while let Some(r)=rows.next()? {
            let key=(r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?);
            groups.entry(key).or_insert_with(Vec::new).push((r.get::<_,i64>(3)?,r.get::<_,String>(4)?));
        }
        drop(rows);
        drop(stmt);
        for ((kind,owner,branch),changes) in groups{
            let current:Option<String>=if kind=="branch" {
                tx.query_row("SELECT head_commit_id FROM module_index_branches
                    WHERE index_id=?1 AND name=?2",params![owner,branch],|r|r.get(0))
                    .optional()?
            } else {
                tx.query_row("SELECT commit_id FROM module_index_release_tags WHERE id=?1",
                    params![owner],|r|r.get(0)).optional()?
            };
            let Some(current)=current else{continue};
            let mut verified=Vec::new();
            for (position,policy) in changes {
                let seat:Option<(String,String)>=tx.query_row(
                    "SELECT version_id,policy_json FROM module_index_entries
                     WHERE commit_id=?1 AND position=?2",
                    params![current,position],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
                if seat.is_some_and(|(version,now)|version==id&&entry_policy_is_latest(&now)) {
                    verified.push((position,policy));
                }
            }
            if !verified.is_empty() {
                revise_policies(tx,&kind,&owner,&branch,&current,&verified)?;
            }
        }
        tx.execute("DELETE FROM product_version_fallback WHERE version_id=?1",[id])?;
    }
    tx.execute("DELETE FROM version_relock WHERE version_id=?1",[id])?;
    Ok(())
}

impl crate::store::Store {
    pub fn version_lock_count(&self,id:&str)->Result<i64,String>{
        self.conn.query_row("SELECT (SELECT COUNT(*) FROM version_relock WHERE version_id=?1)
            +(SELECT COUNT(*) FROM product_version_fallback WHERE version_id=?1)",[id],|r|r.get(0)).map_err(|e|e.to_string())
    }

    pub fn restore_with_locks(&mut self,id:&str,relock:bool)->Result<VersionRestoreOutcome,String>{
        let tx=self.conn.transaction().map_err(|e|e.to_string())?;
        let restored=restore_version_in_tx(&tx,id).map_err(|e|e.to_string())?;
        restore_locks(&tx,id,relock).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e|e.to_string())?;
        Ok(restored)
    }
}
