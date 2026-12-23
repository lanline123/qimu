//! Page revision layer (line B1, 2026-12-19; provenance:
//! 我方新增 — the original product has no per-page revision
//! record, and the canonical model deliberately made the
//! page entity a single shared row edited in place).
//!
//! The page entity keeps its identity forever; this layer
//! only adds a lightweight ledger beside it
//! (`module_page_revisions`, schema 23): every content state
//! the entity has stood in is one row — revision number,
//! content hash, the three content fingerprints, title /
//! description / speaker notes, when it was recorded, what
//! produced it (`source`), and its standing:
//!
//! * `current` — the state the entity presents now. Exactly
//!   one per page (partial unique index).
//! * `pending_publish` — a saved edit that does NOT touch
//!   the entity: every reference, formal versions included,
//!   keeps presenting the current state until a publish
//!   action applies it. At most one per page; saving a
//!   newer pending revision demotes the older one to
//!   `history`, never deletes it.
//! * `history` — a superseded state. Rows are never deleted
//!   by this layer; restoring one applies its snapshot and
//!   records that restore as a NEW revision, so the history
//!   only ever grows.
//!
//! Editing a shared page gains a scope choice
//! ([`PageEditScope`]); the default is the standing
//! behaviour, unchanged:
//!
//! * `update_all` (default) — replace the shared entity in
//!   place; every referencing version observes the new
//!   content (handover §6.3). A pending revision standing
//!   at that moment is superseded into `history`: it was
//!   written against the older current state, and letting a
//!   later publish apply it would silently regress this
//!   newer edit.
//! * `current_position_only` — the one named reference is
//!   repointed to a brand-new page entity carrying the
//!   edited content; the original entity and every other
//!   reference stand untouched. This is the isolation
//!   seat: a draft-side overwrite can fork away from the
//!   formal versions sharing the page instead of writing
//!   through them.
//! * `pending_publish` — the edit is recorded as the
//!   pending revision and nothing presents it yet.
//!
//! Publish actions apply pending revisions: formalizing a
//! draft (`formalize_version`) applies the pending
//! revisions of that version's pages in the same
//! transaction, and freezing an index pin board
//! (`set_index_pins`, the index publish) applies those of
//! the resolved versions' pages. The submission landing's
//! exact-number formalize and pin freeze deliberately do
//! NOT: they reproduce a state reviewers already saw.
//!
//! Recording is lazy-baseline: a page born before this
//! layer (or never edited since) has no rows until its
//! first recorded edit or its first revision listing,
//! which snapshots the standing state as revision 1
//! (`source = "baseline"`). Edit paths therefore call
//! [`ensure_page_revision_baseline`] BEFORE mutating the
//! entity and [`record_page_revision_after_edit`] after,
//! inside the same transaction, so the pre-edit state is
//! always in the ledger before it stops being current.
//!
//! The ledger lives and dies with the entity row
//! (`ON DELETE CASCADE`): the storage layer's orphan
//! reclamation removes both, exactly as it removes the
//! canonical content record. Revision content hashes join
//! the file-GC mark set (`store_gc`), so a history or
//! pending state's bytes are never swept while the row
//! naming them stands.

use super::*;

/// A revision row's standing. Wire form is the stored
/// string: `current` / `pending_publish` / `history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageRevisionStatus {
    Current,
    PendingPublish,
    History,
}

impl PageRevisionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::PendingPublish => "pending_publish",
            Self::History => "history",
        }
    }

    fn parse(raw: &str) -> rusqlite::Result<Self> {
        match raw {
            "current" => Ok(Self::Current),
            "pending_publish" => Ok(Self::PendingPublish),
            "history" => Ok(Self::History),
            other => Err(rusqlite::Error::InvalidParameterName(format!(
                "unknown page revision status {other:?}"
            ))),
        }
    }
}

/// The scope choice offered when editing a shared page
/// (line B1). `UpdateAll` is the default and the standing
/// behaviour; the other two are new options that leave the
/// shared entity — and therefore every formal version
/// referencing it — untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageEditScope {
    /// Replace the shared entity in place; all references
    /// observe the edit (the pre-B1 behaviour).
    #[default]
    UpdateAll,
    /// Fork: only the named reference moves, onto a new
    /// page entity carrying the edited content.
    CurrentPositionOnly,
    /// Record the edit as the pending-publish revision;
    /// nothing presents it until a publish action applies
    /// it.
    PendingPublish,
}

