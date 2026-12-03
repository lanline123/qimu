use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::semver::SemVer;
use qimu_core::store::{MergeResolution, Store};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-merge-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

fn entry(unit_id: &str, rend_id: &str, policy: EntryPolicy, locked_semver: Option<&str>) -> IndexEntry {
    IndexEntry {
        unit_id: Id(unit_id.to_string()),
        rendition_id: Id(rend_id.to_string()),
        lang: String::new(),
        policy,
        locked_semver: locked_semver.map(str::to_string),
        excerpt_slots: None,
        provisional: None,
    }
}

#[test]
fn merge_preview_reports_auto_changes_metadata_and_manual_resolution() {
    let (root, store) = temp_store("manual");
    let group = store.create_group("Company").unwrap();

    let u1 = store
        .create_unit("Cover", None, &group.id, "Author", "zh-CN", "")
        .unwrap();
    let r1 = store.get_or_create_rendition(&u1.id, "standard", "zh-CN").unwrap();
    let v1_1 = store
        .insert_version_from_pages(
            &r1.id,
            SemVer::new(1, 0, 0),
            1,
            "Author",
            "v1",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();

    let u2 = store
        .create_unit("Partners", None, &group.id, "Author", "zh-CN", "")
        .unwrap();
    let r2_brief = store.get_or_create_rendition(&u2.id, "brief", "zh-CN").unwrap();
    let r2_detail = store.get_or_create_rendition(&u2.id, "detail", "zh-CN").unwrap();
    let v2_brief = store
        .insert_version_from_pages(
            &r2_brief.id,
            SemVer::new(1, 0, 0),
            1,
            "Author",
            "brief",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();
    let v2_detail = store
        .insert_version_from_pages(
            &r2_detail.id,
            SemVer::new(2, 1, 0),
            1,
            "Author",
            "detail",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();

    let u3 = store
        .create_unit("RegionalCase", None, &group.id, "Author", "zh-CN", "")
        .unwrap();
    let r3 = store.get_or_create_rendition(&u3.id, "standard", "zh-CN").unwrap();
    store
        .insert_version_from_pages(
            &r3.id,
            SemVer::new(1, 0, 0),
            1,
            "Author",
            "case",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();

    // Base commit on main: u1 (follow latest) + u2 (brief, follow latest)
    let base_entries = vec![
        entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None),
        entry(&u2.id, &r2_brief.id, EntryPolicy::FollowLatest, None),
    ];
    let index = store
        .create_index("Deck", None, &group.id, "Author", "company", base_entries.clone())
        .unwrap();
    let base_head = store.branch_head(&index.id, "main").unwrap().unwrap();

    // Fork feature branch from main
    store.create_branch(&index.id, "huadong", "main", "Author").unwrap();

    // Main locks u1 and locks u2
    let main_entries = vec![
        entry(&u1.id, &r1.id, EntryPolicy::Locked { version_id: Id(v1_1.id.clone()) }, Some("1.0.0")),
        entry(&u2.id, &r2_brief.id, EntryPolicy::Locked { version_id: Id(v2_brief.id.clone()) }, Some("1.0.0")),
    ];
    store.create_commit(&index.id, "main", "Author", "Main lock", main_entries).unwrap();

    // Feature keeps u1 unchanged, modifies u2 differently (conflict), and adds u3 (auto-merge)
    let feature_entries = vec![
        entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None),
        entry(&u2.id, &r2_brief.id, EntryPolicy::Locked { version_id: Id(v2_brief.id.clone()) }, None),
        entry(&u3.id, &r3.id, EntryPolicy::FollowLatest, None),
    ];
    store.create_commit(&index.id, "huadong", "Author", "Feature edits", feature_entries).unwrap();

    let preview = store.preview_merge(&index.id, "huadong", "main").unwrap();
    assert_eq!(preview.base_commit.as_deref(), Some(base_head.as_str()));
    assert!(!preview.clean);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].unit_id, u2.id);

    // Metadata maps include added source-only unit u3 as well as u1/u2
    assert_eq!(preview.unit_names.get(&u2.id).map(String::as_str), Some("Partners"));
    assert_eq!(preview.unit_names.get(&u3.id).map(String::as_str), Some("RegionalCase"));
    assert_eq!(
        preview.rendition_labels.get(&r3.id).map(String::as_str),
        Some("standard · zh-CN")
    );

    // Auto changes capture u1 (kept on ours) and u3 (added from theirs)
    assert!(preview
        .auto_changes
        .iter()
        .any(|c| c.unit_id == u3.id && c.side == "theirs" && c.kind == "added"));
    assert!(preview
        .auto_changes
        .iter()
        .any(|c| c.unit_id == u1.id && c.side == "ours" && c.kind == "updated"));

    // Invalid manual resolution (rendition from u1 used for u2 conflict) is rejected
    let mut bad_res = HashMap::new();
    bad_res.insert(
        preview.conflicts[0].key.clone(),
        MergeResolution::Entry(entry(&u2.id, &r1.id, EntryPolicy::FollowLatest, None)),
    );
    assert!(store
        .execute_merge_resolved(&index.id, "huadong", "main", "Author", &bad_res)
        .is_err());

    // Valid manual resolution switches u2 to r2_detail locked at v2_detail (semver auto-filled)
    let mut good_res = HashMap::new();
    good_res.insert(
        preview.conflicts[0].key.clone(),
        MergeResolution::Entry(entry(
            &u2.id,
            &r2_detail.id,
            EntryPolicy::Locked { version_id: Id(v2_detail.id.clone()) },
            None,
        )),
    );
    let merge_commit = store
        .execute_merge_resolved(&index.id, "huadong", "main", "Author", &good_res)
        .unwrap();

    assert_eq!(merge_commit.entries.len(), 3);
    let resolved_u2 = merge_commit
        .entries
        .iter()
        .find(|e| e.unit_id.0 == u2.id)
        .unwrap();
    assert_eq!(resolved_u2.rendition_id.0, r2_detail.id);
    assert_eq!(resolved_u2.locked_semver.as_deref(), Some("2.1.0"));
    assert!(merge_commit.entries.iter().any(|e| e.unit_id.0 == u3.id));
    assert_eq!(merge_commit.merge_parent_id.is_some(), true);

    // A second merge immediately after merging is rejected (nothing new on huadong)
    assert!(store
        .execute_merge_resolved(&index.id, "huadong", "main", "Author", &HashMap::new())
        .is_err());

    // Continuing on huadong and merging a second time advances merge_base to the first merge's from_head
    let huadong_first_head = merge_commit.merge_parent_id.clone().unwrap();
    let feature_entries_v2 = vec![
        entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None),
        entry(&u2.id, &r2_brief.id, EntryPolicy::Locked { version_id: Id(v2_brief.id.clone()) }, None),
    ];
    store
        .create_commit(&index.id, "huadong", "Author", "Remove u3", feature_entries_v2)
        .unwrap();
    let preview2 = store.preview_merge(&index.id, "huadong", "main").unwrap();
    assert_eq!(preview2.base_commit.as_deref(), Some(huadong_first_head.as_str()));
    // u2 was resolved on main in the first merge; because base advanced, it does NOT re-conflict unless both sides diverge again
    assert!(preview2.auto_changes.iter().any(|c| c.unit_id == u3.id && c.side == "theirs" && c.kind == "removed"));

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

