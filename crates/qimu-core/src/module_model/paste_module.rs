//! A cut from the module wall into a module's version list.
//! Commit ownership, language groups and every live reference together.
use super::*;

#[derive(Debug, Clone, Deserialize)]
pub struct ModulePasteRequest {
    pub source_module_id: String,
    pub target_module_id: String,
    #[serde(default)]
    pub target_version_id: Option<String>,
    #[serde(default)]
    pub at_gap: bool,
    #[serde(default)]
    pub before_version_id: Option<String>,
    #[serde(default)]
    pub after_version_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModulePasteOutcome {
    pub bound_version_id: Option<String>,
    pub added_languages: Vec<String>,
    pub inserted_version_ids: Vec<String>,
}

fn invalid(message: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message.into())
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name], |r| r.get(0),
    )
}

/// A version demoted by a module paste can keep existing exact references.
/// Ordinary drafts are still ineligible for fixed entries.
pub(super) fn pasted_formal_identity(conn: &Connection, version_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pasted_formals WHERE version_id=?1)",
        [version_id], |r| r.get(0),
    )
}

type ReferenceMap = std::collections::HashMap<String, String>;

pub(super) fn rebind_references(
    tx: &Connection,
    source: &str,
    target: &str,
    mapping: &ReferenceMap,
) -> rusqlite::Result<usize> {
    // Binned indexes rebind too when their module
    // dissolves: the source module row is about to cease
    // existing, so leaving a binned index's latest entry
    // anchored to it would restore a dangling reference
    // (and a dual-latest pair the dedup never saw). The
    // bin still takes no other system writes.
    let mut stmt = tx.prepare(
        "SELECT DISTINCT b.index_id,b.name,b.head_commit_id
         FROM module_index_branches b JOIN module_index_entries e ON e.commit_id=b.head_commit_id
         WHERE (e.module_id=?1
            OR e.version_id IN (SELECT id FROM module_versions WHERE module_id=?1))
         ORDER BY b.index_id,b.name",
    )?;
    let heads = stmt.query_map([source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let changed = heads.len();
    for (index, branch, head) in heads {
        let mut stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position",
        )?;
        let rows = stmt.query_map([&head], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','剪切粘贴：迁移模块引用',?5)",
            params![commit_id, index, branch, head, crate::auth::now_ms()],
        )?;
        // Ruling 2026-12-20 (dual latest): merging two modules
        // that both stand follow-latest in one index dedupes to
        // ONE keep-latest entry, whatever the languages (the
        // latest slot is one per module, not per language).
        // The target side's entry survives at its position and
        // keeps following; the source side's is removed, never
        // locked. With no target latest, the first source
        // latest survives re-anchored and any further source
        // latest (pre-existing slot violation) is removed too.
        let from_source = |module: &str, version: &str| {
            module == source || mapping.contains_key(version)
        };
        let keep_latest = rows.iter()
            .find(|r| r.1 == target && entry_policy_is_latest(&r.4))
            .or_else(|| rows.iter().find(|r| {
                from_source(&r.1, &r.2) && entry_policy_is_latest(&r.4)
            }))
            .map(|r| r.0);
        let mut next_position: i64 = 0;
        for (position, mut module, mut version, language, policy, mut entry) in rows {
            let source_side = from_source(&module, &version);
            if (source_side || module == target)
                && entry_policy_is_latest(&policy)
                && keep_latest != Some(position)
            {
                continue;
            }
            if source_side {
                version = match mapping.get(&version) {
                    Some(id) => id.clone(),
                    None if entry_policy_is_latest(&policy) => {
                        standing_id(tx, source, &language, Some(&version))?
                    }
                    None => return Err(invalid("有索引引用无法找到对应版本，未移动来源模块")),
                };
                module = target.into();
                let mut value: serde_json::Value = serde_json::from_str(&entry)
                    .map_err(|_| invalid("索引条目无效，无法安全改绑"))?;
                let object = value.as_object_mut().ok_or_else(|| invalid("索引条目无效，无法安全改绑"))?;
                object.insert("module_id".into(), serde_json::Value::String(module.clone()));
                object.insert("version_id".into(), serde_json::Value::String(version.clone()));
                entry = value.to_string();
            }
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, next_position, module, version, language, policy, entry],
            )?;
            next_position += 1;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index, branch, commit_id],
        )?;
    }

    update_latest_pins(tx, source, Some(target))?;
    let has_products = table_exists(tx, "product_materials")?;
    for (from, to) in mapping {
        // A legacy frozen publication without captured pages cannot be
        // guaranteed unchanged. Refuse instead of silently moving it.
        let legacy_frozen: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_index_pins p
             JOIN module_index_publish_policy pol ON pol.index_id=p.index_id AND pol.strategy='frozen'
             WHERE p.version_id=?1
             AND NOT EXISTS(SELECT 1 FROM module_index_trash t WHERE t.index_id=p.index_id)
             AND NOT EXISTS(SELECT 1 FROM module_index_frozen_manifests f WHERE f.index_id=p.index_id))",
            [from], |r| r.get(0),
        )?;
        if legacy_frozen {
            return Err(invalid("旧冻结演示没有页面快照，本次未合并"));
        }
        tx.execute(
            "UPDATE module_index_pins SET module_id=?2,version_id=?3 WHERE version_id=?1
             AND NOT EXISTS(SELECT 1 FROM module_index_publish_policy pol
                WHERE pol.index_id=module_index_pins.index_id AND pol.strategy='frozen')",
            params![from, target, to],
        )?;
        if has_products && from != to {
            tx.execute(
                "UPDATE product_materials SET ref_id=?2 WHERE ref_kind='module_version' AND ref_id=?1",
                params![from, to],
            )?;
        }
        // The product fallback row names the module whose
        // latest stands in for a trashed version: it must
        // follow the version (and the module) across the
        // dissolution or it resolves against a dead module.
        if table_exists(tx, "product_version_fallback")? {
            tx.execute(
                "UPDATE product_version_fallback SET module_id=?2,version_id=?3 WHERE version_id=?1",
                params![from, target, to],
            )?;
        }
    }
    if table_exists(tx, "product_version_fallback")? {
        tx.execute(
            "UPDATE product_version_fallback SET module_id=?2 WHERE module_id=?1",
            params![source, target],
        )?;
    }
    Ok(changed)
}

