//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Write an index's management fields (rename / move /
/// note, line DF4 gap G4). The three travel together: both
/// route faces treat an absent field as empty, so every
/// caller passes the index's full current record with the
/// one field it means to change.
pub fn update_index(
    conn: &Connection,
    index_id: &str,
    name: &str,
    folder_id: &str,
    note: &str,
) -> rusqlite::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    ensure_index_active(conn, index_id)?;
    let changed = conn.execute(
        "UPDATE module_indexes SET name=?2,folder_id=?3,note=?4 WHERE id=?1",
        params![index_id, name, folder_id.trim(), note],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Reseat indexes in one transaction (line WJ): the #20
/// wall's drag order, submitted as the folder group's FULL
/// new order — each listed index takes the seat of its
/// position in the list (1-based), and indexes the list
/// does not name keep the seat they had. The full-order
/// shape is the point: a partial or relative write would
/// let two drags interleave into an order neither user
/// made, the same reason the entries commit takes whole
/// rows. An id that names no index fails the whole reseat
/// — the caller's read and the store have drifted apart,
/// and nothing is written.
pub fn reseat_indexes(conn: &mut Connection, ordered_ids: &[String]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for (at, id) in ordered_ids.iter().enumerate() {
        ensure_index_active(&tx, id)?;
        let changed = tx.execute(
            "UPDATE module_indexes SET seat=?2 WHERE id=?1",
            params![id, (at + 1) as i64],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
    }
    tx.commit()?;
    Ok(())
}

/// Create a branch from another branch's current immutable commit.
pub fn create_index_branch(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    from_branch: Option<&str>,
) -> rusqlite::Result<()> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("branch name is required".into()));
    }
    ensure_index_active(conn, index_id)?;
    let head: Option<String> = if let Some(from) = from_branch {
        conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
            params![index_id, from],
            |r| r.get(0),
        )?
    } else { None };
    conn.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,?2,?3,?4)",
        params![index_id, branch, head, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Write an immutable commit and atomically move the branch head.
///
/// Commit-time validation (task book §索引, rulings 2026-12-06):
/// entry uniqueness is per version slot, not per module (ruling
/// 2026-12-06 02:15, refined 02:19, superseding line O's
/// one-entry-per-module rule): within one commit, a module may hold
/// at most one follow-latest entry (its latest slot) and at most one
/// fixed entry per pinned version (its fixed:<version_id> slot,
/// keyed by the stable version ID, never the display number). A
/// latest entry and fixed entries of the same module coexist freely
/// — the latest slot never collides with a fixed slot, not even when
/// the latest entry currently resolves to the very version a fixed
/// entry pins. System head rewrites (merge re-anchoring, the
/// trash-time conversion) can leave a head holding a same-slot pair
/// they created; a commit that carries such an inherited pair
/// unchanged is not "adding" it and stays valid, but a commit may
/// never create a new same-slot pair or extend an inherited one.
/// A fixed (non-latest) entry may only reference an active formal
/// version — never a draft and never a version in the recycle bin.
/// Every entry also receives a stable entry ID (see the payload
/// handling below).
pub fn commit_index_entries(
    conn: &mut Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let commit_id = commit_index_entries_tx(&tx, index_id, branch, author, message, entries)?;
    tx.commit()?;
    Ok(commit_id)
}

/// The commit body of [`commit_index_entries`] without its
/// transaction management, for callers that already hold a
/// transaction on the connection (the submission landing,
/// line SR3-a): every validation above applies unchanged --
/// version slots, fixed purity, stable entry IDs -- only the
/// BEGIN/COMMIT shell belongs to the caller.
pub fn commit_index_entries_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, false, &std::collections::HashSet::new(), false)
}

/// The branch-merge form of [`commit_index_entries_tx`]
/// (line YU): identical validations, but an incoming entry
/// ID is also honoured when it stands in `honored_ids` — the
/// entry IDs of the SOURCE branch's head, whose entries keep
/// their identity as they cross into the target branch (an
/// entry's ID is its identity across the whole index, and a
/// merge is precisely the act of two heads becoming one).
/// Only [`merge_index_branches`] may use this form, with the
/// source head it just merged from; ordinary commits keep
/// the parent-head rule.
pub fn commit_index_entries_merging_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
    honored_ids: &std::collections::HashSet<String>,
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, false, honored_ids, false)
}

