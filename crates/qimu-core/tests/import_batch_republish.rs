//! Import batches, ledger filenames, chapter-boundary
//! reuse and formal-version republish (rulings
//! 2026-12-21): one user import operation is one batch
//! however many blocks it lands, the occurrence ledger
//! records the real filename, a multi-chapter import
//! never reuses a version spanning chapters whole (page
//! entities still deduplicate underneath), and an old
//! formal version returns as the newest only through
//! the explicit republish door. All judged on the final
//! DB state.

mod common;

use common::{deck_bytes, temp_root};

use qimu_core::import::ModuleImportStats;
use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::Path;

fn db_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn page_ids_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

/// Five slides in two sections: 第一章 = slides 0-1,
/// 第二章 = slides 2-4.
fn sectioned_deck() -> Vec<u8> {
    deck_bytes(
        &["甲一", "甲二", "乙一", "乙二", "乙三"],
        Some(&[("第一章", vec![0, 1]), ("第二章", vec![2, 3, 4])]),
    )
}

#[test]
fn one_multi_block_import_is_one_batch_and_records_the_filename() {
    let root = temp_root("batch-into");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_planned(&module.id, &opened, &opened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(landed.len(), 2, "one formal version per chapter block");

    // One operation, two blocks: batches counts the
    // operation, occurrences the blocks.
    let stats = store.module_import_stats(&module.id).unwrap();
    assert_eq!(stats.batches, 1);
    assert_eq!(stats.occurrences, 2);
    assert_eq!(stats.reused, 0);
    assert!(stats.last_created_ms > 0);
    assert_eq!(store.count_module_imports(&module.id).unwrap(), 1);

    // The ledger rows share one non-empty batch and carry
    // the real filename the open was given.
    assert_eq!(
        db_count(
            &root,
            "SELECT COUNT(DISTINCT batch_id) FROM module_import_occurrences \
             WHERE batch_id<>''"
        ),
        1
    );
    assert_eq!(
        db_count(
            &root,
            "SELECT COUNT(*) FROM module_import_occurrences \
             WHERE filename='分章稿.pptx' AND batch_id<>''"
        ),
        2
    );

    // The same deck again into the same module: both
    // blocks reuse, no new version, and the operation
    // still counts -- as a second batch.
    let reopened = store
        .open_module_import(&deck, Some("zh"), "分章稿.pptx")
        .unwrap();
    let again = store
        .commit_module_import_planned(&module.id, &reopened, &reopened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(again[0].0.id, landed[0].0.id);
    assert_eq!(again[1].0.id, landed[1].0.id);
    let stats = store.module_import_stats(&module.id).unwrap();
    assert_eq!(stats.batches, 2);
    assert_eq!(stats.occurrences, 4);
    assert_eq!(stats.reused, 2);
    assert_eq!(store.count_module_imports(&module.id).unwrap(), 2);
    assert_eq!(store.list_module_versions(&module.id).unwrap().len(), 2);
    // The version-level count stays a record count.
    assert_eq!(
        store.count_module_version_imports(&landed[0].0.id).unwrap(),
        2
    );

    // A ledger row from before batches existed (no batch
    // id) counts as its own batch, never grouped by guess.
    {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.execute(
            "INSERT INTO module_import_occurrences \
             (id,module_id,version_id,reused,filename,source_key,batch_id,created_ms) \
             VALUES('mio_legacy',?1,?2,0,'旧稿.pptx','','',1)",
            rusqlite::params![module.id, landed[0].0.id],
        )
        .unwrap();
    }
    let stats = store.module_import_stats(&module.id).unwrap();
    assert_eq!(stats.batches, 3);
    assert_eq!(stats.occurrences, 5);

    // No record at all reads all zeros.
    assert_eq!(
        store.module_import_stats("mod_missing").unwrap(),
        ModuleImportStats::default()
    );
    assert_eq!(store.count_module_imports("mod_missing").unwrap(), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn new_modules_import_shares_one_batch_and_splits_reuse_from_fresh() {
    let root = temp_root("batch-new");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &deck,
            "分章稿",
            "",
            "",
        )
        .unwrap();
    assert_eq!(landed.len(), 2);
    let first_module = landed[0].0.id.clone();
    for (module, ..) in &landed {
        let stats = store.module_import_stats(&module.id).unwrap();
        assert_eq!(stats.batches, 1);
        assert_eq!(stats.occurrences, 1);
    }
    // Both modules' rows belong to the one operation and
    // carry the real filename, not the stem argument.
    assert_eq!(
        db_count(
            &root,
            "SELECT COUNT(DISTINCT batch_id) FROM module_import_occurrences"
        ),
        1
    );
    assert_eq!(
        db_count(
            &root,
            "SELECT COUNT(*) FROM module_import_occurrences \
             WHERE filename='分章稿.pptx'"
        ),
        2
    );

    // Automatic split shape: the known chapter reuses its
    // module/version whole, the new chapter lands as a
    // fresh module -- one operation, one new batch.
    let deck2 = deck_bytes(
        &["甲一", "甲二", "丙一", "丙二"],
        Some(&[("第一章", vec![0, 1]), ("新章", vec![2, 3])]),
    );
    let opened2 = store
        .open_module_import(&deck2, Some("zh"), "续章稿.pptx")
        .unwrap();
    let landed2 = store
        .commit_module_import_new_modules(
            &opened2,
            &opened2.plan.clone(),
            &deck2,
            "续章稿",
            "",
            "",
        )
        .unwrap();
    assert_eq!(landed2.len(), 2);
    assert!(landed2[0].4.reused, "the known chapter reuses whole");
    assert_eq!(landed2[0].0.id, first_module);
    assert_eq!(landed2[0].1.id, landed[0].1.id);
    assert!(!landed2[1].4.reused, "the new chapter lands fresh");
    assert_ne!(landed2[1].0.id, first_module);

    // The auto-index pins the reused block fixed and lets
    // the fresh block follow latest.
    let outcome = store.build_import_auto_index(
        &landed2,
        "续章稿.pptx",
        "续章稿",
        "tester",
        "",
        "",
    );
    let index_id = outcome.index_id.expect("index built");
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let entries = store.read_module_index_entries(&head).unwrap();
    assert_eq!(entries[0].policy_json, "{\"mode\":\"fixed\"}");
    assert_eq!(entries[1].policy_json, "{\"mode\":\"latest\"}");

    // Two operations in the ledger, the second spanning
    // two modules under one batch.
    assert_eq!(
        db_count(
            &root,
            "SELECT COUNT(DISTINCT batch_id) FROM module_import_occurrences"
        ),
        2
    );
    let stats = store.module_import_stats(&first_module).unwrap();
    assert_eq!(stats.batches, 2);
    assert_eq!(stats.occurrences, 2);
    assert_eq!(stats.reused, 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn multi_chapter_import_never_reuses_a_version_spanning_chapters() {
    let root = temp_root("chapter-boundary");
    let mut store = Store::open(&root).unwrap();
    // The whole deck first, sectionless: one module, one
    // formal version spanning all five pages.
    let whole = deck_bytes(&["甲一", "甲二", "乙一", "乙二", "乙三"], None);
    let opened = store
        .open_module_import(&whole, Some("zh"), "整稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &whole,
            "整稿",
            "",
            "",
        )
        .unwrap();
    assert_eq!(landed.len(), 1);
    let whole_module = landed[0].0.id.clone();
    let whole_pages = page_ids_of(&store, &landed[0].1.id);
    assert_eq!(whole_pages.len(), 5);
    let contents_before = db_count(&root, "SELECT COUNT(*) FROM module_page_contents");

    // The same pages with chapters: the spanning version
    // is NOT reused whole for either chapter -- each
    // chapter lands as its own module (the chapter rule),
    // while the page entities underneath are the standing
    // ones, deduplicated by fingerprint.
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &deck,
            "分章稿",
            "",
            "",
        )
        .unwrap();
    assert_eq!(landed.len(), 2, "one module per chapter");
    for (module, version, _, _, placement) in &landed {
        assert!(!placement.reused, "no whole-group reuse across chapters");
        assert_ne!(module.id, whole_module);
        for page_id in page_ids_of(&store, &version.id) {
            assert!(
                whole_pages.contains(&page_id),
                "page entities are shared, not copied"
            );
        }
    }
    assert_eq!(
        db_count(&root, "SELECT COUNT(*) FROM module_page_contents"),
        contents_before,
        "no page content was stored twice"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn republish_mints_a_new_formal_sharing_entities_and_keeps_the_source() {
    let root = temp_root("republish");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "原稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &deck,
            "原稿",
            "",
            "",
        )
        .unwrap();
    let module_id = landed[0].0.id.clone();
    let v1 = landed[0].1.clone();
    assert_eq!(v1.number.as_deref(), Some("1.0.0"));

    // Content moves on: a changed deck takes the next
    // number in the same module.
    let changed = deck_bytes(&["甲", "丙"], None);
    let opened = store
        .open_module_import(&changed, Some("zh"), "原稿.pptx")
        .unwrap();
    let (v2, _) = store
        .commit_module_import(&module_id, &opened, &changed)
        .unwrap();
    assert_eq!(v2.number.as_deref(), Some("1.1.0"));

    // Republish the old formal under a chosen new number:
    // same module, same page entities, source kept.
    let v3 = store.republish_module_version(&v1.id, "1.2.0").unwrap();
    assert_eq!(v3.kind, VersionKind::Formal);
    assert_eq!(v3.number.as_deref(), Some("1.2.0"));
    assert_eq!(v3.module_id, module_id);
    assert_ne!(v3.id, v1.id);
    assert_eq!(page_ids_of(&store, &v3.id), page_ids_of(&store, &v1.id));
    let versions = store.list_module_versions(&module_id).unwrap();
    assert_eq!(versions.len(), 3, "the source version is kept");
    assert!(versions.iter().any(|v| v.id == v1.id));

    // A number an active formal already carries refuses,
    // as does a malformed one; neither leaves a copy
    // behind.
    assert!(store.republish_module_version(&v1.id, "1.2.0").is_err());
    assert!(store.republish_module_version(&v1.id, "1.1.0").is_err());
    assert!(store.republish_module_version(&v1.id, "不是版本号").is_err());
    assert_eq!(store.list_module_versions(&module_id).unwrap().len(), 3);

    // A draft cannot be republished (it formalizes
    // instead).
    let draft = store
        .create_module_version(&module_id, VersionKind::Draft, None)
        .unwrap();
    assert!(store.republish_module_version(&draft.id, "9.9.9").is_err());

    // The two-component form pads, the standing
    // exact-number caliber.
    let v4 = store.republish_module_version(&v2.id, "2.0").unwrap();
    assert_eq!(v4.number.as_deref(), Some("2.0.0"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reference_counts_split_latest_and_fixed_indexes_and_showrooms() {
    let root = temp_root("ref-counts");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["甲", "乙", "丙"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "原序稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &deck,
            "原序稿",
            "",
            "",
        )
        .unwrap();
    let module_id = landed[0].0.id.clone();
    let outcome = store.build_import_auto_index(
        &landed,
        "原序稿.pptx",
        "原序稿",
        "tester",
        "",
        "",
    );
    let latest_index = outcome.index_id.expect("latest index built");
    assert_eq!(
        store.module_latest_reference_counts(&module_id).unwrap(),
        (1, 0, 0, 0)
    );

    // A permuted re-import reuses the version and its
    // auto-index pins it fixed: now one of each.
    let reversed = deck_bytes(&["丙", "乙", "甲"], None);
    let opened = store
        .open_module_import(&reversed, Some("zh"), "乱序稿.pptx")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &reversed,
            "乱序稿",
            "",
            "",
        )
        .unwrap();
    assert!(landed[0].4.reused);
    let outcome = store.build_import_auto_index(
        &landed,
        "乱序稿.pptx",
        "乱序稿",
        "tester",
        "",
        "",
    );
    let fixed_index = outcome.index_id.expect("fixed index built");
    assert_eq!(
        store.module_latest_reference_counts(&module_id).unwrap(),
        (1, 1, 0, 0)
    );

    // Showrooms associate through their anchored index.
    let head = store
        .get_module_index_branch_head(&latest_index, "main")
        .unwrap()
        .unwrap();
    store
        .insert_showroom_canonical(
            "最新演示",
            "",
            &latest_index,
            &head,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    assert_eq!(
        store.module_latest_reference_counts(&module_id).unwrap(),
        (1, 1, 1, 0)
    );
    let head = store
        .get_module_index_branch_head(&fixed_index, "main")
        .unwrap()
        .unwrap();
    store
        .insert_showroom_canonical(
            "固定演示",
            "",
            &fixed_index,
            &head,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    assert_eq!(
        store.module_latest_reference_counts(&module_id).unwrap(),
        (1, 1, 1, 1)
    );
    assert_eq!(
        store.module_latest_reference_counts("mod_missing").unwrap(),
        (0, 0, 0, 0)
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