impl PageEditScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UpdateAll => "update_all",
            Self::CurrentPositionOnly => "current_position_only",
            Self::PendingPublish => "pending_publish",
        }
    }
}

/// One content state of a page entity: everything a
/// revision row snapshots and everything applying a
/// revision writes back. `has_content_record` distinguishes
/// an entity the canonical model owns content for from
/// record-less stock, so applying a snapshot restores that
/// distinction instead of fabricating a content record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageContentSnapshot {
    pub content_hash: String,
    pub fingerprint: String,
    pub text_fp: String,
    pub loose_fp: String,
    pub title: String,
    pub description: String,
    pub notes_text: String,
    pub has_content_record: bool,
}

/// One row of the revision ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRevision {
    pub id: String,
    pub page_id: String,
    /// Per-page sequence, 1-based, never reused.
    pub revision_no: i64,
    pub status: PageRevisionStatus,
    /// What produced this state: `baseline` (the lazy
    /// first snapshot), `edit`, `editor_deck`, `metadata`,
    /// `notes`, `media_compress`, `pending`, `fork`,
    /// `restore`, or a caller-named source.
    pub source: String,
    pub snapshot: PageContentSnapshot,
    /// Set when this revision was born by restoring an
    /// older one: the restored row's id. The restored row
    /// itself stays in the ledger untouched.
    pub restored_from_revision_id: Option<String>,
    pub created_ms: i64,
}

/// The landed result of one scoped page edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageEditOutcome {
    /// The entity that now carries the edit: the original
    /// page for `update_all` / `pending_publish`, the new
    /// forked entity for `current_position_only`.
    pub page_id: String,
    /// The reference the edit was addressed through, when
    /// one was named.
    pub reference_id: Option<String>,
    pub scope: PageEditScope,
    /// The revision the edit recorded: the new `current`
    /// row, the `pending_publish` row, or the forked
    /// entity's baseline row.
    pub revision: PageRevision,
}

const REVISION_COLUMNS: &str = "id,page_id,revision_no,status,source,content_hash,fingerprint,\
    text_fp,loose_fp,title,description,notes_text,has_content_record,\
    restored_from_revision_id,created_ms";

fn revision_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PageRevision> {
    Ok(PageRevision {
        id: r.get(0)?,
        page_id: r.get(1)?,
        revision_no: r.get(2)?,
        status: PageRevisionStatus::parse(&r.get::<_, String>(3)?)?,
        source: r.get(4)?,
        snapshot: PageContentSnapshot {
            content_hash: r.get(5)?,
            fingerprint: r.get(6)?,
            text_fp: r.get(7)?,
            loose_fp: r.get(8)?,
            title: r.get(9)?,
            description: r.get(10)?,
            notes_text: r.get(11)?,
            has_content_record: r.get::<_, i64>(12)? != 0,
        },
        restored_from_revision_id: r.get(13)?,
        created_ms: r.get(14)?,
    })
}

