//! Canonical import auto-index, acceptance (line P5-5,
//! fingerprint port design §5.2 + V2 §4.3/amendment note 5):
//! a finished new-modules import leaves an index behind — one
//! follow-latest entry per plan block, in plan order, anchored
//! on the block's formal version (imports are born formal,
//! line UJ) — while the into-existing-module
//! carrier builds none. The build is a best-effort completion
//! step outside the commit transaction: its failure never
//! rolls the import back, leaves no empty index shell, and is
//! kept as a durable index_failed record that a retry can
//! build from or a dismissal can clear. All judged on the
//! final DB state.
//!
//! The deck scaffold is shared from
//! tests/common (generated minimal decks with
//! real sections).

mod common;

use common::{deck_bytes, temp_root};

use qimu_core::import::ImportAutoIndexOutcome;
use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::Path;

/// Five slides in two sections: 第一章 = slides 0-1,
/// 第二章 = slides 2-4.
fn sectioned_deck() -> Vec<u8> {
    deck_bytes(
        &["甲一", "甲二", "乙一", "乙二", "乙三"],
        Some(&[("第一章", vec![0, 1]), ("第二章", vec![2, 3, 4])]),
    )
}

fn head_entries(
    store: &Store,
    index_id: &str,
) -> Vec<qimu_core::module_model::ModuleIndexEntry> {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .expect("the auto-index carries a head commit");
    store.read_module_index_entries(&head).unwrap()
}

fn head_entries_resolved(
    store: &Store,
    index_id: &str,
) -> Vec<qimu_core::module_model::ModuleIndexEntry> {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .expect("the auto-index carries a head commit");
    store.read_module_index_entries_resolved(&head).unwrap()
}

