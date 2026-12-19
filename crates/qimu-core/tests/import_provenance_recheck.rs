//! Canonical import language provenance + recheck,
//! acceptance (line P5-6, design V2 §5 + fingerprint port
//! design §6.2): every reference records how its landing in
//! its language group was decided (explicit / auto / manual),
//! and a fingerprint-known page's landing on re-import is
//! re-decided against the library's standing facts -- the
//! upgrade heals a page first misjudged as zh, while explicit
//! and manual standings are never overridden by detection.
//! All judged on the final DB state.
//!
//! The deck scaffold is shared from
//! tests/common.

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::module_model::VersionKind;
use qimu_core::page_ref_ops::PageRefAnchor;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::Path;

const EN_TEXT: &str =
    "This is an English slide describing the whole plan and the results in detail";
const ZH_TEXT: &str = "这一页是中文内容，介绍整体计划与结果说明，供填充页面使用";


fn set_languages(store: &Store, names: &[&str]) {
    store
        .set_setting("languages", &serde_json::to_string(&names).unwrap())
        .unwrap();
}

/// (language, provenance) of every reference standing in one
/// version, read straight from the DB file.
fn landings(root: &Path, version_id: &str) -> Vec<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT l.language, r.provenance FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1
             ORDER BY l.language, r.position",
        )
        .unwrap();
    let rows = stmt
        .query_map(params![version_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

fn ref_provenance(root: &Path, reference_id: &str) -> String {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT provenance FROM module_page_references WHERE id=?1",
        params![reference_id],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn schema_v11_carries_the_provenance_column() {
    let root = temp_root("schema");
    let store = Store::open(&root).unwrap();
    // v10 added the provenance column this test guards; v11
    // (line P5-5) only added the import index-failure table,
    // v12 (line P5-4) only the lazy pending-import tables,
    // v13 (line DF4) only the index note column, v14 (line
    // WJ) only the module_indexes seat column, v15 (line
    // WK) only the modules seat column, and v16 (line
    // XT-1) only the module trash table and the version
    // trash batch column, and v17 (line YC) only the
    // modules pinned in-use column, v18 (line YQ)
    // only the index export and lineage ledgers, and
    // v19 (line ZC) only the assembly ledgers,
    // v20 only the version card name column,
    // v21 (line C) only the optional page translation
    // links table, v22 (line B2b) only the
    // complete-freeze manifest ledgers, and v23 (line
    // B1) only the page revision ledger table, and
    // v24 (line C) only the update-effect event
    // ledger, so the version pin
    // follows the bumps and the provenance assertions below
    // stand as written.
    assert_eq!(qimu_core::module_model::SCHEMA_VERSION, 24);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let version: String = conn
        .query_row(
            "SELECT value FROM module_model_meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, "23");
    let failure_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='module_import_index_failures'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(failure_table, 1, "v11 carries the index-failure table");
    let mut stmt = conn.prepare("PRAGMA table_info(module_page_references)").unwrap();
    let cols = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let provenance = cols
        .iter()
        .find(|(name, _, _)| name == "provenance")
        .expect("module_page_references carries a provenance column");
    assert_eq!(provenance.1, 1, "provenance is NOT NULL");
    assert_eq!(
        provenance.2.as_deref(),
        Some("'auto'"),
        "rows written without a decision default to 'auto'"
    );
    drop(stmt);
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_detection_landing_stamps_auto() {
    let root = temp_root("auto");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("检测模块", "").unwrap();
    // Default configured languages are zh/en/ja: the English
    // deck is detected and lands in the en group, stamped
    // 'auto' -- the import decided the landing.
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &version.id), vec![("en".to_string(), "auto".to_string())]);
    assert_eq!(store.list_module_pages(&version.id, "en").unwrap().len(), 1);

    // A Chinese deck earns no detection verdict and lands at
    // the default -- still an 'auto' (system) landing.
    let deck = deck_bytes_with_notes(&[(ZH_TEXT, None)]);
    let (version2, _) = store
        .import_module_pptx(&module.id, "zh.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &version2.id), vec![("zh".to_string(), "auto".to_string())]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_explicit_language_stamps_explicit() {
    let root = temp_root("explicit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("显式模块", "").unwrap();
    // The caller names ja for an English-text deck: the
    // landing follows the caller, never the detector, and is
    // stamped 'explicit'.
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "en.pptx", &deck, Some("ja"))
        .unwrap();
    assert_eq!(landings(&root, &version.id), vec![("ja".to_string(), "explicit".to_string())]);
    assert_eq!(store.list_module_pages(&version.id, "ja").unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_upgrades_a_stock_default_page_on_reimport() {
    let root = temp_root("upgrade");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // English is not configured yet: detection earns nothing
    // and the page lands at the default, stamped 'auto' --
    // the stock state the recheck heals.
    set_languages(&store, &["中文"]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v1.id), vec![("zh".to_string(), "auto".to_string())]);
    let page_id = store.list_module_pages(&v1.id, "zh").unwrap()[0].id.clone();

    // English joins the list; the same deck re-imports into
    // another module. The entity is fingerprint-known, every
    // standing reference is an 'auto' one in the default
    // group, and detection now names en: the NEW reference
    // lands in en. The first import's reference is not moved.
    set_languages(&store, &["中文", "英语", "日语"]);
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("en".to_string(), "auto".to_string())]);
    let landed = store.list_module_pages(&v2.id, "en").unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].id, page_id, "the upgrade reuses the same entity");
    assert_eq!(
        landings(&root, &v1.id),
        vec![("zh".to_string(), "auto".to_string())],
        "the recheck never rewrites an existing reference"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_never_overrides_an_explicit_standing() {
    let root = temp_root("explicit-stand");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // The page first stands at zh because a caller explicitly
    // imported it as zh.
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, Some("zh"))
        .unwrap();
    assert_eq!(landings(&root, &v1.id), vec![("zh".to_string(), "explicit".to_string())]);

    // Re-import without an explicit language: detection would
    // name en, but an explicit standing is a human decision --
    // the new reference follows the standing fact (zh), it is
    // not upgraded away from it. The new reference itself is
    // stamped 'auto': THIS import decided nothing by hand.
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("zh".to_string(), "auto".to_string())]);
    assert_eq!(store.list_module_pages(&v2.id, "zh").unwrap().len(), 1);
    assert!(store.list_module_pages(&v2.id, "en").unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_follows_manual_facts_over_detection() {
    let root = temp_root("manual-facts");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let module_c = store.create_module_record("模块丙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // Stock state: the English page stands at zh, auto.
    set_languages(&store, &["中文"]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, None)
        .unwrap();
    let page_id = store.list_module_pages(&v1.id, "zh").unwrap()[0].id.clone();

    // A user then places the page into ja groups of two other
    // versions by hand: those references are 'manual'.
    for module in [&module_b, &module_c] {
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        let placed = store.reference_module_page(&draft.id, "ja", &page_id).unwrap();
        assert_eq!(placed.provenance, "manual");
    }

    // Re-import with en now configured and detectable: the
    // standing facts (two manual ja placements against one
    // auto zh) outrank detection -- the new reference lands
    // in ja, not in the detected en.
    set_languages(&store, &["中文", "英语", "日语"]);
    let module_d = store.create_module_record("模块丁", "").unwrap();
    let (v2, _) = store
        .import_module_pptx(&module_d.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("ja".to_string(), "auto".to_string())]);
    let landed = store.list_module_pages(&v2.id, "ja").unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].id, page_id);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn copy_and_move_stamp_manual_reorder_keeps_provenance() {
    let root = temp_root("ops");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("操作模块", "").unwrap();
    let v1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v3 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let a = store.append_module_page(&v1.id, "zh", "hash-a", "甲页", "").unwrap();
    let b = store.append_module_page(&v1.id, "zh", "hash-b", "乙页", "").unwrap();
    // Seed pages so the target versions have zh groups (and
    // the anchors below name real neighbours).
    let seed2 = store.append_module_page(&v2.id, "zh", "hash-d", "丁页", "").unwrap();
    let seed3 = store.append_module_page(&v3.id, "zh", "hash-c", "丙页", "").unwrap();

    // Copy A's reference into v2's zh group: the created
    // reference is a user gesture's product -- 'manual'.
    let g2 = store.page_ref_group_id(&v2.id, "zh").unwrap().unwrap();
    let copied = store
        .copy_page_refs(
            &[a.reference_id.clone()],
            &PageRefAnchor {
                group_id: g2,
                before_ref_id: Some(seed2.reference_id.clone()),
                after_ref_id: None,
            },
        )
        .unwrap();
    let copied_id = copied.inserted[0].reference_id.clone();
    assert_eq!(ref_provenance(&root, &copied_id), "manual");

    // Move that copy on into v3's zh group: the target
    // reference is likewise born 'manual'.
    let g3 = store.page_ref_group_id(&v3.id, "zh").unwrap().unwrap();
    let moved = store
        .move_page_refs(
            &[copied_id.clone()],
            &PageRefAnchor {
                group_id: g3,
                before_ref_id: Some(seed3.reference_id.clone()),
                after_ref_id: None,
            },
        )
        .unwrap();
    let moved_id = moved.inserted[0].reference_id.clone();
    assert_eq!(ref_provenance(&root, &moved_id), "manual");

    // Reorder changes positions only: provenance is not a
    // landing decision and stays exactly as it was.
    let before = ref_provenance(&root, &b.reference_id);
    store
        .reorder_page_refs(
            &a.group_id,
            &[b.reference_id.clone(), a.reference_id.clone()],
        )
        .unwrap();
    assert_eq!(ref_provenance(&root, &b.reference_id), before);
    assert_eq!(ref_provenance(&root, &a.reference_id), "explicit");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn snapshot_restore_preserves_a_manual_provenance() {
    let root = temp_root("snap");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("快照模块", "").unwrap();
    let v1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let page = store.append_module_page(&v1.id, "zh", "hash-a", "甲页", "").unwrap();
    // A hand placement into v2's ja group: 'manual'.
    let placed = store.reference_module_page(&v2.id, "ja", &page.id).unwrap();
    assert_eq!(placed.provenance, "manual");

    let snap = store
        .snapshot_module_page_reference(&placed.reference_id)
        .unwrap()
        .unwrap();
    assert_eq!(snap.provenance, "manual");
    store.delete_module_page_reference(&placed.reference_id).unwrap();
    store.restore_module_page_references(&[snap]).unwrap();
    assert_eq!(
        ref_provenance(&root, &placed.reference_id),
        "manual",
        "an undo restore must not downgrade a manual reference to auto"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