/// The entity's standing content state, as a snapshot.
/// `QueryReturnedNoRows` when the entity does not exist.
pub fn page_content_snapshot(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<PageContentSnapshot> {
    conn.query_row(
        "SELECT p.content_hash,p.title,p.description,
                c.content_hash,c.fingerprint,c.text_fp,c.loose_fp,c.notes_text
         FROM module_pages p
         LEFT JOIN module_page_contents c ON c.page_id=p.id
         WHERE p.id=?1",
        params![page_id],
        |r| {
            let record_hash: Option<String> = r.get(3)?;
            Ok(PageContentSnapshot {
                // The content record's hash is the canonical
                // pointer when a record stands; the entity
                // row's is the only one record-less stock has.
                content_hash: record_hash
                    .clone()
                    .unwrap_or_else(|| r.get::<_, String>(0).unwrap_or_default()),
                fingerprint: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                text_fp: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                loose_fp: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                title: r.get(1)?,
                description: r.get(2)?,
                notes_text: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                has_content_record: record_hash.is_some(),
            })
        },
    )
}

fn insert_revision(
    conn: &Connection,
    page_id: &str,
    snapshot: &PageContentSnapshot,
    status: PageRevisionStatus,
    source: &str,
    restored_from_revision_id: Option<&str>,
) -> rusqlite::Result<PageRevision> {
    let revision_no: i64 = conn.query_row(
        "SELECT COALESCE(MAX(revision_no)+1,1) FROM module_page_revisions WHERE page_id=?1",
        params![page_id],
        |r| r.get(0),
    )?;
    let revision = PageRevision {
        id: crate::auth::new_id("prev"),
        page_id: page_id.to_string(),
        revision_no,
        status,
        source: source.to_string(),
        snapshot: snapshot.clone(),
        restored_from_revision_id: restored_from_revision_id.map(str::to_string),
        created_ms: crate::auth::now_ms(),
    };
    conn.execute(
        "INSERT INTO module_page_revisions(id,page_id,revision_no,status,source,content_hash,
            fingerprint,text_fp,loose_fp,title,description,notes_text,has_content_record,
            restored_from_revision_id,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![
            revision.id,
            revision.page_id,
            revision.revision_no,
            revision.status.as_str(),
            revision.source,
            revision.snapshot.content_hash,
            revision.snapshot.fingerprint,
            revision.snapshot.text_fp,
            revision.snapshot.loose_fp,
            revision.snapshot.title,
            revision.snapshot.description,
            revision.snapshot.notes_text,
            revision.snapshot.has_content_record as i64,
            revision.restored_from_revision_id,
            revision.created_ms,
        ],
    )?;
    Ok(revision)
}

fn revision_with_status(
    conn: &Connection,
    page_id: &str,
    status: PageRevisionStatus,
) -> rusqlite::Result<Option<PageRevision>> {
    conn.query_row(
        &format!(
            "SELECT {REVISION_COLUMNS} FROM module_page_revisions
             WHERE page_id=?1 AND status=?2 ORDER BY revision_no DESC LIMIT 1"
        ),
        params![page_id, status.as_str()],
        revision_from_row,
    )
    .optional()
}

/// Snapshot the entity's standing state as revision 1 when
/// the ledger holds nothing for it yet (the lazy baseline);
/// otherwise return the standing `current` row. Edit paths
/// call this BEFORE mutating the entity, in the same
/// transaction, so the state being replaced is in the
/// ledger before it stops being current.
pub fn ensure_page_revision_baseline(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<PageRevision> {
    seed_page_revision_baseline(conn, page_id, "baseline")
}

/// [`ensure_page_revision_baseline`] with the source the
/// seeded row names — for a forked entity, whose first
/// state was born by the fork rather than discovered
/// standing (the editor deck save's copy-on-write fork,
/// line A2, recording through this layer).
pub(crate) fn seed_page_revision_baseline(
    conn: &Connection,
    page_id: &str,
    source: &str,
) -> rusqlite::Result<PageRevision> {
    if let Some(current) = revision_with_status(conn, page_id, PageRevisionStatus::Current)? {
        return Ok(current);
    }
    let any: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_page_revisions WHERE page_id=?1)",
        params![page_id],
        |r| r.get(0),
    )?;
    if any {
        // Rows exist but none stands current: the ledger's
        // invariants say this cannot happen (every demotion
        // pairs with an insertion in one transaction), so
        // refuse rather than guess a current state.
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "page {page_id} has revisions but no current revision"
        )));
    }
    let snapshot = page_content_snapshot(conn, page_id)?;
    insert_revision(
        conn,
        page_id,
        &snapshot,
        PageRevisionStatus::Current,
        source,
        None,
    )
}

/// Record the entity's just-mutated state as the new
/// `current` revision: the previous current and any
/// standing pending revision demote to `history` (a
/// pending written against the older state must not
/// regress this newer edit at publish time). A mutation
/// that lands on the identical snapshot records nothing
/// and returns the standing current row. The caller must
/// have ensured the baseline before mutating.
pub fn record_page_revision_after_edit(
    conn: &Connection,
    page_id: &str,
    source: &str,
) -> rusqlite::Result<PageRevision> {
    let snapshot = page_content_snapshot(conn, page_id)?;
    if let Some(current) = revision_with_status(conn, page_id, PageRevisionStatus::Current)? {
        if current.snapshot == snapshot {
            return Ok(current);
        }
    }
    conn.execute(
        "UPDATE module_page_revisions SET status='history'
         WHERE page_id=?1 AND status IN ('current','pending_publish')",
        params![page_id],
    )?;
    insert_revision(
        conn,
        page_id,
        &snapshot,
        PageRevisionStatus::Current,
        source,
        None,
    )
}

