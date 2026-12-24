//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Keep draft slots and sort the formal subsequence numerically, including
/// legacy libraries and exact-number arrivals from imports and restores.
pub fn list_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
           AND t.version_id IS NULL
         ORDER BY v.position,v.created_ms,v.id"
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
    let mut versions = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut formal = versions.iter().filter(|v| v.kind == VersionKind::Formal).cloned().collect::<Vec<_>>();
    formal.sort_by_cached_key(|v| std::cmp::Reverse(v.number.as_deref().and_then(SemVer::parse_lenient)));
    for (slot, mut card) in versions.iter_mut().filter(|v| v.kind == VersionKind::Formal).zip(formal) {
        card.position = slot.position;
        *slot = card;
    }
    Ok(versions)
}

/// Compute the next module-wide number using the established X.Y.Z bump rules.
/// The first formal version starts at 1.0.0; subsequent numbers bump the
/// highest active formal version in this module.
pub(crate) fn next_module_number(conn: &Connection, module_id: &str, increment: Increment) -> rusqlite::Result<String> {
    let mut stmt = conn.prepare(
        "SELECT number FROM module_versions WHERE module_id=?1 AND kind='formal'
         AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
         AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)"
    )?;
    let rows = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?;
    let mut highest: Option<SemVer> = None;
    for row in rows {
        // Semantic caliber: a legacy "1.0" counts as 1.0.0;
        // an unparseable label stands outside generation
        // instead of blocking every formalize.
        if let Some(parsed) = SemVer::parse_lenient(&row?) {
            highest = Some(highest.map_or(parsed, |current| current.max(parsed)));
        }
    }
    match highest {
        Some(current) => {
            let next = current.checked_bumped(increment).filter(|v| {
                v.major <= numbering::MAX_NUMBER_COMPONENT
                    && v.minor <= numbering::MAX_NUMBER_COMPONENT
                    && v.patch <= numbering::MAX_NUMBER_COMPONENT
            });
            next.map(|v| v.to_string()).ok_or_else(|| {
                rusqlite::Error::InvalidParameterName("版本号超出范围".into())
            })
        }
        None => Ok(SemVer::new(1, 0, 0).to_string()),
    }
}

/// Formalize a draft. The system assigns the number; callers choose only the increment.
pub fn formalize_version(conn: &mut Connection, version_id: &str, increment: Increment) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    let current = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft || resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName("only an active draft can be formalized".into()));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("a draft in the recycle bin cannot be formalized; restore it first".into()));
    }
    let number = next_module_number(&tx, &current.module_id, increment)?;
    // Publish action (line B1): pending page revisions of
    // this version's pages take effect as the version
    // formalizes, in the same transaction — before the
    // formal number exists, no reference presented them.
    publish_pending_page_revisions_for_version_tx(&tx, version_id)?;
    let latest_before = latest_active_formal_version(&tx, &current.module_id)?
        .map(|v| v.id);
    tx.execute("UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1", params![version_id, number])?;
    numbering::stamp(&tx, version_id)?;
    // Update-effect ledger (line C): if this landing moved
    // the effective latest, the showrooms / products
    // following the module at latest were auto-updated by
    // it — recorded in this same transaction.
    record_auto_update_if_latest_moved(
        &tx,
        &current.module_id,
        version_id,
        latest_before.as_deref(),
    )?;
    tx.commit()?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Formalize a draft under an exact caller-supplied number,
