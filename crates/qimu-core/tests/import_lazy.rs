//! Canonical lazy import, acceptance (line P5-4, fingerprint
//! port design §4 + V2 §4): a deck opened the lazy way puts
//! its placeholder modules/drafts and its durable pending
//! record on the wall in ONE transaction, lands its pages
//! one transaction at a time (entity/reference + the landed
//! mark atomic), and completes through the standing
//! auto-index step — with the eight crash points of V2 §4.4
//! each proven recoverable without a duplicated entity, a
//! duplicated reference or a lost import. All judged on the
//! final DB state.
//!
//! The deck scaffold is shared from
//! tests/common (generated minimal decks with
//! real sections).

mod common;

use common::{deck_bytes, temp_root};

use qimu_core::import::{ModuleLazyOpened, ModuleLazySplitOutcome, LAZY_FAULT_ENV};
use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

/// The fault-injection environment is process-global, so
/// every test in this binary that drives the lazy pipeline
/// serializes on this lock (the fault is armed only inside
/// the crash tests, and only while they hold the lock).
static FAULT_LOCK: Mutex<()> = Mutex::new(());

fn fault_lock() -> std::sync::MutexGuard<'static, ()> {
    // Poison-tolerant: one failing test must not cascade
    // PoisonError into every other lazy test and mask
    // their own verdicts.
    let guard = FAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    disarm();
    guard
}

fn arm(point: u8) {
    std::env::set_var(LAZY_FAULT_ENV, point.to_string());
}

fn disarm() {
    std::env::remove_var(LAZY_FAULT_ENV);
}

/// Five slides in two sections: 第一章 = slides 0-1,
/// 第二章 = slides 2-4.
fn sectioned_deck() -> Vec<u8> {
    deck_bytes(
        &["甲一", "甲二", "乙一", "乙二", "乙三"],
        Some(&[("第一章", vec![0, 1]), ("第二章", vec![2, 3, 4])]),
    )
}

fn open_lazy_new(
    store: &mut Store,
    deck: &[u8],
    stem: &str,
    acknowledge: bool,
) -> ModuleLazyOpened {
    let opened = store.open_module_import(deck, Some("zh"), stem).unwrap();
    let plan = opened.plan.clone();
    store
        .open_module_import_lazy_new_modules(
            &opened,
            &plan,
            deck,
            &format!("{stem}.pptx"),
            stem,
            "grp-a",
            "",
            "",
            acknowledge,
        )
        .unwrap()
}

fn drive(store: &mut Store, pending_id: &str) -> ModuleLazySplitOutcome {
    let mut last = None;
    for _ in 0..64 {
        let outcome = store
            .split_module_import_page(pending_id, None, "tester")
            .unwrap();
        if outcome.done || outcome.failed {
            last = Some(outcome);
            break;
        }
        last = Some(outcome);
    }
    last.expect("the drive loop produced an outcome")
}

fn sql_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sql_string(root: &Path, sql: &str) -> String {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sql_exec(root: &Path, sql: &str) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(sql, []).unwrap();
}

/// The fingerprints of one version's zh group, in reference
/// order — the sequence the wall presents for that version.
fn fingerprints_in_order(root: &Path, version_id: &str) -> Vec<String> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT c.fingerprint FROM module_page_references r \
             JOIN module_page_groups g ON g.id=r.group_id \
             JOIN module_language_contents l ON l.id=g.language_content_id \
             JOIN module_page_contents c ON c.page_id=r.page_id \
             WHERE l.version_id=?1 ORDER BY r.position",
        )
        .unwrap();
    let rows = stmt
        .query_map([version_id], |r| r.get::<_, String>(0))
        .unwrap();
    rows.collect::<Result<Vec<String>, _>>().unwrap()
}

fn index_entry_fingerprints(root: &Path, store: &Store, index_id: &str) -> Vec<Vec<String>> {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .expect("the index carries a head commit");
    let entries = store.read_module_index_entries(&head).unwrap();
    entries
        .iter()
        .map(|e| fingerprints_in_order(root, &e.version_id))
        .collect()
}

