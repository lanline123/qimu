//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Build and validate a merge plan without writing anything. The subject
/// determines the resulting identity, kind and (when formal) version number.
pub fn plan_merge(conn: &Connection, request: &VersionMergeRequest) -> rusqlite::Result<VersionMergePlan> {
    let subject = get_version(conn, &request.subject_version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if resolve_version_id(conn, &subject.id)? != subject.id {
        return Err(rusqlite::Error::InvalidParameterName("a consumed version cannot be a merge subject".into()));
    }
    if request.consumed_version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("merge requires at least one source".into()));
    }
    let mut consumed = Vec::new();
    for id in &request.consumed_version_ids {
        if id == &subject.id || consumed.contains(id) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate or self merge source".into()));
        }
        let source = get_version(conn, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if source.module_id != subject.module_id {
            return Err(rusqlite::Error::InvalidParameterName("versions can only be merged within the same module".into()));
        }
        if resolve_version_id(conn, &source.id)? != source.id {
            return Err(rusqlite::Error::InvalidParameterName("a consumed version cannot be merged again".into()));
        }
        consumed.push(id.clone());
    }
    if subject.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("a version in the recycle bin cannot be a merge subject".into()));
    }
    for id in &consumed {
        if is_version_trashed(conn, id)? {
            return Err(rusqlite::Error::InvalidParameterName("a version in the recycle bin cannot be merged".into()));
        }
    }
    if subject.kind == VersionKind::Draft {
        // Invariant (ruling 2026-12-05 23:40/23:41): a merge must not
        // leave a module with zero active formal versions. Only a draft
        // subject can do that, by consuming every active formal version
        // (a formal subject keeps the module stocked by surviving).
        let active_formals = active_formal_ids(conn, &subject.module_id)?;
        if !active_formals.is_empty()
            && active_formals.iter().all(|id| consumed.contains(id)) {
            return Err(rusqlite::Error::InvalidParameterName(
                "merge would leave the module without an active formal version".into()
            ));
        }
    }
    Ok(VersionMergePlan {
        module_id: subject.module_id,
        survivor_version_id: subject.id,
        consumed_version_ids: consumed,
        result_kind: subject.kind,
        result_number: subject.number,
    })
}