/// The history-restore form of [`commit_index_entries_tx`]
/// (line G9): identical validations, but an incoming entry ID
/// is honoured even when the parent head no longer holds it --
/// the entry left the head (it was deleted, or moved out) and
/// a history replay is bringing it back with its own ID, the
/// index-entry analogue of `restore_module_page_references`.
/// Only the history layer's restore entry point
/// ([`restore_index_entry_sets`]) may use this form; ordinary
/// commits keep the parent-head rule, so a hand-written or
/// foreign ID still earns a fresh one there.
pub fn commit_index_entries_restoring_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, true, &std::collections::HashSet::new(), false)
}

/// An imported PPT may intentionally repeat a slide. Each occurrence
/// receives its own entry ID. Ordinary commits retain the uniqueness check.
pub(super) fn commit_import_sequence(
    conn: &mut Connection, index_id: &str, author: &str, message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    commit_index_entries_tx_impl(&tx, index_id, "main", author, message, entries,
        false, &std::collections::HashSet::new(), true)?;
    tx.commit()
}

/// Page count of the language group an entry resolves to in
/// its stored language: a fixed entry's own group, a
/// follow-latest entry's currently resolved formal version's
/// group (the same per-language resolution the read chain
/// runs, without a base-order walk -- the stored language is
/// the entry's own). `None` when no such group can be found
/// (a follow-latest entry whose language no active formal
/// version carries and whose anchor version does not carry
/// it either): the caller then refuses to persist a
/// page_order it cannot verify, rather than storing a
/// permutation that may silently reorder a group it was
/// never written for.
fn entry_resolved_group_page_count(
    conn: &Connection,
    version: &ModuleVersion,
    is_latest: bool,
    language: &str,
    anchor_has_language: bool,
) -> rusqlite::Result<Option<usize>> {
    if !is_latest {
        return Ok(Some(list_pages(conn, &version.id, language)?.len()));
    }
    match latest_active_formal_version_for_language(conn, &version.module_id, language, &[])? {
        Some(resolution) => Ok(Some(
            list_pages(conn, &resolution.version.id, &resolution.language)?.len(),
        )),
        None if anchor_has_language => {
            Ok(Some(list_pages(conn, &version.id, language)?.len()))
        }
        None => Ok(None),
    }
}

