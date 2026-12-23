//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Read the current branch head. A branch without a commit returns None.
pub fn get_index_branch_head(
    conn: &Connection,
    index_id: &str,
    branch: &str,
) -> rusqlite::Result<Option<String>> {
    let head: Option<Option<String>> = conn.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id, branch],
        |r| r.get(0),
    ).optional()?;
    head.ok_or(rusqlite::Error::QueryReturnedNoRows).map(|value| value)
}

/// Read immutable commit metadata.
pub fn get_index_commit(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Option<ModuleIndexCommit>> {
    conn.query_row(
        "SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
         FROM module_index_commits WHERE id=?1",
        params![commit_id],
        |r| Ok(ModuleIndexCommit {
            id: r.get(0)?,
            index_id: r.get(1)?,
            branch: r.get(2)?,
            parent_commit_id: r.get(3)?,
            author: r.get(4)?,
            message: r.get(5)?,
            created_ms: r.get(6)?,
        }),
    ).optional()
}

/// List immutable commits for one index branch, newest first.
pub fn list_index_commits(
    conn: &Connection,
    index_id: &str,
    branch: &str,
) -> rusqlite::Result<Vec<ModuleIndexCommit>> {
    let mut stmt = conn.prepare(
        "SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
         FROM module_index_commits WHERE index_id=?1 AND branch=?2
         ORDER BY created_ms DESC,id DESC"
    )?;
    let rows = stmt.query_map(params![index_id, branch], |r| Ok(ModuleIndexCommit {
        id: r.get(0)?, index_id: r.get(1)?, branch: r.get(2)?, parent_commit_id: r.get(3)?,
        author: r.get(4)?, message: r.get(5)?, created_ms: r.get(6)?
    }))?;
    rows.collect()
}

/// List branch names and their current heads for an index.
pub fn list_index_branches(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT name,head_commit_id FROM module_index_branches
         WHERE index_id=?1 ORDER BY name"
    )?;
    let rows = stmt.query_map(params![index_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Read the exact entry sequence stored in an immutable commit.
pub fn read_index_entries(conn: &Connection, commit_id: &str) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let mut stmt = conn.prepare(
        "SELECT version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![commit_id], |r| Ok(ModuleIndexEntry {
        version_id: r.get(0)?,
        language: r.get(1)?,
        policy_json: r.get(2)?,
        entry_json: r.get(3)?,
    }))?;
    rows.collect()
}

/// One stored entry of a commit, in the shape the commit
/// comparison aligns on (line YV): the entry's stable ID
/// (carried in its payload since line O), the module and
/// version its row names, the slot it occupies — follow-latest,
/// or fixed on the stored version ID (`entry_policy_is_latest`)
/// — and its position in the commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitEntryFact {
    #[serde(default)]
    pub selected_reference: Option<String>,
    #[serde(default)]
    pub page_order: Vec<usize>,
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub latest: bool,
    pub position: i64,
}

/// One entry present on only one side of a comparison, or
/// present on both sides at a different order rank (line YV).
/// `position_from` is the entry's position in the source
/// commit (None for an addition), `position_to` its position
/// in the target commit (None for a removal); a moved entry
/// carries both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitEntryDelta {
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub latest: bool,
    pub position_from: Option<i64>,
    pub position_to: Option<i64>,
}

/// One entry present in both commits whose version slot
/// changed (line YV): follow-latest <-> fixed, a fixed entry
/// re-pinned to another version, or the entry re-pointed at
/// another module's version. The positions ride along so the
/// presentation can show where the entry stood and stands;
/// a slot-changed entry is never also reported as moved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitSlotChange {
    pub entry_id: String,
    pub from_module_id: String,
    pub to_module_id: String,
    pub from_version_id: String,
    pub to_version_id: String,
    pub from_latest: bool,
    pub to_latest: bool,
    pub language: String,
    pub position_from: i64,
    pub position_to: i64,
}

/// The read-only comparison of two commits of one index
/// (line YV): what the target commit changed relative to the
/// source commit, aligned by the entries' stable IDs — never
/// by position, so an insertion at the head does not read as
/// every later entry having moved. `moved` is decided by an
/// entry's rank among the entries both commits share, for
/// the same reason; the positions reported are the absolute
/// ones. Pure read: nothing is written, resolved or repaired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitDiff {
    #[serde(default)]
    pub page_order_changes: Vec<IndexCommitEntryDelta>,
    pub from_commit_id: String,
    pub to_commit_id: String,
    pub added: Vec<IndexCommitEntryDelta>,
    pub removed: Vec<IndexCommitEntryDelta>,
    pub slot_changes: Vec<IndexCommitSlotChange>,
    pub moved: Vec<IndexCommitEntryDelta>,
}

