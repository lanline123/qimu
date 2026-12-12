//! Canonical page content ownership (audit S5, line C; handover
//! §2.2 "the page entity contains its own content"): page content
//! bytes are owned by the canonical model — stored through the
//! shared content-addressed file store and recorded in
//! `module_page_contents` keyed by the page entity id. The legacy
//! page store retired with the old model (retire batch 5):
//! stock entities born through the import bridge once kept their
//! content in a legacy row served by a read fallback; the bridge
//! was demolished in phase 6 (line R13, ruling D8 — the bridged
//! stock is abandoned, not materialized), so a record-less
//! entity reads no content until an edit moves its content into
//! canonical ownership. All assertions judge the final DB state.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::VersionKind;
use qimu_core::pptx::Package;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::Path;


/// (content_hash, fingerprint) of the canonical content record for
/// one page entity, when the canonical model owns its content.
fn canonical_content(root: &Path, page_id: &str) -> Option<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT content_hash, fingerprint FROM module_page_contents WHERE page_id=?1",
        params![page_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

fn slide_text_of(package_bytes: &[u8]) -> String {
    let package = Package::load(package_bytes).unwrap();
    let slides = qimu_core::pptx::slides(&package).unwrap();
    assert_eq!(slides.len(), 1, "page content is a single-page package");
    let xml = package.get_text(&slides[0].part).unwrap();
    slide_text_of_xml(&xml)
}

#[test]
fn import_lands_content_in_canonical_records() {
    let root = temp_root("import");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    let bytes = deck_bytes_multi(&["第一页内容甲", "第二页内容乙"]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);

    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(pages.len(), 2);
    let mut texts = Vec::new();
    for page in &pages {
        // Every imported entity owns a canonical content record
        // whose hash matches the entity row and whose bytes are the
        // slide's single-page package.
        let (hash, fingerprint) = canonical_content(&root, &page.id)
            .expect("imported page must have a canonical content record");
        assert_eq!(hash, page.content_hash);
        assert!(!fingerprint.is_empty(), "import records the slide fingerprint");
        let content = store
            .get_module_page_content(&page.id)
            .unwrap()
            .expect("canonical content must be readable");
        assert_eq!(store.file_get(&hash).unwrap(), content);
        texts.push(slide_text_of(&content));
    }
    assert!(texts.iter().any(|t| t.contains("第一页内容甲")), "texts: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("第二页内容乙")), "texts: {texts:?}");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn canonical_content_edit_round_trips() {
    let root = temp_root("edit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("编辑模块", "").unwrap();
    let version = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let before = deck_bytes_multi(&["编辑前的内容"]);
    let page = store
        .append_module_page_content(&version.id, "zh", &before, "fp-before", "标题", "")
        .unwrap();
    let read_back = store.get_module_page_content(&page.id).unwrap().unwrap();
    assert_eq!(read_back, before);
    assert!(slide_text_of(&read_back).contains("编辑前的内容"));

    let after = deck_bytes_multi(&["编辑后的内容"]);
    let new_hash = store
        .update_module_page_content(&page.id, &after, "fp-after", "标题二", "")
        .unwrap();
    assert_ne!(new_hash, page.content_hash);
    let reread = store.get_module_page_content(&page.id).unwrap().unwrap();
    assert_eq!(reread, after, "re-reading after the edit must serve the new bytes");
    assert!(slide_text_of(&reread).contains("编辑后的内容"));

    // DB final state: the content record and the entity row agree on
    // the new hash. The fingerprint expectation is the CURRENT rule,
    // superseding the one this test was written under (line P5-1,
    // design V2 SS1.3): a content edit recomputes all three
    // fingerprints from the submitted bytes and the caller's
    // fingerprint argument -- "fp-after" here -- is ignored, so the
    // record carries the new package's own fingerprint, never the
    // placeholder the caller sent.
    let (hash, fingerprint) = canonical_content(&root, &page.id).unwrap();
    assert_eq!(hash, new_hash);
    let expected_fp = qimu_core::pptx::slides(&Package::load(&after).unwrap()).unwrap()[0]
        .fingerprint
        .clone();
    assert_eq!(fingerprint, expected_fp);
    assert_ne!(fingerprint, "fp-after");
    let listed = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(listed[0].content_hash, new_hash);
    assert_eq!(listed[0].title, "标题二");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn shared_entity_edit_is_visible_from_every_reference() {
    let root = temp_root("shared");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("共享模块", "").unwrap();
    let first = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let second = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let original = deck_bytes_multi(&["共享页原文"]);
    let page = store
        .append_module_page_content(&first.id, "zh", &original, "fp-shared", "共享页", "")
        .unwrap();
    // A second version references the same global entity (§6.1:
    // referencing never clones the entity or its content).
    let placed = store
        .reference_module_page(&second.id, "zh", &page.id)
        .unwrap();
    assert_eq!(placed.id, page.id);
    assert_ne!(placed.reference_id, page.reference_id);

    let edited = deck_bytes_multi(&["共享页改后"]);
    store
        .update_module_page_content(&page.id, &edited, "fp-shared-2", "共享页", "")
        .unwrap();

    // One entity, one content: the read through the entity serves
    // the new bytes, and both placements report the new hash.
    let content = store.get_module_page_content(&page.id).unwrap().unwrap();
    assert_eq!(content, edited);
    for version_id in [&first.id, &second.id] {
        let listed = store.list_module_pages(version_id, "zh").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, page.id);
        assert_eq!(listed[0].content_hash, store.file_put(&edited).unwrap());
    }
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn bridged_stock_is_abandoned_until_an_edit_moves_it_to_canonical() {
    let root = temp_root("stock");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("存量模块", "").unwrap();
    let version = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    // Build a record-less stock entity: a canonical page
    // entity with no canonical content record (the shape
    // the pre-line-C import bridge left behind; its legacy
    // page row retired with the old page store in retire
    // batch 5). Raw rows: a canonical page first (to stand
    // the language group up), then the record-less entity
    // and its reference.
    let stock = deck_bytes_multi(&["存量页内容"]);
    let legacy_id = "pg-stock-legacy".to_string();
    let legacy_hash = store.file_put(&stock).unwrap();
    let anchor = store
        .append_module_page_content(&version.id, "zh", &stock, "fp-anchor", "锚点页", "")
        .unwrap();
    {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        let group_id: String = conn
            .query_row(
                "SELECT group_id FROM module_page_references WHERE page_id=?1",
                params![anchor.id],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
             VALUES(?1,?2,'存量页','',1,1)",
            params![legacy_id, legacy_hash],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
             VALUES('pref-bridged-stock',?1,?2,1,1,'auto')",
            params![group_id, legacy_id],
        )
        .unwrap();
    }
    assert!(
        canonical_content(&root, &legacy_id).is_none(),
        "a bridged stock entity has no canonical content record"
    );
    // The entity and its reference survive; only the content is
    // abandoned.
    let listed = store.list_module_pages(&version.id, "zh").unwrap();
    assert!(listed.iter().any(|p| p.id == legacy_id));

    // With the bridge demolished (ruling D8), the read path no
    // longer reaches the legacy row: the stock content reads as
    // absent, and no canonical record is fabricated by reading.
    assert_eq!(store.get_module_page_content(&legacy_id).unwrap(), None);
    assert!(canonical_content(&root, &legacy_id).is_none());

    // Editing moves the entity's content into canonical ownership.
    let edited = deck_bytes_multi(&["存量页改归 canonical"]);
    store
        .update_module_page_content(&legacy_id, &edited, "", "存量页", "")
        .unwrap();
    let (hash, _) = canonical_content(&root, &legacy_id)
        .expect("after an edit the content must be canonical-owned");
    assert_eq!(store.file_get(&hash).unwrap(), edited);
    assert_eq!(
        store.get_module_page_content(&legacy_id).unwrap().unwrap(),
        edited
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Slide-text extraction for assertions on generated decks
// (the deck scaffold itself lives in tests/common).
// ---------------------------------------------------------------------

fn slide_text_of_xml(xml: &str) -> String {
    // The scaffold slides carry exactly one <a:t> run; extract it
    // without pulling the crate's text module into the test.
    let start = xml.find("<a:t>").map(|i| i + 5).unwrap_or(0);
    let end = xml[start..].find("</a:t>").map(|i| start + i).unwrap_or(xml.len());
    xml[start..end].to_string()
}
