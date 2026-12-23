//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Append a page to the unique page group for one version language.
/// Create a new global page entity for a first-time external import and
/// append a reference to it in the requested language page group. This
/// operation never deduplicates by content hash.
pub fn append_page(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let (_, group) = ensure_language_group(&tx, version_id, language)?;
    let position: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
    let page_id = crate::auth::new_id("page");
    let reference_id = crate::auth::new_id("pref");
    let now = crate::auth::now_ms();
    tx.execute(
        "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![page_id, content_hash, title, description, now],
    )?;
    // The caller of this append names the target language
    // group: an explicit landing (design V2 §5).
    tx.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,'explicit')",
        params![reference_id, group.id, page_id, position, now],
    )?;
    let page = page_by_reference(&tx, &reference_id)?;
    tx.commit()?;
    Ok(page)
}

/// Append a page whose content is owned by the canonical model itself
/// (audit S5, line C): the caller has already stored the content bytes
/// in the shared content-addressed file store and hands over the blob
/// hash; the entity row, its canonical content record
/// (module_page_contents) and the group reference are created in one
/// transaction, so a canonical page is never born borrowing content
/// from the legacy page store. This primitive never deduplicates
/// and never creates a legacy page row: deduplication is the
/// import path's fingerprint-hit decision, taken before it calls
/// here (fingerprint port design §1.3) -- the absence of a lookup
/// in this function is not a model rule. The
/// slide's speaker notes (讲稿) are recorded on the same
/// content record: notes belong to the page entity, exactly
/// like its content bytes (line N1).
pub fn append_page_with_content(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    title: &str,
    description: &str,
    notes_text: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_page_with_content_tx(
        &tx, version_id, language, content_hash, fingerprint, "", "", title, description, notes_text,
    )?;
    tx.commit()?;
    Ok(page)
}

/// [`append_page_with_content`] with the auxiliary
/// suspected-duplicate signals (text / loose fingerprints)
/// recorded alongside the exact fingerprint (fingerprint port
/// design §1.2: the signals are pre-embedded for the manual
/// merge line's pairing queries; empty signals never pair).
pub fn append_page_with_content_full(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_page_with_content_tx(
        &tx, version_id, language, content_hash, fingerprint, text_fp, loose_fp, title, description, notes_text,
    )?;
    tx.commit()?;
    Ok(page)
}

/// The transaction body of [`append_page_with_content`]: the
/// entity row, its canonical content record and the group
/// reference, created on the caller's transaction. The import
/// commit phase lands a whole deck through here -- one
/// transaction for the draft and all its pages, so a failed
/// page rolls the whole import back instead of leaving a
/// compensated half-draft behind.
pub fn append_page_with_content_tx(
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
) -> rusqlite::Result<Page> {
    // The established callers of this primitive hand over a
    // caller-chosen language group: an explicit landing
    // (design V2 §5). The import commit, whose landing may be
    // detection-decided, calls the provenance variant below.
    append_page_with_content_prov_tx(
        conn, version_id, language, content_hash, fingerprint, text_fp, loose_fp, title,
        description, notes_text, "explicit",
    )
}

/// [`append_page_with_content_tx`] with the landing provenance
/// recorded on the new reference (design V2 §5, line P5-6):
/// 'explicit' when the caller named the language, 'auto' when
/// import detection decided the landing.
pub fn append_page_with_content_prov_tx(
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
    provenance: &str,
) -> rusqlite::Result<Page> {
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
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
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![reference_id, group.id, page_id, position, now, provenance],
    )?;
    page_by_reference(conn, &reference_id)
}

/// Record (or replace) the canonical content record of an existing
/// page entity. An empty fingerprint keeps the recorded one, so a
/// content-only edit does not erase provenance the writer lacks.
pub fn set_page_content(
    conn: &Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,updated_ms)
         VALUES(?1,?2,?3,?4)
         ON CONFLICT(page_id) DO UPDATE SET content_hash=excluded.content_hash,
             fingerprint=CASE WHEN excluded.fingerprint='' THEN module_page_contents.fingerprint ELSE excluded.fingerprint END,
             updated_ms=excluded.updated_ms",
        params![page_id, content_hash, fingerprint, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// The blob hash in a page entity's canonical content record, when the
/// canonical model owns the entity's content. Entities without a
/// record (plain `append_page` births, or stock born through the
/// retired legacy bridge) have no canonical content to read.
pub fn page_content_hash(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT content_hash FROM module_page_contents WHERE page_id=?1",
        params![page_id], |r| r.get(0),
    ).optional()
}