fn commit_index_entries_tx_impl(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
    honor_restored_ids: bool,
    extra_honored_ids: &std::collections::HashSet<String>,
    import_sequence: bool,
) -> rusqlite::Result<String> {
    // A binned index takes no commits in any form —
    // ordinary, branch-merge, history-restore and the
    // cross-index move all land through this body.
    ensure_index_active(conn, index_id)?;
    let parent: Option<String> = conn.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id, branch],
        |r| r.get(0),
    )?;
    let commit_id = crate::auth::new_id("ic");
    let created_ms = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![commit_id, index_id, branch, parent, author, message, created_ms],
    )?;
    // Stable entry IDs: an entry is born with an ID in the first commit
    // that contains it and keeps that ID in every later head commit
    // (reorder, policy conversion, re-anchoring) for as long as it
    // survives. The ID lives in the entry payload next to the other
    // embedded identity fields (module_id/version_id/language), so the
    // head-rewriting paths that copy the payload — merge re-anchoring
    // and the trash-time conversion — carry it without knowing about
    // it. An incoming ID is honored only when the parent head contains
    // it and no earlier entry in this commit claimed it; anything else
    // (a re-added entry, an entry copied in from another index, a
    // hand-written ID) is a new entry and receives a fresh ID, so an
    // entry's ID ends when the entry leaves the head.
    // The parent head's entries, by their stable IDs: the set of
    // honor-able IDs, plus each ID's version slot — the slot map is
    // what lets the uniqueness check below tell a pair a commit
    // *inherits unchanged* from a system-written head apart from a
    // pair the commit itself would create.
    let mut parent_entry_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut parent_slots: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    // Each parent entry's identity plus its stored page_order,
    // for the page_order length check below: an order carried
    // unchanged on the very same entry identity is inherited,
    // not newly authored by this commit.
    let mut parent_page_orders: std::collections::HashMap<
        String,
        (String, String, String, bool, Option<serde_json::Value>),
    > = std::collections::HashMap::new();
    if let Some(parent_id) = &parent {
        let mut stmt = conn.prepare(
            "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries WHERE commit_id=?1"
        )?;
        let rows = stmt.query_map(params![parent_id], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, String>(1)?,
            r.get::<_, String>(2)?, r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for (module_id, version_id, language, policy_json, entry_json) in &rows {
            let payload = serde_json::from_str::<serde_json::Value>(entry_json).ok();
            let entry_id = payload.as_ref()
                .and_then(|value| value.get("entry_id")
                    .and_then(|id| id.as_str()).map(str::to_string));
            if let Some(entry_id) = entry_id {
                parent_slots.insert(entry_id.clone(), (
                    module_id.clone(),
                    index_entry_slot_key(policy_json, version_id, entry_json),
                ));
                parent_page_orders.insert(entry_id.clone(), (
                    module_id.clone(),
                    version_id.clone(),
                    normalize_language_code(language)
                        .unwrap_or_else(|| language.trim().to_ascii_lowercase()),
                    entry_policy_is_latest(policy_json),
                    payload.as_ref()
                        .and_then(|value| value.get("page_order").cloned()),
                ));
                parent_entry_ids.insert(entry_id);
            }
        }
    }
    let mut claimed_entry_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut committed_slots: Vec<(String, String, String)> = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        // A purged entry may survive a reorder or repair of a sibling. Copy
        // only an exact parent row, once. Never admit a new dangling identity.
        let Some(version) = get_version(conn, &entry.version_id)? else {
            let payload: serde_json::Value = serde_json::from_str(&entry.entry_json)
                .map_err(|_| rusqlite::Error::QueryReturnedNoRows)?;
            let id = payload["entry_id"].as_str().ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let (mid, slot) = parent_slots.get(id).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            if !claimed_entry_ids.insert(id.to_owned()) || conn.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 SELECT ?1,?2,module_id,version_id,language,policy_json,entry_json FROM module_index_entries
                 WHERE commit_id=?3 AND version_id=?4 AND language=?5 AND policy_json=?6 AND entry_json=?7",
                params![commit_id, position as i64, parent, entry.version_id, entry.language,
                        entry.policy_json, entry.entry_json],
            )? != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            committed_slots.push((id.to_owned(), mid.clone(), slot.clone()));
            continue;
        };
        if resolve_version_id(conn, &entry.version_id)? != entry.version_id {
            return Err(rusqlite::Error::InvalidParameterName("new commits cannot add a consumed version".into()));
        }
        let is_latest = entry_policy_is_latest(&entry.policy_json);
        if !is_latest {
            // A fixed entry may only reference an active formal version
            // (rulings 2026-12-06 00:12/00:13): never a draft, never a
            // version sitting in the recycle bin. (Consumed versions
            // are rejected above for every entry.) Follow-latest entries
            // only need their module to exist, which the version lookup
            // above already establishes.
            if version.kind != VersionKind::Formal && !super::paste_module::pasted_formal_identity(conn, &entry.version_id)? {
                return Err(rusqlite::Error::InvalidParameterName("fixed index entries must reference a formal version".into()));
            }
            if version.trashed_ms.is_some() {
                return Err(rusqlite::Error::InvalidParameterName("fixed index entries cannot reference a version in the recycle bin".into()));
            }
        }
        // D12: one canonical spelling per language (zh-cn
        // lands as zh) and malformed codes never reach
        // storage, for latest entries too.
        let language = normalize_language_code(&entry.language)
            .ok_or_else(|| rusqlite::Error::InvalidParameterName(
                "index entries require an explicit language".into()))?;
        let has_language: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_language_contents WHERE version_id=?1 AND language=?2)",
            params![entry.version_id, language],
            |r| r.get(0),
        )?;
        if !has_language && !is_latest {
            return Err(rusqlite::Error::InvalidParameterName("index entry language does not exist in the referenced version".into()));
        }
        let mut payload: serde_json::Value = serde_json::from_str(&entry.entry_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("entry_json must be valid JSON".into()))?;
        let object = payload.as_object_mut()
            .ok_or_else(|| rusqlite::Error::InvalidParameterName("entry_json must be a JSON object".into()))?;
        page_order::validate_single_page(conn, &entry.version_id, &language, &entry.policy_json, object)?;
        if let Some(value) = object.get("page_order").cloned() {
            let order: Vec<usize> = serde_json::from_value(value.clone())
                .map_err(|_| rusqlite::Error::InvalidParameterName("索引页序格式错误".into()))?;
            if !valid_page_order(&order, order.len()) {
                return Err(rusqlite::Error::InvalidParameterName("索引页序包含重复或越界页码".into()));
            }
            if order.iter().copied().eq(0..order.len()) {
                object.remove("page_order");
            } else {
                // A permutation alone is not enough: its length
                // must equal the page count of the language
                // group this entry resolves to, or the stored
                // order would silently reorder a group it was
                // never written for (a same-count replacement
                // module, a stale order from another group).
                // The one exemption is inheritance: the exact
                // order already stored on this same entry
                // identity (same module, version, language and
                // policy) in the parent head. A follow-latest
                // entry's resolved group can drift after the
                // order was authored; the read chain already
                // falls back to native order on a length
                // mismatch, so re-committing the unchanged
                // entry (an unrelated edit, a sibling repair)
                // must not lock the whole index out. Any change
                // to the order or the identity re-arms the
                // strict check.
                let inherited = object.get("entry_id")
                    .and_then(|id| id.as_str())
                    .filter(|id| !claimed_entry_ids.contains(*id))
                    .and_then(|id| parent_page_orders.get(id))
                    .is_some_and(|(module_id, version_id, parent_language, parent_is_latest, parent_order)| {
                        module_id == &version.module_id
                            && version_id == &entry.version_id
                            && parent_language == &language
                            && *parent_is_latest == is_latest
                            && parent_order.as_ref() == Some(&value)
                    });
                if !inherited {
                    match entry_resolved_group_page_count(
                        conn, &version, is_latest, &language, has_language,
                    )? {
                        Some(count) if count == order.len() => {}
                        Some(count) => {
                            return Err(rusqlite::Error::InvalidParameterName(format!(
                                "索引页序页数与条目解析语言组不一致（页序 {} 页，语言组 {} 页）",
                                order.len(), count
                            )));
                        }
                        None => {
                            return Err(rusqlite::Error::InvalidParameterName(
                                "索引页序无法校验：条目解析语言组不存在".into(),
                            ));
                        }
                    }
                }
            }
        }
        object.insert("module_id".into(), serde_json::Value::String(version.module_id.clone()));
        object.insert("version_id".into(), serde_json::Value::String(entry.version_id.clone()));
        object.insert("language".into(), serde_json::Value::String(language.clone()));
        let entry_id = object.get("entry_id")
            .and_then(|value| value.as_str()).map(str::to_string)
            // Ordinary commits honour an incoming ID only when
            // the parent head holds it; a history restore
            // (honor_restored_ids) also honours an ID the head
            // no longer holds -- that is precisely the deleted
            // or moved-out entry coming back. An ID claimed by
            // an earlier entry of this same commit is never
            // honoured in either mode.
            .filter(|id| !claimed_entry_ids.contains(id)
                && (honor_restored_ids || parent_entry_ids.contains(id)
                    || extra_honored_ids.contains(id)))
            .unwrap_or_else(|| crate::auth::new_id("ie"));
        claimed_entry_ids.insert(entry_id.clone());
        committed_slots.push((entry_id.clone(), version.module_id.clone(),
            index_entry_slot_key(&entry.policy_json, &entry.version_id, &entry.entry_json)));
        object.insert("entry_id".into(), serde_json::Value::String(entry_id));
        let _policy: serde_json::Value = serde_json::from_str(&entry.policy_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("policy_json must be valid JSON".into()))?;
        conn.execute(
            "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![commit_id, position as i64, version.module_id, entry.version_id, language, entry.policy_json, payload.to_string()],
        )?;
    }
    // Version-slot uniqueness (rulings 2026-12-06 02:15/02:19):
    // a slot may be held by more than one entry only when every
    // holder inherited it unchanged from the parent head — a state
    // only system head rewrites create (a merge re-anchoring two
    // pinned versions onto one survivor, a trash-time conversion
    // landing beside a pre-existing follow-latest entry). Any
    // holder that is new, or whose slot changed in this commit,
    // makes the pair a duplicate *addition*: reject the whole
    // commit, naming the module and the slot. Nothing is silently
    // overwritten, re-policied or merged.
    let mut slot_holders: std::collections::HashMap<(String, String), Vec<bool>> =
        std::collections::HashMap::new();
    for (entry_id, module_id, slot) in &committed_slots {
        let inherited = parent_slots.get(entry_id)
            .is_some_and(|(m, s)| m == module_id && s == slot);
        slot_holders
            .entry((module_id.clone(), slot.clone()))
            .or_default()
            .push(inherited);
    }
    for ((module_id, slot), holders) in &slot_holders {
        if !import_sequence && holders.len() > 1 && holders.iter().any(|inherited| !*inherited) {
            return Err(rusqlite::Error::InvalidParameterName(if slot == "latest" {
                format!("index entries contain more than one follow-latest entry for module {module_id}")
            } else {
                format!(
                    "index entries contain module {module_id} version {} more than once",
                    slot.strip_prefix("fixed:").unwrap_or(slot)
                )
            }));
        }
    }
    conn.execute(
        "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
        params![index_id, branch, commit_id],
    )?;
    Ok(commit_id)
}

