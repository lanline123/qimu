//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// One index head a history restore rewrites (line G9): the
/// branch's full stored entry set, recorded entry IDs included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntrySetRestore {
    pub index_id: String,
    pub branch: String,
    pub entries: Vec<ModuleIndexEntry>,
}

/// History restore of index entry sets (line G9): rewrite
/// every named branch head to its recorded entry set in ONE
/// transaction -- a cross-index move therefore undoes (and
/// redoes) atomically, all sets or none. Each set goes through
/// the restoring commit form: recorded entry IDs are honoured
/// verbatim, while every other commit-time validation applies
/// unchanged (version slots, fixed purity, language existence),
/// so a restore whose set would collide with the head state a
/// later change produced fails whole, exactly as a forward
/// commit of the same set would. Returns the new commit IDs,
/// in set order.
pub fn restore_index_entry_sets(
    conn: &mut Connection,
    author: &str,
    message: &str,
    sets: &[IndexEntrySetRestore],
) -> rusqlite::Result<Vec<String>> {
    let tx = conn.transaction()?;
    let mut commit_ids = Vec::with_capacity(sets.len());
    for set in sets {
        commit_ids.push(commit_index_entries_restoring_tx(
            &tx,
            &set.index_id,
            &set.branch,
            author,
            message,
            &set.entries,
        )?);
    }
    tx.commit()?;
    Ok(commit_ids)
}

/// One entry of an index commit as the branch merge sees it
/// (line YU): the stored row plus the stable entry ID its
/// payload carries. Entry identity across branches IS the
/// entry ID — a branch is born by copying a head, so the
/// same entry stands in both heads under the same ID, and
/// the three-way comparison keys on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeEntryView {
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
    pub entry_json: String,
}

/// How one entry of a branch merge could not be settled
/// automatically (line YU). `ModifiedBoth`: both branches
/// changed the entry's content (module / version slot /
/// language / policy / payload) in different ways.
/// `DeletedVsModified`: one branch deleted the entry while
/// the other changed it. `OrderBoth`: both branches moved
/// the entry to different neighbours (its content merged
/// cleanly; the conflict is over placement alone).
/// `SlotCollision`: the two branches' clean changes are
/// individually valid but together would put two entries
/// on one version slot of a module — the merged commit
/// would be refused whole, so the pair is presented as a
/// conflict instead of failing the merge at the door.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexMergeConflictKind {
    ModifiedBoth,
    DeletedVsModified,
    OrderBoth,
    SlotCollision,
}

/// One unsettled entry of a branch merge (line YU). The
/// three views are the entry as the merge base / the target
/// branch / the source branch holds it (None where a side
/// does not hold it). For a `SlotCollision`, `entry_id` is
/// the source-side contender and `other_entry_id` the
/// target-side one; the target/source views carry the two
/// contenders. For an `OrderBoth`, `auto_entry` carries the
/// cleanly merged content whose placement is in dispute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeConflict {
    pub entry_id: String,
    pub other_entry_id: Option<String>,
    pub kind: IndexMergeConflictKind,
    pub base: Option<IndexMergeEntryView>,
    pub target: Option<IndexMergeEntryView>,
    pub source: Option<IndexMergeEntryView>,
    pub auto_entry: Option<IndexMergeEntryView>,
}

/// A branch merge readied (line YU): the two heads, their
/// merge base, the entries that settle automatically (in
/// merged order), and the conflicts a user must rule on.
/// `up_to_date` means the source head already stands in the
/// target's history — there is nothing to merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexBranchMergePlan {
    pub index_id: String,
    pub target_branch: String,
    pub source_branch: String,
    pub target_head: Option<String>,
    pub source_head: Option<String>,
    pub base_commit_id: Option<String>,
    pub up_to_date: bool,
    pub auto_entries: Vec<IndexMergeEntryView>,
    pub conflicts: Vec<IndexMergeConflict>,
}