/// Follow the page-merge records (`module_page_merges`) from
/// a page entity to the survivor a merge left in its place.
/// Merges are recorded by line P5-7; the chain is followed
/// defensively (bounded, cycle-safe) so a malformed record set
/// can never loop a reader.
pub fn resolve_page_merge_winner(conn: &Connection, page_id: &str) -> rusqlite::Result<String> {
    let mut current = page_id.to_string();
    for _ in 0..32 {
        let winner: Option<String> = conn.query_row(
            "SELECT winner_id FROM module_page_merges WHERE loser_id=?1",
            params![current], |r| r.get(0),
        ).optional()?;
        match winner {
            Some(w) if w != current => current = w,
            _ => break,
        }
    }
    Ok(current)
}

/// The import path's fingerprint reuse lookup (fingerprint
/// port design §1.3/§1.4): the earliest-created live entity
/// whose canonical content record carries this exact
/// fingerprint. A merge winner qualifies only through its own
/// current content, never through the former loser's bytes.
/// An empty fingerprint never matches: it marks a record whose
/// fingerprint is pending recompute (§1.4), not a page
/// identity. Read-only; creating entities is the caller's
/// decision, and no other path consults this lookup --
/// fingerprint reuse is an import strategy, not a global
/// auto-merge (design V2 §1.1).
pub fn find_page_id_by_fingerprint(conn: &Connection, fingerprint: &str) -> rusqlite::Result<Option<String>> {
    if fingerprint.is_empty() {
        return Ok(None);
    }
    let hit: Option<String> = conn.query_row(
        "SELECT p.id FROM module_page_contents c JOIN module_pages p ON p.id=c.page_id
         WHERE c.fingerprint=?1
           AND NOT EXISTS (SELECT 1 FROM module_page_merges m WHERE m.loser_id=p.id)
         ORDER BY p.created_ms ASC, p.id ASC LIMIT 1",
        params![fingerprint], |r| r.get(0),
    ).optional()?;
    Ok(hit)
}

/// One recorded page-entity merge: the row of
/// `module_page_merges` written by [`merge_pages`] (fingerprint
/// port design V2 §2.2). The record is the undo and audit
/// handle: it names the survivor, the consumed entity and the
/// exact references the merge repointed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMergeRecord {
    pub id: String,
    pub winner_id: String,
    pub loser_id: String,
    /// The references the merge repointed from the loser to
    /// the winner, in (group, position) order at merge time.
    pub reference_ids: Vec<String>,
    pub author: String,
    pub created_ms: i64,
}

/// The result of [`merge_pages`]: the recorded merge plus the
/// modules the merge touched (every module with a version
/// referencing the winner or the loser) -- the set the
/// caller's publish-permission check must cover (design V2
/// §2.3, ruling 2026-12-05 23:31 §15.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMergeOutcome {
    pub record: PageMergeRecord,
    pub affected_module_ids: Vec<String>,
}

/// The result of [`unmerge_pages`]: the references the undo
/// actually restored to the loser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageUnmergeOutcome {
    pub merge_id: String,
    pub winner_id: String,
    pub loser_id: String,
    pub restored_reference_ids: Vec<String>,
}

fn page_entity_exists(conn: &Connection, page_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id], |r| r.get(0),
    )
}

/// Every module that has at least one version referencing the
/// winner or the loser page entity -- the affected set of a
/// page merge (design V2 §2.3). Sorted for a stable report.
pub fn page_merge_affected_module_ids(
    conn: &Connection,
    winner_id: &str,
    loser_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    for page_id in [winner_id, loser_id] {
        for version in get_module_versions_for_page(conn, page_id)? {
            if !ids.contains(&version.module_id) {
                ids.push(version.module_id);
            }
        }
    }
    ids.sort();
    Ok(ids)
}