/// inside the caller's transaction (no transaction management
/// here). [`formalize_version`] is the standing path -- the
/// system assigns the number and callers choose only the
/// increment -- but a caller that must reproduce a number
/// another library already published and reviewed (the
/// submission landing, line SR3-a: the landed version has to
/// carry the exact number the reviewers saw) cannot take an
/// increment. The guards mirror formalize_version's (an active,
/// unconsumed, untrashed draft), the number must parse, and no
/// other active formal version of the module may already carry
/// it (the standing active-formal uniqueness, judged with the
/// same consumption / trash exclusions `next_module_number`
/// uses).
pub fn formalize_version_with_number(
    conn: &Connection,
    version_id: &str,
    number: &str,
) -> rusqlite::Result<ModuleVersion> {
    let current = get_version(conn, version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft
        || resolve_version_id(conn, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active draft can be formalized".into(),
        ));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "a draft in the recycle bin cannot be formalized; restore it first".into(),
        ));
    }
    let number = match SemVer::parse(number) {
        Ok(v) => v,
        Err(_) => {
            // Submission packages carry the legacy world's
            // business numbers, which allow the two-component
            // form ("1.0"); the canonical model stores full
            // SemVer, so a two-component number pads its patch
            // ("1.0" lands as 1.0.0, the same version identity
            // under SemVer comparison). Anything else malformed
            // stays refused.
            let trimmed = number.trim();
            let core = trimmed
                .strip_prefix('V')
                .or_else(|| trimmed.strip_prefix('v'))
                .unwrap_or(trimmed);
            if core.split('.').count() == 2 {
                SemVer::parse(&format!("{core}.0")).map_err(|_| {
                    rusqlite::Error::InvalidParameterName(
                        "formal version number is invalid".into(),
                    )
                })?
            } else {
                return Err(rusqlite::Error::InvalidParameterName(
                    "formal version number is invalid".into(),
                ));
            }
        }
    }
    .to_string();
    // Occupancy is semantic: an active legacy "1.0" holds
    // the 1.0.0 slot exactly as "1.0.0" does.
    let wanted = SemVer::parse_lenient(&number);
    let clash = active_formal_versions(conn, &current.module_id)?
        .iter()
        .any(|v| {
            v.id != version_id
                && v.number.as_deref().and_then(SemVer::parse_lenient) == wanted
                && wanted.is_some()
        });
    if clash {
        return Err(rusqlite::Error::InvalidParameterName(
            "module already has an active formal version with this number".into(),
        ));
    }
    let latest_before = latest_active_formal_version(conn, &current.module_id)?
        .map(|v| v.id);
    conn.execute(
        "UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1",
        params![version_id, number],
    )?;
    numbering::stamp(conn, version_id)?;
    // Update-effect ledger (line C): a landing under an
    // exact number only auto-updates followers when that
    // number actually becomes the effective latest.
    record_auto_update_if_latest_moved(
        conn,
        &current.module_id,
        version_id,
        latest_before.as_deref(),
    )?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Formalize a draft inside the caller's transaction, with
/// the number assigned by the standing generator
/// ([`next_module_number`] — the same entry
/// [`formalize_version`] uses; no transaction management
/// here). The caller that needs this shape is a commit that
/// must be born formal atomically with its content: the
/// canonical import carriers (line UJ, ruling 2026-12-06:
/// an import's split landing is a formal version, never a
/// draft) create the version and land its pages inside one
/// transaction they already hold, so the standalone path's
/// own transaction cannot nest. The guards mirror
/// formalize_version's (an active, unconsumed, untrashed
/// draft).
pub fn formalize_version_in_tx(
    conn: &Connection,
    version_id: &str,
    increment: Increment,
) -> rusqlite::Result<ModuleVersion> {
    let current = get_version(conn, version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft
        || resolve_version_id(conn, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active draft can be formalized".into(),
        ));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "a draft in the recycle bin cannot be formalized; restore it first".into(),
        ));
    }
    let number = next_module_number(conn, &current.module_id, increment)?;
    let latest_before = latest_active_formal_version(conn, &current.module_id)?
        .map(|v| v.id);
    conn.execute(
        "UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1",
        params![version_id, number],
    )?;
    numbering::stamp(conn, version_id)?;
    // Update-effect ledger (line C), in the caller's
    // transaction like the landing itself.
    record_auto_update_if_latest_moved(
        conn,
        &current.module_id,
        version_id,
        latest_before.as_deref(),
    )?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Reorder a module's active versions. Draft moves have no number side effect;