fn read_index_entry_facts(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Vec<IndexCommitEntryFact>> {
    let mut stmt = conn.prepare(
        "SELECT position,module_id,version_id,language,policy_json,entry_json
         FROM module_index_entries WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![commit_id], |r| {
        let policy_json: String = r.get(4)?;
        let entry_json: String = r.get(5)?;
        Ok(IndexCommitEntryFact {
            selected_reference: entry_single_page(&entry_json).map(|p| p.reference_id),
            page_order: serde_json::from_str::<serde_json::Value>(&entry_json).ok()
                .and_then(|v| serde_json::from_value(v["page_order"].clone()).ok())
                .unwrap_or_default(),
            entry_id: serde_json::from_str::<serde_json::Value>(&entry_json)
                .ok()
                .and_then(|value| {
                    value
                        .get("entry_id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default(),
            module_id: r.get(1)?,
            version_id: r.get(2)?,
            language: r.get(3)?,
            latest: entry_policy_is_latest(&policy_json),
            position: r.get(0)?,
        })
    })?;
    rows.collect()
}

/// Compare two commits of one index (line YV). Both commits
/// must exist and belong to the same index. The comparison
/// reads the stored entry sets exactly as committed — the
/// resolved read is deliberately NOT used: what is being
/// compared is what each commit itself says, not what its
/// references happen to resolve to today.
pub fn diff_index_commits(
    conn: &Connection,
    from_commit_id: &str,
    to_commit_id: &str,
) -> rusqlite::Result<IndexCommitDiff> {
    let from_commit = get_index_commit(conn, from_commit_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let to_commit = get_index_commit(conn, to_commit_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if from_commit.index_id != to_commit.index_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "index commits belong to different indexes".into(),
        ));
    }
    let from = read_index_entry_facts(conn, from_commit_id)?;
    let to = read_index_entry_facts(conn, to_commit_id)?;
    // The alignment key: the stable entry ID. A stored row
    // whose payload carries no ID — nothing the commit path
    // writes looks like that; every commit mints or honours
    // an ID — keys on its own position instead, so it can
    // only ever read as a removal plus an addition, never as
    // a false match against another ID-less row.
    let key = |fact: &IndexCommitEntryFact| -> String {
        if fact.entry_id.is_empty() {
            format!("position:{}", fact.position)
        } else {
            format!("entry:{}", fact.entry_id)
        }
    };
    let from_by_key: std::collections::HashMap<String, &IndexCommitEntryFact> =
        from.iter().map(|fact| (key(fact), fact)).collect();
    let to_by_key: std::collections::HashMap<String, &IndexCommitEntryFact> =
        to.iter().map(|fact| (key(fact), fact)).collect();
    // Ranks among the entries both commits share, per side:
    // the order-change test. An entry whose neighbours were
    // inserted or removed around it keeps its rank and is
    // not reported as moved.
    let from_rank: std::collections::HashMap<String, usize> = from
        .iter()
        .filter(|fact| to_by_key.contains_key(&key(fact)))
        .enumerate()
        .map(|(rank, fact)| (key(fact), rank))
        .collect();
    let to_rank: std::collections::HashMap<String, usize> = to
        .iter()
        .filter(|fact| from_by_key.contains_key(&key(fact)))
        .enumerate()
        .map(|(rank, fact)| (key(fact), rank))
        .collect();
    let delta = |fact: &IndexCommitEntryFact,
                 position_from: Option<i64>,
                 position_to: Option<i64>|
     -> IndexCommitEntryDelta {
        IndexCommitEntryDelta {
            entry_id: fact.entry_id.clone(),
            module_id: fact.module_id.clone(),
            version_id: fact.version_id.clone(),
            language: fact.language.clone(),
            latest: fact.latest,
            position_from,
            position_to,
        }
    };
    let mut diff = IndexCommitDiff {
        page_order_changes: Vec::new(),
        from_commit_id: from_commit_id.to_string(),
        to_commit_id: to_commit_id.to_string(),
        added: Vec::new(),
        removed: Vec::new(),
        slot_changes: Vec::new(),
        moved: Vec::new(),
    };
    for fact in &to {
        let fact_key = key(fact);
        let Some(before) = from_by_key.get(&fact_key) else {
            diff.added.push(delta(fact, None, Some(fact.position)));
            continue;
        };
        if before.page_order != fact.page_order || before.selected_reference != fact.selected_reference {
            diff.page_order_changes.push(delta(fact, Some(before.position), Some(fact.position)));
        }
        let slot_changed = before.module_id != fact.module_id
            || before.latest != fact.latest
            || (!fact.latest && before.version_id != fact.version_id);
        if slot_changed {
            diff.slot_changes.push(IndexCommitSlotChange {
                entry_id: fact.entry_id.clone(),
                from_module_id: before.module_id.clone(),
                to_module_id: fact.module_id.clone(),
                from_version_id: before.version_id.clone(),
                to_version_id: fact.version_id.clone(),
                from_latest: before.latest,
                to_latest: fact.latest,
                language: fact.language.clone(),
                position_from: before.position,
                position_to: fact.position,
            });
        } else if from_rank.get(&fact_key) != to_rank.get(&fact_key) {
            diff.moved.push(delta(fact, Some(before.position), Some(fact.position)));
        }
    }
    for fact in &from {
        if !to_by_key.contains_key(&key(fact)) {
            diff.removed.push(delta(fact, Some(fact.position), None));
        }
    }
    Ok(diff)
}

/// Read a commit's entries with every version reference resolved to
/// the version that is live *now* (handover \§8), for both branch-head
/// reads and historical-commit reads. This form requests no display
/// language and supplies no base-language order, so the resolved
/// read's last-resort tiebreak (the entry's stored language) is what
/// steers it; callers reading for a display language use
/// `read_index_entries_resolved_for_language`, whose chain is
/// requested language, then the base-language order (line L2).
pub fn read_index_entries_resolved(conn: &Connection, commit_id: &str) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    read_index_entries_resolved_for_language(conn, commit_id, None, &[])
}

/// Language-parameterized resolved read:
/// - fixed entries resolve their stored version ID through the
///   consumption tombstone chain (`resolve_version_id`), so a
///   historical commit stays fully resolvable after merges without
///   rewriting stored history;
/// - follow-latest entries resolve per language
///   (`latest_active_formal_version_for_language`, ruling 2026-12-06
///   00:09). The language a read is for is the caller's
///   `requested_language` when given, else the head of
///   `base_languages` (language spec 2026-12-06 \§三; line L2 /
///   audit G-07: the entry's stored language is NOT a resolution
///   source — it is consulted only when neither a requested
///   language nor any base order exists, the order-less read form,
///   and otherwise survives only as the reported language when no
///   language group resolves at all); the returned entry's language
///   reports the language the resolution actually landed in. Fixed
///   entries report through the same `resolve_language` walk the
///   pin board read performs, so the two faces agree. If no active
///   formal version carries any candidate language, the entry falls
///   back to the stored ID's tombstone chain, so the reference
///   still lands on a live version instead of dangling;
/// - a chain that ends on a version in the recycle bin (or one
///   already purged from it) lands on the module's latest active
///   formal version: trashed versions count as gone for resolution
///   (rulings 2026-12-05 23:43/23:47). Fixed entries in live branch
///   heads are additionally converted to follow-latest in storage
///   at trash time (ruling 2026-12-06 00:11), so this read-time
///   fallback is what serves historical commits and any head
///   written before the trash existed.
/// The returned payload mirrors the stored entry_json with its
/// embedded identity (module_id/version_id, and language when the
/// payload carries one) updated to the resolved identity — the same
/// shape the re-anchored head commits written by `merge_versions`
/// carry. The stored commit is never modified; `read_index_entries`
/// keeps returning it exactly as written.
pub fn read_index_entries_resolved_for_language(
    conn: &Connection,
    commit_id: &str,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let mut stmt = conn.prepare(
        "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![commit_id], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
        r.get::<_, String>(3)?, r.get::<_, String>(4)?,
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut resolved_entries = Vec::with_capacity(rows.len());
    for (module_id, version_id, language, policy_json, mut entry_json) in rows {
        match page_order::resolve_selected_entry(conn, &version_id, &language, &policy_json, &entry_json)? {
            page_order::SelectedResolution::Valid(selected) => {
                resolved_entries.push(selected);
                continue;
            }
            // Degraded single page: whole-group fixed chain below (H2).
            page_order::SelectedResolution::Degraded(stripped) => entry_json = stripped,
            page_order::SelectedResolution::NotSingle => {}
        }
        let is_latest = entry_policy_is_latest(&policy_json);
        // The language this read is for (language spec \§三;
        // line L2 / audit G-07): the caller's request first, then
        // the head of the base-language order. The entry's stored
        // language is not a resolution source — it remains only
        // as the tiebreak of the order-less read form (no request
        // and no base order at all), where nothing else can steer.
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages.first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = language.trim().to_ascii_lowercase();
                if stored.is_empty() { None } else { Some(stored) }
            })
            .unwrap_or_default();
        let mut resolved_language: Option<String> = None;
        let chained_id = if is_latest {
            match latest_active_formal_version_for_language(conn, &module_id, &effective_language, base_languages)? {
                Some(resolution) => {
                    resolved_language = Some(resolution.language);
                    resolution.version.id
                }
                None => {
                    // D8: requested -> base order (walked above)
                    // -> the entry's stored language -> the
                    // in-use formal reported in the stored
                    // language (missing-translation mark), never
                    // an arbitrary alphabet-first group.
                    let stored = language.trim().to_ascii_lowercase();
                    let by_stored = if stored.is_empty() || stored == effective_language {
                        None
                    } else {
                        latest_active_formal_version_for_language(
                            conn, &module_id, &stored, &[])?
                    };
                    if let Some(resolution) = by_stored {
                        resolved_language = Some(resolution.language);
                        resolution.version.id
                    } else if let Some(formal) = latest_active_formal_version(conn, &module_id)? {
                        resolved_language = resolve_language(
                            conn, &formal.id, &effective_language,
                            &[base_languages.to_vec(), vec![stored]].concat(),
                        )?.map(|g| g.language);
                        formal.id
                    } else {
                        // D4 + draft ruling: no formal anywhere.
                        // The anchor chain stands wherever it
                        // lands — a draft in this module, or the
                        // survivor in another module after a
                        // language binding consumed the anchor
                        // (historical commits stay resolvable).
                        // A trashed/purged chain end degrades
                        // this one entry to its stored identity
                        // below instead of failing the whole read.
                        resolve_version_id(conn, &version_id)?
                    }
                },
            }
        } else {
            resolve_version_id(conn, &version_id)?
        };
        let chained_version = get_version(conn, &chained_id)?;
        let resolved_id = match &chained_version {
            Some(version) if version.trashed_ms.is_none() => chained_id,
            _ => match latest_active_formal_version(conn, &module_id)? {
                Some(version) => version.id,
                None => chained_id,
            },
        };
        // A per-language winner is an active formal version, so the
        // trash fallback above can only override the chain path,
        // never a per-language hit; `resolved_language` is still
        // exact whenever it is set.
        let out_language = if is_latest {
            match resolved_language {
                Some(actual) => actual,
                None => resolve_language(conn, &resolved_id, &effective_language, base_languages)?
                    .map(|content| content.language)
                    .unwrap_or_else(|| language.clone()),
            }
        } else {
            // A fixed entry reports the language the presentation
            // actually lands in for its resolved version — the
            // same `resolve_language` walk the pin board read
            // performs (line L2 / audit G-07), never the stored
            // language verbatim. The stored language remains only
            // as the report when the version carries no resolvable
            // group at all.
            resolve_language(conn, &resolved_id, &effective_language, base_languages)?
                .map(|content| content.language)
                .unwrap_or_else(|| language.clone())
        };
        let resolved_entry_json = if resolved_id == version_id && out_language == language {
            entry_json
        } else {
            let resolved_module_id = get_version(conn, &resolved_id)?
                .map(|version| version.module_id)
                .unwrap_or(module_id);
            match serde_json::from_str::<serde_json::Value>(&entry_json) {
                Ok(mut payload) if payload.is_object() => {
                    let object = payload.as_object_mut().expect("payload checked as object");
                    object.insert("module_id".into(), serde_json::Value::String(resolved_module_id));
                    object.insert("version_id".into(), serde_json::Value::String(resolved_id.clone()));
                    if object.contains_key("language") {
                        object.insert("language".into(), serde_json::Value::String(out_language.clone()));
                    }
                    payload.to_string()
                }
                // Non-object payloads carry no embedded identity; the
                // entry's own version_id field above is authoritative.
                _ => entry_json,
            }
        };
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: out_language,
            policy_json,
            entry_json: resolved_entry_json,
        });
    }
    Ok(resolved_entries)
}