/// Atomically merge language groups into the explicit subject version.
/// Source language groups are appended in request order; existing subject
/// pages stay first. Duplicate languages are combined into the same unique
/// page group. Every affected active index branch head is re-anchored with a new immutable commit;
/// consumed identities remain as redirect tombstones for historical commits. Any error rolls back every mutation.
/// Atomically merge language groups into the explicit subject version.
/// Source references append in request order; global page entities are never
/// copied or deduplicated. A language absent from the subject is moved intact.
pub fn merge_versions(
    conn: &mut Connection,
    request: &VersionMergeRequest,
) -> rusqlite::Result<VersionMergeOutcome> {
    let tx = conn.transaction()?;
    let plan = plan_merge(&tx, request)?;
    let mut languages = 0usize;
    let mut pages = 0usize;
    for source_id in &plan.consumed_version_ids {
        let source_langs = {
            let mut stmt = tx.prepare("SELECT id,language FROM module_language_contents WHERE version_id=?1 ORDER BY language")?;
            { let rows = stmt.query_map(params![source_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?; rows.collect::<Result<Vec<_>, _>>()? }
        };
        for (source_language_id, language) in source_langs {
            languages+=1;
            let source_group: String = tx.query_row(
                "SELECT id FROM module_page_groups WHERE language_content_id=?1",
                params![source_language_id], |r| r.get(0)
            )?;
            let target: Option<(String, String) >= tx.query_row(
                "SELECT l.id,g.id FROM module_language_contents l
                 JOIN module_page_groups g ON g.language_content_id=l.id
                 WHERE l.version_id=?1 AND l.language=?2",
                params![plan.survivor_version_id, language], |r| Ok((r.get(0)?, r.get(1)?))
            ).optional()?;
            if let Some((_target_language_id, target_group)) = target {
                let start: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
                    params![target_group], |r| r.get(0)
                )?;
                let refs = {
                    let mut stmt = tx.prepare("SELECT id FROM module_page_references WHERE group_id=?1 ORDER BY position")?;
                    { let rows = stmt.query_map(params![source_group], |r| r.get::<_, String>(0))?; rows.collect::<Result<Vec<_>, _>>()? }
                };
                for (offset, reference_id) in refs.iter().enumerate() {
                    tx.execute(
                        "UPDATE module_page_references SET group_id=?2,position=?3 WHERE id=?1",
                        params![reference_id, target_group, start + offset as i64]
                    )?;
                }
                pages+=refs.len();
                tx.execute("DELETE FROM module_language_contents WHERE id=?1", params![source_language_id])?;
            } else {
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM module_page_references WHERE group_id=?1",
                    params![source_group], |r| r.get(0)
                )?;
                tx.execute(
                    "UPDATE module_language_contents SET version_id=?2 WHERE id=?1",
                    params![source_language_id, plan.survivor_version_id]
                )?;
                pages+=count as usize;
            }
        }
    }
    // Fixed-entry purity (ruling 2026-12-06 00:13, no exceptions): a
    // fixed entry may only point at a formal version. When a draft
    // subject consumes a formal version, fixed entries pinned to that
    // formal version are NOT migrated onto the draft subject; the
    // re-anchor converts them to the follow-latest policy instead, in
    // the exact conversion form the deletion path uses
    // (convert_fixed_head_entries_to_latest_on_trash, line K2). A
    // formal subject migrates every entry as before, so the
    // conversion set stays empty in that case.
    let mut convert_fixed_from: Vec<String> = Vec::new();
    if plan.result_kind == VersionKind::Draft {
        for source_id in &plan.consumed_version_ids {
            if get_version(&tx, source_id)?.map(|version| version.kind) == Some(VersionKind::Formal) {
                convert_fixed_from.push(source_id.clone());
            }
        }
    }
    reanchor_index_branch_heads(&tx, &plan.survivor_version_id, &plan.module_id, &plan.consumed_version_ids, &convert_fixed_from)?;
    for source_id in &plan.consumed_version_ids {
        tx.execute(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
             VALUES(?1,?2,?3)",
            params![source_id, plan.survivor_version_id, crate::auth::now_ms()]
        )?;
    }
    // The in-use pin follows the consumption chain like a
    // fixed entry does (line YC): onto a formal survivor it
    // moves; under a draft subject it clears with the fixed
    // entries' conversion above.
    refresh_in_use_pin_tx(&tx, &plan.module_id)?;
    tx.commit()?;
    Ok(VersionMergeOutcome {
        survivor_version_id: plan.survivor_version_id,
        consumed_version_ids: plan.consumed_version_ids,
        merged_language_count: languages,
        merged_page_count: pages,
    })
}

fn module_merge_reanchors_entry(
    source_module_id: &str,
    entry_module_id: &str,
    policy_json: &str,
    conversion_allowed: bool,
) -> bool {
    entry_module_id == source_module_id
        && (conversion_allowed || entry_policy_is_latest(policy_json))
}

/// This legacy merge path does not rewrite the pin board or direct products.
fn guard_legacy_merge_published_reference(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    let pinned: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_index_pins WHERE version_id=?1)",
        [id], |r| r.get(0),
    )?;
    let has_products: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='product_materials')",
        [], |r| r.get(0),
    )?;
    let in_product = has_products && conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM product_materials WHERE ref_kind='module_version' AND ref_id=?1)",
        [id], |r| r.get::<_, bool>(0),
    )?;
    if pinned || in_product {
        return Err(rusqlite::Error::InvalidParameterName(
            "版本仍被发布记录或产品引用，请先替换引用或复制为新草稿".into(),
        ));
    }
    Ok(())
}

