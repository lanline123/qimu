//! Canonical PPTX import fingerprint reuse (fingerprint port
//! design §1, design V2 §1.1/§1.2 -- line P5-1, reversing the
//! line-B behaviour this file used to pin): the import path
//! looks every slide up by its exact content fingerprint and
//! REUSES the live entity behind a hit. Two content-identical
//! slides in one deck land as ONE page entity with two
//! independent references, and importing the same deck twice
//! reuses the first import's formal version outright
//! (9133ee54 whole-group dedup, user-confirmed with Codex;
//! supersedes the old fresh-version-per-import T25 rule). Page IDs are still
//! generated independently of content -- the fingerprint is
//! the import path's reuse key, never an identity. Since line
//! C (audit S5) the import also writes each slide's content
//! straight into the canonical content record, so the
//! assertions below read the canonical
//! `module_page_contents` table. (The legacy `pages`
//! table retired in retire batch 5.)
//!
//! The deck is generated in-file (the file-layer scaffold's
//! minimal-deck pattern): two slides carrying the exact same
//! text, hence the exact same slide XML and fingerprint.

mod common;

use common::{deck_bytes, deck_bytes_multi, temp_root};

use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::path::Path;

const SAME_TEXT: &str = "同一页内容在一次导入中出现两次也必须各自成页";


fn version_kind(root: &Path, version_id: &str) -> String {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT kind FROM module_versions WHERE id=?1",
        params![version_id],
        |r| r.get(0),
    )
    .unwrap()
}

fn version_number(root: &Path, version_id: &str) -> Option<String> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT number FROM module_versions WHERE id=?1",
        params![version_id],
        |r| r.get(0),
    )
    .unwrap()
}

/// The fingerprints recorded in the canonical content records
/// of the given page entities (one entry per record found).
fn canonical_fingerprints(root: &Path, ids: &HashSet<&str>) -> Vec<String> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT page_id, fingerprint FROM module_page_contents")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>()
        .unwrap()
        .into_iter()
        .filter(|(id, _)| ids.contains(id.as_str()))
        .map(|(_, fp)| fp)
        .collect()
}

fn page_ids_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

#[test]
fn canonical_import_gives_identical_slides_one_entity_two_references() {
    let root = temp_root("dup");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    let bytes = deck_bytes_multi(&[SAME_TEXT, SAME_TEXT]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);
    // Line UJ (ruling 2026-12-06): the import is born
    // formal with the module's first formal number.
    assert_eq!(version_kind(&root, &version.id), "formal");
    assert_eq!(version_number(&root, &version.id).as_deref(), Some("1.0.0"));
    assert_eq!(version.kind, VersionKind::Formal);
    assert_eq!(version.number.as_deref(), Some("1.0.0"));

    // One entity, two independent references (design V2
    // §1.2.1): the second identical slide reuses the entity
    // the first one created inside the same commit.
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(
        pages[0].id, pages[1].id,
        "identical slides in one deck must share one page entity (fingerprint reuse)"
    );
    assert_ne!(pages[0].reference_id, pages[1].reference_id);
    assert_eq!(pages[0].position, 0);
    assert_eq!(pages[1].position, 1);
    assert_eq!(pages[0].reference_count, 2);

    // DB final state (line C): exactly ONE canonical
    // content record backs the shared entity.
    let ids: HashSet<&str> = pages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 1);
    let fps = canonical_fingerprints(&root, &ids);
    assert_eq!(fps.len(), 1, "the shared entity has exactly one content record");
    assert!(!fps[0].is_empty(), "the record carries the slide fingerprint");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn canonical_reimport_reuses_the_same_formal_version() {
    let root = temp_root("twice");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    // Two distinct pages: the whole-group reuse below is a
    // page-SET match, not the identical-slide entity share
    // the sibling test pins.
    let bytes = deck_bytes(&["甲页", "乙页"], None);
    let (first, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    let (second, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(
        first.id, second.id,
        "an identical reimport reuses the standing formal version (9133ee54 dedup)"
    );
    // Line UJ: the import is born formal; the identical
    // reimport takes no new formal number.
    assert_eq!(version_kind(&root, &first.id), "formal");
    assert_eq!(version_number(&root, &first.id).as_deref(), Some("1.0.0"));
    assert_eq!(
        store.list_module_versions(&module.id).unwrap().len(),
        1,
        "the reimport minted no second version"
    );

    // The entity set is the first import's, shared as-is.
    let ids_first: HashSet<String> = page_ids_of(&store, &first.id).into_iter().collect();
    let ids_second: HashSet<String> = page_ids_of(&store, &second.id).into_iter().collect();
    assert_eq!(ids_first.len(), 2, "two distinct slides are two entities");
    assert_eq!(
        ids_first, ids_second,
        "the second import must reuse the first import's page entities"
    );

    // DB final state (line C): one canonical content record
    // per entity backs the reused version -- nothing was
    // duplicated across the two imports.
    let all: HashSet<&str> = ids_first.iter().map(|s| s.as_str()).collect();
    assert_eq!(canonical_fingerprints(&root, &all).len(), 2);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn changed_page_into_same_module_takes_new_number_and_shares_unchanged_entity() {
    // Ruling 2026-12-21: content change imported into the
    // same module is a new formal version (Minor bump);
    // the unchanged page keeps its entity identity across
    // the versions (fingerprint reuse is per page, the
    // whole-group reuse above is per page set).
    let root = temp_root("changed-page");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    let (first, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck_bytes(&["甲", "乙"], None), Some("zh"))
        .unwrap();
    assert_eq!(first.number.as_deref(), Some("1.0.0"));
    let first_pages = page_ids_of(&store, &first.id);
    assert_eq!(first_pages.len(), 2);

    let (second, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck_bytes(&["甲", "丙"], None), Some("zh"))
        .unwrap();
    assert_ne!(second.id, first.id, "changed content is a new version");
    assert_eq!(second.number.as_deref(), Some("1.1.0"));
    assert_eq!(store.list_module_versions(&module.id).unwrap().len(), 2);
    let second_pages = page_ids_of(&store, &second.id);
    assert_eq!(second_pages.len(), 2);
    assert_eq!(
        second_pages[0], first_pages[0],
        "the unchanged 甲 page is the same entity in both versions"
    );
    assert_ne!(second_pages[1], first_pages[1], "丙 is a new entity, not 乙");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn superset_into_same_module_takes_new_number_without_reuse() {
    // [甲,乙] -> [甲,乙,丙] into the named module: the
    // page set grew, so the standing version is NOT reused
    // — the superset takes the next formal number whole.
    let root = temp_root("superset");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    let (first, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck_bytes(&["甲", "乙"], None), Some("zh"))
        .unwrap();
    assert_eq!(first.number.as_deref(), Some("1.0.0"));

    let (second, landed) = store
        .import_module_pptx(
            &module.id,
            "deck.pptx",
            &deck_bytes(&["甲", "乙", "丙"], None),
            Some("zh"),
        )
        .unwrap();
    assert_eq!(landed, 3);
    assert_ne!(second.id, first.id, "a superset does not reuse the subset version");
    assert_eq!(second.number.as_deref(), Some("1.1.0"));
    assert_eq!(store.list_module_versions(&module.id).unwrap().len(), 2);
    assert_eq!(page_ids_of(&store, &second.id).len(), 3);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