/// Move entries between two index heads (two indexes, or two
/// branches of one index) in ONE transaction: the core door
/// behind the cross-index cut-paste (Codex 279ce4c0). The
/// request carries both sides' expected entry sets; either
/// head having moved since the cut refuses the whole move.
/// Both commits land or neither does -- the target splice
/// (with the ordinary commit validations: version slots,
/// fixed purity, language existence) and the source removal
/// share this transaction, so a slot collision in the target
/// leaves the source head untouched. Moved entries are new
/// entries in the target head (the ordinary parent-head ID
/// rule mints fresh IDs there; the source IDs retire with
/// the removal), exactly as the two-commit road behaved.
pub fn move_index_entries_atomic(
    conn: &mut Connection,
    req: &IndexMoveRequest,
    author: &str,
) -> rusqlite::Result<()> {
    if req.source == req.target && req.source_branch == req.target_branch {
        return Err(rusqlite::Error::InvalidParameterName(
            "请选择另一索引或分支".into(),
        ));
    }
    let tx = conn.transaction()?;
    for (id, branch, expected) in [
        (&req.source, &req.source_branch, &req.source_before),
        (&req.target, &req.target_branch, &req.target_before),
    ] {
        let current = match get_index_branch_head(&tx, id, branch)? {
            Some(head) => read_index_entries(&tx, &head)?,
            None => Vec::new(),
        };
        if &current != expected {
            return Err(rusqlite::Error::InvalidParameterName(
                "索引已变更，请刷新后重新剪切".into(),
            ));
        }
    }
    let mut taken = std::collections::HashSet::new();
    let mut moved = Vec::new();
    for &i in &req.positions {
        if !taken.insert(i) {
            return Err(rusqlite::Error::InvalidParameterName(
                "移动条目重复".into(),
            ));
        }
        moved.push(req.source_before.get(i).cloned().ok_or_else(|| {
            rusqlite::Error::InvalidParameterName("来源条目已变更".into())
        })?);
    }
    if moved.is_empty() || req.at > req.target_before.len() {
        return Err(rusqlite::Error::InvalidParameterName(
            "移动位置无效".into(),
        ));
    }
    let remaining = req
        .source_before
        .iter()
        .enumerate()
        .filter(|(i, _)| !taken.contains(i))
        .map(|(_, r)| r.clone())
        .collect::<Vec<_>>();
    let mut target = req.target_before.clone();
    target.splice(req.at..req.at, moved);
    commit_index_entries_tx(&tx, &req.target, &req.target_branch, author, "移入索引条目", &target)?;
    commit_index_entries_tx(&tx, &req.source, &req.source_branch, author, "移出索引条目", &remaining)?;
    tx.commit()
}