/// The page entities a published face can present: every page
/// referenced by the versions the indexes' pin boards resolve
/// to, resolved through the same unified chain the pin board
/// read uses (design V2 §2.4 -- the guard must be based on the
/// actually resolved pin page set, not on the page's current
/// group). Any page of a resolved pinned version counts, in
/// any of its language groups: the published face presents the
/// version, not one group.
pub fn pinned_page_ids(
    conn: &Connection,
    base_languages: &[String],
) -> rusqlite::Result<std::collections::HashSet<String>> {
    let index_ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT id FROM module_indexes
             WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                               WHERE t.index_id=module_indexes.id)
             ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut version_ids: Vec<String> = Vec::new();
    for index_id in &index_ids {
        for entry in read_index_pins_resolved_for_language(conn, index_id, None, base_languages)? {
            if !version_ids.contains(&entry.version_id) {
                version_ids.push(entry.version_id);
            }
        }
    }
    let mut pages = std::collections::HashSet::new();
    for version_id in &version_ids {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1",
        )?;
        let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
        for page_id in rows {
            pages.insert(page_id?);
        }
    }
    Ok(pages)
}

/// Read one recorded page merge by its record ID.
pub fn get_page_merge(conn: &Connection, merge_id: &str) -> rusqlite::Result<Option<PageMergeRecord>> {
    conn.query_row(
        "SELECT id,winner_id,loser_id,reference_ids_json,author,created_ms
         FROM module_page_merges WHERE id=?1",
        params![merge_id], |r| {
            let ids_json: String = r.get(3)?;
            let reference_ids: Vec<String> =
                serde_json::from_str(&ids_json).map_err(|e| rusqlite::Error::FromSqlConversionFailure(
                    3, rusqlite::types::Type::Text, Box::new(e),
                ))?;
            Ok(PageMergeRecord {
                id: r.get(0)?, winner_id: r.get(1)?, loser_id: r.get(2)?,
                reference_ids, author: r.get(4)?, created_ms: r.get(5)?,
            })
        },
    ).optional()
}

/// Manually merge one page entity into another (fingerprint
/// port design V2 §2): the loser's every reference is
/// repointed to the winner -- reference IDs and positions do
/// not move -- and a merge record is written, all in one
/// transaction. The loser entity and its content record stay
/// as the traceable merged variant; nothing is deleted.
///
/// Admission (V2 §2.1): the two page IDs must differ -- the
/// same ID is already the same entity, and fingerprint is a
/// hint, never a gate: equal fingerprints do not merge on
/// their own and different ones do not block a manual merge.
/// A winner that is itself a merge loser is first resolved
/// through the merge chain, so records always name a live
/// survivor; a loser that has already been merged is refused
/// (undo that merge first). If either entity sits on a
/// published pin board (the actually resolved pin page set,
/// §2.4) the merge is refused: published faces must not be
/// rewritten through a page-level repoint.
///
/// Permission (§2.3 / §15.9) is the caller's layer: the
/// routes check publish on every module in
/// [`page_merge_affected_module_ids`] before calling here;
/// the outcome reports the same set.
pub fn merge_pages(
    conn: &mut Connection,
    winner_id: &str,
    loser_id: &str,
    author: &str,
    base_languages: &[String],
) -> rusqlite::Result<PageMergeOutcome> {
    if winner_id == loser_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a page cannot be merged into itself: identical page_id is already the same entity".into(),
        ));
    }
    let tx = conn.transaction()?;
    let winner = resolve_page_merge_winner(&tx, winner_id)?;
    if winner == loser_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "the winner already resolves to the loser through an earlier merge".into(),
        ));
    }
    if !page_entity_exists(&tx, &winner)? || !page_entity_exists(&tx, loser_id)? {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let loser_consumed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
        params![loser_id], |r| r.get(0),
    )?;
    if loser_consumed {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "page {loser_id} has already been merged; undo that merge before merging it again"
        )));
    }
    let pinned = pinned_page_ids(&tx, base_languages)?;
    if pinned.contains(&winner) || pinned.contains(loser_id) {
        return Err(rusqlite::Error::InvalidParameterName(
            "a page on a published pin board cannot be merged".into(),
        ));
    }
    let affected_module_ids = page_merge_affected_module_ids(&tx, &winner, loser_id)?;
    let reference_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM module_page_references WHERE page_id=?1 ORDER BY group_id, position, id",
        )?;
        let rows = stmt.query_map(params![loser_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    // Repointing the loser's references would break the
    // page identity a single-page entry names (M1).
    if !reference_ids.is_empty() {
        guard_single_page_sources(&tx, None, None, &reference_ids)?;
    }
    tx.execute(
        "UPDATE module_page_references SET page_id=?1 WHERE page_id=?2",
        params![winner, loser_id],
    )?;
    let record = PageMergeRecord {
        id: crate::auth::new_id("pmerge"),
        winner_id: winner,
        loser_id: loser_id.to_string(),
        reference_ids,
        author: author.to_string(),
        created_ms: crate::auth::now_ms(),
    };
    tx.execute(
        "INSERT INTO module_page_merges(id,winner_id,loser_id,reference_ids_json,author,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            record.id, record.winner_id, record.loser_id,
            serde_json::to_string(&record.reference_ids).unwrap_or_else(|_| "[]".to_string()),
            record.author, record.created_ms,
        ],
    )?;
    tx.commit()?;
    Ok(PageMergeOutcome { record, affected_module_ids })
}