/// Freeze a commit's resolved versions as the index's pin board
/// (the canonical counterpart of the legacy showroom publish pins
/// in `store_show.rs`): one pin per entry position, holding the
/// version identity the resolved read presents now — for a
/// follow-latest entry, the version it currently follows; for a
/// fixed entry, its pinned version after the consumption chain.
/// Re-pinning replaces the whole board in one transaction.
///
/// The board freezes identities, not content. Reading it back
/// (`read_index_pins_resolved_for_language`) runs every identity
/// through the same unified resolution chain as index entries
/// (handover §8.4; ruling 2026-12-06 00:16: the published face
/// shares the working face's chain), so a formal move that
/// renumbers keeps the pin (the ID never moved, T27), a merge
/// consumption follows the survivor, and a trashed or purged
/// version lands on the module's latest active formal version
/// instead of dangling.
pub fn set_index_pins(
    conn: &mut Connection,
    index_id: &str,
    commit_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<ModuleIndexPinSet> {
    // Publish action (line B1): pending page revisions of
    // the resolved versions' pages take effect as the
    // board freezes, in the same transaction. The
    // submission landing calls set_index_pins_tx directly
    // and deliberately does not publish pending revisions:
    // it reproduces a state reviewers already saw.
    let resolved = read_index_entries_resolved_for_language(conn, commit_id, None, base_languages)?;
    let version_ids: Vec<String> = resolved.iter().map(|e| e.version_id.clone()).collect();
    let tx = conn.transaction()?;
    publish_pending_page_revisions_for_versions_tx(&tx, &version_ids)?;
    set_index_pins_tx(&tx, index_id, commit_id, base_languages)?;
    tx.commit()?;
    list_index_pins(conn, index_id).map(|set| set.expect("pin board was just written"))
}

/// The board freeze of [`set_index_pins`] without its
/// transaction management, for callers that already hold a
/// transaction on the connection (the submission landing,
/// line SR3-a): the board is computed and written exactly as
/// the standalone freeze computes it; only the BEGIN/COMMIT
/// shell belongs to the caller.
pub fn set_index_pins_tx(
    conn: &Connection,
    index_id: &str,
    commit_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<()> {
    ensure_index_active(conn, index_id)?;
    let commit = get_index_commit(conn, commit_id)?
        .ok_or_else(|| rusqlite::Error::InvalidParameterName("index commit does not exist".into()))?;
    if commit.index_id != index_id {
        return Err(rusqlite::Error::InvalidParameterName("index commit belongs to another index".into()));
    }
    let resolved = read_index_entries_resolved_for_language(conn, commit_id, None, base_languages)?;
    let stored = read_index_entries(conn, commit_id)?;
    let created_ms = crate::auth::now_ms();
    conn.execute("DELETE FROM module_index_pins WHERE index_id=?1", params![index_id])?;
    for (position, (resolved_entry, stored_entry)) in resolved.iter().zip(stored.iter()).enumerate() {
        let payload: serde_json::Value = serde_json::from_str(&resolved_entry.entry_json)
            .unwrap_or(serde_json::Value::Null);
        let entry_id = payload.get("entry_id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let module_id = match get_version(conn, &resolved_entry.version_id)? {
            Some(version) => version.module_id,
            None => payload.get("module_id").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        };
        conn.execute(
            "INSERT INTO module_index_pins(index_id,commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![index_id, commit_id, position as i64, entry_id, module_id,
                    resolved_entry.version_id, stored_entry.language, stored_entry.policy_json, created_ms],
        )?;
    }
    Ok(())
}

/// The index's pin board as frozen, or None when the index was
/// never published to the board.
pub fn list_index_pins(conn: &Connection, index_id: &str) -> rusqlite::Result<Option<ModuleIndexPinSet>> {
    let mut stmt = conn.prepare(
        "SELECT commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms
         FROM module_index_pins WHERE index_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![index_id], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?,
        r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, i64>(7)?,
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    if rows.is_empty() { return Ok(None); }
    let commit_id = rows[0].0.clone();
    let created_ms = rows[0].7;
    let pins = rows.into_iter().map(|row| ModuleIndexPin {
        position: row.1,
        entry_id: row.2,
        module_id: row.3,
        version_id: row.4,
        language: row.5,
        policy_json: row.6,
    }).collect();
    Ok(Some(ModuleIndexPinSet { index_id: index_id.to_string(), commit_id, created_ms, pins }))
}

/// Remove the index's pin board (unpublish). The index itself and
/// its commits are untouched.
pub fn clear_index_pins(conn: &Connection, index_id: &str) -> rusqlite::Result<()> {
    ensure_index_active(conn, index_id)?;
    conn.execute("DELETE FROM module_index_pins WHERE index_id=?1", params![index_id])?;
    Ok(())
}

/// Read the pin board with every pinned identity resolved through
/// the unified chain, in the same entry shape as
/// `read_index_entries_resolved_for_language`: a pinned identity
/// follows its consumption tombstone to the survivor; a chain end
/// in the recycle bin (or already purged) lands on the module's
/// latest active formal version; the returned language is the one
/// the presentation actually lands in for the resolved version,
/// so the caller marks a translation gap exactly as it does for
/// working-face entries (ruling 2026-12-06 00:19: one shared
/// missing-translation mark). The frozen board is never modified.
pub fn read_index_pins_resolved_for_language(
    conn: &Connection,
    index_id: &str,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let Some(set) = list_index_pins(conn, index_id)? else { return Ok(Vec::new()); };
    let payloads = page_order::pin_payloads(conn, &set.commit_id)?;
    let mut resolved_entries = Vec::with_capacity(set.pins.len());
    for pin in &set.pins {
        let mut source_owned: Option<serde_json::Value> = None;
        match page_order::resolve_selected_pin(
            conn, pin, &set.commit_id,
            payloads.get(pin.position as usize).and_then(Option::as_ref),
        )? {
            page_order::SelectedResolution::Valid(entry) => {
                resolved_entries.push(entry);
                continue;
            }
            page_order::SelectedResolution::Degraded(stripped) => {
                source_owned = serde_json::from_str(&stripped).ok();
            }
            page_order::SelectedResolution::NotSingle => {}
        }
        let source = source_owned.as_ref().or_else(|| {
            payloads.get(pin.position as usize).and_then(Option::as_ref)
        });
        // The same chain as the working face's resolved read
        // (line L2 / audit G-07): the caller's request, then the
        // base-language order's head; the pin's frozen language is
        // only the order-less tiebreak, and the report below still
        // falls back to it when nothing resolves.
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages.first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = pin.language.trim().to_ascii_lowercase();
                if stored.is_empty() { None } else { Some(stored) }
            })
            .unwrap_or_default();
        let chained_id = resolve_version_id(conn, &pin.version_id)?;
        let chained_version = get_version(conn, &chained_id)?;
        let resolved_id = match &chained_version {
            Some(version) if version.trashed_ms.is_none() => chained_id,
            _ => match latest_active_formal_version(conn, &pin.module_id)? {
                Some(version) => version.id,
                None => chained_id,
            },
        };
        let resolved_language = resolve_language(conn, &resolved_id, &effective_language, base_languages)?
            .map(|content| content.language)
            .unwrap_or_else(|| pin.language.clone());
        let resolved_module_id = get_version(conn, &resolved_id)?
            .map(|version| version.module_id)
            .unwrap_or_else(|| pin.module_id.clone());
        let mut payload = serde_json::json!({
            "module_id": resolved_module_id,
            "version_id": resolved_id,
            "entry_id": pin.entry_id,
            "language": resolved_language,
            "pinned_version_id": pin.version_id,
            "pin_commit_id": set.commit_id,
        });
        if let Some(order) = source.and_then(|p| p.get("page_order")) {
            payload["page_order"] = order.clone();
        }
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: resolved_language,
            policy_json: pin.policy_json.clone(),
            entry_json: payload.to_string(),
        });
    }
    Ok(resolved_entries)
}