#[test]
fn single_block_import_builds_auto_index_with_a_latest_entry() {
    let root = temp_root("single");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "单块稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "单块稿", "grp-a", "")
        .unwrap();
    assert_eq!(landed.len(), 1);
    let version_id = landed[0].1.id.clone();
    // Line UJ: the landed version is born formal, first
    // number, in the commit transaction itself.
    assert_eq!(landed[0].1.kind, VersionKind::Formal);
    assert_eq!(landed[0].1.number.as_deref(), Some("1.0.0"));

    let outcome = store.build_import_auto_index(
        &landed,
        "单块稿.pptx",
        "单块稿",
        "tester",
        "grp-a",
        "",
    );
    let index_id = outcome
        .index_id
        .clone()
        .expect("a single-block import builds its index");
    assert_eq!(outcome.index_name.as_deref(), Some("单块稿"));
    assert!(outcome.warning.is_none());
    assert!(outcome.failure_id.is_none());

    let index = store.get_module_index(&index_id).unwrap().unwrap();
    assert_eq!(index.name, "单块稿");
    assert_eq!(index.group_id, "grp-a");
    assert_eq!(index.folder_id, "");

    // One entry: follow-latest, anchored on the imported
    // formal version, in the block's landing language,
    // carrying its origin.
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, version_id);
    assert_eq!(entries[0].language, "zh");
    assert_eq!(entries[0].policy_json, "{\"mode\":\"latest\"}");
    let payload: serde_json::Value = serde_json::from_str(&entries[0].entry_json).unwrap();
    assert_eq!(payload["origin"], "import");
    assert_eq!(payload["filename"], "单块稿.pptx");
    assert_eq!(payload["module_id"], landed[0].0.id);

    // The head commit says where the index came from.
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let commit = store.get_module_index_commit(&head).unwrap().unwrap();
    assert_eq!(commit.message, "导入自 单块稿.pptx");

    // The entry presents the imported formal version
    // itself; a later import into the module lands the
    // next formal version directly, and the follow-latest
    // entry follows it automatically.
    let resolved = head_entries_resolved(&store, &index_id);
    assert_eq!(resolved[0].version_id, version_id);

    let deck2 = deck_bytes(&["四页", "五页"], None);
    let opened2 = store
        .open_module_import(&deck2, Some("zh"), "续稿")
        .unwrap();
    let (second, _) = store
        .commit_module_import(&landed[0].0.id, &opened2, &deck2)
        .unwrap();
    assert_eq!(second.kind, VersionKind::Formal);
    assert_eq!(second.number.as_deref(), Some("1.1.0"));
    let resolved = head_entries_resolved(&store, &index_id);
    assert_eq!(
        resolved[0].version_id, second.id,
        "the follow-latest entry follows the module's newest formal version"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn multi_block_plan_builds_one_index_in_plan_order() {
    let root = temp_root("multi");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    // No group: the internal-constructor path, with an index
    // folder named by the import context.
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "分章稿", "", "")
        .unwrap();
    assert_eq!(landed.len(), 2);

    let outcome = store.build_import_auto_index(
        &landed,
        "分章稿.pptx",
        "分章稿",
        "tester",
        "",
        "fld-idx",
    );
    let index_id = outcome.index_id.clone().expect("index built");
    let index = store.get_module_index(&index_id).unwrap().unwrap();
    assert_eq!(index.name, "分章稿");
    assert_eq!(index.folder_id, "fld-idx");

    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 2, "one entry per block");
    assert_eq!(entries[0].version_id, landed[0].1.id, "plan order kept");
    assert_eq!(entries[1].version_id, landed[1].1.id);
    assert!(entries
        .iter()
        .all(|e| e.policy_json == "{\"mode\":\"latest\"}" && e.language == "zh"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn into_existing_module_import_builds_no_auto_index() {
    let root = temp_root("existing");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    let landed = store
        .commit_module_import_planned(&module.id, &opened, &opened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(landed.len(), 2, "one formal version per block landed");
    assert!(landed.iter().all(|(v, _)| v.kind == VersionKind::Formal));
    assert_eq!(landed[0].0.number.as_deref(), Some("1.0.0"));
    assert_eq!(landed[1].0.number.as_deref(), Some("1.1.0"));

    // The into-module carrier has no completion step: nothing
    // was indexed and nothing failed.
    assert!(store.list_module_indexes().unwrap().is_empty());
    assert!(store.list_import_index_failures().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn auto_index_failure_keeps_the_import_and_leaves_a_dismissable_record() {
    let root = temp_root("failure");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "失手稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "失手稿", "grp-a", "")
        .unwrap();
    let module_id = landed[0].0.id.clone();
    let version_id = landed[0].1.id.clone();

    // The anchor is purged between the commit and the
    // completion step (a concurrent cleanup won the race):
    // the entry commit can no longer validate. Line UJ:
    // the anchor is the module's formal version and a
    // module's last formal version cannot be deleted, so
    // a second import lands in the module first to make
    // the purge possible at all.
    let keep = deck_bytes(&["留一页"], None);
    store
        .import_module_pptx(&module_id, "留稿.pptx", &keep, Some("zh"))
        .unwrap();
    store.delete_module_version(&version_id).unwrap();
    store.purge_module_version(&version_id).unwrap();

    let outcome = store.build_import_auto_index(
        &landed,
        "失手稿.pptx",
        "失手稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    let warning = outcome.warning.clone().expect("the failure is reported");
    assert!(warning.contains("自动索引创建失败"), "warning: {warning}");
    let failure_id = outcome.failure_id.clone().expect("the failure is recorded");

    // The failed completion step itself removed nothing:
    // the module the import created survives (the purged
    // version's own content went with the purge — that was
    // the test's sabotage, not the build's doing).
    let modules = store.list_module_records().unwrap();
    assert_eq!(modules.len(), 1);
    assert_eq!(modules[0].id, module_id);

    // No empty index shell was left behind.
    assert!(store.list_module_indexes().unwrap().is_empty());

    // The record carries everything a retry needs.
    let failures = store.list_import_index_failures().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].id, failure_id);
    assert_eq!(failures[0].stem, "失手稿");
    assert_eq!(failures[0].filename, "失手稿.pptx");
    assert_eq!(failures[0].blocks.len(), 1);
    assert_eq!(failures[0].blocks[0].version_id, version_id);
    assert!(!failures[0].error.is_empty());

    // Dismissal clears the record; the content stays.
    store.dismiss_import_index_failure(&failure_id).unwrap();
    assert!(store.list_import_index_failures().unwrap().is_empty());
    assert_eq!(store.list_module_records().unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recorded_failure_retries_into_an_index_once_the_cause_is_gone() {
    let root = temp_root("retry");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "重试稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "重试稿", "grp-a", "")
        .unwrap();
    let version_id = landed[0].1.id.clone();

    // A build whose entry language the anchor version does
    // not carry fails the commit validation — the record is
    // written by the real failure path.
    let mut wrong_language = landed.clone();
    wrong_language[0].3 = "en".to_string();
    let outcome = store.build_import_auto_index(
        &wrong_language,
        "重试稿.pptx",
        "重试稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    let failure_id = outcome.failure_id.clone().expect("recorded");
    assert!(store.list_module_indexes().unwrap().is_empty());

    // A retry while the cause stands fails again and updates
    // the record's reason instead of dropping it.
    let err = store
        .retry_import_index_failure(&failure_id, "tester")
        .unwrap_err();
    assert!(err.contains("自动索引创建失败"), "err: {err}");
    assert_eq!(store.list_import_index_failures().unwrap().len(), 1);

    // Remove the cause — the version gains the language —
    // and the same record now builds its index.
    store.ensure_module_language(&version_id, "en").unwrap();
    let index_id = store
        .retry_import_index_failure(&failure_id, "tester")
        .unwrap();
    assert!(
        store.list_import_index_failures().unwrap().is_empty(),
        "a successful retry clears the record"
    );
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, version_id);
    assert_eq!(entries[0].language, "en");
    assert_eq!(entries[0].policy_json, "{\"mode\":\"latest\"}");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn duplicate_hit_imported_anyway_builds_a_deferred_name_index() {
    let root = temp_root("dup");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "重导稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "重导稿", "grp-a", "")
        .unwrap();
    let first = store.build_import_auto_index(
        &landed,
        "重导稿.pptx",
        "重导稿",
        "tester",
        "grp-a",
        "",
    );
    let first_index = first.index_id.clone().expect("first index built");

    // The same deck opens again and the duplicate check hits
    // the index the first import built — the closed loop of
    // design §5.2.
    let reopened = store
        .open_module_import(&deck, Some("zh"), "重导稿")
        .unwrap();
    let report = store.check_module_import_duplicate(&reopened).unwrap();
    let matched = report.matched.expect("the auto-index is the duplicate hit");
    assert_eq!(matched.index_id, first_index);

    // The user chooses "仍导入新的": a second import lands
    // and its auto-index defers the taken name instead of
    // adopting the existing index.
    let landed2 = store
        .commit_module_import_new_modules(&reopened, &reopened.plan.clone(), &deck, "重导稿", "grp-a", "")
        .unwrap();
    assert_eq!(landed2[0].0.id, landed[0].0.id);
    assert_eq!(landed2[0].1.id, landed[0].1.id);
    assert!(landed2[0].4.reused);
    let second = store.build_import_auto_index(
        &landed2,
        "重导稿.pptx",
        "重导稿",
        "tester",
        "grp-a",
        "",
    );
    let second_index = second.index_id.clone().expect("second index built");
    assert_ne!(second_index, first_index);
    assert_eq!(second.index_name.as_deref(), Some("重导稿（2）"));
    let entries = head_entries(&store, &second_index);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].version_id, landed2[0].1.id,
        "the second index reuses the exact formal version"
    );
    assert_eq!(
        entries[0].policy_json, "{\"mode\":\"fixed\"}",
        "a reused version is pinned fixed, never follow-latest"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_landing_builds_nothing_and_records_nothing() {
    let root = temp_root("empty");
    let mut store = Store::open(&root).unwrap();
    let outcome: ImportAutoIndexOutcome = store.build_import_auto_index(
        &[],
        "空稿.pptx",
        "空稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    assert!(outcome.warning.is_none());
    assert!(outcome.failure_id.is_none());
    assert!(store.list_module_indexes().unwrap().is_empty());
    assert!(store.list_import_index_failures().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}


fn db_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn db_content_record_count(root: &Path) -> i64 {
    db_count(root, "SELECT COUNT(*) FROM module_page_contents")
}

#[test]
fn reordered_group_reuses_version_and_orders_only_the_new_index() {
    let root = temp_root("ordered-reuse");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙", "丙"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "原稿").unwrap();
    let first = store.commit_module_import_new_modules(
        &opened, &opened.plan, &deck, "原稿", "", "",
    ).unwrap();
    let original = store.list_module_pages(&first[0].1.id, "zh").unwrap();
    let mut reversed = opened.plan.clone();
    reversed[0].pages.reverse();
    let other = store.commit_module_import_new_modules(
        &opened, &reversed, &deck, "重排", "", "",
    ).unwrap();
    assert_eq!(first[0].0.id, other[0].0.id);
    assert_eq!(first[0].1.id, other[0].1.id);
    assert_eq!(other[0].4.page_order, vec![2, 1, 0]);
    let index = store.build_import_auto_index(&other, "重排.pptx", "重排", "tester", "", "")
        .index_id.unwrap();
    let head = store.get_module_index_branch_head(&index, "main").unwrap().unwrap();
    for pinned in [false, true] {
        if pinned { store.set_module_index_pins(&index, &head).unwrap(); }
        let show = store.read_canon_presentation(&index, Some(&head), Some("zh")).unwrap();
        let pages = &show.entries[0].pages;
        assert_eq!(pages.len(), 3);
        assert!(original.iter().rev().zip(pages).all(|(a, b)| a.id == b.page_id));
    }
    assert_eq!(store.list_module_pages(&first[0].1.id, "zh").unwrap(), original);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repeated_import_occurrences_survive_as_distinct_index_entries() {
    let root = temp_root("repeat-slots");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "单页").unwrap();
    let first = store.commit_module_import_new_modules(
        &opened, &opened.plan, &deck, "单页", "", "",
    ).unwrap();
    let repeated = vec![first[0].clone(), first[0].clone()];
    let index = store.build_import_auto_index(&repeated, "重复.pptx", "重复", "tester", "", "")
        .index_id.unwrap();
    let rows = head_entries(&store, &index);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].version_id, rows[1].version_id);
    assert_ne!(rows[0].entry_json, rows[1].entry_json);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn historical_version_reimport_reuses_it_fixed_and_latest_stays() {
    // User ruling 2026-12-21: re-importing an old deck whose
    // page set is a historical formal version reuses THAT
    // version — no 1.3.0, the latest stays 1.2.0, and the
    // new index pins the historical version fixed.
    let root = temp_root("historical-reuse");
    let mut store = Store::open(&root).unwrap();
    let deck_v1 = deck_bytes(&["甲", "乙"], None);
    let opened = store.open_module_import(&deck_v1, Some("zh"), "历史稿").unwrap();
    let first = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck_v1, "历史稿", "", "")
        .unwrap();
    let module_id = first[0].0.id.clone();
    let v1_id = first[0].1.id.clone();
    assert_eq!(first[0].1.number.as_deref(), Some("1.0.0"));

    // Two content-changed imports into the same module take
    // the next formal numbers; distinct pages keep every
    // version's page set unambiguous for the reuse match.
    for (pages, number) in [(&["丙", "丁"][..], "1.1.0"), (&["戊", "己"][..], "1.2.0")] {
        let deck = deck_bytes(pages, None);
        let opened = store.open_module_import(&deck, Some("zh"), "历史稿").unwrap();
        let (version, _) = store.commit_module_import(&module_id, &opened, &deck).unwrap();
        assert_eq!(version.number.as_deref(), Some(number));
    }
    assert_eq!(store.list_module_versions(&module_id).unwrap().len(), 3);
    let latest = store
        .latest_active_formal_module_version(&module_id)
        .unwrap()
        .expect("a latest formal version stands");
    assert_eq!(latest.number.as_deref(), Some("1.2.0"));

    // The 1.0.0 deck again, through the new-modules carrier:
    // the historical version itself is reused.
    let reopened = store.open_module_import(&deck_v1, Some("zh"), "历史稿").unwrap();
    let landed = store
        .commit_module_import_new_modules(&reopened, &reopened.plan.clone(), &deck_v1, "历史稿", "", "")
        .unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0.id, module_id, "the standing module is reused");
    assert_eq!(landed[0].1.id, v1_id, "the historical 1.0.0 version is reused");
    assert_eq!(landed[0].1.number.as_deref(), Some("1.0.0"));
    assert!(landed[0].4.reused);
    assert!(landed[0].4.page_order.is_empty(), "same order needs no permutation");
    assert_eq!(
        store.list_module_versions(&module_id).unwrap().len(),
        3,
        "no 1.3.0 was minted for the re-import"
    );
    let latest = store
        .latest_active_formal_module_version(&module_id)
        .unwrap()
        .expect("a latest formal version stands");
    assert_eq!(latest.number.as_deref(), Some("1.2.0"), "latest did not move");

    // The auto-index entry pins the historical version
    // fixed, and resolution presents 1.0.0, not 1.2.0.
    let outcome = store.build_import_auto_index(&landed, "历史稿.pptx", "历史稿", "tester", "", "");
    let index_id = outcome.index_id.clone().expect("index built");
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, v1_id);
    assert_eq!(entries[0].policy_json, "{\"mode\":\"fixed\"}");
    let resolved = head_entries_resolved(&store, &index_id);
    assert_eq!(resolved[0].version_id, v1_id, "fixed resolution stays on 1.0.0");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn physically_reordered_deck_reuses_version_with_page_order_fixed() {
    // The reorder lives in the deck bytes themselves (not a
    // hand-edited plan): open -> commit -> auto-index over
    // [丙,乙,甲] reuses the [甲,乙,丙] version, records the
    // permutation as page_order, and pins it fixed.
    let root = temp_root("physical-reorder");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙", "丙"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "原序稿").unwrap();
    let first = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "原序稿", "", "")
        .unwrap();
    let module_id = first[0].0.id.clone();
    let version_id = first[0].1.id.clone();

    let reversed_deck = deck_bytes(&["丙", "乙", "甲"], None);
    let reopened = store
        .open_module_import(&reversed_deck, Some("zh"), "乱序稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &reopened,
            &reopened.plan.clone(),
            &reversed_deck,
            "乱序稿",
            "",
            "",
        )
        .unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0.id, module_id);
    assert_eq!(landed[0].1.id, version_id, "the same version is reused");
    assert!(landed[0].4.reused);
    assert_eq!(landed[0].4.page_order, vec![2, 1, 0]);
    assert_eq!(
        store.list_module_versions(&module_id).unwrap().len(),
        1,
        "a permutation mints no new version"
    );

    let outcome = store.build_import_auto_index(&landed, "乱序稿.pptx", "乱序稿", "tester", "", "");
    let index_id = outcome.index_id.clone().expect("index built");
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, version_id);
    assert_eq!(entries[0].policy_json, "{\"mode\":\"fixed\"}");
    let payload: serde_json::Value = serde_json::from_str(&entries[0].entry_json).unwrap();
    assert_eq!(payload["page_order"], serde_json::json!([2, 1, 0]));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_occurrences_count_reuse_and_fresh_landings_apart_from_numbers() {
    // Ruling 2026-12-21: version numbers reflect content
    // change; the import count is recorded separately.
    // Same deck twice: count 1 -> 2, number unmoved.
    // Changed deck: count grows again with the new version.
    // Same-order reuse into the named module (no version,
    // no index) still counts — the ledger row is its trace.
    let root = temp_root("import-count");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "计数稿").unwrap();
    let first = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "计数稿", "", "")
        .unwrap();
    let module_id = first[0].0.id.clone();
    let v1_id = first[0].1.id.clone();
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 1);
    assert_eq!(store.count_module_version_imports(&v1_id).unwrap(), 1);

    let reopened = store.open_module_import(&deck, Some("zh"), "计数稿").unwrap();
    let second = store
        .commit_module_import_new_modules(&reopened, &reopened.plan.clone(), &deck, "计数稿", "", "")
        .unwrap();
    assert!(second[0].4.reused);
    assert_eq!(second[0].1.id, v1_id);
    assert_eq!(second[0].1.number.as_deref(), Some("1.0.0"), "number unmoved");
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 2);
    assert_eq!(store.count_module_version_imports(&v1_id).unwrap(), 2);
    assert_eq!(store.list_module_versions(&module_id).unwrap().len(), 1);

    // Content change into the same module: a fresh formal
    // version and one more occurrence, on the new version.
    let changed = deck_bytes(&["甲", "丙"], None);
    let opened = store.open_module_import(&changed, Some("zh"), "计数稿").unwrap();
    let (v2, _) = store.commit_module_import(&module_id, &opened, &changed).unwrap();
    assert_eq!(v2.number.as_deref(), Some("1.1.0"));
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 3);
    assert_eq!(store.count_module_version_imports(&v2.id).unwrap(), 1);
    assert_eq!(store.count_module_version_imports(&v1_id).unwrap(), 2);

    // The changed deck again into the named module, same
    // order: whole-group reuse with no new version and no
    // permutation index — but the count still moves.
    let reopened = store.open_module_import(&changed, Some("zh"), "计数稿").unwrap();
    let (again, _) = store.commit_module_import(&module_id, &reopened, &changed).unwrap();
    assert_eq!(again.id, v2.id);
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 4);
    assert_eq!(store.count_module_version_imports(&v2.id).unwrap(), 2);
    assert_eq!(store.list_module_versions(&module_id).unwrap().len(), 2);
    assert!(store.list_module_indexes().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn graph_forks_exact_commit_and_rejects_duplicate_tags_atomically() {
    let root = temp_root("commit-graph-tag");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["第一页"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "原稿").unwrap();
    let landed = store.commit_module_import_new_modules(
        &opened, &opened.plan, &deck, "原稿", "grp-a", ""
    ).unwrap();
    let make = |store: &mut Store, name: &str| {
        store.build_import_auto_index(&landed, "原稿.pptx", name, "tester", "grp-a", "")
            .index_id.unwrap()
    };
    let id = make(&mut store, "主索引");
    let other = make(&mut store, "另一索引");
    let first = store.get_module_index_branch_head(&id, "main").unwrap().unwrap();
    let entries = head_entries(&store, &id);
    let next = store.commit_module_index_entries(&id, "main", "tester", "更新", &entries).unwrap();
    assert!(store.fork_module_index_commit(&other, "dev", &first).is_err());
    store.fork_module_index_commit(&id, "dev", &first).unwrap();
    assert_eq!(store.get_module_index_branch_head(&id, "dev").unwrap().as_ref(), Some(&first));
    store.publish_index_commit(&id, &first, None, Some("V1.0.0")).unwrap();
    assert!(store.publish_index_commit(&id, &next, None, Some("v1.0.0")).is_err());
    let graph = store.module_index_commit_graph(&id).unwrap();
    assert_eq!(graph["published"].as_str(), Some(first.as_str()));
    assert_eq!(graph["commits"][1]["tag"], "V1.0.0");
    assert_eq!(graph["commits"][0]["entry_count"], 1);
}

#[test]
fn delivery_preserves_parts_and_repeat_import_reports_actual_versions() {
    let root = temp_root("delivery");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let original = sectioned_deck();
    let pkg = qimu_core::pptx::Package::load(&original).unwrap();
    let deck = pkg.to_delivery_bytes().unwrap();
    assert!(deck.len() < pkg.to_bytes().unwrap().len());
    assert_eq!(deck, pkg.to_delivery_bytes().unwrap());
    assert_eq!(qimu_core::pptx::Package::load(&deck).unwrap().parts, pkg.parts);
    let mut ids = Vec::new();
    for repeat in [false, true] {
        let opened = store.open_module_import(&deck, Some("zh"), "分章稿").unwrap();
        let (rows, index) = store.commit_module_import_report(&module.id, &opened, &opened.plan, &deck).unwrap();
        assert!(index.warning.is_none());
        assert_eq!(rows.len(), 2);
        for (i, placement) in rows.into_iter().enumerate() {
            let v = placement.version;
            assert_eq!(v.kind, VersionKind::Formal);
            assert_eq!(placement.reused, repeat);
            if repeat { assert_eq!(v.id, ids[i]); } else { ids.push(v.id); }
        }
    }
}