#[test]
fn lazy_open_new_modules_creates_placeholders_and_record_atomically() {
    let _guard = fault_lock();
    let root = temp_root("open-new");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let lazy = open_lazy_new(&mut store, &deck, "分章稿", true);
    assert_eq!(lazy.state, "splitting");
    assert_eq!(lazy.slide_count, 5);
    assert!(lazy.duplicate.is_none());

    // The record and its page rows exist; the placeholders
    // exist; nothing has landed anywhere.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_import_pages"), 5);
    assert_eq!(
        sql_count(&root, "SELECT COUNT(*) FROM module_pending_import_pages WHERE state='pending'"),
        5
    );
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 2);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='draft'"), 2);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 0);

    // The planned landing: per (block, language) target
    // positions counted in plan order.
    let states = store.list_module_lazy_imports().unwrap();
    assert_eq!(states.len(), 1);
    let positions: Vec<(usize, String)> = states[0]
        .pages
        .iter()
        .map(|p| (p.slide_index, p.state.clone()))
        .collect();
    assert!(positions.iter().all(|(_, s)| s == "pending"));
    let rec_positions: Vec<i64> = {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        let mut stmt = conn
            .prepare("SELECT target_position FROM module_pending_import_pages ORDER BY slide_index")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).unwrap();
        rows.collect::<Result<Vec<i64>, _>>().unwrap()
    };
    assert_eq!(rec_positions, vec![0, 1, 0, 1, 2]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_open_into_existing_module_lands_formal_and_builds_no_index() {
    let _guard = fault_lock();
    let root = temp_root("open-into");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "入模块稿").unwrap();
    let plan = opened.plan.clone();
    let lazy = store
        .open_module_import_lazy_into_module(
            &module.id,
            &opened,
            &plan,
            &deck,
            "入模块稿.pptx",
            "入模块稿",
            true,
        )
        .unwrap();
    assert_eq!(lazy.state, "splitting");
    // One module only (the target), one new placeholder
    // draft inside it.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 1);
    let versions = store.list_module_versions(&module.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(
        versions[0].kind,
        VersionKind::Draft,
        "the placeholder is a draft while the split is in flight"
    );

    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done, "into-module lazy import completes: {outcome:?}");
    assert!(outcome.index_id.is_none(), "the into-module carrier builds no index");
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    // Line UJ: at completion the placeholder is formalized
    // with the module's first formal number.
    let versions = store.list_module_versions(&module.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].kind, VersionKind::Formal);
    assert_eq!(versions[0].number.as_deref(), Some("1.0.0"));
    let pages = store.list_module_pages(&versions[0].id, "zh").unwrap();
    assert_eq!(pages.len(), 2);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_split_lands_all_pages_and_builds_auto_index() {
    let _guard = fault_lock();
    let root = temp_root("full");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let lazy = open_lazy_new(&mut store, &deck, "分章稿", true);
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done, "the lazy import completes: {outcome:?}");
    assert!(!outcome.failed);
    assert_eq!(outcome.split_count, 5);
    let index_id = outcome.index_id.clone().expect("completion builds the auto-index");
    assert_eq!(outcome.index_name.as_deref(), Some("分章稿"));
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 5);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 5);
    // Line UJ: completion formalized both blocks'
    // placeholders — no import draft remains, and each new
    // module's version carries its first formal number.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='draft'"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='formal'"), 2);
    assert_eq!(
        sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='formal' AND number='1.0.0'"),
        2
    );

    // Equivalence with the one-shot road: the same deck
    // committed in one transaction produces the same
    // per-entry fingerprint sequences through its own
    // auto-index.
    let root2 = temp_root("full-oneshot");
    let mut store2 = Store::open(&root2).unwrap();
    let opened2 = store2.open_module_import(&deck, Some("zh"), "分章稿").unwrap();
    let landed = store2
        .commit_module_import_new_modules(&opened2, &opened2.plan.clone(), &deck, "分章稿", "grp-a", "")
        .unwrap();
    let outcome2 = store2.build_import_auto_index(&landed, "分章稿.pptx", "分章稿", "tester", "grp-a", "");
    let index2 = outcome2.index_id.clone().unwrap();
    assert_eq!(
        index_entry_fingerprints(&root, &store, &index_id),
        index_entry_fingerprints(&root2, &store2, &index2),
        "lazy and one-shot landings present identical page sequences"
    );
    drop(store);
    drop(store2);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&root2).unwrap();
}

/// Perf line P4: the batched split road lands the identical
/// import as the single-step drive — one generous-budget
/// call completes the whole deck (auto-index, formalized
/// placeholders, record deleted), and a zero budget is
/// exactly one page, the progress checkpoint boundary.
#[test]
fn lazy_split_batch_completes_and_zero_budget_lands_one_page() {
    let _guard = fault_lock();
    let root = temp_root("batch");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let lazy = open_lazy_new(&mut store, &deck, "批稿", true);

    // Zero budget: exactly the first page lands.
    let one = store
        .split_module_import_batch(&lazy.pending_id, "tester", std::time::Duration::ZERO)
        .unwrap();
    assert!(!one.done && !one.failed, "one page only: {one:?}");
    assert_eq!(one.split_count, 1);
    assert_eq!(one.slide_count, 5);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);

    // A generous budget finishes the rest in one call.
    let outcome = store
        .split_module_import_batch(
            &lazy.pending_id,
            "tester",
            std::time::Duration::from_secs(60),
        )
        .unwrap();
    assert!(outcome.done, "the batch completes the import: {outcome:?}");
    assert_eq!(outcome.split_count, 5);
    let index_id = outcome.index_id.clone().expect("completion builds the auto-index");
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 5);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 5);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='draft'"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions WHERE kind='formal'"), 2);

    // The batched landing presents the same page sequences
    // as the one-shot road (deck order, block grouping).
    let root2 = temp_root("batch-oneshot");
    let mut store2 = Store::open(&root2).unwrap();
    let opened2 = store2.open_module_import(&deck, Some("zh"), "批稿").unwrap();
    let landed = store2
        .commit_module_import_new_modules(&opened2, &opened2.plan.clone(), &deck, "批稿", "grp-a", "")
        .unwrap();
    let outcome2 = store2.build_import_auto_index(&landed, "批稿.pptx", "批稿", "tester", "grp-a", "");
    let index2 = outcome2.index_id.clone().unwrap();
    assert_eq!(
        index_entry_fingerprints(&root, &store, &index_id),
        index_entry_fingerprints(&root2, &store2, &index2),
        "batched and one-shot landings present identical page sequences"
    );
    drop(store);
    drop(store2);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&root2).unwrap();
}