/// The reviewed/frozen presented list for one index, by entry
/// position (line B2c seam): today the pin board — the list
/// the last publish freeze captured. Sibling line B2b's
/// freeze list replaces this source when it lands; the faces
/// read only through the surface reads below.
fn strategy_listed_versions(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<std::collections::HashMap<i64, String>> {
    let mut listed = std::collections::HashMap::new();
    if let Some(set) = list_index_pins(conn, index_id)? {
        for pin in set.pins {
            listed.insert(pin.position, pin.version_id);
        }
    }
    Ok(listed)
}

/// Resolve one listed/stored identity under a directive:
/// `FrozenVersion` verbatim (no chain, no recycle-bin
/// landing); `ReviewedVersion` / `StandOnStored` through the
/// standing fixed chain (consumption following, a trashed or
/// purged end lands on the module's latest active formal
/// version — non-frozen tiers keep that rule).
fn resolve_strategy_identity(
    conn: &Connection,
    module_id: &str,
    stored_version_id: &str,
    directive: &StrategyDirective,
) -> rusqlite::Result<String> {
    match directive {
        StrategyDirective::FrozenVersion(version_id) => Ok(version_id.clone()),
        StrategyDirective::ReviewedVersion(version_id) => {
            resolve_fixed_chain(conn, module_id, version_id)
        }
        StrategyDirective::StandOnStored => {
            resolve_fixed_chain(conn, module_id, stored_version_id)
        }
        StrategyDirective::Standing => {
            resolve_fixed_chain(conn, module_id, stored_version_id)
        }
    }
}

fn resolve_fixed_chain(
    conn: &Connection,
    module_id: &str,
    version_id: &str,
) -> rusqlite::Result<String> {
    let chained_id = resolve_version_id(conn, version_id)?;
    let chained_version = get_version(conn, &chained_id)?;
    Ok(match &chained_version {
        Some(version) if version.trashed_ms.is_none() => chained_id,
        _ => match latest_active_formal_version(conn, module_id)? {
            Some(version) => version.id,
            None => chained_id,
        },
    })
}

/// Strategy-honouring entry read for one presenting face
/// （演示 / 产品引用 / 分享， line B2c): `Latest` is exactly
/// `read_index_entries_resolved_for_language` （始终最新现行
/// 为）; `Reviewed` presents the reviewed list and never
/// advances on unreviewed source changes （跟随审核版，未审不
/// 更新）; `Frozen` presents the captured list verbatim
/// （冻结按清单）. The working face keeps the standing read —
/// only presenting faces come through here.
pub fn read_index_entries_resolved_for_surface(
    conn: &Connection,
    index_id: &str,
    commit_id: &str,
    surface: StrategySurface,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let tier = index_publish_strategy_tier(conn, index_id)?;
    if tier == PublishStrategyTier::Latest {
        return read_index_entries_resolved_for_language(
            conn,
            commit_id,
            requested_language,
            base_languages,
        );
    }
    let listed = strategy_listed_versions(conn, index_id)?;
    let mut stmt = conn.prepare(
        "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt
        .query_map(params![commit_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut resolved_entries = Vec::with_capacity(rows.len());
    for (position, (module_id, version_id, language, policy_json, entry_json)) in
        rows.into_iter().enumerate()
    {
        let directive = strategy_directive(
            tier,
            surface,
            listed.get(&(position as i64)).map(|v| v.as_str()),
        );
        // A single page goes through the strategy list too
        // (H3): only when the reviewed/frozen list names the
        // very version the page was picked from does the
        // single page stand; a list naming another version
        // presents that version whole-group, and a degraded
        // source falls through the same chain (H2).
        let listed_elsewhere = match &directive {
            StrategyDirective::ReviewedVersion(v) | StrategyDirective::FrozenVersion(v) => {
                v != &version_id
            }
            _ => false,
        };
        let mut entry_json = entry_json;
        if listed_elsewhere && entry_json.contains("single_page") {
            entry_json = page_order::strip_single_page_raw(&entry_json);
        } else {
            match page_order::resolve_selected_entry(conn, &version_id, &language, &policy_json, &entry_json)? {
                page_order::SelectedResolution::Valid(selected) => {
                    resolved_entries.push(selected);
                    continue;
                }
                page_order::SelectedResolution::Degraded(stripped) => entry_json = stripped,
                page_order::SelectedResolution::NotSingle => {}
            }
        }
        let resolved_id =
            resolve_strategy_identity(conn, &module_id, &version_id, &directive)?;
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages
                    .first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = language.trim().to_ascii_lowercase();
                if stored.is_empty() {
                    None
                } else {
                    Some(stored)
                }
            })
            .unwrap_or_default();
        let out_language = resolve_language(conn, &resolved_id, &effective_language, base_languages)?
            .map(|content| content.language)
            .unwrap_or_else(|| language.clone());
        let resolved_entry_json = if resolved_id == version_id && out_language == language {
            entry_json
        } else {
            let resolved_module_id = get_version(conn, &resolved_id)?
                .map(|version| version.module_id)
                .unwrap_or(module_id);
            match serde_json::from_str::<serde_json::Value>(&entry_json) {
                Ok(mut payload) if payload.is_object() => {
                    let object = payload.as_object_mut().expect("payload checked as object");
                    object.insert(
                        "module_id".into(),
                        serde_json::Value::String(resolved_module_id),
                    );
                    object.insert(
                        "version_id".into(),
                        serde_json::Value::String(resolved_id.clone()),
                    );
                    if object.contains_key("language") {
                        object.insert(
                            "language".into(),
                            serde_json::Value::String(out_language.clone()),
                        );
                    }
                    payload.to_string()
                }
                _ => entry_json,
            }
        };
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: out_language,
            policy_json,
            entry_json: resolved_entry_json,
        });
    }
    Ok(resolved_entries)
}