/// A single-version operation cannot guess a replacement for an exact
/// reference. Following-latest entries alone never block the move.
pub(super) fn guard_exact_departure(tx: &Connection, id: &str) -> rusqlite::Result<()> {
    // Walk backwards from the survivor. Historical references may still name
    // any consumed predecessor, including one no longer in module_versions.
    // UNION deduplicates branches and terminates even on cyclic legacy data.
    const LINEAGE: &str = "WITH RECURSIVE lineage(id) AS (
        SELECT ?1
        UNION
        SELECT c.version_id FROM module_version_consumptions c
        JOIN lineage l ON l.id=c.survivor_version_id
    )";
    let mut stmt = tx.prepare(&format!(
        "{LINEAGE} SELECT e.policy_json FROM module_index_entries e
         JOIN module_index_branches b ON b.head_commit_id=e.commit_id
         WHERE e.version_id IN (SELECT id FROM lineage)
           AND NOT EXISTS(SELECT 1 FROM module_index_trash t WHERE t.index_id=b.index_id)"
    ))?;
    for policy in stmt.query_map([id], |r| r.get::<_, String>(0))? {
        if !entry_policy_is_latest(&policy?) {
            return Err(invalid("该版本已被锁定。请先指定替代版本，或复制并保留原版"));
        }
    }
    let mut stmt = tx.prepare(&format!(
        "{LINEAGE} SELECT p.index_id,p.policy_json,EXISTS(SELECT 1 FROM module_index_frozen_manifests f
            WHERE f.index_id=p.index_id) FROM module_index_pins p
         WHERE p.version_id IN (SELECT id FROM lineage)
           AND NOT EXISTS(SELECT 1 FROM module_index_trash t WHERE t.index_id=p.index_id)"
    ))?;
    for row in stmt.query_map([id], |r| Ok((r.get::<_, String>(0)?,r.get::<_, String>(1)?,r.get::<_, bool>(2)?)))? {
        let (index, policy, has_snapshot) = row?;
        let protected = match index_publish_strategy_tier(tx, &index)? {
            PublishStrategyTier::Frozen => !has_snapshot,
            PublishStrategyTier::Reviewed => true,
            PublishStrategyTier::Latest => !entry_policy_is_latest(&policy),
        };
        if protected {
            return Err(invalid("该版本仍有已发布引用。请保留原版并复制，或先处理发布引用"));
        }
    }
    if table_exists(tx, "product_materials")?
        && tx.query_row(
            &format!("{LINEAGE} SELECT EXISTS(SELECT 1 FROM product_materials
                WHERE ref_kind='module_version' AND ref_id IN (SELECT id FROM lineage))"),
            [id], |r| r.get::<_, bool>(0),
        )?
    {
        return Err(invalid("该版本或其合并前的版本仍被产品引用。请替换引用，或复制并保留原版"));
    }
    Ok(())
}