/// The user's ruling on one merge conflict (line YU):
/// take the target branch's side, take the source branch's
/// side, or drop the entry from the merged result entirely
/// （都不要）. For a `SlotCollision`, Target keeps the
/// target contender and drops the source one, Source the
/// reverse, Drop drops both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexMergeChoice {
    Target,
    Source,
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeResolution {
    pub entry_id: String,
    pub choice: IndexMergeChoice,
}

/// What a branch merge landed (line YU): the new commit on
/// the target branch — or, when the merged result equals
/// the standing target head (or the source was already
/// contained), no new commit at all and `up_to_date` set,
/// with `commit_id` naming the standing head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexBranchMergeOutcome {
    pub commit_id: Option<String>,
    pub up_to_date: bool,
    pub entry_count: usize,
}

/// The stored entries of one commit as merge views, in
/// stored order (line YU).
fn read_commit_entry_views(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Vec<IndexMergeEntryView>> {
    let mut stmt = conn.prepare(
        "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![commit_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut views = Vec::new();
    for row in rows {
        let (module_id, version_id, language, policy_json, entry_json) = row?;
        let entry_id = serde_json::from_str::<serde_json::Value>(&entry_json)
            .ok()
            .and_then(|value| {
                value
                    .get("entry_id")
                    .and_then(|id| id.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        views.push(IndexMergeEntryView {
            entry_id,
            module_id,
            version_id,
            language,
            policy_json,
            entry_json,
        });
    }
    Ok(views)
}

/// Content equality of two merge views (line YU): every
/// stored field, with both JSON payloads compared as values
/// so key order never fakes a change. The entry ID itself
/// is the comparison key and is not compared.
fn index_merge_views_equal(a: &IndexMergeEntryView, b: &IndexMergeEntryView) -> bool {
    fn as_value(raw: &str) -> serde_json::Value {
        serde_json::from_str(raw).unwrap_or(serde_json::Value::String(raw.to_string()))
    }
    a.module_id == b.module_id
        && a.version_id == b.version_id
        && a.language == b.language
        && as_value(&a.policy_json) == as_value(&b.policy_json)
        && as_value(&a.entry_json) == as_value(&b.entry_json)
}

/// Visit both parents, nearest first. Old single-parent commits still work.
fn index_commit_ancestor_chain(
    conn: &Connection,
    head: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut chain = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from([head.to_owned()]);
    let mut parents = conn.prepare(
        "SELECT c.parent_commit_id,m.source_commit_id FROM module_index_commits c
         LEFT JOIN module_index_merge_parents m ON m.commit_id=c.id WHERE c.id=?1")?;
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) { continue; }
        if let Some((first, second)) = parents.query_row([&id], |r|
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
        ).optional()? {
            queue.extend(first);
            queue.extend(second);
        }
        chain.push(id);
    }
    Ok(chain)
}

/// The merge base of two branch heads (line YU): the
/// youngest commit standing in both chains, or None when
/// the branches share no history (or a head is empty).
fn index_merge_base(
    conn: &Connection,
    target_head: Option<&str>,
    source_head: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    let (Some(target), Some(source)) = (target_head, source_head) else {
        return Ok(None);
    };
    let target_chain = index_commit_ancestor_chain(conn, target)?;
    let target_set: std::collections::HashSet<&str> =
        target_chain.iter().map(String::as_str).collect();
    let source_chain = index_commit_ancestor_chain(conn, source)?;
    let common: Vec<&String> = source_chain.iter()
        .filter(|id| target_set.contains(id.as_str()))
        .collect();
    if common.is_empty() {
        return Ok(None);
    }
    // D6 (git semantics): the base is a common ancestor not
    // contained in any other common ancestor. BFS edge
    // distance alone can surface an older ancestor first
    // when a merge commit's two parents differ in age, and
    // an over-old base resurrects deleted entries or
    // invents conflicts. Among maximal candidates the
    // youngest by creation time wins.
    let mut contained: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for candidate in &common {
        for ancestor in index_commit_ancestor_chain(conn, candidate)? {
            if ancestor != **candidate {
                contained.insert(ancestor);
            }
        }
    }
    let mut maximal: Vec<&String> = common.into_iter()
        .filter(|id| !contained.contains(*id))
        .collect();
    if maximal.is_empty() {
        maximal = source_chain.iter()
            .filter(|id| target_set.contains(id.as_str()))
            .collect();
    }
    let mut best: Option<(i64, String)> = None;
    for candidate in maximal {
        let created_ms: i64 = conn.query_row(
            "SELECT created_ms FROM module_index_commits WHERE id=?1",
            [candidate], |r| r.get(0),
        ).optional()?.unwrap_or(0);
        if best.as_ref().is_none_or(|(ms, _)| created_ms > *ms) {
            best = Some((created_ms, candidate.clone()));
        }
    }
    Ok(best.map(|(_, id)| id))
}

/// The shared computation of [`plan_index_branch_merge`]
/// and [`merge_index_branches`] (line YU): the plan plus,
/// for the entries that settle automatically, which of them
/// take the SOURCE branch's placement (source-only moves
/// and source additions) when the merged order is built.
struct IndexMergeComputation {
    plan: IndexBranchMergePlan,
    auto_source_placed: std::collections::HashSet<String>,
}

fn compute_index_branch_merge(
    conn: &Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
) -> rusqlite::Result<IndexMergeComputation> {
    let target_head = get_index_branch_head(conn, index_id, target_branch)?;
    let source_head = get_index_branch_head(conn, index_id, source_branch)?;
    // Already contained: the source head stands in the
    // target's own history (or there is no source head at
    // all) — nothing to merge, whoever asks.
    let up_to_date = match (&target_head, &source_head) {
        (_, None) => true,
        (Some(target), Some(source)) => {
            index_commit_ancestor_chain(conn, target)?.iter().any(|id| id == source)
        }
        (None, Some(_)) => false,
    };
    let base_commit_id = if up_to_date {
        source_head.clone()
    } else {
        index_merge_base(conn, target_head.as_deref(), source_head.as_deref())?
    };
    let read_views = |head: &Option<String>| -> rusqlite::Result<Vec<IndexMergeEntryView>> {
        match head {
            Some(id) => read_commit_entry_views(conn, id),
            None => Ok(Vec::new()),
        }
    };
    let base_entries = read_views(&base_commit_id)?;
    let target_entries = read_views(&target_head)?;
    let source_entries = read_views(&source_head)?;
    let by_id = |entries: &[IndexMergeEntryView]| -> std::collections::HashMap<String, IndexMergeEntryView> {
        entries
            .iter()
            .enumerate()
            .map(|(at, e)| {
                // Committed entries always carry an ID; a
                // row without one (pre-identity history) is
                // keyed by its position so it can only ever
                // compare as itself on its own side.
                let key = if e.entry_id.is_empty() {
                    format!("\u{0}noid:{at}:{}", e.module_id)
                } else {
                    e.entry_id.clone()
                };
                (key, e.clone())
            })
            .collect()
    };
    let base_map = by_id(&base_entries);
    let target_map = by_id(&target_entries);
    let source_map = by_id(&source_entries);
    let seq_of = |entries: &[IndexMergeEntryView]| -> Vec<String> {
        entries
            .iter()
            .enumerate()
            .map(|(at, e)| {
                if e.entry_id.is_empty() {
                    format!("\u{0}noid:{at}:{}", e.module_id)
                } else {
                    e.entry_id.clone()
                }
            })
            .collect()
    };
    let base_seq = seq_of(&base_entries);
    let target_seq = seq_of(&target_entries);
    let source_seq = seq_of(&source_entries);

    let mut merged: std::collections::HashMap<String, IndexMergeEntryView> =
        std::collections::HashMap::new();
    let mut conflicts: Vec<IndexMergeConflict> = Vec::new();
    let mut all_ids: Vec<String> = Vec::new();
    for id in base_seq.iter().chain(target_seq.iter()).chain(source_seq.iter()) {
        if !all_ids.contains(id) {
            all_ids.push(id.clone());
        }
    }
    for id in &all_ids {
        let b = base_map.get(id);
        let t = target_map.get(id);
        let s = source_map.get(id);
        match (b, t, s) {
            (Some(bv), Some(tv), Some(sv)) => {
                let t_changed = !index_merge_views_equal(tv, bv);
                let s_changed = !index_merge_views_equal(sv, bv);
                if !t_changed && !s_changed {
                    merged.insert(id.clone(), bv.clone());
                } else if !t_changed {
                    merged.insert(id.clone(), sv.clone());
                } else if !s_changed {
                    merged.insert(id.clone(), tv.clone());
                } else if index_merge_views_equal(tv, sv) {
                    merged.insert(id.clone(), tv.clone());
                } else {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::ModifiedBoth,
                        base: Some(bv.clone()),
                        target: Some(tv.clone()),
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (Some(bv), Some(tv), None) => {
                // Deleted on the source side: settles only
                // when the target side left it untouched.
                if !index_merge_views_equal(tv, bv) {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::DeletedVsModified,
                        base: Some(bv.clone()),
                        target: Some(tv.clone()),
                        source: None,
                        auto_entry: None,
                    });
                }
            }
            (Some(bv), None, Some(sv)) => {
                if !index_merge_views_equal(sv, bv) {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::DeletedVsModified,
                        base: Some(bv.clone()),
                        target: None,
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (Some(_), None, None) => {}
            (None, Some(tv), Some(sv)) => {
                if index_merge_views_equal(tv, sv) {
                    merged.insert(id.clone(), tv.clone());
                } else {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::ModifiedBoth,
                        base: None,
                        target: Some(tv.clone()),
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (None, Some(tv), None) => {
                merged.insert(id.clone(), tv.clone());
            }
            (None, None, Some(sv)) => {
                merged.insert(id.clone(), sv.clone());
            }
            (None, None, None) => {}
        }
    }

    // Placement (line YU): an entry's anchor is its
    // predecessor among the entries standing in all three
    // heads — additions and deletions around it never fake
    // a move. Both sides moving one entry to different
    // anchors is a conflict over placement alone; a
    // one-sided move is adopted from the side that made it.
    let common: std::collections::HashSet<String> = base_map
        .keys()
        .filter(|id| target_map.contains_key(*id) && source_map.contains_key(*id))
        .cloned()
        .collect();
    let anchor_of = |seq: &[String], id: &str| -> String {
        let restricted: Vec<&String> = seq.iter().filter(|x| common.contains(*x)).collect();
        match restricted.iter().position(|x| *x == id) {
            Some(0) | None => String::new(),
            Some(at) => restricted[at - 1].clone(),
        }
    };
    let mut source_placed: std::collections::HashSet<String> = std::collections::HashSet::new();
    for id in &common {
        if !merged.contains_key(id) {
            continue; // content already in conflict
        }
        let base_anchor = anchor_of(&base_seq, id);
        let target_anchor = anchor_of(&target_seq, id);
        let source_anchor = anchor_of(&source_seq, id);
        let target_moved = target_anchor != base_anchor;
        let source_moved = source_anchor != base_anchor;
        if target_moved && source_moved && target_anchor != source_anchor {
            let auto = merged.remove(id);
            conflicts.push(IndexMergeConflict {
                entry_id: id.clone(),
                other_entry_id: None,
                kind: IndexMergeConflictKind::OrderBoth,
                base: base_map.get(id).cloned(),
                target: target_map.get(id).cloned(),
                source: source_map.get(id).cloned(),
                auto_entry: auto,
            });
        } else if source_moved && !target_moved {
            source_placed.insert(id.clone());
        }
    }
    // Source additions take the source placement by
    // construction (they stand nowhere else).
    for id in merged.keys() {
        if !target_map.contains_key(id) {
            source_placed.insert(id.clone());
        }
    }

    // Slot collisions (line YU): two clean changes can be
    // individually valid and still collide on one version
    // slot — the merged commit would be refused whole. A
    // pair the TARGET head itself already holds unchanged
    // is the standing inheritance case and stays legal.
    let mut slot_groups: std::collections::HashMap<(String, String), Vec<String>> =
        std::collections::HashMap::new();
    for (id, view) in &merged {
        let slot = index_entry_slot_key(&view.policy_json, &view.version_id, &view.entry_json);
        slot_groups
            .entry((view.module_id.clone(), slot))
            .or_default()
            .push(id.clone());
    }
    let mut collision_pairs: Vec<(String, String)> = Vec::new();
    for ((module_id, slot), holders) in &slot_groups {
        if holders.len() < 2 {
            continue;
        }
        let all_inherited = holders.iter().all(|id| {
            target_map.get(id).is_some_and(|tv| {
                index_entry_slot_key(&tv.policy_json, &tv.version_id, &tv.entry_json) == *slot
                    && tv.module_id == *module_id
            })
        });
        if all_inherited {
            continue;
        }
        // The contenders: prefer a source-side holder as
        // the primary and a target-side holder as the
        // counterpart; same-side pairs (both inherited on
        // the source side) pair off in sequence order.
        let mut sorted = holders.clone();
        sorted.sort();
        let primary = sorted
            .iter()
            .find(|id| !target_map.contains_key(*id))
            .cloned()
            .unwrap_or_else(|| sorted[0].clone());
        let counterpart = sorted
            .iter()
            .find(|id| *id != &primary && target_map.contains_key(*id))
            .cloned()
            .or_else(|| sorted.iter().find(|id| *id != &primary).cloned());
        if let Some(other) = counterpart {
            collision_pairs.push((primary, other));
        }
    }
    for (primary, other) in collision_pairs {
        let primary_view = merged.remove(&primary);
        let other_view = merged.remove(&other);
        source_placed.remove(&primary);
        source_placed.remove(&other);
        let _ = (primary_view, other_view);
        conflicts.push(IndexMergeConflict {
            entry_id: primary.clone(),
            other_entry_id: Some(other.clone()),
            kind: IndexMergeConflictKind::SlotCollision,
            base: base_map.get(&primary).cloned(),
            target: target_map.get(&other).cloned().or_else(|| target_map.get(&primary).cloned()),
            source: source_map.get(&primary).cloned().or_else(|| source_map.get(&other).cloned()),
            auto_entry: None,
        });
    }

    let auto_entries = build_index_merge_order(&target_seq, &source_seq, &merged, &source_placed);
    Ok(IndexMergeComputation {
        plan: IndexBranchMergePlan {
            index_id: index_id.to_string(),
            target_branch: target_branch.to_string(),
            source_branch: source_branch.to_string(),
            target_head,
            source_head,
            base_commit_id,
            up_to_date,
            auto_entries,
            conflicts,
        },
        auto_source_placed: source_placed,
    })
}

/// Build the merged order (line YU): start from the target
/// branch's order over the merged set, then re-seat every
/// source-placed entry — in source order, so chains of
/// source additions land in their source sequence — right
/// after its nearest source predecessor that stands in the
/// merged set (the front when it has none).
fn build_index_merge_order(
    target_seq: &[String],
    source_seq: &[String],
    merged: &std::collections::HashMap<String, IndexMergeEntryView>,
    source_placed: &std::collections::HashSet<String>,
) -> Vec<IndexMergeEntryView> {
    let mut seq: Vec<String> = target_seq
        .iter()
        .filter(|id| merged.contains_key(*id))
        .cloned()
        .collect();
    for id in source_seq.iter().filter(|id| source_placed.contains(*id)) {
        seq.retain(|x| x != id);
        let at = source_seq.iter().position(|x| x == id).unwrap_or(0);
        let anchor = source_seq[..at]
            .iter()
            .rev()
            .find(|x| *x != id && seq.contains(*x));
        match anchor {
            Some(anchor) => {
                let pos = seq.iter().position(|x| x == anchor).unwrap_or(0);
                seq.insert(pos + 1, id.clone());
            }
            None => seq.insert(0, id.clone()),
        }
    }
    seq.iter().filter_map(|id| merged.get(id).cloned()).collect()
}

/// Plan a branch merge without writing anything (line YU):
/// the three-way comparison of two branch heads against
/// their merge base — what settles automatically, and what
/// needs the user's ruling. See [`IndexBranchMergePlan`].
pub fn plan_index_branch_merge(
    conn: &Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
) -> rusqlite::Result<IndexBranchMergePlan> {
    Ok(compute_index_branch_merge(conn, index_id, target_branch, source_branch)?.plan)
}

/// Merge one branch into another at entry granularity
/// (line YU): recompute the three-way plan inside the
/// transaction, apply the user's rulings to its conflicts,
/// and land the result as ONE new commit on the target
/// branch through the standing commit door — every
/// commit-time validation (version slots, fixed purity,
/// language existence) applies unchanged, and any failure
/// (an unresolved conflict, a refused commit) rolls the
/// whole merge back: both heads stand exactly as they did.
/// The source branch is never written.
pub fn merge_index_branches(
    conn: &mut Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
    author: &str,
    message: &str,
    resolutions: &[IndexMergeResolution],
) -> rusqlite::Result<IndexBranchMergeOutcome> {
    merge_index_branches_checked(conn, index_id, target_branch, source_branch,
        author, message, resolutions, None)
}

pub(super) fn merge_index_branches_checked(
    conn: &mut Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
    author: &str,
    message: &str,
    resolutions: &[IndexMergeResolution],
    expected_heads: Option<[Option<String>; 2]>,
) -> rusqlite::Result<IndexBranchMergeOutcome> {
    // A binned index merges nothing (the same-as-target
    // arm below writes its commit directly, bypassing
    // the commit body's own gate).
    ensure_index_active(conn, index_id)?;
    let tx = conn.transaction()?;
    let computation = compute_index_branch_merge(&tx, index_id, target_branch, source_branch)?;
    let plan = computation.plan;
    if let Some([target, source]) = expected_heads {
        if target != plan.target_head || source != plan.source_head {
            return Err(rusqlite::Error::InvalidParameterName(
                "分支在预览后发生变化，请重新查看合并结果".into()));
        }
    }
    if plan.up_to_date {
        return Ok(IndexBranchMergeOutcome {
            commit_id: plan.target_head.clone(),
            up_to_date: true,
            entry_count: plan.auto_entries.len(),
        });
    }
    let mut merged: std::collections::HashMap<String, IndexMergeEntryView> = plan
        .auto_entries
        .iter()
        .map(|e| (e.entry_id.clone(), e.clone()))
        .collect();
    let mut source_placed = computation.auto_source_placed;
    for conflict in &plan.conflicts {
        let Some(resolution) = resolutions
            .iter()
            .find(|r| r.entry_id == conflict.entry_id)
        else {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "index merge conflict for entry {} is unresolved",
                conflict.entry_id
            )));
        };
        match conflict.kind {
            IndexMergeConflictKind::ModifiedBoth => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.target {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.source {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::DeletedVsModified => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.target {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.source {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::OrderBoth => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.auto_entry {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.auto_entry {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::SlotCollision => {
                let other = conflict.other_entry_id.clone().unwrap_or_default();
                match resolution.choice {
                    IndexMergeChoice::Target => {
                        if let Some(view) = &conflict.target {
                            merged.insert(other.clone(), view.clone());
                            source_placed.remove(&other);
                        }
                    }
                    IndexMergeChoice::Source => {
                        if let Some(view) = &conflict.source {
                            merged.insert(conflict.entry_id.clone(), view.clone());
                            source_placed.insert(conflict.entry_id.clone());
                        }
                    }
                    IndexMergeChoice::Drop => {}
                }
            }
        }
    }
    // Rebuild the side sequences for the final order from
    // the two heads as computed (the plan's auto order used
    // the same builder; the resolved set needs a fresh run).
    let target_entries = match &plan.target_head {
        Some(head) => read_commit_entry_views(&tx, head)?,
        None => Vec::new(),
    };
    let source_entries = match &plan.source_head {
        Some(head) => read_commit_entry_views(&tx, head)?,
        None => Vec::new(),
    };
    let seq_of = |entries: &[IndexMergeEntryView]| -> Vec<String> {
        entries.iter().map(|e| e.entry_id.clone()).collect()
    };
    let ordered = build_index_merge_order(
        &seq_of(&target_entries),
        &seq_of(&source_entries),
        &merged,
        &source_placed,
    );
    // D7: even when the merged result equals the target head
    // verbatim (every conflict ruled for the target side),
    // the merge still lands a commit recording the source
    // head as second parent — otherwise the same conflicts
    // are re-reported on every later merge and the commit
    // graph never shows the merge happened. The verbatim
    // copy is written directly, without re-running commit
    // validation over entries the target head already holds.
    let target_views = read_commit_entry_views(
        &tx,
        plan.target_head.as_deref().unwrap_or_default(),
    )
    .unwrap_or_default();
    let same_as_target = plan.target_head.is_some()
        && ordered.len() == target_views.len()
        && ordered
            .iter()
            .zip(target_views.iter())
            .all(|(a, b)| a.entry_id == b.entry_id && index_merge_views_equal(a, b));
    if same_as_target {
        let commit_id = crate::auth::new_id("ic");
        let message = if message.trim().is_empty() {
            format!("merge {source_branch} into {target_branch}")
        } else {
            message.to_string()
        };
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![commit_id, index_id, target_branch, plan.target_head,
                    author, message, crate::auth::now_ms()],
        )?;
        for (position, view) in ordered.iter().enumerate() {
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position as i64, view.module_id, view.version_id,
                        view.language, view.policy_json, view.entry_json],
            )?;
        }
        if let Some(source) = &plan.source_head {
            tx.execute("INSERT INTO module_index_merge_parents(commit_id,source_commit_id) VALUES(?1,?2)",
                params![commit_id, source])?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id, target_branch, commit_id],
        )?;
        tx.commit()?;
        return Ok(IndexBranchMergeOutcome {
            commit_id: Some(commit_id),
            up_to_date: false,
            entry_count: ordered.len(),
        });
    }
    let entries: Vec<ModuleIndexEntry> = ordered
        .iter()
        .map(|view| ModuleIndexEntry {
            version_id: view.version_id.clone(),
            language: view.language.clone(),
            policy_json: view.policy_json.clone(),
            entry_json: view.entry_json.clone(),
        })
        .collect();
    let honored: std::collections::HashSet<String> =
        ordered.iter().map(|view| view.entry_id.clone()).collect();
    let message = if message.trim().is_empty() {
        format!("merge {source_branch} into {target_branch}")
    } else {
        message.to_string()
    };
    let commit_id = commit_index_entries_merging_tx(
        &tx,
        index_id,
        target_branch,
        author,
        &message,
        &entries,
        &honored,
    )?;
    if let Some(source) = &plan.source_head {
        tx.execute("INSERT INTO module_index_merge_parents(commit_id,source_commit_id) VALUES(?1,?2)",
            params![commit_id, source])?;
    }
    tx.commit()?;
    Ok(IndexBranchMergeOutcome {
        commit_id: Some(commit_id),
        up_to_date: false,
        entry_count: ordered.len(),
    })
}
/// §5.2): a matched version and its index-local page order, or a newly
/// imported module whose first version is followed by the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportAutoIndexBlock {
    #[serde(default)]
    pub reused: bool,
    #[serde(default)]
    pub page_order: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_page: Option<SinglePageRef>,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
}

/// Build the index a finished new-modules import leaves behind
/// with fixed entries for matches and latest entries for new modules, in source
/// order. Repeated slides keep their separate positions.
/// The name is the file stem; a name another index
/// already holds defers to "stem（2）", "stem（3）"… — the
/// legacy naming rule, minus the legacy adoption shortcut: the
/// whole-deck duplicate prompt (§2) already offered the
/// existing index, so a caller that reaches this point has
/// chosen a new one, and there is no adopt path. Zero blocks
/// build nothing. When the entry commit fails, the half-created
/// index shell is removed again, so a failed build never leaves
/// an empty index behind.
pub fn create_import_auto_index(
    conn: &mut Connection,
    stem: &str,
    filename: &str,
    author: &str,
    group_id: &str,
    index_folder_id: &str,
    blocks: &[ImportAutoIndexBlock],
) -> rusqlite::Result<Option<String>> {
    if blocks.is_empty() {
        return Ok(None);
    }
    // A block's language is a factual claim -- the language
    // its first page actually landed in -- not a presentation
    // preference. General follow-latest entries may name a
    // language the anchor version does not carry yet (the
    // resolution falls back per language), but an auto-index
    // block that does so means the import's own record moved
    // under it: fail the build so the caller records a
    // retryable failure instead of silently presenting the
    // fallback language as the landed one.
    for block in blocks {
        let language = normalize_language_code(&block.language).ok_or_else(|| {
            rusqlite::Error::InvalidParameterName(
                "index entries require an explicit language".into(),
            )
        })?;
        let has_language: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_language_contents WHERE version_id=?1 AND language=?2)",
            params![block.version_id, language],
            |r| r.get(0),
        )?;
        if !has_language {
            return Err(rusqlite::Error::InvalidParameterName(
                "index entry language does not exist in the referenced version".into(),
            ));
        }
    }
    let stem = stem.trim();
    if stem.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "auto-index name is required".into(),
        ));
    }
    let existing = list_indexes(conn)?;
    let mut n = 1usize;
    let name = loop {
        let candidate = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem}（{n}）")
        };
        if !existing.iter().any(|index| index.name == candidate) {
            break candidate;
        }
        n += 1;
    };
    let index = if group_id.trim().is_empty() {
        let id = create_index(conn, &name)?;
        if !index_folder_id.trim().is_empty() {
            update_index(conn, &id, &name, index_folder_id, "")?;
        }
        get_index(conn, &id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?
    } else {
        create_index_in_group(conn, &name, group_id, index_folder_id)?
    };
    let entries: Vec<ModuleIndexEntry> = blocks
        .iter()
        .map(|block| ModuleIndexEntry {
            version_id: block.version_id.clone(),
            language: block.language.clone(),
            // Reproduce an exact match, even if it is historical. Newly
            // created modules keep the normal follow-latest policy.
            policy_json: if block.reused {
                r#"{"mode":"fixed"}"#.to_string()
            } else {
                r#"{"mode":"latest"}"#.to_string()
            },
            entry_json: {
                let mut payload = serde_json::json!({
                    "origin": "import", "filename": filename, "page_order": block.page_order,
                });
                if let Some(selected) = &block.single_page {
                    payload["single_page"] = serde_json::json!(selected);
                }
                payload.to_string()
            },
        })
        .collect();
    let message = format!("导入自 {filename}");
    if let Err(error) = super::commits::commit_import_sequence(conn, &index.id, author, &message, &entries) {
        // The build is best-effort (design §5.2): the caller
        // reports the failure and keeps a retry record; the
        // empty shell must not stay behind as a phantom index.
        let _ = delete_index_rows(conn, &index.id);
        return Err(error);
    }
    Ok(Some(index.id))
}