#[test]
fn lazy_split_out_of_order_preserves_deck_order() {
    let _guard = fault_lock();
    let root = temp_root("order");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页", "四页"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "序稿").unwrap();
    let expected: Vec<String> = opened.pages.iter().map(|p| p.fingerprint.clone()).collect();
    let plan = opened.plan.clone();
    let lazy = store
        .open_module_import_lazy_new_modules(
            &opened,
            &plan,
            &deck,
            "序稿.pptx",
            "序稿",
            "grp-a",
            "",
            "",
            true,
        )
        .unwrap();
    let version_id = sql_string(
        &root,
        "SELECT version_id FROM module_pending_import_pages WHERE slide_index=0",
    );
    for index in [3usize, 1, 2] {
        let outcome = store
            .split_module_import_page(&lazy.pending_id, Some(index), "tester")
            .unwrap();
        assert!(!outcome.done, "not complete before the last page lands");
    }
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    assert!(outcome.done);
    assert_eq!(fingerprints_in_order(&root, &version_id), expected);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_point_1_before_record_leaves_nothing() {
    let _guard = fault_lock();
    let root = temp_root("crash1");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "崩一稿").unwrap();
    let plan = opened.plan.clone();
    arm(1);
    let result = store.open_module_import_lazy_new_modules(
        &opened, &plan, &deck, "崩一稿.pptx", "崩一稿", "grp-a", "", "", true,
    );
    disarm();
    assert!(result.is_err(), "the armed point fails the open");
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 0);
    // The retry starts from the pre-open state and succeeds.
    let lazy = open_lazy_new(&mut store, &deck, "崩一稿", true);
    assert_eq!(lazy.state, "splitting");
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_point_2_during_placeholders_rolls_back_whole() {
    let _guard = fault_lock();
    let root = temp_root("crash2");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store.open_module_import(&deck, Some("zh"), "崩二稿").unwrap();
    let plan = opened.plan.clone();
    arm(2);
    let result = store.open_module_import_lazy_new_modules(
        &opened, &plan, &deck, "崩二稿.pptx", "崩二稿", "grp-a", "", "", true,
    );
    disarm();
    assert!(result.is_err());
    // No placeholder without a record, no record without
    // its placeholders: the creation transaction is atomic.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions"), 0);
    let lazy = open_lazy_new(&mut store, &deck, "崩二稿", true);
    assert_eq!(lazy.slide_count, 5);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 2);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_points_3_and_4_inside_landing_roll_back() {
    let _guard = fault_lock();
    for point in [3u8, 4] {
        let root = temp_root(&format!("crash{point}"));
        let mut store = Store::open(&root).unwrap();
        let deck = deck_bytes(&["一页", "二页", "三页"], None);
        let lazy = open_lazy_new(&mut store, &deck, "崩内稿", true);
        arm(point);
        let result = store.split_module_import_page(&lazy.pending_id, Some(0), "tester");
        disarm();
        assert!(result.is_err(), "point {point} fails the split step");
        // The landing transaction rolled back whole: no
        // entity, no reference, the page still pending.
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 0);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 0);
        assert_eq!(
            sql_count(&root, "SELECT COUNT(*) FROM module_pending_import_pages WHERE state='pending'"),
            3
        );
        let outcome = drive(&mut store, &lazy.pending_id);
        assert!(outcome.done, "the resumed import completes after point {point}");
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 3);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
        drop(store);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn lazy_crash_point_5_before_page_mark_rolls_back() {
    let _guard = fault_lock();
    let root = temp_root("crash5");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "崩五稿", true);
    arm(5);
    let result = store.split_module_import_page(&lazy.pending_id, Some(0), "tester");
    disarm();
    assert!(result.is_err());
    // The mark and the landing are one transaction: with the
    // mark unwritten, the landing does not exist either —
    // never "landed but still pending", never the reverse.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 0);
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    assert!(!outcome.done);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_point_6_after_commit_resumes_as_noop() {
    let _guard = fault_lock();
    let root = temp_root("crash6");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "崩六稿", true);
    arm(6);
    let result = store.split_module_import_page(&lazy.pending_id, Some(0), "tester");
    disarm();
    assert!(result.is_err(), "the worker never saw the result");
    // But the landing committed WITH its mark: the page
    // stands landed exactly once.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    assert_eq!(
        sql_count(&root, "SELECT COUNT(*) FROM module_pending_import_pages WHERE state='landed'"),
        1
    );
    // The resumed step for that page is a no-op — no second
    // entity, no second reference.
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    assert!(!outcome.done);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_point_7_before_auto_index_redrives_completion() {
    let _guard = fault_lock();
    let root = temp_root("crash7");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "崩七稿", true);
    store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    arm(7);
    let result = store.split_module_import_page(&lazy.pending_id, Some(1), "tester");
    disarm();
    assert!(result.is_err());
    // Every page landed; the record stands; no index yet.
    assert_eq!(
        sql_count(&root, "SELECT COUNT(*) FROM module_pending_import_pages WHERE state='landed'"),
        2
    );
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 0);
    // The resumed step re-drives exactly the completion jump.
    let outcome = store
        .split_module_import_page(&lazy.pending_id, None, "tester")
        .unwrap();
    assert!(outcome.done);
    assert!(outcome.index_id.is_some());
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_crash_point_8_after_failed_auto_index_keeps_single_failure_record() {
    let _guard = fault_lock();
    let root = temp_root("crash8");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    // An empty stem makes the auto-index build fail (its
    // name is required) while the plan's named block still
    // lands normally — the failure is recorded durably.
    let opened = store.open_module_import(&deck, Some("zh"), "").unwrap();
    let mut plan = opened.plan.clone();
    plan[0].name = "块名".to_string();
    let lazy = store
        .open_module_import_lazy_new_modules(&opened, &plan, &deck, "无名稿.pptx", "", "grp-a", "", "", true)
        .unwrap();
    store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    arm(8);
    let result = store.split_module_import_page(&lazy.pending_id, Some(1), "tester");
    disarm();
    assert!(result.is_err(), "the process dies after the failed build, before the record's deletion");
    // The failure is recorded exactly once; the pending
    // record still stands, carrying the failure's id.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_import_index_failures"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 1);
    let failure_id = sql_string(&root, "SELECT id FROM module_import_index_failures");
    // The resume reads the recorded outcome: no second
    // build, no second failure record — only the deletion
    // remains, and the outcome still reports the failure.
    let outcome = store
        .split_module_import_page(&lazy.pending_id, None, "tester")
        .unwrap();
    assert!(outcome.done);
    assert_eq!(outcome.index_failure_id.as_deref(), Some(failure_id.as_str()));
    assert!(outcome.index_warning.is_some());
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_import_index_failures"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    // And the recorded failure is the standing retry surface.
    let failures = store.list_import_index_failures().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].id, failure_id);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_duplicate_hold_and_both_decisions() {
    let _guard = fault_lock();
    let root = temp_root("dup");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    // First import, one-shot: builds the auto-index the
    // lazy open will match against.
    let opened = store.open_module_import(&deck, Some("zh"), "重稿").unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "重稿", "grp-a", "")
        .unwrap();
    let built = store.build_import_auto_index(&landed, "重稿.pptx", "重稿", "tester", "grp-a", "");
    assert!(built.index_id.is_some());
    let modules_before = sql_count(&root, "SELECT COUNT(*) FROM modules");

    // The lazy open of the same deck is held.
    let lazy = open_lazy_new(&mut store, &deck, "重稿", false);
    assert_eq!(lazy.state, "dup_hold");
    let duplicate = lazy.duplicate.clone().expect("the hold names its match");
    assert_eq!(duplicate.index_name, "重稿");
    // Splits are no-ops while held.
    let outcome = store
        .split_module_import_page(&lazy.pending_id, None, "tester")
        .unwrap();
    assert_eq!(outcome.state, "dup_hold");
    assert!(!outcome.done);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);

    // Abandon: the record AND its empty placeholders go.
    let state = store.resolve_module_lazy_duplicate(&lazy.pending_id, false).unwrap();
    assert_eq!(state.state, "discarded");
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), modules_before);

    // Again, this time proceed: the deck lands by whole-
    // group module reuse (9133ee54 dedup semantics, user-
    // confirmed with Codex): the existing modules/versions
    // are reused, so no new entities AND no new references;
    // the completion builds the deferred-name index over
    // the reused modules.
    let lazy = open_lazy_new(&mut store, &deck, "重稿", false);
    assert_eq!(lazy.state, "dup_hold");
    let state = store.resolve_module_lazy_duplicate(&lazy.pending_id, true).unwrap();
    assert_eq!(state.state, "splitting");
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(outcome.index_name.as_deref(), Some("重稿（2）"));
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 3);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);

    // With the decision pre-made, the open never holds —
    // and a dismissal deletes only the record, leaving the
    // placeholders as the user's content.
    let lazy = open_lazy_new(&mut store, &deck, "重稿", true);
    assert_eq!(lazy.state, "splitting");
    let modules_with_placeholder = sql_count(&root, "SELECT COUNT(*) FROM modules");
    store.dismiss_module_lazy_import(&lazy.pending_id).unwrap();
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), modules_with_placeholder);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_fingerprint_gate_failure_is_terminal_and_dismissable() {
    let _guard = fault_lock();
    let root = temp_root("gate");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "门稿", true);
    // Corrupt one page's recorded fingerprint: the fragment
    // the split builds can never match it — the gate fires.
    sql_exec(
        &root,
        &format!(
            "UPDATE module_pending_import_pages SET fingerprint='bogus' WHERE pending_id='{}' AND slide_index=1",
            lazy.pending_id
        ),
    );
    store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(1), "tester")
        .unwrap();
    assert!(outcome.failed, "the gate failure is terminal: {outcome:?}");
    assert_eq!(outcome.state, "failed");
    // The record stays, with page 0 landed and page 2 still
    // pending; further splits report the standing failure.
    let states = store.list_module_lazy_imports().unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].state, "failed");
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(2), "tester")
        .unwrap();
    assert!(outcome.failed);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    // Dismissal clears the record; the landed page stays.
    store.dismiss_module_lazy_import(&lazy.pending_id).unwrap();
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_per_page_failure_marks_only_that_page() {
    let _guard = fault_lock();
    let root = temp_root("pagefail");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "页败稿", true);
    // Point the record at a deck blob that does not exist:
    // the page's fragment cannot even be built — a local
    // failure, not an identity one.
    let real_hash = sql_string(&root, "SELECT deck_hash FROM module_pending_imports");
    sql_exec(&root, "UPDATE module_pending_imports SET deck_hash='missing-blob'");
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(0), "tester")
        .unwrap();
    assert!(!outcome.failed, "a per-page failure is not the import's failure");
    assert!(!outcome.done);
    assert!(outcome.error.contains("拆分失败"));
    let states = store.list_module_lazy_imports().unwrap();
    assert_eq!(states[0].pages[0].state, "failed");
    assert_eq!(states[0].pages[1].state, "pending");
    // Heal the pointer and drive on: the import completes,
    // reporting the failed page, with the other two landed.
    sql_exec(
        &root,
        &format!("UPDATE module_pending_imports SET deck_hash='{real_hash}'"),
    );
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(outcome.failed_pages, vec![0]);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 2);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_repeated_triggers_never_double_land() {
    let _guard = fault_lock();
    let root = temp_root("double");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let lazy = open_lazy_new(&mut store, &deck, "双跑稿", true);
    // The same page split twice lands once.
    store.split_module_import_page(&lazy.pending_id, Some(0), "tester").unwrap();
    store.split_module_import_page(&lazy.pending_id, Some(0), "tester").unwrap();
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 1);
    // Out-of-order and repeated, then the last page twice
    // over (the second call after completion finds no
    // record — the completed state — and errors honestly).
    store.split_module_import_page(&lazy.pending_id, Some(2), "tester").unwrap();
    store.split_module_import_page(&lazy.pending_id, Some(2), "tester").unwrap();
    let outcome = store
        .split_module_import_page(&lazy.pending_id, Some(1), "tester")
        .unwrap();
    assert!(outcome.done);
    let again = store.split_module_import_page(&lazy.pending_id, Some(1), "tester");
    assert!(again.is_err());
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 3);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pending_imports"), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_gone_pages_are_skipped_and_completion_uses_surviving_blocks() {
    let _guard = fault_lock();
    let root = temp_root("gone");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let lazy = open_lazy_new(&mut store, &deck, "分章稿", true);
    // Trash the first block's placeholder draft mid-split:
    // its pages resolve as gone and are never resurrected.
    let block0_version = sql_string(
        &root,
        "SELECT version_id FROM module_pending_import_pages WHERE slide_index=0",
    );
    store.delete_module_version(&block0_version).unwrap();
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done, "gone pages do not block completion: {outcome:?}");
    assert!(outcome.failed_pages.is_empty());
    // Only the surviving block's pages landed, and the
    // auto-index carries only its entry.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
    let index_id = outcome.index_id.clone().expect("the surviving block still indexes");
    let head = store.get_module_index_branch_head(&index_id, "main").unwrap().unwrap();
    let entries = store.read_module_index_entries(&head).unwrap();
    assert_eq!(entries.len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lazy_import_occurrences_count_fresh_landing_and_reuse() {
    // Ruling 2026-12-21, lazy carrier: the completion jump
    // records one occurrence per landed block — the fresh
    // landing once, and a later lazy re-import that reuses
    // the standing version once more, with no new number.
    let _guard = fault_lock();
    let root = temp_root("lazy-count");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙"], None);

    let lazy = open_lazy_new(&mut store, &deck, "懒计数稿", true);
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(outcome.module_ids.len(), 1);
    let module_id = outcome.module_ids[0].clone();
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 1);
    let versions = store.list_module_versions(&module_id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].number.as_deref(), Some("1.0.0"));
    assert_eq!(store.count_module_version_imports(&versions[0].id).unwrap(), 1);

    // Same deck, lazy again, duplicate pre-acknowledged:
    // the block reuses the standing version at open and
    // completion records the second occurrence.
    let lazy = open_lazy_new(&mut store, &deck, "懒计数稿", true);
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(outcome.module_ids, vec![module_id.clone()]);
    assert_eq!(store.count_module_imports(&module_id).unwrap(), 2);
    assert_eq!(store.count_module_version_imports(&versions[0].id).unwrap(), 2);
    let versions = store.list_module_versions(&module_id).unwrap();
    assert_eq!(versions.len(), 1, "reuse minted no new version");
    assert_eq!(versions[0].number.as_deref(), Some("1.0.0"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn page_import_reuses_complete_versions_across_sections_and_shares_partial_hits() {
    let _guard = fault_lock();
    for lazy in [false, true] {
        let root = temp_root(if lazy { "page-reuse-lazy" } else { "page-reuse-direct" });
        let mut store = Store::open(&root).unwrap();
        let seed = deck_bytes(&["甲", "乙", "丙"], None);
        let opened = store.open_module_import(&seed, Some("zh"), "原稿").unwrap();
        let original = store.commit_module_import_new_modules(
            &opened, &opened.plan, &seed, "原稿", "", "",
        ).unwrap();
        let version = &original[0].1.id;
        let deck = deck_bytes(
            &["甲", "乙", "丙", "新一", "新二", "乙"],
            Some(&[("上", vec![0]), ("下", vec![1, 2, 3, 4, 5])]),
        );
        let opened = store.open_module_import(&deck, Some("zh"), "混合稿").unwrap();
        let plan: Vec<_> = opened.pages.iter().enumerate().map(|(i, page)| {
            qimu_core::import::ImportBlockSpec {
                name: page.title.clone(), pages: vec![i], lang: None, form: None,
            }
        }).collect();
        let expected: Vec<_> = opened.pages.iter().map(|page| page.fingerprint.clone()).collect();
        let index = if lazy {
            let pending = store.open_module_import_lazy_new_modules(
                &opened, &plan, &deck, "混合稿.pptx", "混合稿", "", "", "", true,
            ).unwrap();
            let result = drive(&mut store, &pending.pending_id);
            assert!(result.done && !result.failed, "{}", result.error);
            result.index_id.unwrap()
        } else {
            let placements = store.commit_module_import_new_modules(
                &opened, &plan, &deck, "混合稿", "", "",
            ).unwrap();
            assert!(placements[0].4.reused);
            assert_eq!(&placements[0].1.id, version);
            store.build_import_auto_index(
                &placements, "混合稿.pptx", "混合稿", "tester", "", "",
            ).index_id.unwrap()
        };
        let head = store.get_module_index_branch_head(&index, "main").unwrap().unwrap();
        let entries = store.read_module_index_entries(&head).unwrap();
        assert_eq!(&entries[3].version_id, version);
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        let groups: Vec<Vec<_>> = entries.iter().map(|entry| {
            qimu_core::module_model::ordered_entry_pages(&conn, entry).unwrap()
                .into_iter().map(|p| p.fingerprint).collect()
        }).collect();
        drop(conn);
        assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [3, 1, 1, 1]);
        assert_eq!(groups.into_iter().flatten().collect::<Vec<_>>(), expected);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 3);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions"), 3);
        assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_pages"), 5);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn single_page_index_survives_reorder_reopen_and_cross_library_fetch() {
    use qimu_core::module_model::{entry_single_page, ModuleIndexEntry, SinglePageRef};
    let root = temp_root("single-source");
    let mut store = Store::open(&root).unwrap();
    let seed = deck_bytes(&["甲", "乙", "丙", "丁"], None);
    let opened = store.open_module_import(&seed, Some("zh"), "原稿").unwrap();
    let original = store.commit_module_import_new_modules(
        &opened, &opened.plan, &seed, "原稿", "", "",
    ).unwrap();
    let version = &original[0].1.id;
    let pages = store.list_module_pages(version, "zh").unwrap();
    let index = store.create_module_index("选页").unwrap();
    let select = |i| ModuleIndexEntry {
        version_id: version.clone(), language: "zh".into(),
        policy_json: r#"{"mode":"fixed"}"#.into(),
        entry_json: serde_json::json!({
            "single_page": SinglePageRef::from_page(&pages[i], i),
        }).to_string(),
    };
    let mut bad = select(1);
    bad.policy_json = r#"{"mode":"latest"}"#.into();
    assert!(store.commit_module_index_entries(&index, "main", "test", "invalid", &[bad]).is_err());
    let mut bad = select(1);
    bad.entry_json = bad.entry_json.replace(&pages[1].id, &pages[0].id);
    assert!(store.commit_module_index_entries(&index, "main", "test", "invalid", &[bad]).is_err());
    let head = store.commit_module_index_entries(
        &index, "main", "test", "选页", &[select(3), select(1)],
    ).unwrap();
    store.set_module_index_pins(&index, &head).unwrap();
    assert!(store.delete_module_page_reference(&pages[3].reference_id).is_err());
    assert!(store.delete_module_language(version, "zh").is_err());
    assert!(store.delete_module_version(version).is_err());
    let reversed: Vec<_> = pages.iter().rev().map(|p| p.reference_id.clone()).collect();
    store.reorder_module_pages(version, "zh", &reversed).unwrap();
    drop(store);
    let store = Store::open(&root).unwrap();
    let entries = store.read_module_index_entries_resolved_for_language(&head, Some("en")).unwrap();
    assert_eq!(entries[0].language, "zh");
    assert_eq!(entry_single_page(&entries[0].entry_json).unwrap().slot, 0);
    assert_eq!(entry_single_page(&entries[1].entry_json).unwrap().slot, 2);
    assert_eq!(store.index_wall_counts(&entries).unwrap(), (2,1));
    let pinned = store.read_module_index_pins_resolved_for_language(&index, Some("en")).unwrap();
    for list in [&entries, &pinned] {
        let (ids, _, _) = store.canon_material_with(list, |id, _| Ok(id.to_string())).unwrap();
        assert_eq!(ids, [pages[3].id.clone(), pages[1].id.clone()]);
        assert_eq!(store.canon_export_material(list).unwrap().0.len(), 2);
    }
    let (manifest, files) = store.build_canon_presentation_fetch(&index, Some(&head), Some("en")).unwrap();
    assert_eq!(manifest.versions[0].groups[0].pages.len(), 2);
    let dest = temp_root("single-destination");
    let other = Store::open(&dest).unwrap();
    let group = other.create_group("取用").unwrap();
    let landed = other.land_canon_presentation(&manifest, &files.into_iter().collect(), &group.id, "test").unwrap();
    let result = other.read_canon_presentation(&landed.index_id, Some(&landed.commit_id), None).unwrap();
    let titles: Vec<_> = result.entries.iter().flat_map(|e| e.pages.iter().map(|p| p.title.as_str())).collect();
    assert_eq!(titles, ["丁", "乙"]);
    drop(other);
    drop(store);
    std::fs::remove_dir_all(dest).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}


#[test]
fn degraded_single_page_never_drags_the_face_and_holders_guard_purge() {
    use qimu_core::module_model::{entry_single_page, ModuleIndexEntry, SinglePageRef};
    let root = temp_root("single-degraded");
    let mut store = Store::open(&root).unwrap();
    let seed = deck_bytes(&["甲", "乙", "丙"], None);
    let opened = store.open_module_import(&seed, Some("zh"), "原稿").unwrap();
    let original = store.commit_module_import_new_modules(
        &opened, &opened.plan, &seed, "原稿", "", "",
    ).unwrap();
    let version = original[0].1.id.clone();
    let pages = store.list_module_pages(&version, "zh").unwrap();
    let index = store.create_module_index("选页").unwrap();
    let entry = ModuleIndexEntry {
        version_id: version.clone(), language: "zh".into(),
        policy_json: r#"{"mode":"fixed"}"#.into(),
        entry_json: serde_json::json!({
            "single_page": SinglePageRef::from_page(&pages[1], 1),
        }).to_string(),
    };
    let head = store.commit_module_index_entries(
        &index, "main", "test", "选页", &[entry],
    ).unwrap();
    // Page merge / fork must not break the named identity (M1).
    assert!(store.merge_module_pages(&pages[0].id, &pages[1].id, "test").is_err());
    // A trashed index still holds its head (H1).
    store.delete_module_index(&index).unwrap();
    assert!(store.delete_module_version(&version).is_err());
    store.restore_module_index(&index).unwrap();
    // Source trashed behind the guard's back (legacy data):
    // the read degrades instead of erroring, presents
    // nothing from the bin, and purge stays blocked (H1/H2).
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO module_version_trash(version_id,trashed_ms) VALUES(?1,1)",
        [&version],
    ).unwrap();
    drop(conn);
    let entries = store.read_module_index_entries_resolved(&head).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entry_single_page(&entries[0].entry_json).is_none());
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    assert!(qimu_core::module_model::ordered_entry_pages(&conn, &entries[0])
        .unwrap().is_empty());
    conn.execute("DELETE FROM module_version_trash WHERE version_id=?1", [&version]).unwrap();
    // A release tag alone (head moved on) still guards (H1).
    conn.execute(
        "INSERT INTO module_index_release_tags(id,index_id,branch,commit_id,tag,major,minor,patch)
         VALUES('tag-x',?1,'main',?2,'v1',1,0,0)",
        rusqlite::params![index, head],
    ).unwrap();
    drop(conn);
    store.commit_module_index_entries(&index, "main", "test", "移除", &[]).unwrap();
    assert!(store.delete_module_version(&version).is_err());
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute("DELETE FROM module_index_release_tags WHERE id='tag-x'", []).unwrap();
    drop(conn);
    store.delete_module_version(&version).unwrap();
    store.purge_module_version(&version).unwrap();
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_slide_file_reuses_only_that_page_and_removing_the_entry_releases_it() {
    let _guard = fault_lock();
    let root = temp_root("single-file");
    let mut store = Store::open(&root).unwrap();
    let original = deck_bytes(&["开篇", "正文", "附录"], None);
    let source = store.open_module_import(&original, Some("zh"), "源稿").unwrap();
    let rows = store.commit_module_import_new_modules(
        &source, &source.plan, &original, "源稿", "", "",
    ).unwrap();
    let page = store.list_module_pages(&rows[0].1.id, "zh").unwrap()[1].clone();
    let bytes = deck_bytes(&["正文"], None);
    let opened = store.open_module_import(&bytes, Some("zh"), "摘录").unwrap();
    let landed = store.commit_module_import_new_modules(
        &opened, &opened.plan, &bytes, "摘录", "", "",
    ).unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0.id, rows[0].0.id);
    assert_eq!(landed[0].1.id, rows[0].1.id);
    assert_eq!(landed[0].2, 1);
    assert!(landed[0].4.single_page.as_ref().unwrap().matches(&page));
    let index = store.build_import_auto_index(
        &landed, "摘录.pptx", "摘录", "tester", "", "",
    ).index_id.unwrap();
    let head = store.get_module_index_branch_head(&index, "main").unwrap().unwrap();
    let entries = store.read_module_index_entries_resolved(&head).unwrap();
    assert_eq!(store.index_wall_counts(&entries).unwrap(), (1,1));
    assert_eq!(store.canon_export_material(&entries).unwrap().0.len(), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 3);
    store.set_module_index_pins(&index, &head).unwrap();
    store.commit_module_index_entries(&index, "main", "test", "移除条目", &[]).unwrap();
    assert_eq!(store.list_module_pages(&rows[0].1.id, "zh").unwrap().len(), 3);
    assert!(store.delete_module_page_reference(&page.reference_id).is_err());
    store.clear_module_index_pins(&index).unwrap();
    store.delete_module_page_reference(&page.reference_id).unwrap();
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