/// Undo one recorded page merge (design V2 §2.5): a recorded
/// reference is restored to the loser ONLY where it still
/// points at this merge's winner. A recorded reference that a
/// later user operation repointed to another entity is a
/// conflict: the whole undo is refused with the conflicting
/// reference IDs named, and nothing is partially restored --
/// the undo never overrides a later change. A recorded
/// reference that has since been deleted is simply not
/// restored (the deletion is itself the later user decision;
/// the undo leaves it deleted). The winner entity itself is
/// never written, so edits made to the winner after the
/// merge are never rolled back by an undo. On success the
/// merge record is deleted in the same transaction; the
/// loser entity, which the merge kept, becomes referenced
/// again wherever its references were restored.
pub fn unmerge_pages(conn: &mut Connection, merge_id: &str) -> rusqlite::Result<PageUnmergeOutcome> {
    let tx = conn.transaction()?;
    let record = get_page_merge(&tx, merge_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut conflicts: Vec<String> = Vec::new();
    let mut restorable: Vec<String> = Vec::new();
    for reference_id in &record.reference_ids {
        let current: Option<String> = tx.query_row(
            "SELECT page_id FROM module_page_references WHERE id=?1",
            params![reference_id], |r| r.get(0),
        ).optional()?;
        match current {
            Some(page_id) if page_id == record.winner_id => restorable.push(reference_id.clone()),
            Some(_) => conflicts.push(reference_id.clone()),
            None => {}
        }
    }
    if !conflicts.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "undo merge conflicts: {} recorded reference(s) no longer point at the winner: {}",
            conflicts.len(),
            conflicts.join(", ")
        )));
    }
    if !restorable.is_empty() {
        guard_single_page_sources(&tx, None, None, &restorable)?;
    }
    for reference_id in &restorable {
        tx.execute(
            "UPDATE module_page_references SET page_id=?1 WHERE id=?2",
            params![record.loser_id, reference_id],
        )?;
    }
    tx.execute("DELETE FROM module_page_merges WHERE id=?1", params![record.id])?;
    let outcome = PageUnmergeOutcome {
        merge_id: record.id.clone(),
        winner_id: record.winner_id.clone(),
        loser_id: record.loser_id.clone(),
        restored_reference_ids: restorable,
    };
    tx.commit()?;
    Ok(outcome)
}

/// One side of the canonical manual page-merge confirmation
/// (line VI, VG item 24): the entity's label, its first
/// registration, its live reference count, the modules that
/// reference it, and a thumbnail anchor — one referencing
/// module version plus the page's slot in that version's
/// language group, the address the UA thumbnail channel
/// resolves. Serialized in the shape the client's merge
/// dialog was written against, so the dialog body carries
/// over unchanged from the legacy store's preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePageMergeSide {
    pub id: String,
    pub title: String,
    pub desc: String,
    pub created_ms: i64,
    pub ref_count: i64,
    pub containers: Vec<String>,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub unit_name: String,
}

