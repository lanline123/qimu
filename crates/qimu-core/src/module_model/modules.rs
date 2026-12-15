//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Create a module in an authorization group. Module identity is stable across versions.
pub fn create_module_in_group(
    conn: &Connection,
    name: &str,
    description: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<Module> {
    let name = name.trim();
    let group_id = group_id.trim();
    if name.is_empty() || group_id.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name and group are required".into()));
    }
    let module = Module {
        id: crate::auth::new_id("mod"),
        name: name.to_string(),
        description: description.to_string(),
        group_id: group_id.to_string(),
        folder_id: folder_id.trim().to_string(),
        created_ms: crate::auth::now_ms(),
        seat: 0,
        pinned_in_use_version_id: None,
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id, module.name, module.description, module.group_id, module.folder_id, module.created_ms],
    )?;
    Ok(module)
}

/// Convenience constructor for internal/test modules without an organization scope.
pub fn create_module(
    conn: &Connection,
    name: &str,
    description: &str,
) -> rusqlite::Result<Module> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name is required".into()));
    }
    let module = Module {
        id: crate::auth::new_id("mod"),
        name: name.to_string(),
        description: description.to_string(),
        group_id: String::new(),
        folder_id: String::new(),
        created_ms: crate::auth::now_ms(),
        seat: 0,
        pinned_in_use_version_id: None,
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id, module.name, module.description, module.group_id, module.folder_id, module.created_ms],
    )?;
    Ok(module)
}

/// Load a module by its stable identity.
pub fn get_module(conn: &Connection, module_id: &str) -> rusqlite::Result<Option<Module>> {
    conn.query_row(
        "SELECT id,name,description,group_id,folder_id,created_ms,seat,pinned_in_use_version_id FROM modules WHERE id=?1",
        params![module_id],
        |r| Ok(Module {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            group_id: r.get(3)?,
            folder_id: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
            pinned_in_use_version_id: r.get(7)?,
        }),
    ).optional()
}

/// List modules by creation order. Modules sitting in the
/// recycle bin (line XT-1, gap G5) are not listed: every wall
/// and the canonical search read through this list, and a
/// trashed module counts as gone for all of them — it is read
/// back through `list_trashed_modules` instead.
pub fn list_modules(conn: &Connection) -> rusqlite::Result<Vec<Module>> {
    let mut stmt = conn.prepare(
        "SELECT id,name,description,group_id,folder_id,created_ms,seat,pinned_in_use_version_id FROM modules
         WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=modules.id)
         ORDER BY created_ms,id"
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Module {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            group_id: r.get(3)?,
            folder_id: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
            pinned_in_use_version_id: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// Update the module's display metadata without changing its identity or versions.
pub fn update_module(
    conn: &Connection,
    module_id: &str,
    name: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name is required".into()));
    }
    let changed = conn.execute(
        "UPDATE modules SET name=?2,description=?3 WHERE id=?1",
        params![module_id, name, description],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Re-file a module under another folder (line UF: the #30
/// wall's card drop onto a folder section, and the card menu's
/// move-to-folder). Folder filing is pure placement: the
/// module's identity, versions and index references do not
/// move with it (move ≠ merge). An empty folder id files the
/// module under 未分类. The seat clears with the home change
/// (line WK): a seat is only meaningful inside the group it
/// was numbered in, so the module joins its new group
/// unseated, at its end — the index side's caliber
/// (Store::move_index).
pub fn set_module_folder(
    conn: &Connection,
    module_id: &str,
    folder_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE modules SET folder_id=?2, seat=0 WHERE id=?1",
        params![module_id, folder_id.trim()],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Pin one of the module's formal versions as its in-use
/// version (line YC, user ruling 2026-12-07 12:37: the #31
/// version cards' 使用 button). The pin is a stored state,
/// not a derivation: while it stands, the unified in-use
/// resolution (`latest_active_formal_version` and its
/// per-language sibling) returns the pinned version on
/// every face. Pin purity mirrors the fixed-entry purity
/// (ruling 2026-12-06 00:12, no exceptions): only an active
/// formal version of this module can be pinned — a draft,
/// a trashed version, a consumed version or another
/// module's version is refused whole.
pub fn set_module_in_use_pin(
    conn: &mut Connection,
    module_id: &str,
    version_id: &str,
) -> rusqlite::Result<Module> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let version = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.module_id != module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "the pinned version belongs to another module".into(),
        ));
    }
    if version.kind != VersionKind::Formal
        || version.trashed_ms.is_some()
        || resolve_version_id(&tx, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active formal version can be pinned as in use".into(),
        ));
    }
    tx.execute(
        "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
        params![module_id, version_id],
    )?;
    let module = get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(module)
}