/// Every revision of one page, newest first. Listing a
/// page with an empty ledger snapshots its standing state
/// as the baseline first, so the face always has the
/// current state to show.
pub fn list_page_revisions(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Vec<PageRevision>> {
    ensure_page_revision_baseline(conn, page_id)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {REVISION_COLUMNS} FROM module_page_revisions
         WHERE page_id=?1 ORDER BY revision_no DESC"
    ))?;
    let rows = stmt.query_map(params![page_id], revision_from_row)?;
    rows.collect()
}

/// One revision by its row id.
pub fn get_page_revision(
    conn: &Connection,
    revision_id: &str,
) -> rusqlite::Result<Option<PageRevision>> {
    conn.query_row(
        &format!("SELECT {REVISION_COLUMNS} FROM module_page_revisions WHERE id=?1"),
        params![revision_id],
        revision_from_row,
    )
    .optional()
}

/// Write a snapshot onto the entity row and its canonical
/// content record, in the caller's transaction. A snapshot
/// taken from record-less stock removes a content record
/// the entity gained since, restoring the exact standing
/// the snapshot captured.
fn apply_snapshot_to_entity(
    conn: &Connection,
    page_id: &str,
    snapshot: &PageContentSnapshot,
) -> rusqlite::Result<()> {
    update_page(
        conn,
        page_id,
        &snapshot.content_hash,
        &snapshot.title,
        &snapshot.description,
    )?;
    if snapshot.has_content_record {
        set_page_content_full(
            conn,
            page_id,
            &snapshot.content_hash,
            &snapshot.fingerprint,
            &snapshot.text_fp,
            &snapshot.loose_fp,
        )?;
        set_page_notes_text(conn, page_id, &snapshot.notes_text)?;
    } else {
        conn.execute(
            "DELETE FROM module_page_contents WHERE page_id=?1",
            params![page_id],
        )?;
    }
    Ok(())
}

fn save_pending_page_revision_tx(
    conn: &Connection,
    page_id: &str,
    snapshot: &PageContentSnapshot,
    source: &str,
) -> rusqlite::Result<PageRevision> {
    let current = ensure_page_revision_baseline(conn, page_id)?;
    if current.snapshot == *snapshot {
        // Saving the standing state as pending would publish
        // nothing; the current row already names it.
        return Ok(current);
    }
    if let Some(pending) =
        revision_with_status(conn, page_id, PageRevisionStatus::PendingPublish)?
    {
        if pending.snapshot == *snapshot {
            return Ok(pending);
        }
        // The older pending is superseded, not deleted: it
        // stays viewable and restorable as history.
        conn.execute(
            "UPDATE module_page_revisions SET status='history' WHERE id=?1",
            params![pending.id],
        )?;
    }
    insert_revision(
        conn,
        page_id,
        snapshot,
        PageRevisionStatus::PendingPublish,
        source,
        None,
    )
}

/// Save an edit as the page's pending-publish revision.
/// The entity is not touched: every reference keeps
/// presenting the current state until a publish action
/// applies the pending revision.
pub fn save_pending_page_revision(
    conn: &mut Connection,
    page_id: &str,
    snapshot: &PageContentSnapshot,
    source: &str,
) -> rusqlite::Result<PageRevision> {
    let tx = conn.transaction()?;
    let revision = save_pending_page_revision_tx(&tx, page_id, snapshot, source)?;
    tx.commit()?;
    Ok(revision)
}