/// The canonical merge confirmation's data: both sides (each
/// id first resolved through the merge chain — pointing at
/// an already-merged page means pointing at its winner),
/// the recommended winner (the standing rule from the legacy
/// preview: the more-referenced page; ties go to the
/// earlier registration; a full tie keeps the first page),
/// and the published-pin guard's verdict — the name of an
/// index whose resolved pin board presents either page,
/// when one does (the merge itself refuses those pages; see
/// `merge_pages`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePageMergePreview {
    pub a: ModulePageMergeSide,
    pub b: ModulePageMergeSide,
    pub default_winner: String,
    pub pinned_by: Option<String>,
}

/// One side of a suspected same-page pair in the canonical
/// model: the entity plus the module anchor the client's
/// after-import filter matches on (the module of the side's
/// thumbnail-anchor version).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSuspectedPairSide {
    pub page_id: String,
    pub title: String,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub module_id: String,
}

/// A suspected same-page pair in the canonical model (line
/// VI): two distinct live page entities carrying different
/// content fingerprints that share a loose signal. A hint
/// only — the pair becomes one page only through the manual
/// merge and its own guards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSuspectedPair {
    pub a: ModuleSuspectedPairSide,
    pub b: ModuleSuspectedPairSide,
}

/// One page entity's thumbnail anchor: the first referencing
/// (module version, group slot, module) in version-id order
/// — the address the UA thumbnail channel resolves a
/// canonical page through. `None` when nothing references
/// the page.
pub(crate) fn module_page_anchor(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<(String, i64, String, String)>> {
    conn.query_row(
        "SELECT l.version_id, r.position, v.module_id, m.name FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         JOIN modules m ON m.id=v.module_id
         WHERE r.page_id=?1 ORDER BY l.version_id, r.position, r.id LIMIT 1",
        params![page_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    )
    .optional()
}

/// The merge-confirmation facts of one canonical page
/// entity. `None` when the entity does not exist.
fn module_page_merge_side(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<ModulePageMergeSide>> {
    let row = conn
        .query_row(
            "SELECT title, description, created_ms FROM module_pages WHERE id=?1",
            params![page_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((title, desc, created_ms)) = row else {
        return Ok(None);
    };
    let ref_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM module_page_references WHERE page_id=?1",
        params![page_id],
        |r| r.get(0),
    )?;
    let mut containers: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT m.name FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             JOIN module_versions v ON v.id=l.version_id
             JOIN modules m ON m.id=v.module_id
             WHERE r.page_id=?1 ORDER BY m.name",
        )?;
        let rows = stmt.query_map(params![page_id], |r| r.get::<_, String>(0))?;
        for name in rows {
            containers.push(name?);
        }
    }
    containers.truncate(3);
    let (thumb_version_id, thumb_pos, unit_name) = match module_page_anchor(conn, page_id)? {
        Some((version_id, position, _module_id, module_name)) => {
            (version_id, position.max(0) as usize, module_name)
        }
        None => (String::new(), 0, String::new()),
    };
    Ok(Some(ModulePageMergeSide {
        id: page_id.to_string(),
        title,
        desc,
        created_ms,
        ref_count,
        containers,
        thumb_version_id,
        thumb_pos,
        unit_name,
    }))
}

/// The name of an index whose resolved pin board presents
/// this page entity, when one does — the canonical form of
/// the merge preview's live-pin verdict. Mirrors
/// `pinned_page_ids`' resolution walk, per index, so the
/// verdict can name its source; the merge's own guard uses
/// the set form and stays the authority.
fn module_page_pin_source(
    conn: &Connection,
    page_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<String>> {
    let indexes: Vec<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, name FROM module_indexes
             WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                               WHERE t.index_id=module_indexes.id)
             ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (index_id, name) in &indexes {
        let mut version_ids: Vec<String> = Vec::new();
        for entry in read_index_pins_resolved_for_language(conn, index_id, None, base_languages)? {
            if !version_ids.contains(&entry.version_id) {
                version_ids.push(entry.version_id);
            }
        }
        for version_id in &version_ids {
            let hit: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_references r
                 JOIN module_page_groups g ON g.id=r.group_id
                 JOIN module_language_contents l ON l.id=g.language_content_id
                 WHERE l.version_id=?1 AND r.page_id=?2)",
                params![version_id, page_id],
                |r| r.get(0),
            )?;
            if hit {
                return Ok(Some(name.clone()));
            }
        }
    }
    Ok(None)
}