pub(super) fn module_reference_map(
    tx: &Connection,
    source: &str,
) -> rusqlite::Result<ReferenceMap> {
    let mut stmt = tx.prepare("SELECT id FROM module_versions WHERE module_id=?1")?;
    let ids = stmt.query_map([source], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter().map(|id| Ok((id.clone(), resolve_version_id(tx, &id)?))).collect()
}

/// Plan both active sets together before transferring ownership. Inactive
/// versions retain their historical numbers and never participate in a cascade.
pub(super) fn move_module_versions(
    tx: &Connection,
    source: &str,
    target: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = tx.prepare("SELECT id FROM module_versions WHERE module_id=?1 ORDER BY position,created_ms,id")?;
    let ids = stmt.query_map([source], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    // Capture the standing state before renumbering: the
    // target's effective latest (for the update-effect
    // ledger) and both in-use pins.
    let latest_before = latest_active_formal_version(tx, target)?.map(|v| v.id);
    let pin_of = |module: &str| -> rusqlite::Result<Option<String>> {
        Ok(tx
            .query_row(
                "SELECT pinned_in_use_version_id FROM modules WHERE id=?1",
                [module],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    };
    let target_pin = pin_of(target)?;
    let source_pin = pin_of(source)?;
    numbering::merge_order(tx, target, source)?;
    tx.execute("UPDATE module_versions SET module_id=?2 WHERE module_id=?1", params![source, target])?;
    // Inactive cards (trashed / consumed) keep their old
    // seats, which now collide with the merged active
    // wall's 0..n. Reseat only the colliding ones past
    // every standing seat; the rest keep their place.
    let active_len = list_versions(tx, target)?.len() as i64;
    let mut stmt = tx.prepare(
        "SELECT v.id,v.position FROM module_versions v WHERE v.module_id=?1
           AND (EXISTS(SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
             OR EXISTS(SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id))
         ORDER BY v.position,v.created_ms,v.id",
    )?;
    let inactive = stmt
        .query_map([target], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    let mut next_seat = inactive
        .iter()
        .map(|(_, pos)| pos + 1)
        .max()
        .unwrap_or(active_len)
        .max(active_len);
    for (id, pos) in inactive {
        if pos < active_len {
            tx.execute(
                "UPDATE module_versions SET position=?2 WHERE id=?1",
                params![id, next_seat],
            )?;
            next_seat += 1;
        }
    }
    // The source's in-use pin migrates when the target
    // stands unpinned — the pinned version's identity is
    // unchanged by the move (a consumed pin resolves to
    // its survivor, e.g. the simple-bind anchor). A pinned
    // target keeps its own pin.
    if target_pin.is_none() {
        if let Some(pinned) = source_pin {
            let resolved = resolve_version_id(tx, &pinned)?;
            if active_formal_versions(tx, target)?.iter().any(|v| v.id == resolved) {
                tx.execute(
                    "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
                    params![target, resolved],
                )?;
            }
        }
    }
    refresh_in_use_pin_tx(tx, target)?;
    // If the merged timeline flipped the effective latest
    // identity, follow-latest showrooms / products were
    // auto-updated by the merge — ledger it in this
    // transaction, exactly as a formalize landing does.
    if let Some(latest_after) = latest_active_formal_version(tx, target)? {
        record_auto_update_if_latest_moved(
            tx,
            target,
            &latest_after.id,
            latest_before.as_deref(),
        )?;
    }
    Ok(ids)
}

pub fn paste_cut_module(
    conn: &mut Connection,
    request: &ModulePasteRequest,
) -> rusqlite::Result<ModulePasteOutcome> {
    let source = &request.source_module_id;
    let target = &request.target_module_id;
    if source == target {
        return Err(invalid("不能把模块粘贴到自己"));
    }
    let tx = conn.transaction()?;
    for id in [source, target] {
        get_module(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if is_module_trashed(&tx, id)? {
            return Err(invalid("不能合并回收站中的模块"));
        }
    }
    guard_cached_source(&tx, source)?;
    guard_cached_target(&tx, target)?;
    let source_versions = list_versions(&tx, source)?;
    let target_versions = list_versions(&tx, target)?;
    if source_versions.is_empty() {
        return Err(invalid("来源模块没有可迁入的版本"));
    }
    let selected = request.target_version_id.as_ref().map(|id| {
        target_versions.iter().find(|v| v.id == *id)
            .ok_or_else(|| invalid("目标版本已变化，请重新选择"))
    }).transpose()?;

    let mut bound_version_id = None;
    let mut added_languages = Vec::new();
    if let (false, [incoming], Some(destination)) =
        (request.at_gap, source_versions.as_slice(), selected)
    {
        let incoming_groups = list_languages(&tx, &incoming.id)?;
        let destination_groups = list_languages(&tx, &destination.id)?;
        // Automatic language binding must never publish draft content or
        // demote a formal. Mixed kinds travel as separate version cards.
        if incoming.kind == destination.kind
            && !incoming_groups.is_empty()
            && incoming_groups.iter().all(|g| destination_groups.iter().all(|d| d.language != g.language))
        {
            guard_binding_target(&tx, &destination.id,
                &incoming_groups.iter().map(|g| g.language.clone()).collect::<Vec<_>>())?;
            for group in incoming_groups {
                tx.execute("UPDATE module_language_contents SET version_id=?2 WHERE id=?1",
                    params![group.id, destination.id])?;
                added_languages.push(group.language);
            }
            tx.execute(
                "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms) VALUES(?1,?2,?3)",
                params![incoming.id, destination.id, crate::auth::now_ms()],
            )?;
            if destination.kind == VersionKind::Draft && pasted_formal_identity(&tx, &incoming.id)? {
                tx.execute("INSERT OR IGNORE INTO module_pasted_formals(version_id) VALUES(?1)", [&destination.id])?;
            }
            bound_version_id = Some(destination.id.clone());
        }
    }

    let mapping = module_reference_map(&tx, source)?;
    rebind_references(&tx, source, target, &mapping)?;
    move_module_versions(&tx, source, target)?;
    tx.execute("DELETE FROM modules WHERE id=?1", [source])?;

    let inserted: Vec<_> = if bound_version_id.is_some() { Vec::new() } else { source_versions };
    // A gap selects independent transfer instead of language binding.
    // Validate the drop against the original wall, then keep the merged timeline.
    if request.at_gap {
        let at = match request.before_version_id.as_ref() {
            Some(before) => target_versions.iter().position(|v| &v.id == before)
                .ok_or_else(|| invalid("插入位置已变化，请重新选择"))?,
            None => target_versions.len(),
        };
        if target_versions.get(at.wrapping_sub(1)).map(|v| &v.id) != request.after_version_id.as_ref() {
            return Err(invalid("插入位置已变化，请重新选择"));
        }
    }
    tx.commit()?;
    Ok(ModulePasteOutcome {
        bound_version_id,
        added_languages,
        inserted_version_ids: inserted.into_iter().map(|v| v.id).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        super::super::schema::install(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('s','Source','',1),('t','Target','',2);",
        ).unwrap();
        conn
    }

    fn version(conn: &Connection, module: &str, id: &str, number: &str, date: i64, position: i64, language: &str) {
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES(?1,?2,'formal',?3,?4,?5)",
            params![id, module, number, date, position],
        ).unwrap();
        ensure_language_group(conn, id, language).unwrap();
    }

    fn request(card: Option<&str>) -> ModulePasteRequest {
        ModulePasteRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
            target_version_id: card.map(str::to_owned), at_gap: false,
            before_version_id: None, after_version_id: None,
        }
    }

    fn lock_source(conn: &mut Connection, source_version: &str) -> (String, String) {
        let index = create_index(conn, "Customer deck").unwrap();
        let head = commit_index_entries(conn, &index, "main", "tester", "lock English", &[
            ModuleIndexEntry {
                version_id: source_version.into(), language: "en".into(),
                policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into(),
            },
        ]).unwrap();
        set_index_pins(conn, &index, &head, &[]).unwrap();
        (index, head)
    }

    fn assert_lock(conn: &Connection, index: &str, original: &str, expected: &str) {
        let head = get_index_branch_head(conn, index, "main").unwrap().unwrap();
        assert_ne!(head, original);
        let entry = read_index_entries(&conn, &head).unwrap().remove(0);
        assert_eq!(entry.version_id, expected);
        assert!(!entry_policy_is_latest(&entry.policy_json));
        let resolved = read_index_entries_resolved_for_language(conn, original, Some("en"), &[])
            .unwrap().remove(0);
        assert_eq!((resolved.version_id.as_str(), resolved.language.as_str()), (expected, "en"));
        let pins = list_index_pins(conn, index).unwrap().unwrap();
        assert_eq!((pins.pins[0].module_id.as_str(), pins.pins[0].version_id.as_str()), ("t", expected));
    }

    #[test]
    fn paste_module_binds_only_selected_version_and_preserves_lock() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 20, 0, "en");
        version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
        version(&conn, "t", "t2", "2.0.0", 30, 1, "zh");
        let (index, original) = lock_source(&mut conn, "s1");
        let outcome = paste_cut_module(&mut conn, &request(Some("t1"))).unwrap();
        assert_eq!(outcome.bound_version_id.as_deref(), Some("t1"));
        assert_eq!(outcome.added_languages, ["en"]);
        assert_eq!(list_languages(&conn, "t1").unwrap().len(), 2);
        assert_eq!(list_languages(&conn, "t2").unwrap().len(), 1);
        assert!(get_module(&conn, "s").unwrap().is_none());
        assert_lock(&conn, &index, &original, "t1");
    }

    #[test]
    fn paste_module_batches_by_creation_date_even_on_card_and_keeps_locks() {
        let mut conn = setup();
        version(&conn, "s", "s2", "2.0.0", 25, 0, "en");
        version(&conn, "s", "s1", "1.0.0", 15, 1, "en");
        version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
        version(&conn, "t", "t2", "2.0.0", 20, 1, "zh");
        let (index, original) = lock_source(&mut conn, "s1");
        let outcome = paste_cut_module(&mut conn, &request(Some("t1"))).unwrap();
        assert!(outcome.bound_version_id.is_none());
        let versions = list_versions(&conn, "t").unwrap();
        assert_eq!(versions.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["s2", "t2", "s1", "t1"]);
        assert_eq!(versions[2].created_ms, 15);
        assert_eq!(versions[1].kind, VersionKind::Formal);
        assert_lock(&conn, &index, &original, "s1");
        let head = get_index_branch_head(&conn, &index, "main").unwrap().unwrap();
        let entries = read_index_entries(&conn, &head).unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "keep the lock", &entries).unwrap();
    }

    #[test]
    fn paste_module_overlap_and_explicit_gap_keep_independent_formals() {
        for gap in [false, true] {
            let mut conn = setup();
            version(&conn, "s", "s1", "1.0.0", 40, 0, if gap { "en" } else { "zh" });
            version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
            version(&conn, "t", "t2", "2.0.0", 20, 1, "zh");
            let mut req = request(if gap { None } else { Some("t1") });
            if gap {
                req.at_gap = true;
                req.after_version_id = Some("t2".into());
                req.before_version_id = Some("t1".into());
            }
            let outcome = paste_cut_module(&mut conn, &req).unwrap();
            assert!(outcome.bound_version_id.is_none());
            assert_eq!(list_languages(&conn, "t1").unwrap().len(), 1);
            let order = list_versions(&conn, "t").unwrap().into_iter().map(|v| v.id).collect::<Vec<_>>();
            assert_eq!(order, ["s1", "t2", "t1"]);
        }
    }

    #[test]
    fn paste_module_never_downgrades_a_formal_into_a_selected_draft() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 15, 0, "en");
        let target = create_version(&conn, "t", VersionKind::Draft, None).unwrap();
        ensure_language_group(&conn, &target.id, "zh").unwrap();
        let outcome = paste_cut_module(&mut conn, &request(Some(&target.id))).unwrap();
        assert_eq!(outcome.bound_version_id, None);
        assert_eq!(get_version(&conn, "s1").unwrap().unwrap().kind, VersionKind::Formal);
        assert_eq!(get_version(&conn, &target.id).unwrap().unwrap().kind, VersionKind::Draft);
    }

    #[test]
    fn paste_module_keeps_incoming_draft_out_of_selected_formal() {
        let mut conn = setup();
        let draft = create_version(&conn, "s", VersionKind::Draft, None).unwrap();
        ensure_language_group(&conn, &draft.id, "en").unwrap();
        version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
        let result = paste_cut_module(&mut conn, &request(Some("t1"))).unwrap();
        assert!(result.bound_version_id.is_none());
        let moved = get_version(&conn, &draft.id).unwrap().unwrap();
        assert_eq!(moved.module_id, "t");
        assert_eq!(moved.kind, VersionKind::Draft);
        assert_eq!(list_languages(&conn, "t1").unwrap().len(), 1);
        assert_eq!(list_languages(&conn, &draft.id).unwrap()[0].language, "en");
    }

    #[test]
    fn exact_departure_checks_indirect_pins_and_products_without_blocking_latest() {
        let mut conn = setup();
        for (i, id) in ["v1", "v2", "v3"].into_iter().enumerate() {
            version(&conn, "s", id, &format!("{}.0.0", i + 1), i as i64, i as i64, "en");
        }
        let (index, _) = lock_source(&mut conn, "v1");
        conn.execute_batch(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
                VALUES('v1','v2',1),('v2','v3',2);"
        ).unwrap();
        assert!(guard_exact_departure(&conn, "v3").is_err());
        conn.execute("UPDATE module_index_entries SET policy_json='latest' WHERE version_id='v1'", []).unwrap();
        assert!(guard_exact_departure(&conn, "v3").is_err());
        conn.execute("DELETE FROM module_index_pins WHERE index_id=?1", [&index]).unwrap();
        guard_exact_departure(&conn, "v3").unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS product_materials(ref_kind TEXT, ref_id TEXT);
             INSERT INTO product_materials(ref_kind,ref_id) VALUES('module_version','v1');"
        ).unwrap();
        assert!(guard_exact_departure(&conn, "v3").is_err());
        guard_exact_departure(&conn, "unrelated").unwrap();
    }

    #[test]
    fn paste_module_bad_gap_rolls_back() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 15, 0, "en");
        version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
        let (index, head) = lock_source(&mut conn, "s1");
        let mut req = request(None);
        req.at_gap = true;
        req.before_version_id = Some("missing".into());
        assert!(paste_cut_module(&mut conn, &req).is_err());
        assert!(get_module(&conn, "s").unwrap().is_some());
        assert_eq!(get_version(&conn, "s1").unwrap().unwrap().kind, VersionKind::Formal);
        assert_eq!(get_index_branch_head(&conn, &index, "main").unwrap().as_deref(), Some(head.as_str()));
        assert_eq!(list_index_pins(&conn, &index).unwrap().unwrap().pins[0].module_id, "s");
    }
    fn latest_entry(version_id: &str, language: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.into(),
            language: language.into(),
            policy_json: r#"{"mode":"latest","keep":"yes"}"#.into(),
            entry_json: "{}".into(),
        }
    }

    #[test]
    fn dual_latest_different_languages_dedupes_to_one_keep_latest() {
        // Ruling 2026-12-20: one keep-latest entry/pin
        // survives a module merge, target side, any language.
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 10, 0, "zh");
        version(&conn, "t", "t1", "1.0.0", 20, 0, "en");
        let index = create_index(&mut conn, "Deck").unwrap();
        let head = commit_index_entries(&mut conn, &index, "main", "tester", "both latest", &[
            latest_entry("s1", "zh"),
            latest_entry("t1", "en"),
        ]).unwrap();
        set_index_pins(&mut conn, &index, &head, &[]).unwrap();
        merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
        }).unwrap();
        let head = get_index_branch_head(&conn, &index, "main").unwrap().unwrap();
        let entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(entries.len(), 1, "dual latest dedupes to one entry");
        assert_eq!(entries[0].version_id, "t1");
        assert!(entry_policy_is_latest(&entries[0].policy_json),
            "survivor keeps following latest, never locked");
        assert!(entries[0].policy_json.contains("keep"),
            "policy extra fields survive");
        let pins = list_index_pins(&conn, &index).unwrap().unwrap();
        assert_eq!(pins.pins.len(), 1, "dual latest pins dedupe to one");
        assert_eq!(pins.pins[0].module_id, "t");
        assert!(entry_policy_is_latest(&pins.pins[0].policy_json));
        assert_eq!(pins.pins[0].position, 0);
    }

    #[test]
    fn pure_draft_latest_merges_and_presents_draft_everywhere() {
        // Ruling 2026-12-20: a draft-only module's latest
        // reference lands on the draft on the working face,
        // through a merge, and on the published face.
        let mut conn = setup();
        let draft = create_version(&conn, "s", VersionKind::Draft, None).unwrap();
        ensure_language_group(&conn, &draft.id, "zh").unwrap();
        version(&conn, "t", "t1", "1.0.0", 20, 0, "en");
        let index = create_index(&mut conn, "Draft deck").unwrap();
        let head = commit_index_entries(&mut conn, &index, "main", "tester", "draft latest", &[
            latest_entry(&draft.id, "zh"),
        ]).unwrap();
        set_index_pins(&mut conn, &index, &head, &[]).unwrap();
        let shown = read_index_pins_resolved_for_language(&conn, &index, Some("zh"), &[])
            .unwrap();
        assert_eq!(shown[0].version_id, draft.id, "published face shows the draft");
        merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
        }).unwrap();
        let pins = list_index_pins(&conn, &index).unwrap().unwrap();
        assert_eq!(pins.pins[0].module_id, "t");
        assert!(entry_policy_is_latest(&pins.pins[0].policy_json));
        let head = get_index_branch_head(&conn, &index, "main").unwrap().unwrap();
        let entries = read_index_entries_resolved_for_language(
            &conn, &head, Some("zh"), &[]).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entry_policy_is_latest(&entries[0].policy_json));
    }

    #[test]
    fn cached_target_module_refuses_merge_paste_and_transfer() {
        // D1: no door writes local versions into a module
        // holding organization-cache versions.
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 10, 0, "zh");
        version(&conn, "t", "t1", "1.0.0", 20, 0, "zh");
        conn.execute_batch(
            "CREATE TABLE org_cache_versions(
                version_id TEXT PRIMARY KEY, module_id TEXT NOT NULL,
                submission_id TEXT NOT NULL DEFAULT '',
                landed_index_id TEXT NOT NULL DEFAULT '',
                landed_showroom_id TEXT NOT NULL DEFAULT '',
                adopted_revision TEXT NOT NULL DEFAULT '',
                languages TEXT NOT NULL DEFAULT '',
                converted_ms INTEGER NOT NULL DEFAULT 0);
             INSERT INTO org_cache_versions(version_id,module_id) VALUES('t1','t');",
        ).unwrap();
        assert!(merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
        }).is_err());
        assert!(paste_cut_module(&mut conn, &request(None)).is_err());
        assert!(transfer_versions(&mut conn, "t", &VersionTransferBatch {
            source_module_id: "s".into(), version_ids: vec!["s1".into()],
            card: None, before: None, after: None, at_gap: false,
        }).is_err());
        assert!(get_module(&conn, "s").unwrap().is_some(), "refusals roll back");
        assert_eq!(get_version(&conn, "s1").unwrap().unwrap().module_id, "s");
    }

    #[test]
    fn historical_latest_entry_resolves_across_language_binding() {
        // D4: after the source formal is consumed into the
        // target anchor, the pre-binding commit still reads.
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 10, 0, "en");
        version(&conn, "t", "t1", "1.0.0", 20, 0, "zh");
        let index = create_index(&mut conn, "History").unwrap();
        let historical = commit_index_entries(
            &mut conn, &index, "main", "tester", "before bind", &[
                latest_entry("s1", "en"),
            ]).unwrap();
        let outcome = paste_cut_module(&mut conn, &request(Some("t1"))).unwrap();
        assert_eq!(outcome.bound_version_id.as_deref(), Some("t1"));
        let entries = read_index_entries_resolved_for_language(
            &conn, &historical, Some("en"), &[]).unwrap();
        assert_eq!(entries.len(), 1, "historical read does not fail whole");
        assert_eq!(entries[0].version_id, "t1",
            "chain lands on the binding survivor");
    }

    #[test]
    fn merge_migrates_source_pin_fallback_and_binned_latest() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 10, 0, "zh");
        version(&conn, "s", "s2", "2.0.0", 20, 1, "zh");
        version(&conn, "t", "t1", "3.0.0", 30, 0, "en");
        conn.execute("UPDATE modules SET pinned_in_use_version_id='s1' WHERE id='s'", []).unwrap();
        conn.execute(
            "INSERT INTO product_version_fallback(material_id,module_id,version_id) VALUES('mat','s','s1')",
            [],
        ).unwrap();
        // A binned index holding both modules at latest.
        let index = create_index(&mut conn, "Binned").unwrap();
        let head = commit_index_entries(&mut conn, &index, "main", "tester", "both latest", &[
            latest_entry("s1", "zh"),
            latest_entry("t1", "en"),
        ]).unwrap();
        set_index_pins(&mut conn, &index, &head, &[]).unwrap();
        delete_index(&mut conn, &index).unwrap();
        merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
        }).unwrap();
        // Source pin migrated (target stood unpinned).
        assert_eq!(
            get_module(&conn, "t").unwrap().unwrap().pinned_in_use_version_id.as_deref(),
            Some("s1")
        );
        assert_eq!(latest_active_formal_version(&conn, "t").unwrap().unwrap().id, "s1");
        // Product fallback followed the module.
        let fb: (String, String) = conn.query_row(
            "SELECT module_id,version_id FROM product_version_fallback WHERE material_id='mat'",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(fb, ("t".into(), "s1".into()));
        // Binned index was rebound + deduped; restore is clean.
        restore_index(&conn, &index).unwrap();
        let head = get_index_branch_head(&conn, &index, "main").unwrap().unwrap();
        let entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(entries.len(), 1, "binned dual latest dedupes");
        assert_eq!(entries[0].module_id, "t");
        let pins = list_index_pins(&conn, &index).unwrap().unwrap();
        assert_eq!(pins.pins.len(), 1);
        assert_eq!(pins.pins[0].module_id, "t");
    }

    #[test]
    fn merge_latest_flip_writes_update_effect_ledger() {
        let mut conn = setup();
        version(&conn, "s", "s1", "9.0.0", 20, 0, "zh");
        version(&conn, "t", "t1", "1.0.0", 10, 0, "zh");
        let index = create_index(&mut conn, "Deck").unwrap();
        let head = commit_index_entries(&mut conn, &index, "main", "tester", "latest", &[
            latest_entry("t1", "zh"),
        ]).unwrap();
        set_index_pins(&mut conn, &index, &head, &[]).unwrap();
        conn.execute_batch(
            "CREATE TABLE product_materials(id TEXT, product_id TEXT, ref_kind TEXT, ref_id TEXT);",
        ).unwrap();
        conn.execute(
            "INSERT INTO product_materials VALUES('mat','prod','module_index',?1)",
            [&index],
        ).unwrap();
        merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id: "s".into(), target_module_id: "t".into(),
        }).unwrap();
        assert_eq!(latest_active_formal_version(&conn, "t").unwrap().unwrap().id, "s1");
        let events: i64 = conn.query_row(
            "SELECT COUNT(*) FROM update_effect_events WHERE kind='product' AND object_id='prod' AND version_id='s1'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(events, 1, "latest flip ledgers the auto-updated product");
    }

    #[test]
    fn binding_guard_is_scoped_to_frozen_languages() {
        // D15: a mark freezing only en does not refuse zh.
        let conn = setup();
        version(&conn, "t", "t1", "1.0.0", 20, 0, "en");
        conn.execute_batch(
            "CREATE TABLE org_cache_versions(
                version_id TEXT PRIMARY KEY, module_id TEXT NOT NULL,
                languages TEXT NOT NULL DEFAULT '');
             INSERT INTO org_cache_versions(version_id,module_id,languages)
                VALUES('t1','t','en');",
        ).unwrap();
        guard_binding_target(&conn, "t1", &["zh".into()]).unwrap();
        assert!(guard_binding_target(&conn, "t1", &["en".into()]).is_err());
    }

}