/// moving a formal version requires an increment (the tier pick: patch /
/// minor / major) and renumbers it while retaining its stable ID
/// (handover §4.5, reaffirmed by the user 2026-12-20: a same-list
/// drag or cut-paste reseat is a move, never a placement-only keep-number
/// shuffle). A formal move with `increment: None` refuses whole; dropping
/// the card back into its original slot is not a move and never renumbers.
pub fn reorder_versions(conn: &mut Connection, module_id: &str, moved_version_id: &str, ordered_version_ids: &[String], increment: Option<Increment>) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    let versions = list_versions(&tx, module_id)?;
    let moved = versions.iter().find(|v| v.id == moved_version_id).cloned().ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let current_order = versions.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
    let mut requested = ordered_version_ids.to_vec();
    requested.sort();
    let mut expected = current_order.clone();
    expected.sort();
    if requested != expected || requested.len() != ordered_version_ids.len() {
        return Err(rusqlite::Error::InvalidParameterName("version order must be a complete permutation of this module".into()));
    }

    // A drag is one moved card, not an arbitrary rewrite of the whole
    // version list. This also distinguishes a real move from a pointer
    // release that lands back at the card's original position.
    let old_index = current_order.iter().position(|id| id == moved_version_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let new_index = ordered_version_ids.iter().position(|id| id == moved_version_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut expected_after_move = current_order.clone();
    expected_after_move.remove(old_index);
    expected_after_move.insert(new_index, moved_version_id.to_string());
    if expected_after_move != ordered_version_ids {
        return Err(rusqlite::Error::InvalidParameterName("version reorder must represent moving only the selected version".into()));
    }
    let did_move = old_index != new_index;

    match (moved.kind, did_move, increment) {
        (VersionKind::Draft, _, None) => {}
        (VersionKind::Draft, _, Some(_)) => return Err(rusqlite::Error::InvalidParameterName("draft versions do not receive a version-number increment".into())),
        (VersionKind::Formal, false, _) => {
            // Dropping a card back into its original slot is not a move:
            // neither its stable ID nor its formal number changes.
            tx.rollback()?;
            return get_version(conn, moved_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows);
        }
        (VersionKind::Formal, true, None) => return Err(rusqlite::Error::InvalidParameterName("moving a formal version requires a renumber increment (patch, minor or major)".into())),
        (VersionKind::Formal, true, Some(inc)) => {
            paste_module::guard_cached_target(&tx, module_id)?;
            numbering::revise(&tx, module_id, moved_version_id, &numbering::labels(&versions),
                &NumberEdit::Place { slot: new_index, increment: inc, number: None })?;
        }
    }
    if did_move && moved.kind == VersionKind::Draft {
        for (position, id) in ordered_version_ids.iter().enumerate() {
            tx.execute("UPDATE module_versions SET position=?2 WHERE id=?1 AND module_id=?3", params![id, position as i64, module_id])?;
        }
    }
    tx.commit()?;
    get_version(conn, moved_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Load the ordered pages belonging to one version-language pair.
/// List one language group as page entities joined to local references.
pub fn list_pages(conn: &Connection, version_id: &str, language: &str) -> rusqlite::Result<Vec<Page>> {
    let normalized = language.trim().to_ascii_lowercase();
    let mut stmt = conn.prepare(
        "SELECT p.id,r.id,r.group_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance,
                (SELECT COUNT(*) FROM module_page_references x WHERE x.page_id=p.id)
         FROM module_page_references r
         JOIN module_pages p ON p.id=r.page_id
         LEFT JOIN module_page_contents c ON c.page_id=p.id
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2
         ORDER BY r.position,r.id"
    )?;
    let rows = stmt.query_map(params![version_id, normalized], |r| Ok(Page {
        id: r.get(0)?, reference_id: r.get(1)?, group_id: r.get(2)?, position: r.get(3)?,
        content_hash: r.get(4)?, title: r.get(5)?, description: r.get(6)?, notes_text: r.get(7)?,
        fingerprint: r.get(8)?, text_fp: r.get(9)?, loose_fp: r.get(10)?, provenance: r.get(11)?,
        reference_count: r.get(12)?,
    }))?;
    rows.collect()
}

/// All active module versions that use this shared page entity. Authorization
/// for a global edit must cover every returned module, not merely one location.
pub fn get_module_versions_for_page(conn: &Connection, page_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         JOIN module_language_contents l ON l.version_id=v.id
         JOIN module_page_groups g ON g.language_content_id=l.id
         JOIN module_page_references r ON r.group_id=g.id
         WHERE r.page_id=?1 ORDER BY v.created_ms,v.id"
    )?;
    let rows = stmt.query_map(params![page_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {id: r.get(0)?, module_id: r.get(1)?, kind: if kind=="draft"{VersionKind::Draft} else {VersionKind::Formal}, number: r.get(3)?, created_ms: r.get(4)?, position: r.get(5)?, trashed_ms: r.get(6)?, name: r.get(7)?})
    })?;
    rows.collect()
}

pub fn get_module_version_for_page(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    Ok(get_module_versions_for_page(conn, page_id)?.into_iter().next())
}

pub fn get_module_version_for_reference(conn: &Connection, reference_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         LEFT JOIN module_version_trash t ON t.version_id=v.id WHERE r.id=?1",
        params![reference_id], |r| {
            let kind: String = r.get(2)?;
            Ok(ModuleVersion {id: r.get(0)?, module_id: r.get(1)?, kind: if kind=="draft"{VersionKind::Draft} else {VersionKind::Formal}, number: r.get(3)?, created_ms: r.get(4)?, position: r.get(5)?, trashed_ms: r.get(6)?, name: r.get(7)?})
        }
    ).optional()
}