/// Two branches forked from the same base that touch *different* entries
/// must land one after another (serial merge queue), not collide just
/// because they share a fork point.
#[test]
fn batch_merge_lands_independent_branches_serially() {
    let (root, store) = temp_store("batch-clean");
    let group = store.create_group("Company").unwrap();

    let mut ut = Vec::new();
    let mut rt = Vec::new();
    for name in ["Cover", "Partners", "RegionalCase"].iter() {
        let u = store
            .create_unit(name, None, &group.id, "Author", "zh-CN", "")
            .unwrap();
        let r = store.get_or_create_rendition(&u.id, "standard", "zh-CN").unwrap();
        store
            .insert_version_from_pages(
                &r.id,
                SemVer::new(1, 0, 0),
                1,
                "Author",
                "v1",
                "normal",
                &[],
                &[],
                &[],
                Some(b"pptx-stub"),
            )
            .unwrap();
        ut.push(u.id);
        rt.push(r.id);
    }

    let index = store
        .create_index(
            "Deck",
            None,
            &group.id,
            "Author",
            "company",
            vec![entry(&ut[0], &rt[0], EntryPolicy::FollowLatest, None)],
        )
        .unwrap();
    let base_head = store.branch_head(&index.id, "main").unwrap().unwrap();

    store.create_branch(&index.id, "b1", "main", "Author").unwrap();
    store.create_branch(&index.id, "b2", "main", "Author").unwrap();

    // b1 adds u2, b2 adds u3 — disjoint, so both must merge clean.
    store
        .create_commit(
            &index.id,
            "b1",
            "Author",
            "add u2",
            vec![
                entry(&ut[0], &rt[0], EntryPolicy::FollowLatest, None),
                entry(&ut[1], &rt[1], EntryPolicy::FollowLatest, None),
            ],
        )
        .unwrap();
    store
        .create_commit(
            &index.id,
            "b2",
            "Author",
            "add u3",
            vec![
                entry(&ut[0], &rt[0], EntryPolicy::FollowLatest, None),
                entry(&ut[2], &rt[2], EntryPolicy::FollowLatest, None),
            ],
        )
        .unwrap();

    let queue = vec!["b1".to_string(), "b2".to_string()];
    let preview = store.preview_merge_batch(&index.id, &queue, "main").unwrap();
    assert!(preview.clean);
    assert_eq!(preview.blocked_at, None);
    assert_eq!(preview.steps.len(), 2);
    assert!(preview.skipped.is_empty());
    // Step 2 merges into step 1's simulated head, and its base is still
    // the shared fork point — that is what keeps the second merge from
    // reporting the first one's additions as conflicts.
    assert_eq!(preview.steps[0].base_commit.as_deref(), Some(base_head.as_str()));
    assert_eq!(preview.steps[1].base_commit.as_deref(), Some(base_head.as_str()));
    assert_eq!(preview.steps[1].into_head, "sim-merge-1");

    let out = store
        .execute_merge_batch(&index.id, &queue, "main", "Author", &HashMap::new())
        .unwrap();
    assert_eq!(out.commits.len(), 2);
    assert!(out.commits.iter().all(|c| c.merge_parent_id.is_some()));

    let head = store.get_commit(&out.into_head).unwrap();
    let units: Vec<&str> = head.entries.iter().map(|e| e.unit_id.0.as_str()).collect();
    assert_eq!(units.len(), 3);
    assert!(units.contains(&ut[1].as_str()));
    assert!(units.contains(&ut[2].as_str()));

    // Re-running the same queue is a no-op, not an error.
    let again = store
        .execute_merge_batch(&index.id, &queue, "main", "Author", &HashMap::new())
        .unwrap();
    assert!(again.commits.is_empty());
    assert_eq!(again.skipped.len(), 2);

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

/// The second branch in a queue conflicting with the first must stop the
/// queue, and executing it must leave the target branch untouched — no
/// half-landed queue.
#[test]
fn batch_merge_blocks_on_later_conflict_and_rolls_back() {
    let (root, store) = temp_store("batch-conflict");
    let group = store.create_group("Company").unwrap();

    let mut ut = Vec::new();
    let mut rt = Vec::new();
    let mut vt = Vec::new();
    for name in ["Cover", "Partners", "RegionalCase"] {
        let u = store
            .create_unit(name, None, &group.id, "Author", "zh-CN", "")
            .unwrap();
        let r = store.get_or_create_rendition(&u.id, "standard", "zh-CN").unwrap();
        let v = store
            .insert_version_from_pages(
                &r.id,
                SemVer::new(1, 0, 0),
                1,
                "Author",
                "v1",
                "normal",
                &[],
                &[],
                &[],
                Some(b"pptx-stub"),
            )
            .unwrap();
        ut.push(u.id);
        rt.push(r.id);
        vt.push(v.id);
    }

    let index = store
        .create_index(
            "Deck",
            None,
            &group.id,
            "Author",
            "company",
            vec![entry(&ut[0], &rt[0], EntryPolicy::FollowLatest, None)],
        )
        .unwrap();
    let base_head = store.branch_head(&index.id, "main").unwrap().unwrap();

    store.create_branch(&index.id, "b1", "main", "Author").unwrap();
    store.create_branch(&index.id, "b2", "main", "Author").unwrap();

    // b1: adds u2 and re-locks u1 at 2.0.0. b2: adds u3 and locks the same
    // u1 entry at 3.0.0 — same entry, both sides changed, so the queue must
    // stop at the second branch.
    store
        .create_commit(
            &index.id,
            "b1",
            "Author",
            "add u2, relock u1",
            vec![
                entry(
                    &ut[0],
                    &rt[0],
                    EntryPolicy::Locked { version_id: Id(vt[0].clone()) },
                    Some("2.0.0"),
                ),
                entry(&ut[1], &rt[1], EntryPolicy::FollowLatest, None),
            ],
        )
        .unwrap();
    store
        .create_commit(&index.id, "b2", "Author", "add u3, relock u1", vec![
            entry(
                &ut[0],
                &rt[0],
                EntryPolicy::Locked { version_id: Id(vt[0].clone()) },
                Some("3.0.0"),
            ),
            entry(&ut[2], &rt[2], EntryPolicy::FollowLatest, None),
        ])
        .unwrap();

    let queue = vec!["b1".to_string(), "b2".to_string()];
    let preview = store.preview_merge_batch(&index.id, &queue, "main").unwrap();
    assert!(!preview.clean);
    assert_eq!(preview.blocked_at, Some(1));
    assert_eq!(preview.steps.len(), 2);
    assert!(preview.steps[0].clean);
    assert!(!preview.steps[1].clean);
    assert_eq!(preview.steps[1].conflicts[0].unit_id, ut[0]);

    // Executing with no resolutions must fail and leave main at its base.
    assert!(store
        .execute_merge_batch(&index.id, &queue, "main", "Author", &HashMap::new())
        .is_err());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().as_deref(),
        Some(base_head.as_str())
    );
    // The clean first step must have been rolled back with it.
    let main_commits = store.list_commits(&index.id, "main").unwrap();
    assert_eq!(main_commits.len(), 1);

    // Resolving the blocked step lets the whole queue land.
    let mut per_branch = HashMap::new();
    let resolved = preview.steps[1]
        .conflicts
        .iter()
        .map(|c| (c.key.clone(), MergeResolution::Side("theirs".into())))
        .collect::<HashMap<_, _>>();
    per_branch.insert("b2".to_string(), resolved);
    let out = store
        .execute_merge_batch(&index.id, &queue, "main", "Author", &per_branch)
        .unwrap();
    assert_eq!(out.commits.len(), 2);
    let head = store.get_commit(&out.into_head).unwrap();
    let units: Vec<&str> = head.entries.iter().map(|e| e.unit_id.0.as_str()).collect();
    assert_eq!(units.len(), 3);
    assert!(units.contains(&ut[1].as_str()));
    assert!(units.contains(&ut[2].as_str()));
    // "theirs" won the u1 conflict: b2's 3.0.0 lock is what landed.
    let u1_final = head.entries.iter().find(|e| e.unit_id.0 == ut[0]).unwrap();
    assert_eq!(u1_final.locked_semver.as_deref(), Some("3.0.0"));

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

/// Continuing work on an already-merged branch and re-queueing it must
/// use the previous merge as the base — the same guarantee the
/// single-branch merge gets from `merge_parent_id`, now across a queue.
#[test]
fn batch_merge_second_round_advances_base() {
    let (root, store) = temp_store("batch-round2");
    let group = store.create_group("Company").unwrap();

    let u1 = store
        .create_unit("Cover", None, &group.id, "Author", "zh-CN", "")
        .unwrap();
    let r1 = store.get_or_create_rendition(&u1.id, "standard", "zh-CN").unwrap();
    store
        .insert_version_from_pages(
            &r1.id,
            SemVer::new(1, 0, 0),
            1,
            "Author",
            "v1",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();
    let u2 = store
        .create_unit("Partners", None, &group.id, "Author", "zh-CN", "")
        .unwrap();
    let r2 = store.get_or_create_rendition(&u2.id, "standard", "zh-CN").unwrap();
    store
        .insert_version_from_pages(
            &r2.id,
            SemVer::new(1, 0, 0),
            1,
            "Author",
            "v1",
            "normal",
            &[],
            &[],
            &[],
            Some(b"pptx-stub"),
        )
        .unwrap();

    let index = store
        .create_index(
            "Deck",
            None,
            &group.id,
            "Author",
            "company",
            vec![entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None)],
        )
        .unwrap();
    store.create_branch(&index.id, "b1", "main", "Author").unwrap();
    store
        .create_commit(
            &index.id,
            "b1",
            "Author",
            "add u2",
            vec![
                entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None),
                entry(&u2.id, &r2.id, EntryPolicy::FollowLatest, None),
            ],
        )
        .unwrap();

    let queue = vec!["b1".to_string()];
    let out = store
        .execute_merge_batch(&index.id, &queue, "main", "Author", &HashMap::new())
        .unwrap();
    assert_eq!(out.commits.len(), 1);
    let first_from_head = out.commits[0].merge_parent_id.clone().unwrap();

    // b1 keeps working and drops u2; the second merge must see the first
    // merge as its base, so the removal is a one-sided change that lands
    // clean instead of re-raking the whole fork.
    store
        .create_commit(
            &index.id,
            "b1",
            "Author",
            "drop u2",
            vec![entry(&u1.id, &r1.id, EntryPolicy::FollowLatest, None)],
        )
        .unwrap();
    let preview = store.preview_merge_batch(&index.id, &queue, "main").unwrap();
    assert!(preview.clean);
    assert_eq!(
        preview.steps[0].base_commit.as_deref(),
        Some(first_from_head.as_str())
    );
    assert!(preview.steps[0]
        .auto_changes
        .iter()
        .any(|c| c.unit_id == u2.id && c.kind == "removed"));

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