pub(super) fn guard_cached_source(tx: &Connection, module: &str) -> rusqlite::Result<()> {
    if table_exists(tx, "org_cache_versions")? && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM org_cache_versions WHERE module_id=?1)", [module],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(invalid(crate::store_org_cache::ORG_CACHE_READONLY));
    }
    Ok(())
}

/// D1: writing INTO a module that holds organization-cache
/// (read-only) versions is refused inside the transaction, for
/// every whole-module door (merge / paste / simple-bind /
/// batch transfer). Local versions landing there would mix
/// into the enterprise module's source mapping and could be
/// submitted as that module's next version.
pub(super) fn guard_cached_target(tx: &Connection, module: &str) -> rusqlite::Result<()> {
    guard_cached_source(tx, module)
}

/// D15: the binding guard is scoped to the language groups
/// being bound in. A cache mark freezes only the groups its
/// package carried (empty list = all); binding a group the
/// mark does not cover stays allowed at this gate.
pub(super) fn guard_binding_target(
    tx: &Connection,
    version: &str,
    languages: &[String],
) -> rusqlite::Result<()> {
    if !table_exists(tx, "org_cache_versions")? {
        return Ok(());
    }
    let frozen: Option<String> = tx.query_row(
        "SELECT languages FROM org_cache_versions WHERE version_id=?1", [version],
        |row| row.get(0),
    ).optional()?;
    if let Some(frozen) = frozen {
        let covers_all = frozen.trim().is_empty();
        let covered: Vec<String> = frozen.split(',')
            .map(|l| l.trim().to_ascii_lowercase()).collect();
        if covers_all || languages.is_empty()
            || languages.iter().any(|l| covered.contains(&l.trim().to_ascii_lowercase()))
        {
            return Err(invalid(crate::store_org_cache::ORG_CACHE_READONLY));
        }
    }
    Ok(())
}