/// Edit the one shared page entity. No history or per-reference copy is made.
///
/// The entity row's `content_hash` writers, classified
/// (fingerprint freshness, line P5-1): exactly three paths
/// write it -- creation (`append_page` /
/// `append_page_with_content*`, where row and content record
/// are born together), the
/// content-edit chain (`replace_page_content*`, same
/// transaction as the content record, both hashes from the
/// same bytes), and this metadata entry. A metadata caller
/// must pass the hash the entity already carries;
/// `Store::update_module_page` enforces that against the
/// canonical content record when one exists, so the entity
/// row and the content record cannot silently diverge. A
/// caller that wants to point the entity at new bytes goes
/// through the content-edit chain, never through here.
pub fn update_page(conn: &Connection, page_id: &str, content_hash: &str, title: &str, description: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pages SET content_hash=?2,title=?3,description=?4,updated_ms=?5 WHERE id=?1",
        params![page_id, content_hash, title, description, crate::auth::now_ms()]
    )?;
    if changed == 0 {return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Version+language addressed reorder: an adapter over the
/// page-reference operation service (line WT, converging WP
/// audit item O1). The S2 service
/// (`crate::page_ref_ops::reorder_refs`) is the one
/// implementation of group reorder -- complete-permutation
/// validation, position rewrite and the history-facing
/// outcome all live there; this entry only resolves the
/// caller's (version, language) address to its page group.
/// A version/language pair with no page group fails with
/// QueryReturnedNoRows, exactly as the former inline group
/// lookup did.
pub fn reorder_pages(conn: &mut Connection, version_id: &str, language: &str, ordered_reference_ids: &[String]) -> rusqlite::Result<()> {
    let group_id = crate::page_ref_ops::page_group_id(conn, version_id, language)?
        .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows)?;
    crate::page_ref_ops::reorder_refs(conn, &group_id, ordered_reference_ids)?;
    Ok(())
}

/// Remove one local reference: a single-item adapter over
/// the page-reference operation service (line WT, converging
/// WP audit item O2). `crate::page_ref_ops::delete_refs` is
/// the one implementation of reference deletion; its
/// compaction (the group's surviving references rewritten
/// to 0..n-1 in `position, id` order) is the discipline the
/// former inline body applied, and its outcome is what the
/// history layer rolls back with. Only the reference is
/// removed: the global page entity is never collected here,
/// not even when this was its last reference anywhere. An
/// unreferenced entity stays as orphaned data whose
/// lifecycle belongs to the storage layer (page reference
/// spec §2.6, 2026-12-06, superseding handover §7.2's
/// synchronous collection); `collect_orphaned_pages` is the
/// explicit reclamation entry. Other module/version
/// positions remain independent.
pub fn delete_page(conn: &mut Connection, reference_id: &str) -> rusqlite::Result<()> {
    crate::page_ref_ops::delete_refs(conn, &[reference_id.to_string()])?;
    Ok(())
}