/// The canonical page-merge confirmation's data (line VI):
/// both ids resolve through the merge chain first, and two
/// ids resolving to the same entity are refused here with
/// the reason the dialog would have shown.
pub fn module_page_merge_preview(
    conn: &Connection,
    a_id: &str,
    b_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<ModulePageMergePreview> {
    let a_resolved = resolve_page_merge_winner(conn, a_id)?;
    let b_resolved = resolve_page_merge_winner(conn, b_id)?;
    if a_resolved == b_resolved {
        return Err(rusqlite::Error::InvalidParameterName(
            "the two pages already resolve to one page entity".into(),
        ));
    }
    let a =
        module_page_merge_side(conn, &a_resolved)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let b =
        module_page_merge_side(conn, &b_resolved)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let default_winner = if a.ref_count != b.ref_count {
        if a.ref_count > b.ref_count {
            a.id.clone()
        } else {
            b.id.clone()
        }
    } else if a.created_ms != b.created_ms {
        if a.created_ms < b.created_ms {
            a.id.clone()
        } else {
            b.id.clone()
        }
    } else {
        a.id.clone()
    };
    let pinned_by = match module_page_pin_source(conn, &a.id, base_languages)? {
        Some(name) => Some(name),
        None => module_page_pin_source(conn, &b.id, base_languages)?,
    };
    Ok(ModulePageMergePreview {
        a,
        b,
        default_winner,
        pinned_by,
    })
}

/// Suspected same-page pairs over canonical page entities
/// (line VI, the loose-signal derivation of VG item 24):
/// entities with different content fingerprints sharing a
/// loose signal — the same normalized text fingerprint, or
/// the same loose fingerprint (the same slide modulo
/// serialization drift: a re-save). The legacy store's third
/// signal, thumbnail perceptual hashes, has no canonical
/// counterpart (no such column exists on canonical content
/// records) and is not carried over. A hint only — nothing
/// here merges or rewrites anything. Pairs are offered only
/// for live, unconsumed entities: a merge loser keeps its
/// content record, so the signal join alone would keep
/// offering already-merged pairs, and an entity with no
/// reference has no thumbnail anchor to show.
pub fn suspected_module_page_pairs(
    conn: &Connection,
) -> rusqlite::Result<Vec<ModuleSuspectedPair>> {
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let mut candidates: Vec<(String, String)> = Vec::new();
    // Equality on a stored loose-signal column (normalized
    // text, loose content). The column names come from this
    // fixed list, never from input.
    for col in ["text_fp", "loose_fp"] {
        let mut stmt = conn.prepare(&format!(
            "SELECT a.page_id, b.page_id FROM module_page_contents a
             JOIN module_page_contents b ON a.{col} = b.{col} AND a.page_id < b.page_id
             WHERE a.{col} <> '' AND a.fingerprint <> b.fingerprint
             ORDER BY a.page_id, b.page_id LIMIT 200"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (x, y) = row?;
            if seen.insert((x.clone(), y.clone())) {
                candidates.push((x, y));
            }
        }
    }
    let mut out = Vec::new();
    for (x, y) in candidates {
        let mut sides = Vec::new();
        for page_id in [&x, &y] {
            let consumed: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
                params![page_id],
                |r| r.get(0),
            )?;
            if consumed {
                sides.clear();
                break;
            }
            let title: Option<String> = conn
                .query_row(
                    "SELECT title FROM module_pages WHERE id=?1",
                    params![page_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(title) = title else {
                sides.clear();
                break;
            };
            let Some((version_id, position, module_id, _module_name)) =
                module_page_anchor(conn, page_id)?
            else {
                sides.clear();
                break;
            };
            sides.push(ModuleSuspectedPairSide {
                page_id: page_id.clone(),
                title,
                thumb_version_id: version_id,
                thumb_pos: position.max(0) as usize,
                module_id,
            });
        }
        if sides.len() == 2 {
            let b = sides.pop().unwrap();
            let a = sides.pop().unwrap();
            out.push(ModuleSuspectedPair { a, b });
        }
        if out.len() >= 50 {
            break;
        }
    }
    Ok(out)
}

/// The speaker notes (讲稿) recorded on a page entity's canonical
/// content record. `None` when the entity has no canonical content
/// record at all (record-less stock); `Some("")` when a record
/// exists but carries no notes.
pub fn page_notes_text(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT notes_text FROM module_page_contents WHERE page_id=?1",
        params![page_id], |r| r.get(0),
    ).optional()
}

/// Replace the speaker notes on a page entity's canonical content
/// record. Only an existing record is updated: a record is never
/// fabricated for a record-less entity. Returns whether a record
/// existed.
pub fn set_page_notes_text(conn: &Connection, page_id: &str, notes_text: &str) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE module_page_contents SET notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    Ok(changed > 0)
}

/// Move a page entity to a rebuilt content package after a
/// speaker-notes edit (design V2 §1.4): the entity row's
/// content pointer, the content record's three fingerprints
/// and the recorded notes move in one transaction, so no
/// reader can observe the new notes under the old fingerprint.
pub fn replace_page_notes(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    notes_text: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    // Revision ledger (line B1): the pre-edit state is
    // snapshotted before the entity moves, the new state
    // recorded after, in this same transaction.
    ensure_page_revision_baseline(&tx, page_id)?;
    tx.execute(
        "UPDATE module_pages SET content_hash=?2, updated_ms=?3 WHERE id=?1",
        params![page_id, content_hash, crate::auth::now_ms()],
    )?;
    set_page_content_full(&tx, page_id, content_hash, fingerprint, text_fp, loose_fp)?;
    tx.execute(
        "UPDATE module_page_contents SET notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    record_page_revision_after_edit(&tx, page_id, "notes")?;
    tx.commit()
}

/// Mark a page entity's fingerprints pending recompute (design
/// V2 §1.4, second option): an edit changed the content (the
/// speaker notes) but the stored package could not be rebuilt
/// to carry it, so the recorded fingerprints no longer
/// describe the content. They are blanked -- an empty
/// fingerprint never participates in exact reuse or in
/// whole-deck comparison -- while the edited notes are still
/// recorded. The next content edit through the canonical
/// chain recomputes all three from real bytes.
pub fn mark_page_fingerprint_pending(
    conn: &Connection,
    page_id: &str,
    notes_text: &str,
) -> rusqlite::Result<()> {
    // A record-less entity has nothing to mark (the
    // standing no-op); the revision ledger is not seeded
    // for a write that changes nothing.
    if page_notes_text(conn, page_id)?.is_none() {
        return Ok(());
    }
    ensure_page_revision_baseline(conn, page_id)?;
    conn.execute(
        "UPDATE module_page_contents SET fingerprint='', text_fp='', loose_fp='',
            notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    record_page_revision_after_edit(conn, page_id, "notes")?;
    Ok(())
}

/// Replace a page entity's content and metadata in one transaction:
/// the shared entity row and its canonical content record move
/// together, so every reference observes the same new content.
pub fn replace_page_content(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    ensure_page_revision_baseline(&tx, page_id)?;
    update_page(&tx, page_id, content_hash, title, description)?;
    set_page_content(&tx, page_id, content_hash, fingerprint)?;
    record_page_revision_after_edit(&tx, page_id, "edit")?;
    tx.commit()
}

/// Record a page entity's canonical content record with all
/// three content fingerprints written unconditionally. This
/// is the content-edit chain's writer (design V2 §1.3): the
/// caller recomputed every fingerprint from the very bytes
/// being stored, so there is nothing to preserve -- unlike
/// `set_page_content`, whose keep-on-empty fingerprint
/// semantic exists for writers that replace content bytes
/// without holding a recomputed fingerprint, and which must
/// therefore never be fed a content change that DID recompute
/// one (the stale-value divergence §1.3 forbids enters
/// through exactly that mix-up).
pub fn set_page_content_full(
    conn: &Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(page_id) DO UPDATE SET content_hash=excluded.content_hash,
             fingerprint=excluded.fingerprint, text_fp=excluded.text_fp,
             loose_fp=excluded.loose_fp, updated_ms=excluded.updated_ms",
        params![page_id, content_hash, fingerprint, text_fp, loose_fp, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// [`replace_page_content`] with the auxiliary signals: the
/// shared entity row and its canonical content record (all
/// three fingerprints) move together in one transaction.
/// This is the variant the Store content-edit entry uses,
/// because it recomputes every fingerprint from the stored
/// bytes (design V2 §1.3).
pub fn replace_page_content_full(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    ensure_page_revision_baseline(&tx, page_id)?;
    update_page(&tx, page_id, content_hash, title, description)?;
    set_page_content_full(&tx, page_id, content_hash, fingerprint, text_fp, loose_fp)?;
    record_page_revision_after_edit(&tx, page_id, "edit")?;
    tx.commit()
}

/// Add another use of an existing global page entity. Ordinary drag/drop and
/// module-version copying use this path; the source page is never cloned.
pub fn reference_page(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_reference_tx(&tx, version_id, language, page_id)?;
    tx.commit()?;
    Ok(page)
}

/// The transaction body of [`reference_page`]: one more use of
/// an existing global page entity, created on the caller's
/// transaction. Its established callers place the page by a
/// user gesture (drag/drop onto a group), so the reference is
/// born 'manual' (design V2 §5, amendment note 4). The import
/// commit phase, whose landing is caller-named or
/// detection-decided, calls the provenance variant below.
pub fn append_reference_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
) -> rusqlite::Result<Page> {
    append_reference_prov_tx(conn, version_id, language, page_id, "manual")
}

/// [`append_reference_tx`] with the landing provenance recorded
/// on the new reference (design V2 §5, line P5-6).
pub fn append_reference_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
    provenance: &str,
) -> rusqlite::Result<Page> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id], |r| r.get(0),
    )?;
    if !exists {
        // Explicit, showable wording (ruling 2026-12-21):
        // a cut/copy payload holds its page ids only in
        // client memory, so an entity that stood
        // unreferenced past the 30-second grace is gone by
        // paste time — that must read as a clear refusal,
        // never a bare no-rows failure or a silent skip.
        return Err(rusqlite::Error::InvalidParameterName(
            "页面已不存在（无引用超过 30 秒已被回收），无法粘贴或恢复引用".into(),
        ));
    }
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
    let reference_id = crate::auth::new_id("pref");
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![reference_id, group.id, page_id, position, crate::auth::now_ms(), provenance],
    )?;
    page_by_reference(conn, &reference_id)
}