/// Unlike a single-version move, a module merge rewrites live index heads.
/// Only admit references that the rewrite below will actually re-anchor.
fn guard_module_merge_references(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    transferred_version_ids: &[String],
) -> rusqlite::Result<()> {
    for version_id in transferred_version_ids {
        guard_legacy_merge_published_reference(tx, version_id)?;
    }
    let mut stmt = tx.prepare(
        "SELECT DISTINCT b.index_id,e.module_id,e.policy_json
         FROM module_index_branches b
         JOIN module_index_entries e ON e.commit_id=b.head_commit_id
         JOIN module_versions v ON v.id=e.version_id
         WHERE v.module_id=?1",
    )?;
    let rows = stmt.query_map([source_module_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    for row in rows {
        let (index_id, module_id, policy_json) = row?;
        let can_convert = fixed_conversion_allowed(index_publish_strategy_tier(tx, &index_id)?);
        if !module_merge_reanchors_entry(source_module_id, &module_id, &policy_json, can_convert) {
            return Err(rusqlite::Error::InvalidParameterName(
                "来源版本仍被无法重挂的索引条目引用（例如冻结的固定条目），请先处理引用".into(),
            ));
        }
    }
    Ok(())
}

/// Module-merge counterpart of `reanchor_index_branch_heads`: every
/// active branch head carrying an entry for the dissolved source module
/// receives a replacement commit in which those entries belong to the
/// target module. Follow-latest entries re-anchor to the target module:
/// their stored version ID becomes the target's current latest active
/// formal version when one exists, so the stored head matches what
/// read-time resolution yields; when the target has no active formal
/// version the transferred version ID is kept and resolution falls back
/// to it. Fixed entries convert to follow-latest in place (ruling
/// 2026-12-06 00:12): a fixed entry may only pin a formal version, and
/// the transferred version arrives as a draft, so the entry keeps its
/// identity and position but switches policy and anchors exactly like a
/// follow-latest entry — the same conversion deletion applies when a
/// pinned version stops being formal. Historical commits are never
/// rewritten.
fn reanchor_index_branch_heads_for_module(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<usize> {
    let target_latest_id = latest_active_formal_version(tx, target_module_id)?.map(|version| version.id);
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL ORDER BY index_id,name"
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

        if !rows.iter().any(|row| row.1 == source_module_id) { continue; }
        // Line B2c: a frozen index's fixed entries stand
        // verbatim through a module merge — no re-anchor, no
        // convert-to-latest (non-frozen rule only).
        let conversion_allowed =
            fixed_conversion_allowed(index_publish_strategy_tier(tx, &index_id)?);
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','模块合并：引用重锚定',?5)",
            params![commit_id, index_id, branch, head_id, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let (new_module, new_version, new_policy, new_payload) = if !module_merge_reanchors_entry(source_module_id, &module_id, &policy_json, conversion_allowed) {
                (module_id, version_id, policy_json, entry_json)
            } else {
                let mut payload: serde_json::Value = serde_json::from_str(&entry_json)
                    .map_err(|_| rusqlite::Error::InvalidParameterName("stored index entry JSON is invalid".into()))?;
                let object = payload.as_object_mut()
                    .ok_or_else(|| rusqlite::Error::InvalidParameterName("stored index entry must be an object".into()))?;
                object.insert("module_id".into(), serde_json::Value::String(target_module_id.to_string()));
                let anchored = target_latest_id.clone().unwrap_or_else(|| version_id.clone());
                object.insert("version_id".into(), serde_json::Value::String(anchored.clone()));
                // A fixed entry may only pin a formal version. The
                // transferred version arrives as a draft, so a fixed
                // entry anchored at the source module converts to
                // follow-latest in place — same entry, same position —
                // and anchors exactly like a native follow-latest entry
                // (ruling 2026-12-06 00:12). Follow-latest entries keep
                // their stored policy untouched.
                let new_policy = if entry_policy_is_latest(&policy_json) {
                    policy_json
                } else {
                    "{\"mode\":\"latest\"}".to_string()
                };
                (target_module_id.to_string(), anchored, new_policy, payload.to_string())
            };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, new_module, new_version, language, new_policy, new_payload],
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

/// Atomically merge a whole module into another module (rulings
/// 2026-12-05 23:30 and 23:52). Every version of the source module —
/// drafts, active formal versions and consumed tombstones alike —
/// changes ownership to the target module with its identity unchanged,
/// and every transferred version becomes a draft: formal versions
/// surrender their numbers (the numbers are released, never carried
/// over and never renumbered), so the target module's own versions,
/// numbers, active formal set and follow-latest target are completely
/// untouched and no number collision can arise. Consumption mappings
/// reference version IDs only, so they transfer implicitly with the
/// version set — both endpoints move together and no chain breaks.
/// Language contents, page groups and page references are keyed by
/// version ID and move with their versions. Index branch heads that
/// reference the source module are re-anchored in the same transaction
/// (see `reanchor_index_branch_heads_for_module`); historical commits
/// keep resolving by version ID. The source module row is dissolved
/// last. The "at least one active formal version" invariant governs
/// versions inside a living module; a module that ceases to exist is
/// not subject to it, and the target's formal set never shrinks here.
pub fn merge_modules(
    conn: &mut Connection,
    request: &ModuleMergeRequest,
) -> rusqlite::Result<ModuleMergeOutcome> {
    if request.source_module_id == request.target_module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a module cannot be merged into itself".into(),
        ));
    }
    let tx = conn.transaction()?;
    get_module(&tx, &request.target_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    get_module(&tx, &request.source_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let (transferred_version_ids, demoted_formal_count, reanchored_branch_count) =
        dissolve_module_into_tx(&tx, &request.source_module_id, &request.target_module_id)?;
    tx.commit()?;
    Ok(ModuleMergeOutcome {
        target_module_id: request.target_module_id.clone(),
        dissolved_module_id: request.source_module_id.clone(),
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    })
}

/// The dissolve half of a module merge, on the caller's
/// transaction (shared by `merge_modules` and the simple
/// bind): every version of the source module changes ownership
/// to the target as a draft, index branch heads re-anchor, and
/// the source module row is deleted. Both modules must already
/// be known to exist. Returns the transferred version IDs in
/// the source's version order, the demoted formal count and
/// the re-anchored branch count.
fn dissolve_module_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<(Vec<String>, usize, usize)> {
    // Snapshot the source version set in its established order. The set
    // includes consumed tombstones: they are versions of the source
    // module and transfer with everything else.
    let transferred_version_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM module_versions WHERE module_id=?1 ORDER BY position,created_ms,id",
        )?;
        let rows = stmt.query_map(params![source_module_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    guard_module_merge_references(tx, source_module_id, &transferred_version_ids)?;
    // Demote before moving: once every source version is a draft, the
    // active-formal-number uniqueness triggers have nothing to conflict
    // with in the target module.
    let demoted_formal_count = tx.execute(
        "UPDATE module_versions SET kind='draft', number=NULL
         WHERE module_id=?1 AND kind='formal'",
        params![source_module_id],
    )?;

    // Append the transferred set after the target's existing versions,
    // preserving the source's relative order.
    let position_base: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        params![target_module_id],
        |r| r.get(0),
    )?;
    for (offset, version_id) in transferred_version_ids.iter().enumerate() {
        tx.execute(
            "UPDATE module_versions SET module_id=?2, position=?3 WHERE id=?1",
            params![version_id, target_module_id, position_base + offset as i64],
        )?;
    }

    let reanchored_branch_count =
        reanchor_index_branch_heads_for_module(tx, source_module_id, target_module_id)?;

    tx.execute("DELETE FROM modules WHERE id=?1", params![source_module_id])?;
    Ok((
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    ))
}

/// The simple-bind probe, shared by the read-only check and
/// the combination's in-transaction re-check (line YO). The
/// three gates, in order: (1) the source module carries
/// exactly one active formal version — drafts alongside do not
/// block; (2) the target module has an in-use version under
/// the unified resolution (the YC pin stands in front of the
/// keep-latest derivation), which anchors the bind without
/// ambiguity; (3) every language page group of the source
/// formal version is absent from that anchor version — one
/// group per language per version, so a shared language can
/// never land.
fn simple_bind_probe_on(
    conn: &Connection,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<SimpleBindProbe> {
    if source_module_id == target_module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a module cannot be merged into itself".into(),
        ));
    }
    get_module(conn, target_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    get_module(conn, source_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut probe = SimpleBindProbe {
        eligible: false,
        blocked_code: None,
        overlap_languages: Vec::new(),
        source_formal_version_id: None,
        anchor_version_id: None,
        source_languages: Vec::new(),
    };
    let formals = active_formal_versions(conn, source_module_id)?;
    if formals.len() != 1 {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE.to_string());
        return Ok(probe);
    }
    let formal = formals
        .into_iter()
        .next()
        .expect("one active formal version");
    probe.source_formal_version_id = Some(formal.id.clone());
    probe.source_languages = list_languages(conn, &formal.id)?
        .into_iter()
        .map(|content| content.language)
        .collect();
    let Some(anchor) = latest_active_formal_version(conn, target_module_id)? else {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_TARGET_NO_IN_USE.to_string());
        return Ok(probe);
    };
    probe.anchor_version_id = Some(anchor.id.clone());
    let anchor_languages: std::collections::HashSet<String> = list_languages(conn, &anchor.id)?
        .into_iter()
        .map(|content| content.language)
        .collect();
    probe.overlap_languages = probe
        .source_languages
        .iter()
        .filter(|language| anchor_languages.contains(*language))
        .cloned()
        .collect();
    if !probe.overlap_languages.is_empty() {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_LANGUAGE_OVERLAP.to_string());
        return Ok(probe);
    }
    probe.eligible = true;
    Ok(probe)
}