/// Strategy-honouring pin-board read for one presenting face
/// (line B2c): `Latest` （始终最新） is the standing chain
/// the entries surface read serves — a follow-latest pin
/// follows its module's latest active formal version per
/// language, a fixed pin resolves through the consumption /
/// recycle-bin chain; `Reviewed` presents the board as the
/// reviewed list (the board only moves on a reviewed
/// landing, so unreviewed head changes never enter) through
/// the standing chain; `Frozen` presents the captured
/// identities verbatim — a frozen target later deleted or
/// merged does not drift to latest. The board itself is
/// never rewritten by any tier's read: `Latest` following a
/// newer formal is a read-time resolution, exactly as the
/// working face's follow-latest entry resolves, so a demo
/// (and a product material referencing it) follows updates
/// while the frozen board keeps recording what publish
/// presented.
pub fn read_index_pins_resolved_for_surface(
    conn: &Connection,
    index_id: &str,
    surface: StrategySurface,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let tier = index_publish_strategy_tier(conn, index_id)?;
    if tier == PublishStrategyTier::Reviewed {
        // Reviewed: the board is the reviewed list, read
        // through the standing chain — its identities stand
        // until a reviewed landing rewrites the board.
        let _ = surface;
        return read_index_pins_resolved_for_language(
            conn,
            index_id,
            requested_language,
            base_languages,
        );
    }
    let Some(set) = list_index_pins(conn, index_id)? else {
        return Ok(Vec::new());
    };
    let payloads = page_order::pin_payloads(conn, &set.commit_id)?;
    let mut resolved_entries = Vec::with_capacity(set.pins.len());
    for pin in &set.pins {
        let mut source_owned: Option<serde_json::Value> = None;
        match page_order::resolve_selected_pin(
            conn, pin, &set.commit_id,
            payloads.get(pin.position as usize).and_then(Option::as_ref),
        )? {
            page_order::SelectedResolution::Valid(entry) => {
                resolved_entries.push(entry);
                continue;
            }
            page_order::SelectedResolution::Degraded(stripped) => {
                source_owned = serde_json::from_str(&stripped).ok();
            }
            page_order::SelectedResolution::NotSingle => {}
        }
        let source = source_owned.as_ref().or_else(|| {
            payloads.get(pin.position as usize).and_then(Option::as_ref)
        });
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages
                    .first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = pin.language.trim().to_ascii_lowercase();
                if stored.is_empty() {
                    None
                } else {
                    Some(stored)
                }
            })
            .unwrap_or_default();
        // Latest + follow-latest policy: per-language latest,
        // the same resolution the entries read performs. A
        // module with no active formal version in any
        // candidate language falls back to the pinned
        // identity's chain, never to nothing.
        let followed = if tier == PublishStrategyTier::Latest
            && entry_policy_is_latest(&pin.policy_json)
        {
            latest_active_formal_version_for_language(
                conn,
                &pin.module_id,
                &effective_language,
                base_languages,
            )?
        } else {
            None
        };
        let (resolved_id, resolved_language) = match followed {
            Some(resolution) => (resolution.version.id, resolution.language),
            None if tier == PublishStrategyTier::Latest && entry_policy_is_latest(&pin.policy_json) => {
                // Same chain as the working face (D5/D8): the
                // pin's stored language next, then the in-use
                // formal, then — a pure-draft module — the
                // pinned draft anchor itself. The published
                // face presents the draft, never a whole-face
                // error for want of a formal version.
                let stored = pin.language.trim().to_ascii_lowercase();
                let by_stored = if stored.is_empty() || stored == effective_language {
                    None
                } else {
                    latest_active_formal_version_for_language(
                        conn, &pin.module_id, &stored, &[])?
                };
                if let Some(resolution) = by_stored {
                    (resolution.version.id, resolution.language)
                } else if let Some(formal) = latest_active_formal_version(conn, &pin.module_id)? {
                    let language = resolve_language(
                        conn, &formal.id, &effective_language,
                        &[base_languages.to_vec(), vec![stored]].concat(),
                    )?.map(|g| g.language).unwrap_or_else(|| pin.language.clone());
                    (formal.id, language)
                } else {
                    let chained = resolve_version_id(conn, &pin.version_id)?;
                    let language = resolve_language(
                        conn, &chained, &effective_language, base_languages,
                    )?.map(|g| g.language).unwrap_or_else(|| pin.language.clone());
                    (chained, language)
                }
            }
            None => {
                let directive =
                    strategy_directive(tier, surface, Some(&pin.version_id));
                let resolved_id = resolve_strategy_identity(
                    conn,
                    &pin.module_id,
                    &pin.version_id,
                    &directive,
                )?;
                let resolved_language = resolve_language(
                    conn,
                    &resolved_id,
                    &effective_language,
                    base_languages,
                )?
                .map(|content| content.language)
                .unwrap_or_else(|| pin.language.clone());
                (resolved_id, resolved_language)
            }
        };
        let resolved_module_id = get_version(conn, &resolved_id)?
            .map(|version| version.module_id)
            .unwrap_or_else(|| pin.module_id.clone());
        let mut payload = serde_json::json!({
            "module_id": resolved_module_id,
            "version_id": resolved_id,
            "entry_id": pin.entry_id,
            "language": resolved_language,
            "pinned_version_id": pin.version_id,
            "pin_commit_id": set.commit_id,
        });
        if let Some(order) = source.and_then(|p| p.get("page_order")) {
            payload["page_order"] = order.clone();
        }
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: resolved_language,
            policy_json: pin.policy_json.clone(),
            entry_json: payload.to_string(),
        });
    }
    Ok(resolved_entries)
}

