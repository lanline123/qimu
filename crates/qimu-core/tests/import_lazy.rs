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
//! The deck scaffold is copied from
//! tests/import_auto_index.rs (generated minimal decks with
//! real sections).

use qimu_core::import::{ModuleLazyOpened, ModuleLazySplitOutcome, LAZY_FAULT_ENV};
use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The fault-injection environment is process-global, so
/// every test in this binary that drives the lazy pipeline
/// serializes on this lock (the fault is armed only inside
/// the crash tests, and only while they hold the lock).
static FAULT_LOCK: Mutex<()> = Mutex::new(());

fn fault_lock() -> std::sync::MutexGuard<'static, ()> {
    let guard = FAULT_LOCK.lock().unwrap();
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

    // Again, this time proceed: the deck lands (all pages
    // are fingerprint hits — no new entities) and the
    // completion builds the deferred-name index.
    let lazy = open_lazy_new(&mut store, &deck, "重稿", false);
    assert_eq!(lazy.state, "dup_hold");
    let state = store.resolve_module_lazy_duplicate(&lazy.pending_id, true).unwrap();
    assert_eq!(state.state, "splitting");
    let outcome = drive(&mut store, &lazy.pending_id);
    assert!(outcome.done);
    assert_eq!(outcome.index_name.as_deref(), Some("重稿（2）"));
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_contents"), 3);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM module_page_references"), 6);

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

// ---------------------------------------------------------------------
// Minimal deck with optional real sections, generated (the
// stored-zip scaffold copied from tests/import_auto_index.rs,
// with a p14:sectionLst wired into presentation.xml).
// ---------------------------------------------------------------------

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-lazy-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let crc = crc32(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;
        let name = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x21u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
    );
    for (id, ty, target) in rels {
        s.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// One slide per text; `sections`, when given, names the
/// deck's real sections as (name, 0-based slide indices) --
/// they are written as a p14:sectionLst over the same slide
/// ids the presentation lists (256 + index).
fn deck_bytes(slides: &[&str], sections: Option<&[(&str, Vec<usize>)]>) -> Vec<u8> {
    let n = slides.len();
    let mut ct = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
    );
    for i in 1..=n {
        ct.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    ct.push_str(
        "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
         <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
         <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
         </Types>",
    );
    let mut sld_ids = String::new();
    let mut pres_rels: Vec<(String, String, String)> = vec![(
        "rId1".into(),
        "slideMaster".into(),
        "slideMasters/slideMaster1.xml".into(),
    )];
    for i in 1..=n {
        sld_ids.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            255 + i,
            i + 1
        ));
        pres_rels.push((
            format!("rId{}", i + 1),
            "slide".into(),
            format!("slides/slide{i}.xml"),
        ));
    }
    let mut ext = String::new();
    if let Some(sections) = sections {
        let mut secs = String::new();
        for (k, (name, pages)) in sections.iter().enumerate() {
            let mut ids = String::new();
            for &p in pages {
                ids.push_str(&format!("<p14:sldId id=\"{}\"/>", 256 + p));
            }
            secs.push_str(&format!(
                "<p14:section name=\"{name}\" id=\"{{00000000-0000-0000-0000-{:012}}}\"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>",
                k + 1
            ));
        }
        ext = format!(
            "<p:extLst><p:ext uri=\"{{E76CE94A-603C-4142-B9EB-6D13700156E4}}\"><p14:sectionLst>{secs}</p14:sectionLst></p:ext></p:extLst>"
        );
    }
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">\
         <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{sld_ids}</p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"5143500\"/>{ext}</p:presentation>"
    );
    let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), ct.into_bytes()),
        (
            "_rels/.rels".into(),
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
        ),
        ("ppt/presentation.xml".into(), pres.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            rels_xml(&pres_rels_refs).into_bytes(),
        ),
    ];
    for (i, text) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into_bytes(),
        ));
    }
    parts.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    parts.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    parts.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/theme/theme1.xml".into(),
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    build_zip(&parts)
}