/// The version a follow-latest reference stands on in `module`
/// for `language`: that language's latest formal, else the
/// in-use/greatest formal, else (ruling 2026-12-20, draft
/// modules) the preferred anchor when it still lives in the
/// module, else an active draft carrying the language, else
/// the first active version. A pure-draft module therefore
/// presents its draft everywhere instead of erroring.
fn standing_id(
    tx: &Connection,
    module: &str,
    language: &str,
    preferred: Option<&str>,
) -> rusqlite::Result<String> {
    if let Some(hit) = latest_active_formal_version_for_language(tx, module, language, &[])? {
        return Ok(hit.version.id);
    }
    if let Some(formal) = latest_active_formal_version(tx, module)? {
        return Ok(formal.id);
    }
    if let Some(preferred) = preferred {
        let resolved = resolve_version_id(tx, preferred)?;
        if get_version(tx, &resolved)?.is_some_and(|v| {
            v.module_id == module && v.trashed_ms.is_none()
        }) {
            return Ok(resolved);
        }
    }
    let active = list_versions(tx, module)?;
    for version in &active {
        if list_languages(tx, &version.id)?.iter()
            .any(|g| g.language.eq_ignore_ascii_case(language))
        {
            return Ok(version.id.clone());
        }
    }
    active.into_iter().next().map(|v| v.id)
        .ok_or_else(|| invalid("跟随最新的索引缺少可用版本，请先调整索引引用"))
}

