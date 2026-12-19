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
    {
        let mut bound_languages: Vec<String> = Vec::new();
        for id in &plan.consumed_version_ids {
            super::paste_module::guard_binding_target(&tx, id, &[])?;
            for group in list_languages(&tx, id)? {
                if !bound_languages.contains(&group.language) {
                    bound_languages.push(group.language);
                }
            }
        }
        // A cache subject may still receive language groups
        // its mark does not freeze (D15); frozen groups refuse.
        super::paste_module::guard_binding_target(
            &tx, &plan.survivor_version_id, &bound_languages)?;
    }
    if plan.result_kind == VersionKind::Draft {
        for id in &plan.consumed_version_ids {
            super::paste_module::guard_exact_departure(&tx, id)?;
        }
    }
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
    for source_id in &plan.consumed_version_ids {
        tx.execute(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
             VALUES(?1,?2,?3)",
            params![source_id, plan.survivor_version_id, crate::auth::now_ms()]
        )?;
    }
    refresh_in_use_pin_tx(&tx, &plan.module_id)?;
    reanchor_index_branch_heads(&tx, &plan.survivor_version_id, &plan.module_id, &plan.consumed_version_ids)?;
    tx.commit()?;
    Ok(VersionMergeOutcome {
        survivor_version_id: plan.survivor_version_id,
        consumed_version_ids: plan.consumed_version_ids,
        merged_language_count: languages,
        merged_page_count: pages,
    })
}

/// Absorb a module, retaining formal status and exact reference policies.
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

/// Shared legacy landing for both whole-module moves and explicit language
/// binding. The clipboard path calls the same move and reference helpers.
pub(super) fn dissolve_module_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<(Vec<String>, usize, usize)> {
    for id in [source_module_id, target_module_id] {
        if is_module_trashed(tx, id)? {
            return Err(rusqlite::Error::InvalidParameterName(
                "不能合并回收站中的模块".into(),
            ));
        }
    }
    super::paste_module::guard_cached_source(tx, source_module_id)?;
    super::paste_module::guard_cached_target(tx, target_module_id)?;
    let mapping = super::paste_module::module_reference_map(tx, source_module_id)?;
    let reanchored = super::paste_module::rebind_references(
        tx, source_module_id, target_module_id, &mapping,
    )?;
    let transferred = super::paste_module::move_module_versions(tx, source_module_id, target_module_id)?;
    tx.execute("DELETE FROM modules WHERE id=?1", [source_module_id])?;
    // Keep the legacy response shape: a module merge no longer demotes any formal.
    Ok((transferred, 0, reanchored))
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
/// without changing kind, references keep their policies, and the source
/// module row is deleted last.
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
    super::paste_module::guard_binding_target(&tx, &anchor_version_id,
        &contents.iter().map(|c| c.language.clone()).collect::<Vec<_>>())?;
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