/// Restore one revision: its snapshot becomes the entity's
/// standing state, recorded as a NEW current revision
/// naming the restored row. The previous current and any
/// pending revision demote to `history`; no row is ever
/// deleted, so a restore is itself undoable by restoring
/// the state it replaced. Restoring the pending revision
/// applies it immediately (the explicit act the publish
/// gate was waiting for, taken by hand).
pub fn restore_page_revision(
    conn: &mut Connection,
    page_id: &str,
    revision_id: &str,
    source: &str,
) -> rusqlite::Result<PageRevision> {
    let tx = conn.transaction()?;
    ensure_page_revision_baseline(&tx, page_id)?;
    let target = get_page_revision(&tx, revision_id)?
        .filter(|r| r.page_id == page_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    apply_snapshot_to_entity(&tx, page_id, &target.snapshot)?;
    tx.execute(
        "UPDATE module_page_revisions SET status='history'
         WHERE page_id=?1 AND status IN ('current','pending_publish')",
        params![page_id],
    )?;
    let revision = insert_revision(
        &tx,
        page_id,
        &target.snapshot,
        PageRevisionStatus::Current,
        source,
        Some(&target.id),
    )?;
    tx.commit()?;
    Ok(revision)
}

/// Edit one page under a scope choice, in one transaction.
/// `reference_id` names the position the edit was made
/// from; it is required for `current_position_only` (the
/// one reference that forks) and recorded on the outcome
/// otherwise. The snapshot is the edit's full resulting
/// content state — the caller recomputed the fingerprints
/// from the bytes it stored, exactly as the standing
/// content-edit chain requires.
pub fn edit_page_with_scope(
    conn: &mut Connection,
    page_id: &str,
    reference_id: Option<&str>,
    scope: PageEditScope,
    snapshot: &PageContentSnapshot,
    source: &str,
) -> rusqlite::Result<PageEditOutcome> {
    let tx = conn.transaction()?;
    // The pre-edit state enters the ledger first, whichever
    // scope follows: update-all replaces it, pending stands
    // beside it, and a fork leaves it as the original's
    // current state.
    ensure_page_revision_baseline(&tx, page_id)?;
    let outcome = match scope {
        PageEditScope::UpdateAll => {
            apply_snapshot_to_entity(&tx, page_id, snapshot)?;
            let revision = record_page_revision_after_edit(&tx, page_id, source)?;
            PageEditOutcome {
                page_id: page_id.to_string(),
                reference_id: reference_id.map(str::to_string),
                scope,
                revision,
            }
        }
        PageEditScope::PendingPublish => {
            let revision = save_pending_page_revision_tx(&tx, page_id, snapshot, source)?;
            PageEditOutcome {
                page_id: page_id.to_string(),
                reference_id: reference_id.map(str::to_string),
                scope,
                revision,
            }
        }
        PageEditScope::CurrentPositionOnly => {
            let reference_id = reference_id.ok_or_else(|| {
                rusqlite::Error::InvalidParameterName(
                    "current-position-only edit requires the reference being edited".into(),
                )
            })?;
            let referenced_page: Option<String> = tx
                .query_row(
                    "SELECT page_id FROM module_page_references WHERE id=?1",
                    params![reference_id],
                    |r| r.get(0),
                )
                .optional()?;
            match referenced_page {
                Some(owner) if owner == page_id => {}
                Some(_) => {
                    return Err(rusqlite::Error::InvalidParameterName(format!(
                        "reference {reference_id} does not reference page {page_id}"
                    )));
                }
                None => return Err(rusqlite::Error::QueryReturnedNoRows),
            }
            // Forking repoints this reference at a new entity,
            // breaking the page identity a single-page entry
            // names; refuse while one stands (M1).
            guard_single_page_sources(
                &tx, None, None, std::slice::from_ref(&reference_id.to_string()),
            )?;
            // The fork: a new entity born carrying the edited
            // content, its own baseline revision naming the
            // fork, and the one reference repointed at it.
            // The original entity, its ledger and every other
            // reference stand exactly as they were.
            let fork_id = crate::auth::new_id("page");
            let now = crate::auth::now_ms();
            tx.execute(
                "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
                 VALUES(?1,?2,?3,?4,?5,?5)",
                params![
                    fork_id,
                    snapshot.content_hash,
                    snapshot.title,
                    snapshot.description,
                    now
                ],
            )?;
            if snapshot.has_content_record {
                tx.execute(
                    "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                     VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        fork_id,
                        snapshot.content_hash,
                        snapshot.fingerprint,
                        snapshot.text_fp,
                        snapshot.loose_fp,
                        snapshot.notes_text,
                        now
                    ],
                )?;
            }
            let revision = insert_revision(
                &tx,
                &fork_id,
                snapshot,
                PageRevisionStatus::Current,
                source,
                None,
            )?;
            tx.execute(
                "UPDATE module_page_references SET page_id=?2 WHERE id=?1",
                params![reference_id, fork_id],
            )?;
            PageEditOutcome {
                page_id: fork_id,
                reference_id: Some(reference_id.to_string()),
                scope,
                revision,
            }
        }
    };
    tx.commit()?;
    Ok(outcome)
}