pub(super) fn refresh_latest_pins(tx: &Connection, source: &str) -> rusqlite::Result<()> {
    update_latest_pins(tx, source, None)
}

fn update_latest_pins(tx: &Connection, source: &str, merging_into: Option<&str>) -> rusqlite::Result<()> {
    // Binned pin boards re-anchor with the rest (see
    // rebind_references): the source module is dissolving.
    let mut stmt = tx.prepare(
        "SELECT DISTINCT index_id FROM module_index_pins WHERE module_id=?1",
    )?;
    let indexes = stmt.query_map([source], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for index in indexes {
        if index_publish_strategy_tier(tx, &index)? != PublishStrategyTier::Latest { continue; }
        let mut stmt = tx.prepare("SELECT position,module_id,version_id,language,policy_json
            FROM module_index_pins WHERE index_id=?1 ORDER BY position")?;
        let rows = stmt.query_map([&index], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        // Dual-latest dedup (ruling 2026-12-20), pin board
        // form: keep one keep-latest pin for the merged
        // module — the target side's when it has one, else
        // the first source side's — and delete the rest,
        // whatever their languages. Never lock either side.
        let keep_latest = merging_into.and_then(|target| {
            rows.iter()
                .find(|r| r.1 == target && entry_policy_is_latest(&r.4))
                .map(|r| r.0)
        }).or_else(|| rows.iter()
            .find(|r| r.1 == source && entry_policy_is_latest(&r.4))
            .map(|r| r.0));
        for (position, module, version, language, policy) in &rows {
            if !entry_policy_is_latest(policy) { continue; }
            let ours = module == source
                || merging_into.is_some_and(|target| module == target);
            if !ours { continue; }
            if merging_into.is_some() && keep_latest != Some(*position) {
                {
                    tx.execute("DELETE FROM module_index_pins WHERE index_id=?1 AND position=?2",
                        params![index, position])?;
                }
                continue;
            }
            if module != source { continue; }
            // Source pin survives: re-anchor it. With no formal
            // anywhere the draft anchor stands (D3); a binding
            // that consumed the anchor resolves through the
            // tombstone chain into the target module.
            let home = merging_into.unwrap_or(source);
            let resolved = resolve_version_id(tx, version)?;
            let resolved_home = get_version(tx, &resolved)?
                .filter(|v| v.trashed_ms.is_none())
                .map(|v| v.module_id);
            let id = if merging_into.is_some()
                && resolved_home.as_deref() == merging_into
            {
                resolved
            } else {
                match standing_id(tx, source, language, Some(version)) {
                    Ok(id) => id,
                    Err(_) => standing_id(tx, home, language, Some(version))?,
                }
            };
            tx.execute("UPDATE module_index_pins SET module_id=?3,version_id=?4
                WHERE index_id=?1 AND position=?2",
                params![index, position, home, id])?;
        }
        if merging_into.is_some() {
            // Compact positions after any dedup deletion.
            let mut stmt = tx.prepare(
                "SELECT position FROM module_index_pins WHERE index_id=?1 ORDER BY position")?;
            let positions = stmt.query_map([&index], |r| r.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            for (next, position) in positions.into_iter().enumerate() {
                if position != next as i64 {
                    tx.execute("UPDATE module_index_pins SET position=?3
                        WHERE index_id=?1 AND position=?2",
                        params![index, position, next as i64])?;
                }
            }
        }
    }
    Ok(())
}