/// Point-in-time capture of one page reference plus the page-entity
/// fields a later restore needs. This is the accounting shape the
/// page-reference operation service (page-reference spec §12.3)
/// returns for created/deleted references and the history layer
/// (§9.4) stores: reference identity, owning page group, original
/// position, and the entity's content pointer and titles at capture
/// time. Restoring never rolls the shared entity's content back
/// (§2.2); these fields only resurrect an entity row after the
/// storage layer has reclaimed it (`collect_orphaned_pages` or the
/// recycle-bin purge's reclamation step) - reference deletion
/// itself never collects an entity (§2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageReferenceSnapshot {
    pub reference_id: String,
    pub group_id: String,
    pub page_id: String,
    pub position: i64,
    pub content_hash: String,
    pub title: String,
    pub description: String,
    /// Speaker notes on the entity's canonical content record at
    /// capture time (empty when the entity has no record), so a
    /// restore that resurrects the entity does not drop them.
    pub notes_text: String,
    /// The entity's content fingerprints at capture time
    /// (fingerprint port design §8, review item 3-3): a restore
    /// that resurrects the entity writes them back verbatim, so
    /// the resurrected entity re-enters exact fingerprint reuse
    /// instead of silently dropping out of it. Empty when the
    /// entity had no canonical content record, or its
    /// fingerprint was pending recompute at capture time.
    pub fingerprint: String,
    pub text_fp: String,
    pub loose_fp: String,
    /// The reference's landing provenance at capture time
    /// (design V2 §5, line P5-6), written back verbatim by a
    /// restore: an undo must not silently downgrade a 'manual'
    /// reference to 'auto' on its way through the history
    /// layer.
    pub provenance: String,
}

/// Capture the current state of one page reference for operation
/// accounting / undo snapshots. Returns None when the reference no
/// longer exists.
pub fn snapshot_page_reference(conn:&Connection,reference_id:&str)->rusqlite::Result<Option<PageReferenceSnapshot>>{
    conn.query_row(
        "SELECT r.id,r.group_id,r.page_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance
         FROM module_page_references r JOIN module_pages p ON p.id=r.page_id
         LEFT JOIN module_page_contents c ON c.page_id=p.id WHERE r.id=?1",
        params![reference_id],|r|Ok(PageReferenceSnapshot{
            reference_id:r.get(0)?,group_id:r.get(1)?,page_id:r.get(2)?,position:r.get(3)?,
            content_hash:r.get(4)?,title:r.get(5)?,description:r.get(6)?,notes_text:r.get(7)?,
            fingerprint:r.get(8)?,text_fp:r.get(9)?,loose_fp:r.get(10)?,provenance:r.get(11)?,
        })
    ).optional()
}

