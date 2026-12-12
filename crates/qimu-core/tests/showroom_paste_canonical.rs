//! Line SR1-d: the showroom paste's canonical landing. A
//! clipboard fragment's pages land through the import
//! fingerprint kernel (`Store::land_paste_fragment`): pages
//! the library already holds are REUSED as shared entities,
//! genuinely new pages are created once, and every use is a
//! canonical page reference in a fresh module's fresh
//! formal version (born formal since line XS, ruling
//! 2026-12-07) — no
//! legacy unit, version or index row is written, and the
//! references carry the `manual` provenance of a user
//! gesture (design V2 §5, amendment note 4).
//!
//! Acceptance (SR0 §1.4/§1.5, SR1-d scope):
//! - pasting N pages leaves only canonical entity/reference
//!   rows in the DB final state (no legacy tables at all);
//! - a fingerprint-identical page reuses the existing
//!   entity (asserted by entity id and by the module_pages
//!   count growing only by the genuinely new pages);
//! - the pasted sequence stands up as a canonical index +
//!   canon-anchored showroom item presenting exactly the
//!   pasted page order, with zero legacy showroom pins.

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::module_model::ModuleIndexEntry;
use qimu_core::store::Store;
use rusqlite::{params, Connection};


fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn paste_lands_only_canonical_rows_and_reuses_by_fingerprint() {
    let root = temp_root("reuse");
    let mut store = Store::open(&root).unwrap();
    let conn = Connection::open(root.join("qimu.db")).unwrap();

    // Stock: a deck of pages A B already imported — entities
    // for A and B exist in the library.
    let stock = store.create_module_record("存量模块", "").unwrap();
    let deck_ab = deck_bytes_with_notes(&[("甲页", None), ("乙页", None)]);
    let opened = store
        .open_module_import(&deck_ab, Some("zh"), "ab")
        .unwrap();
    let (stock_version, _) = store
        .commit_module_import(&stock.id, &opened, &deck_ab)
        .unwrap();
    let stock_pages = store.list_module_pages(&stock_version.id, "zh").unwrap();
    assert_eq!(stock_pages.len(), 2);
    let page_b_id = stock_pages[1].id.clone();

    let pages_before = count(&conn, "module_pages");

    // Paste a fragment holding B (already in the library)
    // and C (new).
    let fragment = deck_bytes_with_notes(&[("乙页", None), ("丙页", None)]);
    let landing = store
        .land_paste_fragment("", "剪贴板页面", &fragment, Some("zh"))
        .unwrap();
    assert_eq!(landing.language, "zh");
    assert_eq!(landing.pages.len(), 2);
    // Born formal (line XS, ruling 2026-12-07): a paste
    // landing follows its source's nature, and a fragment
    // channel carries no source version, so the host
    // version is the fresh module's first formal version.
    let landed_version = store
        .get_module_version(&landing.version_id)
        .unwrap()
        .expect("the paste host version exists");
    assert_eq!(
        landed_version.kind,
        qimu_core::module_model::VersionKind::Formal
    );
    assert_eq!(landed_version.number.as_deref(), Some("1.0.0"));
    assert_eq!(landing.pages[0].position, 0);
    assert_eq!(landing.pages[1].position, 1);
    // B landed as the SAME shared entity; only C is new.
    assert_eq!(landing.pages[0].page_id, page_b_id);
    assert_eq!(count(&conn, "module_pages"), pages_before + 1);
    // The paste version's group holds exactly the two
    // references, both stamped with the gesture provenance.
    let group = store.list_module_pages(&landing.version_id, "zh").unwrap();
    assert_eq!(group.len(), 2);
    assert_eq!(group[0].id, page_b_id);
    // References carry no version column of their own: a
    // reference belongs to a version through its page group
    // (group -> language content -> version).
    let provenance: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT r.provenance FROM module_page_references r \
                 JOIN module_page_groups g ON g.id = r.group_id \
                 JOIN module_language_contents lc \
                   ON lc.id = g.language_content_id \
                 WHERE lc.version_id=?1 ORDER BY r.position",
            )
            .unwrap();
        stmt.query_map(params![landing.version_id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(provenance, vec!["manual".to_string(), "manual".to_string()]);
    // Nothing legacy exists to write to: the old object
    // tables retired in batch 5 slice 4 (guard in store.rs).
    let legacy_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' \
             AND name IN ('units', 'versions', 'indexes_tbl')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy_tables, 0);
}

#[test]
fn paste_index_and_canonical_deck_present_the_pasted_sequence() {
    let root = temp_root("deck");
    let mut store = Store::open(&root).unwrap();
    let conn = Connection::open(root.join("qimu.db")).unwrap();

    let fragment = deck_bytes_with_notes(&[("第一页", None), ("第二页", None), ("第三页", None)]);
    let landing = store
        .land_paste_fragment("", "剪贴板演示", &fragment, Some("zh"))
        .unwrap();
    let expected_fps: Vec<String> = store
        .list_module_pages(&landing.version_id, "zh")
        .unwrap()
        .iter()
        .map(|page| page.fingerprint.clone())
        .collect();
    assert_eq!(expected_fps.len(), 3);

    // The paste index (the client composition's core steps):
    // one follow-latest entry anchored on the paste version.
    let index = store
        .create_module_index_in_group("剪贴板演示", "g1", "")
        .unwrap();
    let entry = ModuleIndexEntry {
        version_id: landing.version_id.clone(),
        language: "zh".to_string(),
        policy_json: "{\"mode\":\"latest\"}".to_string(),
        entry_json: serde_json::json!({
            "origin": "paste",
            "module_id": landing.module_id,
            "version_id": landing.version_id,
        })
        .to_string(),
    };
    let commit = store
        .commit_module_index_entries(&index.id, "main", "测试", "粘贴新建", &[entry])
        .unwrap();
    let rec = store
        .insert_showroom_canonical(
            "剪贴板演示",
            "",
            &index.id,
            &commit,
            "owner",
            "live",
            None,
            qimu_core::store::SCOPE_ORG_PUBLIC,
        )
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();

    assert_eq!(rec.canon_index_id.as_deref(), Some(index.id.as_str()));
    assert_eq!(
        count(&conn, "sqlite_master WHERE type='table' AND name='showroom_pins'"),
        0,
        "the retired showroom_pins table must not exist (R14)"
    );
    let presented = store
        .read_showroom_canon_entries(&index.id, Some(&commit), None)
        .unwrap();
    assert_eq!(presented.len(), 1);
    let presented_pages = store
        .list_module_pages(&presented[0].version_id, &presented[0].language)
        .unwrap();
    let presented_fps: Vec<String> = presented_pages
        .iter()
        .map(|page| page.fingerprint.clone())
        .collect();
    assert_eq!(presented_fps, expected_fps);
}
