//! Canonical PPTX import fingerprint reuse (fingerprint port
//! design §1, design V2 §1.1/§1.2 -- line P5-1, reversing the
//! line-B behaviour this file used to pin): the import path
//! looks every slide up by its exact content fingerprint and
//! REUSES the live entity behind a hit. Two content-identical
//! slides in one deck land as ONE page entity with two
//! independent references, and importing the same deck twice
//! creates a second independent formal version whose references point
//! at the first import's entity set. Page IDs are still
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

use common::{deck_bytes_multi, temp_root};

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
fn canonical_reimport_creates_second_formal_version_sharing_entities() {
    let root = temp_root("twice");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    let bytes = deck_bytes_multi(&[SAME_TEXT, SAME_TEXT]);
    let (first, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    let (second, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_ne!(
        first.id, second.id,
        "every import creates a fresh version (T25)"
    );
    // Line UJ: both imports are born formal; the second
    // takes the module's next formal number.
    assert_eq!(version_kind(&root, &first.id), "formal");
    assert_eq!(version_kind(&root, &second.id), "formal");
    assert_eq!(version_number(&root, &first.id).as_deref(), Some("1.0.0"));
    assert_eq!(version_number(&root, &second.id).as_deref(), Some("1.1.0"));

    // The container rule is unchanged (a fresh version per
    // import), but the entity set is shared: the second
    // version's references point at the first import's entity.
    let ids_first: HashSet<String> = page_ids_of(&store, &first.id).into_iter().collect();
    let ids_second: HashSet<String> = page_ids_of(&store, &second.id).into_iter().collect();
    assert_eq!(ids_first.len(), 1, "the deck's two identical slides are one entity");
    assert_eq!(
        ids_first, ids_second,
        "the second import must reuse the first import's page entities"
    );

    // DB final state (line C): one canonical content record
    // backs both versions -- nothing was duplicated across
    // the two imports.
    let all: HashSet<&str> = ids_first.iter().map(|s| s.as_str()).collect();
    assert_eq!(canonical_fingerprints(&root, &all).len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