/// Restore previously captured page references with their original
/// IDs, groups and positions, in one transaction (history undo/redo
/// primitive, page-reference spec §9.2). Semantics:
///
/// - A snapshot whose reference is already live with the same group
///   and page is a no-op; a live reference reusing the ID for a
///   different target aborts the whole restore.
/// - A page entity the storage layer has since reclaimed
///   (`collect_orphaned_pages` or the purge reclamation step -
///   reference deletion itself never collects, §2.6) is resurrected
///   from the snapshot: row plus its canonical content record,
///   carrying the fingerprints the snapshot recorded verbatim
///   (fingerprint port design §8) -- a resurrected entity
///   re-enters exact fingerprint reuse instead of dropping out
///   of it with an empty fingerprint. An entity that still
///   exists is never modified, including its content-record state:
///   an entity without a canonical content record (e.g. created
///   by plain `append_page`) keeps having none.
/// - Restored references are spliced into their group's current
///   order at their original positions, clamped to the group's
///   current length, keeping their snapshot relative order; the
///   group's positions are then rewritten compactly.
/// - A snapshot whose page group no longer exists aborts the whole
///   restore; nothing is partially applied.
/// - A snapshot naming a page entity a merge has since consumed
///   is rewritten through the merge mapping to the winner before
///   any check (fingerprint port design §8): the restore
///   lands on the winner and never resurrects a reference to
///   the loser. Undoing the merge first (which deletes the
///   record) is the only way a snapshot restores to the loser.
pub fn restore_page_references(conn:&mut Connection,snapshots:&[PageReferenceSnapshot])->rusqlite::Result<()>{
    if snapshots.is_empty(){return Ok(());}
    let tx=conn.transaction()?;
    // Merge mapping first (fingerprint port design §8, review
    // item 3-4): a snapshot naming a merge loser is rewritten
    // to the merge's winner BEFORE any identity comparison or
    // entity resurrection below. After a merge, the live
    // reference with the snapshot's ID points at the winner --
    // without this rewrite the identity check would abort the
    // whole restore, and the resurrection inserts would
    // rebuild a reference to the consumed loser. When the
    // merge has been undone first, no record remains and the
    // snapshot restores to the loser exactly as captured.
    let effective:Vec<PageReferenceSnapshot>=snapshots.iter().map(|snap|{
        let winner=resolve_page_merge_winner(&tx,&snap.page_id)?;
        if winner==snap.page_id {Ok(snap.clone())} else {
            Ok(PageReferenceSnapshot{page_id:winner,..snap.clone()})
        }
    }).collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups:Vec<(String,Vec<&PageReferenceSnapshot>)>=Vec::new();
    for snap in &effective{
        match groups.iter_mut().find(|(g,_)|*g==snap.group_id){
            Some((_,v))=>v.push(snap),
            None=>groups.push((snap.group_id.clone(),vec![snap])),
        }
    }
    let now=crate::auth::now_ms();
    for (group_id,mut snaps) in groups{
        snaps.sort_by_key(|s|s.position);
        let group_exists:bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_page_groups WHERE id=?1)",
            params![group_id],|r|r.get(0)
        )?;
        if !group_exists{
            return Err(rusqlite::Error::InvalidParameterName(format!("page group {group_id} no longer exists")));
        }
        for snap in &snaps{
            let entity_inserted=tx.execute(
                "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
                 VALUES(?1,?2,?3,?4,?5,?5) ON CONFLICT(id) DO NOTHING",
                params![snap.page_id,snap.content_hash,snap.title,snap.description,now]
            )?;
            // The canonical content record is recreated only when
            // this restore actually resurrects the entity row. A
            // surviving entity keeps its content-record state
            // exactly as it was: one without a record (e.g.
            // created by plain append_page) must not gain a
            // fabricated record as a side effect of an undo.
            if entity_inserted>0{
                tx.execute(
                    "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                     VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(page_id) DO NOTHING",
                    params![snap.page_id,snap.content_hash,snap.fingerprint,snap.text_fp,snap.loose_fp,snap.notes_text,now]
                )?;
            }
            let existing:Option<(String,String)>=tx.query_row(
                "SELECT group_id,page_id FROM module_page_references WHERE id=?1",
                params![snap.reference_id],|r|Ok((r.get(0)?,r.get(1)?))
            ).optional()?;
            if let Some((g,p))=existing{
                if g!=group_id||p!=snap.page_id{
                    return Err(rusqlite::Error::InvalidParameterName(format!("reference {} already exists with a different target",snap.reference_id)));
                }
            }
        }
        let existing:Vec<(String,i64)>={
            let mut stmt=tx.prepare("SELECT id,position FROM module_page_references WHERE group_id=?1 ORDER BY position,id")?;
            let rows=stmt.query_map(params![group_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?;
            rows.collect::<Result<Vec<_>,_>>()?
        };
        let existing_ids:Vec<String>=existing.iter().map(|(id,_)|id.clone()).collect();
        let pending:Vec<&PageReferenceSnapshot>=snaps.iter().copied().filter(|s|!existing_ids.contains(&s.reference_id)).collect();
        let mut merged:Vec<String>=existing_ids.clone();
        for snap in &pending{
            let at=(snap.position.max(0) as usize).min(merged.len());
            merged.insert(at,snap.reference_id.clone());
        }
        // Insert the restored rows first at temporary positions
        // above the group's current maximum, then shift the whole
        // group through an offset window and assign the compact
        // final positions, so the UNIQUE(group_id, position)
        // constraint never sees a clash at any step.
        let mut next_temp=existing.iter().map(|(_,p)|*p).max().unwrap_or(-1)+1;
        for snap in &pending{
            tx.execute(
                "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![snap.reference_id,group_id,snap.page_id,next_temp,now,snap.provenance]
            )?;
            next_temp+=1;
        }
        let offset=merged.len() as i64+1;
        tx.execute("UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",params![group_id,offset])?;
        for (position,id) in merged.iter().enumerate(){
            tx.execute("UPDATE module_page_references SET position=?2 WHERE id=?1",params![id,position as i64])?;
        }
    }
    tx.commit()
}