/// Every live reference of one page entity, as (group language,
/// provenance) pairs in landing order: the fact base the import
/// language recheck reads (fingerprint port design §6.2, line
/// P5-6). Group language is the language the reference actually
/// stands in; provenance is how that landing was decided.
pub fn reference_group_languages(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT l.language, r.provenance FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE r.page_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=l.version_id)
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=l.version_id)
         ORDER BY r.created_ms, r.id",
    )?;
    let rows = stmt.query_map(params![page_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    rows.collect()
}

pub(crate) fn page_by_reference(conn: &Connection, reference_id: &str) -> rusqlite::Result<Page> {
    conn.query_row(
        "SELECT p.id,r.id,r.group_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance,
                (SELECT COUNT(*) FROM module_page_references x WHERE x.page_id=p.id)
         FROM module_pages p JOIN module_page_references r ON r.page_id=p.id
         LEFT JOIN module_page_contents c ON c.page_id=p.id
         WHERE r.id=?1",
        params![reference_id],
        |r| Ok(Page {
            id: r.get(0)?, reference_id: r.get(1)?, group_id: r.get(2)?, position: r.get(3)?,
            content_hash: r.get(4)?, title: r.get(5)?, description: r.get(6)?, notes_text: r.get(7)?,
            fingerprint: r.get(8)?, text_fp: r.get(9)?, loose_fp: r.get(10)?, provenance: r.get(11)?,
            reference_count: r.get(12)?,
        }),
    )
}

/// The address one page reference stands at — (version,
/// language group, position) — or None when the reference
/// no longer exists. The inverse of the client's
/// version:slot registration: a page-reference clipboard
/// payload landing on a page wall that addresses pages by
/// (version, slot) (the showroom deck's working order,
/// old-tail T1) resolves each reference back to its
/// standing address through this read; the entity itself
/// is never copied.
pub(crate) fn page_reference_address(
    conn: &Connection,
    reference_id: &str,
) -> rusqlite::Result<Option<(String, String, i64)>> {
    conn.query_row(
        "SELECT l.version_id, l.language, r.position
         FROM module_page_references r
         JOIN module_page_groups g ON g.id = r.group_id
         JOIN module_language_contents l ON l.id = g.language_content_id
         WHERE r.id = ?1",
        params![reference_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(other),
    })
}