/// Apply one page's pending revision, when it stands: the
/// entity takes the pending snapshot, the previous current
/// demotes to `history`, and the pending row itself becomes
/// `current` — it keeps its revision number, which is
/// always the newest, because any newer current edit would
/// have superseded it into history first.
fn publish_pending_page_revision_tx(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<bool> {
    let Some(pending) =
        revision_with_status(conn, page_id, PageRevisionStatus::PendingPublish)?
    else {
        return Ok(false);
    };
    apply_snapshot_to_entity(conn, page_id, &pending.snapshot)?;
    conn.execute(
        "UPDATE module_page_revisions SET status='history'
         WHERE page_id=?1 AND status='current'",
        params![page_id],
    )?;
    conn.execute(
        "UPDATE module_page_revisions SET status='current' WHERE id=?1",
        params![pending.id],
    )?;
    Ok(true)
}

/// Apply the pending revisions of every page one version
/// references (all its language groups), in the caller's
/// transaction. This is the publish action's half of the
/// pending contract; `formalize_version` runs it in the
/// formalizing transaction. Returns how many pages had a
/// pending revision applied.
pub(crate) fn publish_pending_page_revisions_for_version_tx(
    conn: &Connection,
    version_id: &str,
) -> rusqlite::Result<usize> {
    let page_ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1 ORDER BY r.page_id",
        )?;
        let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut applied = 0;
    for page_id in &page_ids {
        if publish_pending_page_revision_tx(conn, page_id)? {
            applied += 1;
        }
    }
    Ok(applied)
}

/// [`publish_pending_page_revisions_for_version_tx`] over
/// several versions at once (the index publish: every
/// resolved version's pages), deduplicated by page.
pub(crate) fn publish_pending_page_revisions_for_versions_tx(
    conn: &Connection,
    version_ids: &[String],
) -> rusqlite::Result<usize> {
    let mut seen: Vec<String> = Vec::new();
    let mut applied = 0;
    for version_id in version_ids {
        let page_ids: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT r.page_id FROM module_page_references r
                 JOIN module_page_groups g ON g.id=r.group_id
                 JOIN module_language_contents l ON l.id=g.language_content_id
                 WHERE l.version_id=?1 ORDER BY r.page_id",
            )?;
            let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for page_id in page_ids {
            if seen.contains(&page_id) {
                continue;
            }
            seen.push(page_id.clone());
            if publish_pending_page_revision_tx(conn, &page_id)? {
                applied += 1;
            }
        }
    }
    Ok(applied)
}