/// Remove a stored logical file's bytes -- the whole-file
/// object and every recipe part -- leaving its rows (the
/// recipe, the page content record) standing, exactly the
/// state a reclaimed or lost blob leaves behind.
fn delete_stored_blob(root: &Path, hash: &str) {
    use rusqlite::OptionalExtension;
    let remove = |key: &str| {
        let path = root
            .join("files")
            .join(&key[..2])
            .join(format!("{key}.bin"));
        let _ = std::fs::remove_file(path);
    };
    remove(hash);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let recipe: Option<String> = conn
        .query_row(
            "SELECT recipe FROM pptx_file_recipes WHERE file_hash=?1",
            [hash],
            |r| r.get(0),
        )
        .optional()
        .unwrap();
    if let Some(recipe) = recipe {
        let recipe: serde_json::Value = serde_json::from_str(&recipe).unwrap();
        if let Some(skeleton) = recipe["skeleton"].as_str() {
            remove(skeleton);
        }
        if let Some(resources) = recipe["resources"].as_array() {
            for resource in resources {
                if let Some(part) = resource["hash"].as_str() {
                    remove(part);
                }
            }
        }
    }
}

/// Seed a three-page formal version, then lazy-open a deck
/// whose first page partial-matches it (single-page reuse)
/// and whose second page is fresh. Returns the store, the
/// seed version id, the pending id and the deck's page
/// fingerprints in order.
fn lazy_single_page_reuse_setup(
    root: &Path,
) -> (Store, String, String, Vec<String>) {
    let mut store = Store::open(root).unwrap();
    let seed = deck_bytes(&["甲", "乙", "丙"], None);
    let opened = store.open_module_import(&seed, Some("zh"), "原稿").unwrap();
    let original = store
        .commit_module_import_new_modules(&opened, &opened.plan, &seed, "原稿", "", "")
        .unwrap();
    let version = original[0].1.id.clone();
    let deck = deck_bytes(&["乙", "新一"], None);
    let opened = store.open_module_import(&deck, Some("zh"), "摘录稿").unwrap();
    let plan: Vec<_> = opened
        .pages
        .iter()
        .enumerate()
        .map(|(i, page)| qimu_core::import::ImportBlockSpec {
            name: page.title.clone(),
            pages: vec![i],
            lang: None,
            form: None,
        })
        .collect();
    let expected: Vec<_> = opened
        .pages
        .iter()
        .map(|page| page.fingerprint.clone())
        .collect();
    let pending = store
        .open_module_import_lazy_new_modules(
            &opened, &plan, &deck, "摘录稿.pptx", "摘录稿", "", "", "", true,
        )
        .unwrap();
    (store, version, pending.pending_id, expected)
}

