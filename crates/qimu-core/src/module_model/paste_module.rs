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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_id: Option<String>,
    pub rebound_index_branches: usize,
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
         WHERE e.module_id=?1 OR e.version_id IN (SELECT id FROM module_versions WHERE module_id=?1)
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
        for (position, mut module, mut version, language, policy, mut entry) in rows {
            if let Some(landed) = mapping.get(&version) {
                module = target.into();
                version = landed.clone();
                let mut value: serde_json::Value = serde_json::from_str(&entry)
                    .map_err(|_| invalid("索引条目无效，无法安全改绑"))?;
                let object = value.as_object_mut().ok_or_else(|| invalid("索引条目无效，无法安全改绑"))?;
                object.insert("module_id".into(), serde_json::Value::String(module.clone()));
                object.insert("version_id".into(), serde_json::Value::String(version.clone()));
                entry = value.to_string();
            } else if module == source {
                return Err(invalid("有索引引用无法找到对应版本，未移动来源模块"));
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
    }
    Ok(changed)
}

/// A single-version operation cannot guess a replacement for an exact
/// reference. Following-latest entries alone never block the move.
pub(super) fn guard_exact_departure(tx: &Connection, id: &str) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(
        "SELECT e.policy_json FROM module_index_entries e
         JOIN module_index_branches b ON b.head_commit_id=e.commit_id WHERE e.version_id=?1",
    )?;
    for policy in stmt.query_map([id], |r| r.get::<_, String>(0))? {
        if !entry_policy_is_latest(&policy?) {
            return Err(invalid("该版本已被锁定。请先指定替代版本，或复制并保留原版"));
        }
    }
    let mut stmt = tx.prepare(
        "SELECT p.index_id,p.policy_json,EXISTS(SELECT 1 FROM module_index_frozen_manifests f
            WHERE f.index_id=p.index_id) FROM module_index_pins p WHERE p.version_id=?1",
    )?;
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
            "SELECT EXISTS(SELECT 1 FROM product_materials WHERE ref_kind='module_version' AND ref_id=?1)",
            [id], |r| r.get::<_, bool>(0),
        )?
    {
        return Err(invalid("该版本仍被产品直接引用。请替换引用，或复制并保留原版"));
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
    for (i, (_, number)) in versions.iter().enumerate() {
        if let Some(value) = number.as_deref() {
            if !used.insert(key(value)) {
                collisions.push((i, value));
            }
        }
        numbers.push(number.clone());
    }
    for (i, number) in collisions {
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
    paste_cut_module_impl(conn, request, false)
}

pub(super) fn paste_cut_module_recorded(
    conn: &mut Connection, request: &ModulePasteRequest,
) -> rusqlite::Result<ModulePasteOutcome> {
    paste_cut_module_impl(conn, request, true)
}

fn paste_cut_module_impl(
    conn: &mut Connection, request: &ModulePasteRequest, record: bool,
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

    let mut inverse = if record {
        Some(super::paste_undo::Inverse::capture(&tx, source, target)?)
    } else { None };
    let mut bound_version_id = None;
    let mut added_languages = Vec::new();
    if let (false, [incoming], Some(destination)) =
        (request.at_gap, source_versions.as_slice(), selected)
    {
        let incoming_groups = list_languages(&tx, &incoming.id)?;
        let destination_groups = list_languages(&tx, &destination.id)?;
        // Binding must not downgrade a formal source or implicitly
        // publish a target draft. Keep it as a separate formal instead.
        if (incoming.kind != VersionKind::Formal || destination.kind == VersionKind::Formal)
            && !incoming_groups.is_empty()
            && incoming_groups.iter().all(|g| destination_groups.iter().all(|d| d.language != g.language))
        {
            if let Some(inverse) = &mut inverse {
                inverse.track_binding(&tx, &incoming.id, &destination.id)?;
            }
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
    let rebound_index_branches = rebind_references(&tx, source, target, &mapping)?;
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
    let undo_id = inverse.map(|record| record.save(&tx)).transpose()?;
    tx.commit()?;
    Ok(ModulePasteOutcome {
        undo_id,
        rebound_index_branches,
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
    #[test]
    fn paste_module_undo_restores_formals_and_compensates_index_history() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 30, 4, "en");
        version(&conn, "t", "t1", "1.0.0", 10, 8, "zh");
        conn.execute("UPDATE modules SET folder_id='source-folder',seat=12 WHERE id='s'", []).unwrap();
        let (index, prior) = lock_source(&mut conn, "s1");
        let req = request(None);
        let receipt = paste_cut_module_recorded(&mut conn, &req).unwrap();
        assert_eq!(receipt.rebound_index_branches, 1);
        let merged_head = get_index_branch_head(&conn, &index, "main").unwrap().unwrap();
        assert_ne!(prior, merged_head);
        assert_eq!(get_version(&conn, "s1").unwrap().unwrap().number.as_deref(), Some("1.0.1"));
        let token = receipt.undo_id.unwrap();
        super::super::paste_undo::undo_module_paste(&mut conn,"t",&token).unwrap();
        assert!(super::super::paste_undo::undo_module_paste(&mut conn,"t",&token).is_err());
        let original = get_module(&conn,"s").unwrap().unwrap();
        assert_eq!((original.folder_id.as_str(), original.seat), ("source-folder", 12));
        let restored = get_version(&conn,"s1").unwrap().unwrap();
        assert_eq!((restored.module_id.as_str(),restored.number.as_deref(),restored.position), ("s",Some("1.0.0"),4));
        assert_eq!(get_version(&conn,"t1").unwrap().unwrap().position,8);
        let head = get_index_branch_head(&conn,&index,"main").unwrap().unwrap();
        assert_ne!(head,prior);
        assert_ne!(head,merged_head);
        assert_eq!(get_index_commit(&conn,&head).unwrap().unwrap().parent_commit_id.as_deref(),Some(merged_head.as_str()));
        assert!(get_index_commit(&conn,&prior).unwrap().is_some());
        assert_eq!(read_index_entries(&conn,&head).unwrap(),read_index_entries(&conn,&prior).unwrap());
        assert_eq!(list_index_pins(&conn,&index).unwrap().unwrap().pins[0].module_id,"s");
    }

    #[test]
    fn paste_module_undo_splits_bound_language_and_restores_product_link() {
        let mut conn = setup();
        version(&conn, "s", "s1", "1.0.0", 30, 0, "en");
        version(&conn, "t", "t1", "2.0.0", 10, 0, "zh");
        conn.execute_batch("CREATE TABLE product_materials(id TEXT PRIMARY KEY, ref_kind TEXT, ref_id TEXT);
            INSERT INTO product_materials VALUES('material','module_version','s1');").unwrap();
        let original_group = list_languages(&conn,"s1").unwrap().remove(0);
        let receipt = paste_cut_module_recorded(&mut conn, &request(Some("t1"))).unwrap();
        assert_eq!(resolve_version_id(&conn,"s1").unwrap(),"t1");
        let ref_id = |db: &Connection| db.query_row("SELECT ref_id FROM product_materials WHERE id='material'",[],|r| r.get::<_,String>(0)).unwrap();
        assert_eq!(ref_id(&conn),"t1");
        super::super::paste_undo::undo_module_paste(&mut conn,"t",&receipt.undo_id.unwrap()).unwrap();
        assert_eq!(resolve_version_id(&conn,"s1").unwrap(),"s1");
        assert_eq!(list_languages(&conn,"s1").unwrap(),vec![original_group]);
        assert_eq!(list_languages(&conn,"t1").unwrap().len(),1);
        assert_eq!(ref_id(&conn),"s1");
    }

    #[test]
    fn paste_module_undo_refuses_conflicting_page_edit_or_index_commit() {
        for update_page in [true,false] {
            let mut conn = setup();
            version(&conn, "s", "s1", "1.0.0", 30, 0, "en");
            version(&conn, "t", "t1", "2.0.0", 10, 0, "zh");
            let page = append_page(&mut conn,"s1","en","hash","before","").unwrap();
            let (index, _) = lock_source(&mut conn, "s1");
            let receipt = paste_cut_module_recorded(&mut conn, &request(Some("t1"))).unwrap();
            if update_page {
                conn.execute("UPDATE module_pages SET title='after' WHERE id=?1",[&page.id]).unwrap();
            } else {
                let head = get_index_branch_head(&conn,&index,"main").unwrap().unwrap();
                let entries = read_index_entries(&conn,&head).unwrap();
                commit_index_entries(&mut conn,&index,"main","other","new change",&entries).unwrap();
            }
            assert!(super::super::paste_undo::undo_module_paste(&mut conn,"t",&receipt.undo_id.unwrap()).is_err());
            assert!(get_module(&conn,"s").unwrap().is_none());
            assert_eq!(resolve_version_id(&conn,"s1").unwrap(),"t1");
        }
    }

    #[test]
    fn paste_module_undo_does_not_touch_frozen_snapshots() {
        let mut conn = setup();
        version(&conn,"s","s1","1.0.0",30,0,"en");
        version(&conn,"t","t1","2.0.0",10,0,"zh");
        let (index, original) = lock_source(&mut conn, "s1");
        conn.execute("INSERT INTO module_index_frozen_manifests(index_id,commit_id,created_ms) VALUES(?1,?2,1)",
            params![index,original]).unwrap();
        conn.execute("INSERT INTO module_index_frozen_entries(index_id,position,module_id,version_id) VALUES(?1,0,'s','s1')",
            [&index]).unwrap();
        conn.execute("INSERT INTO module_index_frozen_pages(index_id,sequence,entry_position,page_position,page_id,title)
            VALUES(?1,0,0,0,'page','snapshot text')",[&index]).unwrap();
        set_index_publish_strategy(&conn,&index,PublishStrategy::Frozen).unwrap();

        let receipt = paste_cut_module_recorded(&mut conn,&request(Some("t1"))).unwrap();
        super::super::paste_undo::undo_module_paste(&mut conn,"t",&receipt.undo_id.unwrap()).unwrap();
        let frozen: (String,String,String) = conn.query_row(
            "SELECT e.module_id,e.version_id,p.title FROM module_index_frozen_entries e
             JOIN module_index_frozen_pages p ON p.index_id=e.index_id WHERE e.index_id=?1",
             [&index],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(frozen,("s".into(),"s1".into(),"snapshot text".into()));
        assert_eq!(list_index_pins(&conn,&index).unwrap().unwrap().pins[0].version_id,"s1");
    }

}
