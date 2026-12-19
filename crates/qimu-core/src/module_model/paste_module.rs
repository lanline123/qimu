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
    let mut stmt = tx.prepare(
        "SELECT DISTINCT b.index_id,b.name,b.head_commit_id
         FROM module_index_branches b JOIN module_index_entries e ON e.commit_id=b.head_commit_id
         WHERE e.module_id=?1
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
        let shared = shared_languages(rows.iter().map(|r| (r.1.as_str(),r.3.as_str(),r.4.as_str())),
            source, target);
        for (position, mut module, mut version, language, mut policy, mut entry) in rows {
            let lock = (module == source || module == target)
                && entry_policy_is_latest(&policy) && shared.contains(&language.to_ascii_lowercase());
            if lock {
                if let Some(hit) = latest_active_formal_version_for_language(tx, &module, &language, &[])? {
                    version = hit.version.id;
                } else if module != source || !mapping.get(&version).is_some_and(|id| id != &version) {
                    return Err(invalid("两个模块在同一索引跟随最新，缺少可锁定的同语言正式版，请先调整引用"));
                }
                policy = LOCKED.into();
            }
            if module == source || lock {
                if module == source {
                    version = match mapping.get(&version) {
                        Some(id) => id.clone(),
                        None if entry_policy_is_latest(&policy) => standing_id(tx, source, &language)?,
                        None => return Err(invalid("有索引引用无法找到对应版本，未移动来源模块")),
                    };
                    module = target.into();
                }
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
                params![commit_id, position, module, version, language, policy, entry],
            )?;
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
             AND NOT EXISTS(SELECT 1 FROM module_index_frozen_manifests f WHERE f.index_id=p.index_id))",
            [from], |r| r.get(0),
        )?;
        if legacy_frozen {
            return Err(invalid("旧冻结演示没有页面快照，本次未合并"));
        }
        tx.execute(
            "UPDATE module_index_pins SET module_id=?2,version_id=?3 WHERE version_id=?1 AND module_id=?4
             AND NOT EXISTS(SELECT 1 FROM module_index_publish_policy pol
                WHERE pol.index_id=module_index_pins.index_id AND pol.strategy='frozen')",
            params![from, target, to, source],
        )?;
        if has_products && from != to {
            tx.execute(
                "UPDATE product_materials SET ref_id=?2 WHERE ref_kind='module_version' AND ref_id=?1",
                params![from, to],
            )?;
        }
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
         WHERE e.version_id IN (SELECT id FROM lineage)"
    ))?;
    for policy in stmt.query_map([id], |r| r.get::<_, String>(0))? {
        if !entry_policy_is_latest(&policy?) {
            return Err(invalid("该版本已被锁定。请先指定替代版本，或复制并保留原版"));
        }
    }
    let mut stmt = tx.prepare(&format!(
        "{LINEAGE} SELECT p.index_id,p.policy_json,EXISTS(SELECT 1 FROM module_index_frozen_manifests f
            WHERE f.index_id=p.index_id) FROM module_index_pins p
         WHERE p.version_id IN (SELECT id FROM lineage)"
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

/// Move formal and draft identities intact. Keep the target's existing
/// labels and reserve every free source label before assigning collision
/// suffixes, so one collision cannot renumber an unrelated incoming card.
pub(super) fn move_module_versions(
    tx: &Connection,
    source: &str,
    target: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = tx.prepare(
        "SELECT id,number FROM module_versions WHERE module_id=?1 ORDER BY position,created_ms,id",
    )?;
    let versions = stmt.query_map([source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let key = |value: &str| SemVer::parse_lenient(value)
        .map(|number| number.to_string()).unwrap_or_else(|| value.to_owned());
    let mut used: std::collections::HashSet<String> =
        list_versions(tx, target)?.iter().filter_map(|v| v.number.as_deref())
            .map(key).collect();
    let mut numbers = Vec::with_capacity(versions.len());
    let mut collisions = Vec::new();
    let active: std::collections::HashSet<String> = list_versions(tx, source)?
        .into_iter().map(|v| v.id).collect();
    let mut hidden = Vec::new();
    for (i, (id, number)) in versions.iter().enumerate() {
        if !active.contains(id) {
            if let Some(label) = number.as_deref() { hidden.push((i, label)); }
            numbers.push(number.clone());
            continue;
        }
        if let Some(value) = number.as_deref() {
            if !used.insert(key(value)) {
                collisions.push((i, value));
            }
        }
        numbers.push(number.clone());
    }
    // SQLite checks the destination number even for a hidden row being moved.
    // Allocate hidden collisions last so they never displace a visible card.
    for (i, number) in collisions.into_iter().chain(hidden) {
        if !active.contains(&versions[i].0) && used.insert(key(number)) { continue; }
        let mut next = SemVer::parse_lenient(number).unwrap_or(SemVer::new(1, 0, 0));
        loop {
            next.patch = next.patch.checked_add(1)
                .ok_or_else(|| invalid("正式版版本号已达上限，请先调整冲突版本号"))?;
            let label = next.to_string();
            if used.insert(label.clone()) {
                numbers[i] = Some(label);
                break;
            }
        }
    }

    let position_base: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        [target], |r| r.get(0),
    )?;
    for (offset, ((id, _), number)) in versions.iter().zip(&numbers).enumerate() {
        tx.execute("UPDATE module_versions SET module_id=?2,number=?3,position=?4 WHERE id=?1",
            params![id, target, number, position_base + offset as i64])?;
    }
    Ok(versions.into_iter().map(|(id, _)| id).collect())
}

fn date_order(existing: &[ModuleVersion], incoming: &[ModuleVersion]) -> Vec<String> {
    let descending = existing.first().zip(existing.last())
        .is_some_and(|(first, last)| first.created_ms > last.created_ms);
    let mut order: Vec<_> = existing.iter().map(|v| (v.id.clone(), v.created_ms)).collect();
    let mut incoming: Vec<_> = incoming.iter().collect();
    incoming.sort_by(|a, b| {
        if descending { b.created_ms.cmp(&a.created_ms) } else { a.created_ms.cmp(&b.created_ms) }
    });
    // Never reorder target cards the user has already arranged.
    for version in incoming {
        let at = order.iter().position(|(_, date)| {
            if descending { *date < version.created_ms } else { *date > version.created_ms }
        }).unwrap_or(order.len());
        order.insert(at, (version.id.clone(), version.created_ms));
    }
    order.into_iter().map(|(id, _)| id).collect()
}

/// A single source can supply missing language groups to one explicitly chosen
/// version. All other cases keep independent versions using the gap or original dates.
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
            guard_binding_target(&tx, &destination.id)?;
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
    if !inserted.is_empty() {
        let order = if request.at_gap {
            let mut order: Vec<_> = target_versions.iter().map(|v| v.id.clone()).collect();
            let at = match request.before_version_id.as_ref() {
                Some(before) => order.iter().position(|id| id == before)
                    .ok_or_else(|| invalid("插入位置已变化，请重新选择"))?,
                None => order.len(),
            };
            if order.get(at.wrapping_sub(1)) != request.after_version_id.as_ref() {
                return Err(invalid("插入位置已变化，请重新选择"));
            }
            order.splice(at..at, inserted.iter().map(|v| v.id.clone()));
            order
        } else {
            date_order(&target_versions, &inserted)
        };
        for (i, id) in order.iter().enumerate() {
            tx.execute("UPDATE module_versions SET position=?2 WHERE id=?1", params![id, i as i64])?;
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
        assert_eq!(versions.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["t1", "s1", "t2", "s2"]);
        assert_eq!(versions[1].created_ms, 15);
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
                req.after_version_id = Some("t1".into());
                req.before_version_id = Some("t2".into());
            }
            let outcome = paste_cut_module(&mut conn, &req).unwrap();
            assert!(outcome.bound_version_id.is_none());
            assert_eq!(list_languages(&conn, "t1").unwrap().len(), 1);
            let order = list_versions(&conn, "t").unwrap().into_iter().map(|v| v.id).collect::<Vec<_>>();
            assert_eq!(order, if gap { ["t1", "s1", "t2"] } else { ["t1", "t2", "s1"] });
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

pub(super) fn guard_binding_target(tx: &Connection, version: &str) -> rusqlite::Result<()> {
    if table_exists(tx, "org_cache_versions")? && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM org_cache_versions WHERE version_id=?1)", [version],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(invalid(crate::store_org_cache::ORG_CACHE_READONLY));
    }
    Ok(())
}

const LOCKED: &str = r#"{"mode":"locked"}"#;

fn standing_id(tx: &Connection, module: &str, language: &str) -> rusqlite::Result<String> {
    if let Some(hit) = latest_active_formal_version_for_language(tx, module, language, &[])? {
        return Ok(hit.version.id);
    }
    latest_active_formal_version(tx, module)?.map(|v| v.id)
        .ok_or_else(|| invalid("跟随最新的索引缺少可用正式版，请先调整索引引用"))
}

// Only a shared latest slot needs locking. Keep both positions and the
// versions each module displayed before their number spaces are combined.
fn shared_languages<'a>(
    rows: impl Iterator<Item = (&'a str, &'a str, &'a str)>, source: &str, target: &str,
) -> std::collections::HashSet<String> {
    let mut left = std::collections::HashSet::new();
    let mut right = std::collections::HashSet::new();
    for (module, language, policy) in rows {
        if !entry_policy_is_latest(policy) { continue; }
        if module == source { left.insert(language.to_ascii_lowercase()); }
        if module == target { right.insert(language.to_ascii_lowercase()); }
    }
    left.intersection(&right).cloned().collect()
}

pub(super) fn refresh_latest_pins(tx: &Connection, source: &str) -> rusqlite::Result<()> {
    update_latest_pins(tx, source, None)
}

fn update_latest_pins(tx: &Connection, source: &str, merging_into: Option<&str>) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare("SELECT DISTINCT index_id FROM module_index_pins WHERE module_id=?1")?;
    let indexes = stmt.query_map([source], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for index in indexes {
        if index_publish_strategy_tier(tx, &index)? != PublishStrategyTier::Latest { continue; }
        let mut stmt = tx.prepare("SELECT position,module_id,version_id,language,policy_json
            FROM module_index_pins WHERE index_id=?1 AND module_id IN (?2,?3)")?;
        let rows = stmt.query_map(params![index, source, merging_into], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let shared = shared_languages(rows.iter().map(|r| (r.1.as_str(),r.3.as_str(),r.4.as_str())),
            source, merging_into.unwrap_or_default());
        for (position, module, version, language, policy) in rows {
            if !entry_policy_is_latest(&policy) { continue; }
            let lock = shared.contains(&language.to_ascii_lowercase());
            let current = get_version(tx, &resolve_version_id(tx, &version)?)?;
            let valid = current.is_some_and(|v| v.module_id == module
                && v.kind == VersionKind::Formal && v.trashed_ms.is_none());
            if !lock && (module != source || valid) { continue; }
            let id = match standing_id(tx, &module, &language) {
                Ok(id) => id,
                Err(_) if module == source && merging_into.is_some() => {
                    // Language binding already consumed the source formal.
                    let id = resolve_version_id(tx, &version)?;
                    let v = get_version(tx, &id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                    if Some(v.module_id.as_str()) != merging_into || v.kind != VersionKind::Formal
                        || v.trashed_ms.is_some() {
                        return Err(invalid("演示缺少对应正式版，请先调整发布引用"));
                    }
                    id
                }
                Err(e) => return Err(e),
            };
            let home = if module == source { merging_into.unwrap_or(source) } else { &module };
            tx.execute("UPDATE module_index_pins SET module_id=?3,version_id=?4,policy_json=?5
                WHERE index_id=?1 AND position=?2",
                params![index, position, home, id, if lock { LOCKED } else { policy.as_str() }])?;
        }
    }
    Ok(())
}