/// Return the module to the automatic mode （保持最新）:
/// clear the in-use pin so the resolution derives the
/// greatest active formal number again (line YC, the #31
/// version section's 保持最新 button). Clearing a module
/// that stands unpinned is a no-op success — the button
/// stands greyed in that state, but the road does not
/// depend on the face's gating.
pub fn clear_module_in_use_pin(conn: &mut Connection, module_id: &str) -> rusqlite::Result<Module> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.execute(
        "UPDATE modules SET pinned_in_use_version_id=NULL WHERE id=?1",
        params![module_id],
    )?;
    let module = get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(module)
}

/// Keep a module's in-use pin honest inside a mutation
/// that changed its version set (line YC): the pin follows
/// the consumption chain to its surviving end — the same
/// identity walk fixed index entries read through — and
/// stands only while that end is an active formal version
/// of the module. A pin whose target was trashed, consumed
/// by a draft subject, demoted or removed outright clears
/// here, in the caller's transaction, so resolution falls
/// back to the derived 保持最新 from the same commit
/// onward. Restores never call this: a cleared pin is not
/// pulled back, exactly as trash-time fixed-entry
/// conversions are not pulled back (ruling 2026-12-05
/// 23:47).
pub(crate) fn refresh_in_use_pin_tx(conn: &Connection, module_id: &str) -> rusqlite::Result<()> {
    let pinned: Option<String> = conn
        .query_row(
            "SELECT pinned_in_use_version_id FROM modules WHERE id=?1",
            params![module_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(pinned) = pinned else {
        return Ok(());
    };
    let resolved = resolve_version_id(conn, &pinned)?;
    let stands = active_formal_versions(conn, module_id)?
        .iter()
        .any(|v| v.id == resolved);
    if stands {
        if resolved != pinned {
            conn.execute(
                "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
                params![module_id, resolved],
            )?;
        }
    } else {
        conn.execute(
            "UPDATE modules SET pinned_in_use_version_id=NULL WHERE id=?1",
            params![module_id],
        )?;
    }
    Ok(())
}

/// Reseat a batch of modules inside their shared home folder
/// group (the #30 wall's in-wall drag sort, line WK —
/// `Store::reseat_indexes`' surgery carried to the canonical
/// module table): the batch, taken in the group's current
/// display sequence, is lifted out and reinserted in front of
/// `before_id` (None = the group's end; a before_id inside
/// the batch or outside the group seats the batch at the
/// end). The group's members are then renumbered 1..n along
/// the new order; no other group's seats are touched, because
/// the wall reads seats only within a folder partition.
/// Every id must exist and share one home group — a
/// cross-folder batch is a rehome, not a reseat, and is
/// refused whole rather than half-applied. The group's
/// display sequence is seated members by seat, the unseated
/// in creation order behind them — the sequence the wall's
/// section partition preserves from `list_modules`.
pub fn reseat_modules(
    conn: &Connection,
    ids: &[String],
    before_id: Option<&str>,
) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let all = list_modules(conn)?;
    let want: std::collections::HashSet<&String> = ids.iter().collect();
    if all.iter().filter(|m| want.contains(&m.id)).count() != want.len() {
        return Err(rusqlite::Error::InvalidParameterName(
            "要重排的模块不存在".into(),
        ));
    }
    let first = all
        .iter()
        .find(|m| want.contains(&m.id))
        .ok_or_else(|| {
            rusqlite::Error::InvalidParameterName("要重排的模块不存在".into())
        })?;
    let group = first.folder_id.clone();
    // The group's current display sequence.
    let mut members: Vec<&Module> =
        all.iter().filter(|m| m.folder_id == group).collect();
    members.sort_by_key(|m| (m.seat == 0, m.seat));
    // The batch in that same sequence (the caller's id order
    // is not trusted — move_units' discipline).
    let batch: Vec<String> = members
        .iter()
        .filter(|m| want.contains(&m.id))
        .map(|m| m.id.clone())
        .collect();
    if batch.len() != want.len() {
        // Every named module exists (checked above) but some
        // live in another group: a cross-folder batch is a
        // rehome, not a reseat.
        return Err(rusqlite::Error::InvalidParameterName(
            "只能在同一文件夹内重排模块".into(),
        ));
    }
    let mut seq: Vec<String> = members.iter().map(|m| m.id.clone()).collect();
    seq.retain(|x| !batch.contains(x));
    let pos = before_id
        .and_then(|b| seq.iter().position(|x| x == b))
        .unwrap_or(seq.len());
    for (off, id) in batch.iter().enumerate() {
        seq.insert(pos + off, id.clone());
    }
    let tx = conn.unchecked_transaction()?;
    for (idx, mid) in seq.iter().enumerate() {
        tx.execute(
            "UPDATE modules SET seat=?2 WHERE id=?1",
            params![mid, (idx + 1) as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Duplicate a whole module (line S3, user ruling
/// 2026-12-15: 复制模块＝整模块副本含全部版本）: a fresh
/// module identity carrying every ACTIVE version of the
/// source — drafts and formals alike, kind, formal number,
/// card name and position preserved (numbers are per-module,
/// so the copy's formals keep theirs), every language group
/// with its page references re-minted against the SAME page
/// entities (references copy, entities never do — the
/// `copy_version` stance), provenance carried verbatim, and
/// the in-use pin re-pointed at the copied version it named.
/// Versions in the recycle bin and consumed tombstones are
/// not active stock and do not travel (the bin is a deletion
/// state, not content). The copy files under `folder_id`
/// (None = the source's own folder), named with the standing
/// 副本 suffix, seat unseated — the caller reseats it at the
/// paste seam. One transaction: a failed duplicate leaves
/// nothing behind.
pub fn duplicate_module(
    conn: &mut Connection,
    source_module_id: &str,
    folder_id: Option<&str>,
) -> rusqlite::Result<Module> {
    let tx = conn.transaction()?;
    let source = get_module(&tx, source_module_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(&tx, source_module_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot duplicate a module in the recycle bin".into(),
        ));
    }
    let copy = Module {
        id: crate::auth::new_id("mod"),
        name: format!("{} 副本", source.name),
        description: source.description.clone(),
        group_id: source.group_id.clone(),
        folder_id: folder_id
            .map(|f| f.trim().to_string())
            .unwrap_or_else(|| source.folder_id.clone()),
        created_ms: crate::auth::now_ms(),
        seat: 0,
        pinned_in_use_version_id: None,
    };
    tx.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![copy.id, copy.name, copy.description, copy.group_id, copy.folder_id, copy.created_ms],
    )?;
    let mut pin_copy: Option<String> = None;
    for version in list_versions(&tx, source_module_id)? {
        let new_version_id = crate::auth::new_id("mv");
        tx.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position,name)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                new_version_id,
                copy.id,
                version.kind.as_str(),
                version.number,
                crate::auth::now_ms(),
                version.position,
                version.name
            ],
        )?;
        if source.pinned_in_use_version_id.as_deref() == Some(version.id.as_str()) {
            pin_copy = Some(new_version_id.clone());
        }
        // Review marks travel with the copied version (the
        // mark is the version's own fact, 机翻/需复核 included);
        // the table lives in the store schema, so its absence
        // (a bare module-model connection) is not an error.
        let marks_installed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='version_review_marks')",
            [],
            |r| r.get::<_, i64>(0),
        )? != 0;
        if marks_installed {
            tx.execute(
                "INSERT OR IGNORE INTO version_review_marks(version_id,source,marked_ms)
                 SELECT ?2,source,marked_ms FROM version_review_marks WHERE version_id=?1",
                params![version.id, new_version_id],
            )?;
        }
        for language in list_languages(&tx, &version.id)? {
            let (_, target_group) =
                ensure_language_group(&tx, &new_version_id, &language.language)?;
            let refs = {
                let mut stmt = tx.prepare(
                    "SELECT page_id,position,provenance FROM module_page_references
                     WHERE group_id=?1 ORDER BY position",
                )?;
                let rows = stmt.query_map(params![language.page_group_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for (page_id, position, provenance) in refs {
                tx.execute(
                    "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
                     VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        crate::auth::new_id("pref"),
                        target_group.id,
                        page_id,
                        position,
                        crate::auth::now_ms(),
                        provenance
                    ],
                )?;
            }
        }
    }
    if let Some(pin) = &pin_copy {
        tx.execute(
            "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
            params![copy.id, pin],
        )?;
    }
    let module = get_module(&tx, &copy.id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(module)
}