/// Apply the pending revisions of one version's pages as
/// its own transaction — the explicit publish seat for
/// callers whose publish action is not formalize / pin.
pub fn publish_pending_page_revisions_for_version(
    conn: &mut Connection,
    version_id: &str,
) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let applied = publish_pending_page_revisions_for_version_tx(&tx, version_id)?;
    tx.commit()?;
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(hash: &str, title: &str) -> PageContentSnapshot {
        PageContentSnapshot {
            content_hash: hash.to_string(),
            fingerprint: format!("fp-{hash}"),
            text_fp: String::new(),
            loose_fp: String::new(),
            title: title.to_string(),
            description: String::new(),
            notes_text: String::new(),
            has_content_record: true,
        }
    }

    /// One page shared by a draft of module A and a formal
    /// version of module B — the shared-entity shape the
    /// three scopes exist for.
    struct Shared {
        conn: Connection,
        draft_id: String,
        formal_id: String,
        page: Page,
        formal_page: Page,
    }

    fn shared_page() -> Shared {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module_a = create_module(&conn, "A", "").unwrap();
        let draft = create_version(&conn, &module_a.id, VersionKind::Draft, None).unwrap();
        let page = append_page_with_content_full(
            &mut conn,
            &draft.id,
            "zh",
            "hash-1",
            "fp-hash-1",
            "",
            "",
            "原标题",
            "",
            "",
        )
        .unwrap();
        let module_b = create_module(&conn, "B", "").unwrap();
        let b_draft = create_version(&conn, &module_b.id, VersionKind::Draft, None).unwrap();
        let formal_page = reference_page(&mut conn, &b_draft.id, "zh", &page.id).unwrap();
        let formal = formalize_version(&mut conn, &b_draft.id, Increment::Minor).unwrap();
        Shared {
            conn,
            draft_id: draft.id,
            formal_id: formal.id,
            page,
            formal_page,
        }
    }

    fn shown_hash(conn: &Connection, version_id: &str) -> String {
        list_pages(conn, version_id, "zh").unwrap()[0]
            .content_hash
            .clone()
    }

    #[test]
    fn pending_revision_does_not_touch_formal_until_publish() {
        let mut s = shared_page();
        let outcome = edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            Some(&s.page.reference_id),
            PageEditScope::PendingPublish,
            &snapshot("hash-2", "待发布标题"),
            "pending",
        )
        .unwrap();
        assert_eq!(outcome.revision.status, PageRevisionStatus::PendingPublish);
        assert_eq!(outcome.revision.revision_no, 2);
        // Neither the draft nor the formal version presents
        // the pending state.
        assert_eq!(shown_hash(&s.conn, &s.draft_id), "hash-1");
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-1");
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].status, PageRevisionStatus::PendingPublish);
        assert_eq!(revisions[1].status, PageRevisionStatus::Current);
        assert_eq!(revisions[1].source, "baseline");

        // The publish action — formalizing the draft —
        // applies it in the same transaction.
        formalize_version(&mut s.conn, &s.draft_id, Increment::Minor).unwrap();
        assert_eq!(shown_hash(&s.conn, &s.draft_id), "hash-2");
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-2");
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 2, "publish promotes, never deletes");
        assert_eq!(revisions[0].status, PageRevisionStatus::Current);
        assert_eq!(revisions[0].revision_no, 2);
        assert_eq!(revisions[1].status, PageRevisionStatus::History);
    }

    #[test]
    fn index_pin_publish_applies_pending_revision() {
        let mut s = shared_page();
        edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::PendingPublish,
            &snapshot("hash-2", "待发布标题"),
            "pending",
        )
        .unwrap();
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-1");
        let index_id = create_index(&mut s.conn, "Idx").unwrap();
        let commit = commit_index_entries(
            &mut s.conn,
            &index_id,
            "main",
            "tester",
            "c1",
            &[ModuleIndexEntry {
                version_id: s.formal_id.clone(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            }],
        )
        .unwrap();
        set_index_pins(&mut s.conn, &index_id, &commit, &[]).unwrap();
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-2");
    }

    #[test]
    fn three_scopes_have_distinct_semantics() {
        let mut s = shared_page();
        // Default scope: the standing shared edit.
        assert_eq!(PageEditScope::default(), PageEditScope::UpdateAll);
        let outcome = edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            Some(&s.page.reference_id),
            PageEditScope::UpdateAll,
            &snapshot("hash-2", "全更新"),
            "edit",
        )
        .unwrap();
        assert_eq!(outcome.page_id, s.page.id);
        assert_eq!(shown_hash(&s.conn, &s.draft_id), "hash-2");
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-2");
        assert_eq!(outcome.revision.revision_no, 2);
        assert_eq!(outcome.revision.status, PageRevisionStatus::Current);

        // Current position only: the draft's reference forks
        // onto a new entity; the formal version and the
        // original entity stand untouched.
        let outcome = edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            Some(&s.page.reference_id),
            PageEditScope::CurrentPositionOnly,
            &snapshot("hash-3", "仅此处"),
            "fork",
        )
        .unwrap();
        assert_ne!(outcome.page_id, s.page.id);
        assert_eq!(outcome.revision.page_id, outcome.page_id);
        assert_eq!(outcome.revision.revision_no, 1);
        let draft_pages = list_pages(&s.conn, &s.draft_id, "zh").unwrap();
        assert_eq!(draft_pages[0].id, outcome.page_id);
        assert_eq!(draft_pages[0].content_hash, "hash-3");
        assert_eq!(
            draft_pages[0].reference_id, s.page.reference_id,
            "the reference identity survives the fork"
        );
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-2");
        assert_eq!(
            page_content_snapshot(&s.conn, &s.page.id)
                .unwrap()
                .content_hash,
            "hash-2",
            "the original entity is untouched by the fork"
        );

        // The fork scope refuses to guess its position.
        assert!(edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::CurrentPositionOnly,
            &snapshot("hash-4", "无位置"),
            "fork",
        )
        .is_err());
        assert!(edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            Some(&s.formal_page.reference_id),
            PageEditScope::CurrentPositionOnly,
            &snapshot("hash-4", "错位置"),
            "fork",
        )
        .is_ok());
        // ^ the formal reference DOES reference the original
        // entity, so forking from it is legitimate; it is
        // the draft reference above that no longer does.
        assert!(edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            Some(&s.page.reference_id),
            PageEditScope::CurrentPositionOnly,
            &snapshot("hash-5", "已分叉"),
            "fork",
        )
        .is_err());
    }

    #[test]
    fn restore_generates_a_new_revision_and_keeps_history() {
        let mut s = shared_page();
        edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::UpdateAll,
            &snapshot("hash-2", "第二版"),
            "edit",
        )
        .unwrap();
        edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::UpdateAll,
            &snapshot("hash-3", "第三版"),
            "edit",
        )
        .unwrap();
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 3);
        let baseline = revisions.last().unwrap().clone();
        assert_eq!(baseline.snapshot.content_hash, "hash-1");

        let restored =
            restore_page_revision(&mut s.conn, &s.page.id, &baseline.id, "restore").unwrap();
        assert_eq!(restored.revision_no, 4, "restore is a new revision");
        assert_eq!(restored.status, PageRevisionStatus::Current);
        assert_eq!(
            restored.restored_from_revision_id.as_deref(),
            Some(baseline.id.as_str())
        );
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-1");

        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 4, "history only grows");
        assert_eq!(
            revisions
                .iter()
                .filter(|r| r.status == PageRevisionStatus::Current)
                .count(),
            1
        );
        // The state the restore replaced is itself
        // restorable: restore is undoable.
        let third = revisions
            .iter()
            .find(|r| r.snapshot.content_hash == "hash-3")
            .unwrap()
            .clone();
        assert_eq!(third.status, PageRevisionStatus::History);
        restore_page_revision(&mut s.conn, &s.page.id, &third.id, "restore").unwrap();
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-3");
        assert_eq!(list_page_revisions(&s.conn, &s.page.id).unwrap().len(), 5);
    }

    #[test]
    fn newer_edits_supersede_a_standing_pending_revision() {
        let mut s = shared_page();
        save_pending_page_revision(
            &mut s.conn,
            &s.page.id,
            &snapshot("hash-2", "待发布一"),
            "pending",
        )
        .unwrap();
        save_pending_page_revision(
            &mut s.conn,
            &s.page.id,
            &snapshot("hash-3", "待发布二"),
            "pending",
        )
        .unwrap();
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 3);
        assert_eq!(
            revisions
                .iter()
                .filter(|r| r.status == PageRevisionStatus::PendingPublish)
                .count(),
            1,
            "at most one pending stands"
        );
        assert_eq!(revisions[0].snapshot.content_hash, "hash-3");

        // A newer update-all edit supersedes the pending
        // written against the older state: publishing must
        // not regress it.
        edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::UpdateAll,
            &snapshot("hash-4", "更新"),
            "edit",
        )
        .unwrap();
        formalize_version(&mut s.conn, &s.draft_id, Increment::Minor).unwrap();
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-4");
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert!(revisions
            .iter()
            .all(|r| r.status != PageRevisionStatus::PendingPublish));
        assert_eq!(revisions.len(), 4, "superseded rows stay as history");
    }

    #[test]
    fn baseline_is_lazy_and_identical_edits_record_nothing() {
        let mut s = shared_page();
        // Listing seeds the baseline from the standing state.
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].source, "baseline");
        assert_eq!(revisions[0].snapshot.content_hash, "hash-1");
        // An edit landing on the identical snapshot is a
        // no-op in the ledger.
        let outcome = edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::UpdateAll,
            &snapshot("hash-1", "原标题"),
            "edit",
        )
        .unwrap();
        assert_eq!(outcome.revision.revision_no, 1);
        assert_eq!(list_page_revisions(&s.conn, &s.page.id).unwrap().len(), 1);
        // Saving the standing state as pending is likewise
        // a no-op: there is nothing to publish.
        let outcome = edit_page_with_scope(
            &mut s.conn,
            &s.page.id,
            None,
            PageEditScope::PendingPublish,
            &snapshot("hash-1", "原标题"),
            "pending",
        )
        .unwrap();
        assert_eq!(outcome.revision.status, PageRevisionStatus::Current);
        assert_eq!(list_page_revisions(&s.conn, &s.page.id).unwrap().len(), 1);
    }

    #[test]
    fn standing_edit_paths_record_revisions() {
        let mut s = shared_page();
        // The pre-B1 content replace keeps its semantics and
        // gains the ledger: baseline + the edit.
        replace_page_content_full(
            &mut s.conn,
            &s.page.id,
            "hash-2",
            "fp-hash-2",
            "",
            "",
            "替换后",
            "",
        )
        .unwrap();
        assert_eq!(shown_hash(&s.conn, &s.formal_id), "hash-2");
        let revisions = list_page_revisions(&s.conn, &s.page.id).unwrap();
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].source, "edit");
        assert_eq!(revisions[0].snapshot.content_hash, "hash-2");
        assert_eq!(revisions[1].source, "baseline");
        assert_eq!(revisions[1].snapshot.content_hash, "hash-1");
    }
}