/// Remove one language of a version: its language content, page group
/// and that group's references go away (FK cascade). Page entities
/// are never collected here (page reference spec §2.6, 2026-12-06):
/// an entity whose last reference lived in this group stays as
/// orphaned data for the storage layer to reclaim through
/// `collect_orphaned_pages`.
pub fn delete_language(conn: &mut Connection, version_id: &str, language: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let normalized = language.trim().to_ascii_lowercase();
    let group_id: Option<String >= tx.query_row(
        "SELECT g.id FROM module_page_groups g JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2", params![version_id, normalized], |r| r.get(0)
    ).optional()?;
    let group_id = group_id.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    guard_single_page_sources(&tx, Some(version_id), Some(&group_id), &[])?;
    // Capture the group's entities before the cascade so
    // any the removal orphans start their 30-second grace
    // at this moment (ruling 2026-12-21), stamped in the
    // same transaction below.
    let page_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT page_id FROM module_page_references WHERE group_id=?1",
        )?;
        let rows = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    tx.execute("DELETE FROM module_language_contents WHERE version_id=?1 AND language=?2", params![version_id, normalized])?;
    stamp_orphan_candidates(&tx, &page_ids, crate::auth::now_ms())?;
    tx.commit()
}

/// Revise the language of a module's only page group (user
/// ruling 2026-12-06 23:35): a manual correction of a page
/// set's language attribution, gated on the module holding
/// exactly ONE active version and that version holding
/// exactly ONE language page group — with two or more groups
/// there is no single "the page set" whose language could be
/// revised, and with several versions the correction is a
/// per-version matter, not a module-card one. Both counts
/// are re-validated here, inside the one transaction, so no
/// caller-side gate can widen the rule. The revision renames
/// the language content in place: the group, its references
/// and their positions do not move, page entities and their
/// fingerprints are untouched, and every reference in the
/// group is stamped 'manual' provenance — the group's
/// language now stands by a human decision, so no automatic
/// recheck may route placements over it (the V2 §5 caliber
/// the unified move service stamps on its landings).
/// Renaming to the language the group already wears is a
/// no-op. Index entries are not rewritten: their stored
/// language is not a resolution source (see
/// `read_index_entries_resolved_for_language`), so
/// resolution simply lands on the renamed group.
pub fn revise_language(
    conn: &mut Connection,
    version_id: &str,
    new_language: &str,
) -> rusqlite::Result<LanguageContent> {
    let normalized = new_language.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("language is required".into()));
    }
    let tx = conn.transaction()?;
    let version = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot revise the language of a consumed version".into(),
        ));
    }
    if version.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot revise the language of a version in the recycle bin".into(),
        ));
    }
    if list_versions(&tx, &version.module_id)?.len() != 1 {
        return Err(rusqlite::Error::InvalidParameterName(
            "language revision requires a module with exactly one version".into(),
        ));
    }
    let languages = list_languages(&tx, version_id)?;
    if languages.len() != 1 {
        return Err(rusqlite::Error::InvalidParameterName(
            "language revision requires a version with exactly one language page group".into(),
        ));
    }
    let current = languages.into_iter().next().expect("one language checked above");
    if current.language == normalized {
        tx.commit()?;
        return Ok(current);
    }
    tx.execute(
        "UPDATE module_language_contents SET language=?2 WHERE id=?1",
        params![current.id, normalized],
    )?;
    tx.execute(
        "UPDATE module_page_references SET provenance='manual' WHERE group_id=?1",
        params![current.page_group_id],
    )?;
    tx.commit()?;
    Ok(LanguageContent { language: normalized, ..current })
}