#[test]
fn lazy_single_page_source_deleted_mid_split_falls_back_to_fresh_module() {
    let _guard = fault_lock();
    let root = temp_root("single-fallback");
    let (mut store, version, pending_id, expected) =
        lazy_single_page_reuse_setup(&root);
    // The reused page's source reference is deleted while
    // the import is still splitting: completion's
    // check_pending must fail, and the page must land
    // fresh from the pending deck instead of being skipped
    // under a done report.
    let source_page = store.list_module_pages(&version, "zh").unwrap()[1].clone();
    store
        .delete_module_page_reference(&source_page.reference_id)
        .unwrap();
    let outcome = drive(&mut store, &pending_id);
    assert!(outcome.done && !outcome.failed, "{outcome:?}");
    let warning = outcome.index_warning.clone().unwrap_or_default();
    assert!(warning.contains("回退新落地一页模块"), "{warning}");
    assert!(!warning.contains("已跳过"), "{warning}");
    // Seed module + fresh page module + fallback module.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 3);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_versions"), 3);
    // The auto-index carries both pages, in deck order.
    let index_id = outcome.index_id.clone().expect("the import still indexes");
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let entries = store.read_module_index_entries(&head).unwrap();
    assert_eq!(entries.len(), 2);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let groups: Vec<Vec<_>> = entries
        .iter()
        .map(|entry| {
            qimu_core::module_model::ordered_entry_pages(&conn, entry)
                .unwrap()
                .into_iter()
                .map(|p| p.fingerprint)
                .collect()
        })
        .collect();
    drop(conn);
    assert_eq!(groups.into_iter().flatten().collect::<Vec<_>>(), expected);
    // The fallback module is a real landed import: counted
    // once, and the pending record completed away.
    let fallback_module = outcome.module_ids[0].clone();
    assert_eq!(store.count_module_imports(&fallback_module).unwrap(), 1);
    assert!(store.get_module_lazy_import(&pending_id).unwrap().is_none());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn lazy_single_page_fallback_failure_parks_import_failed() {
    let _guard = fault_lock();
    let root = temp_root("single-fallback-failed");
    let (mut store, version, pending_id, _expected) =
        lazy_single_page_reuse_setup(&root);
    let source_page = store.list_module_pages(&version, "zh").unwrap()[1].clone();
    store
        .delete_module_page_reference(&source_page.reference_id)
        .unwrap();
    // The pending deck bytes are gone too: the fallback
    // cannot land, so the import parks in the failed state
    // with its record kept -- never done over a lost page.
    let deck_hash = sql_string(
        &root,
        "SELECT deck_hash FROM module_pending_imports",
    );
    delete_stored_blob(&root, &deck_hash);
    let outcome = drive(&mut store, &pending_id);
    assert!(!outcome.done && outcome.failed, "{outcome:?}");
    assert!(outcome.error.contains("回退落地失败"), "{}", outcome.error);
    let state = store
        .get_module_lazy_import(&pending_id)
        .unwrap()
        .expect("the failed record is kept for disposition");
    assert_eq!(state.state, "failed");
    assert!(state.error.contains("回退落地失败"), "{}", state.error);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reuse_candidate_with_missing_blob_lands_fresh_instead_of_reusing() {
    let _guard = fault_lock();
    let root = temp_root("reuse-missing-blob");
    let mut store = Store::open(&root).unwrap();
    let seed = deck_bytes(&["开篇", "正文", "附录"], None);
    let opened = store.open_module_import(&seed, Some("zh"), "源稿").unwrap();
    let rows = store
        .commit_module_import_new_modules(&opened, &opened.plan, &seed, "源稿", "", "")
        .unwrap();
    let page = store.list_module_pages(&rows[0].1.id, "zh").unwrap()[1].clone();
    // The page's recorded content hash still stands, but
    // its blob is gone: reuse must not land a reference to
    // absent content.
    delete_stored_blob(&root, &page.content_hash);
    assert!(store.file_get(&page.content_hash).is_err());
    let bytes = deck_bytes(&["正文"], None);
    let opened = store.open_module_import(&bytes, Some("zh"), "摘录").unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan, &bytes, "摘录", "", "")
        .unwrap();
    assert_eq!(landed.len(), 1);
    assert_ne!(landed[0].0.id, rows[0].0.id, "a fresh module landed");
    assert!(!landed[0].4.reused);
    assert!(landed[0].4.single_page.is_none());
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM modules"), 2);
    // The fresh landing re-stored the fragment from the
    // source deck: the landed page's bytes read back.
    let landed_page = store.list_module_pages(&landed[0].1.id, "zh").unwrap()[0].clone();
    assert!(store.file_get(&landed_page.content_hash).is_ok());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
