//! Canonical page content ownership (audit S5, line C; handover
//! §2.2 "the page entity contains its own content"): page content
//! bytes are owned by the canonical model — stored through the
//! shared content-addressed file store and recorded in
//! `module_page_contents` keyed by the page entity id. The legacy
//! page store is out of the canonical read/write path entirely:
//! stock entities born through the import bridge once kept their
//! content in a legacy row served by a read fallback; the bridge
//! was demolished in phase 6 (line R13, ruling D8 — the bridged
//! stock is abandoned, not materialized), so a record-less
//! entity reads no content until an edit moves its content into
//! canonical ownership. All assertions judge the final DB state.

use qimu_core::module_model::VersionKind;
use qimu_core::pptx::Package;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-pagecontent-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn legacy_page_count(root: &Path) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row("SELECT COUNT(*) FROM pages", [], |r| r.get(0))
        .unwrap()
}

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
fn import_lands_content_in_canonical_records_with_no_legacy_rows() {
    let root = temp_root("import");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入模块", "").unwrap();
    assert_eq!(legacy_page_count(&root), 0);
    let bytes = deck_bytes_multi(&["第一页内容甲", "第二页内容乙"]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);

    // The canonical import writes zero legacy page rows.
    assert_eq!(
        legacy_page_count(&root),
        0,
        "canonical import must not create legacy page rows (line C)"
    );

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
    // Build a stock entity exactly the way the pre-line-C import
    // bridge did: a legacy page row whose id the canonical entity
    // borrows, with no canonical content record. The bridge's
    // append API is gone (line R13), so the shape is built with
    // raw rows: a canonical page first (to stand the language
    // group up), then the borrowed-id entity and its reference.
    let stock = deck_bytes_multi(&["存量页内容"]);
    let legacy = store
        .register_page_unique("fp-stock", "存量页", "", &stock)
        .unwrap();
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
            params![legacy.id, legacy.hash],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
             VALUES('pref-bridged-stock',?1,?2,1,1,'auto')",
            params![group_id, legacy.id],
        )
        .unwrap();
    }
    assert!(
        canonical_content(&root, &legacy.id).is_none(),
        "a bridged stock entity has no canonical content record"
    );
    // The entity and its reference survive; only the content is
    // abandoned.
    let listed = store.list_module_pages(&version.id, "zh").unwrap();
    assert!(listed.iter().any(|p| p.id == legacy.id));

    // With the bridge demolished (ruling D8), the read path no
    // longer reaches the legacy row: the stock content reads as
    // absent, and no canonical record is fabricated by reading.
    assert_eq!(store.get_module_page_content(&legacy.id).unwrap(), None);
    assert!(canonical_content(&root, &legacy.id).is_none());

    // Editing moves the entity's content into canonical ownership;
    // the legacy row keeps its original hash (canonical writes
    // never touch the legacy store).
    let edited = deck_bytes_multi(&["存量页改归 canonical"]);
    store
        .update_module_page_content(&legacy.id, &edited, "", "存量页", "")
        .unwrap();
    let (hash, _) = canonical_content(&root, &legacy.id)
        .expect("after an edit the content must be canonical-owned");
    assert_eq!(store.file_get(&hash).unwrap(), edited);
    assert_eq!(
        store.get_module_page_content(&legacy.id).unwrap().unwrap(),
        edited
    );
    let legacy_after = store.get_page(&legacy.id).unwrap().unwrap();
    assert_eq!(
        legacy_after.hash, legacy.hash,
        "the legacy row must stay untouched by canonical writes"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal multi-slide deck, generated (the file-layer scaffold's
// pattern: stored-zip entries, hand-written parts) — copied from
// crates/qimu-core/tests/import_module_unique_pages.rs.
// ---------------------------------------------------------------------

fn slide_text_of_xml(xml: &str) -> String {
    // The scaffold slides carry exactly one <a:t> run; extract it
    // without pulling the crate's text module into the test.
    let start = xml.find("<a:t>").map(|i| i + 5).unwrap_or(0);
    let end = xml[start..].find("</a:t>").map(|i| start + i).unwrap_or(xml.len());
    xml[start..end].to_string()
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

/// The multi-slide sibling of `deck_bytes` (same stored-zip
/// scaffold, one slide part per text).
fn deck_bytes_multi(texts: &[&str]) -> Vec<u8> {
    let n = texts.len();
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
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{sld_ids}</p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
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
    for (i, text) in texts.iter().enumerate() {
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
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