/// Read-only simple-bind check (line YO): would dropping the
/// source module onto the target module bind simply, and if
/// not, why not. Writes nothing.
pub fn simple_bind_probe(
    conn: &Connection,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<SimpleBindProbe> {
    simple_bind_probe_on(conn, source_module_id, target_module_id)
}

/// Atomically simple-bind a whole module into another module
/// (line YO; the old model's drag combination rebuilt on the
/// canonical model, user rulings 2026-12-07 13:45/13:46). One
/// transaction, all-or-nothing: the probe is re-checked inside
/// the transaction, then the source's one active formal
/// version gives up every language page group it carries —
/// group rows move intact, page references keep their identity
/// and order, the shared page entities are never copied — into
/// the target module's in-use version, where each group lands
/// under its own language. The emptied formal version is
/// consumed by that anchor (the `merge_versions` tombstone),
/// so identities that pointed at it resolve to the anchor that
/// now carries its pages. Everything else the source module
/// owns dissolves exactly as an ordinary module merge
/// dissolves it (`dissolve_module_into_tx`): versions transfer
/// as drafts, index branch heads re-anchor under the standing
/// fixed-purity and slot rules, the source module row is
/// deleted last.
pub fn merge_modules_simple_bind(
    conn: &mut Connection,
    request: &ModuleMergeRequest,
) -> rusqlite::Result<SimpleBindOutcome> {
    let tx = conn.transaction()?;
    let probe = simple_bind_probe_on(&tx, &request.source_module_id, &request.target_module_id)?;
    if !probe.eligible {
        return Err(rusqlite::Error::InvalidParameterName(
            "不满足简单绑定条件".into(),
        ));
    }
    let source_formal_version_id = probe
        .source_formal_version_id
        .clone()
        .expect("an eligible probe names the source formal version");
    let anchor_version_id = probe
        .anchor_version_id
        .clone()
        .expect("an eligible probe names the anchor version");

    // Move the page groups: a language content row carries its
    // page group and every reference with it, so re-homing the
    // row lands the whole group under the anchor version.
    let contents = list_languages(&tx, &source_formal_version_id)?;
    let mut moved_page_count = 0usize;
    for content in &contents {
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM module_page_references WHERE group_id=?1",
            params![content.page_group_id],
            |r| r.get(0),
        )?;
        moved_page_count += count as usize;
        tx.execute(
            "UPDATE module_language_contents SET version_id=?2 WHERE id=?1",
            params![content.id, anchor_version_id],
        )?;
    }
    let moved_language_count = contents.len();

    // The emptied formal version is consumed by the anchor.
    tx.execute(
        "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
         VALUES(?1,?2,?3)",
        params![
            source_formal_version_id,
            anchor_version_id,
            crate::auth::now_ms()
        ],
    )?;

    let (transferred_version_ids, demoted_formal_count, reanchored_branch_count) =
        dissolve_module_into_tx(&tx, &request.source_module_id, &request.target_module_id)?;
    tx.commit()?;
    Ok(SimpleBindOutcome {
        target_module_id: request.target_module_id.clone(),
        dissolved_module_id: request.source_module_id.clone(),
        anchor_version_id,
        source_formal_version_id,
        moved_language_count,
        moved_page_count,
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    })
}