/// One page of a deck being whole-deck duplicate-checked
/// (fingerprint port design V2 §3): the page's exact content
/// fingerprint, the language group it will land in, and the
/// ordinal of the chapter block it belongs to. Today's import
/// lands one block per deck, so callers pass block 0; the
/// chunking port (line P5-3) will fill real block ordinals
/// from the deck's sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSequencePage {
    pub fingerprint: String,
    pub language: String,
    pub block: usize,
}

/// One whole-deck duplicate hit: an existing canonical index
/// whose resolved page sequence — its default branch head's,
/// or its published pin board's — is identical to the deck's.
/// The match is a prompt, never a veto (design V2 §3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexSeqMatch {
    pub index_id: String,
    pub index_name: String,
    pub created_ms: i64,
    pub page_count: usize,
    /// The branch whose head produced the match; for a pin
    /// board hit, the branch the board was frozen from.
    pub branch: String,
    /// True when the match came from the index's published
    /// pin board rather than its working head.
    pub published: bool,
}

/// The outcome of a whole-deck duplicate check: the earliest
/// matching index, if any, plus how many candidate indexes
/// had to be skipped as incomparable (design V2 §3.1: an
/// index with a fingerprint-less resolved page cannot take
/// part in an exact comparison — it is never treated as an
/// empty sequence, and the skip is reported, not silent).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckDuplicateReport {
    pub matched: Option<ModuleIndexSeqMatch>,
    pub incomparable_indexes: usize,
}

/// One occurrence in presentation order, including its language.
struct SequenceCell {
    language: String,
    fingerprint: String,
}

fn ordered_sequence(cells: Vec<SequenceCell>) -> Vec<(String, String)> {
    // Source order, including repeated occurrences, is the deck identity.
    // Grouping by language first could turn A/B/C and B/A/C into a match.
    cells.into_iter().map(|c| (c.language, c.fingerprint)).collect()
}

/// Deck-side cells: a page's position is its ordinal among
/// the pages of its own block and language, counted in deck
/// order (design V2 §3.2 as scoped by amendment note 3).
fn deck_sequence_cells(pages: &[DeckSequencePage]) -> Vec<SequenceCell> {
    pages.iter().map(|page| SequenceCell {
        language: page.language.trim().to_ascii_lowercase(),
        fingerprint: page.fingerprint.clone(),
    }).collect()
}

/// Only the presented language contributes pages. Alternate translations
/// do not appear between two successive index entries.
fn index_sequence_cells(
    conn: &Connection,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<Option<Vec<SequenceCell>>> {
    let mut cells = Vec::new();
    for entry in entries {
        if get_resolved_version(conn, &entry.version_id)?.is_none() { return Ok(None); }
        {
            let language_code = entry.language.trim().to_ascii_lowercase();
            let pages = ordered_entry_pages(conn, entry)?;
            if pages.is_empty() { return Ok(None); }
            for page in pages {
                if page.fingerprint.trim().is_empty() {
                    return Ok(None);
                }
                cells.push(SequenceCell {
                    language: language_code.clone(),
                    fingerprint: page.fingerprint,
                });
            }
        }
    }
    Ok(Some(cells))
}

/// Whole-deck duplicate check (design V2 §3, ruling
/// 2026-12-06 01:38: the pre-import whole-deck prompt is
/// kept): compare the deck's page sequence against every
/// canonical index's current resolved page sequence — the
/// default branch head's and the published pin board's —
/// computed on the spot, never stored (design §2.2: a
/// stored sequence would silently go stale, because
/// read-time resolution drifts when versions are trashed,
/// consumed or converted without any new commit). Both
/// sides flatten through the one global sort above and
/// hash through the legacy chain's own `seq_fp_of_fps`, so
/// an index the import itself produced is hit by the same
/// deck that produced it. Pure query: writes nothing.
pub fn find_duplicate_index_for_deck(
    conn: &Connection,
    deck_pages: &[DeckSequencePage],
) -> rusqlite::Result<DeckDuplicateReport> {
    let mut report = DeckDuplicateReport::default();
    if deck_pages.is_empty()
        || deck_pages
            .iter()
            .any(|page| page.fingerprint.trim().is_empty())
    {
        return Ok(report);
    }
    let deck_sequence = ordered_sequence(deck_sequence_cells(deck_pages));
    let mut best: Option<ModuleIndexSeqMatch> = None;
    for index in list_indexes(conn)? {
        // The published pin board is a candidate in its own
        // right (design V2 §3.1): it is the canonical
        // counterpart of the legacy chain's published-tag
        // hit, and it keeps matching after the working head
        // moves on.
        let mut candidates: Vec<(Vec<ModuleIndexEntry>, String, bool)> = Vec::new();
        if let Some(pin_set) = list_index_pins(conn, &index.id)? {
            let entries =
                read_index_pins_resolved_for_language(conn, &index.id, None, &[])?;
            if !entries.is_empty() {
                let branch = get_index_commit(conn, &pin_set.commit_id)?
                    .map(|commit| commit.branch)
                    .unwrap_or_default();
                candidates.push((entries, branch, true));
            }
        }
        let branches = list_index_branches(conn, &index.id)?;
        let default_branch = branches
            .iter()
            .find(|(name, _)| name == "main")
            .or_else(|| branches.first());
        if let Some((branch_name, Some(head_commit_id))) = default_branch {
            let entries = read_index_entries_resolved(conn, head_commit_id)?;
            if !entries.is_empty() {
                candidates.push((entries, branch_name.clone(), false));
            }
        }
        for (entries, branch, published) in candidates {
            let Some(cells) = index_sequence_cells(conn, &entries)? else {
                report.incomparable_indexes += 1;
                continue;
            };
            let sequence = ordered_sequence(cells);
            if sequence.len() == deck_sequence.len()
                && !sequence.is_empty()
                && sequence == deck_sequence
            {
                let matched = ModuleIndexSeqMatch {
                    index_id: index.id.clone(),
                    index_name: index.name.clone(),
                    created_ms: index.created_ms,
                    page_count: sequence.len(),
                    branch,
                    published,
                };
                if best
                    .as_ref()
                    .map_or(true, |held| matched.created_ms < held.created_ms)
                {
                    best = Some(matched);
                }
            }
        }
    }
    report.matched = best;
    Ok(report)
}

/// For every active branch head containing a consumed version, create a
/// replacement commit. Old commits and unrelated entry payloads stay intact.
///
/// Re-anchor mutable index branches only; published snapshot tables and
/// historical commits are not rewritten by this operation.
pub(crate) fn reanchor_index_branch_heads(
    tx: &rusqlite::Transaction<'_>,
    survivor_version_id: &str,
    survivor_module_id: &str,
    consumed_version_ids: &[String],
) -> rusqlite::Result<usize> {
    // Binned indexes are skipped whole (user ruling
    // 2026-12-21): no system commits land on a deleted
    // index; its consumed identities resolve through
    // the standing chain at read time instead.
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

        if !rows.iter().any(|row| consumed_version_ids.contains(&row.2)) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','版本合并：引用重锚定',?5)",
            params![commit_id, index_id, branch, head_id, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let (new_module, new_version, new_language, new_payload) =
                if consumed_version_ids.contains(&version_id) {
                    let mut anchor = survivor_version_id.to_owned();
                    let mut chosen_language = resolve_language(tx, &anchor, &language, &[])?
                        .map(|group| group.language).unwrap_or_else(|| language.clone());
                    if entry_policy_is_latest(&policy_json) {
                        if let Some(formal) =
                            latest_active_formal_version_for_language(tx, survivor_module_id, &language, &[])?
                        {
                            anchor = formal.version.id;
                            chosen_language = formal.language;
                        }
                    }
                    if entry_policy_is_latest(&policy_json) {
                        // A temporary fallback must not change the saved language.
                        chosen_language = language.clone();
                    } else if resolve_language(tx, &anchor, &chosen_language, &[])?.is_none() {
                        if let Some(group) = list_languages(tx, &anchor)?.into_iter().next() {
                            chosen_language = group.language;
                        }
                    }
                    let mut payload: serde_json::Value = serde_json::from_str(&entry_json)
                        .map_err(|_| rusqlite::Error::InvalidParameterName("stored index entry JSON is invalid".into()))?;
                    let object = payload.as_object_mut()
                        .ok_or_else(|| rusqlite::Error::InvalidParameterName("stored index entry must be an object".into()))?;
                    object.insert("module_id".into(), serde_json::Value::String(survivor_module_id.into()));
                    object.insert("version_id".into(), serde_json::Value::String(anchor.clone()));
                    object.insert("language".into(), serde_json::Value::String(chosen_language.clone()));
                    (survivor_module_id.to_owned(), anchor, chosen_language, payload.to_string())
                } else {
                    (module_id, version_id, language, entry_json)
                };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, new_module, new_version, new_language, policy_json, new_payload],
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
