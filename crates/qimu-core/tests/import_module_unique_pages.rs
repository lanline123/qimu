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
//! straight into the canonical content record: no legacy page
//! row is created at all, so the assertions below read the
//! canonical `module_page_contents` table and require the
//! legacy `pages` table to stay empty.
//!
//! The deck is generated in-file (the file-layer scaffold's
//! minimal-deck pattern): two slides carrying the exact same
//! text, hence the exact same slide XML and fingerprint.

use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SAME_TEXT: &str = "同一页内容在一次导入中出现两次也必须各自成页";

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-modimp-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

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

/// All ids in the legacy page store.
fn legacy_pages(root: &Path) -> Vec<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn.prepare("SELECT id, fp FROM pages").unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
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

    // DB final state (line C): the legacy page store stays
    // completely empty, and exactly ONE canonical content
    // record backs the shared entity.
    let ids: HashSet<&str> = pages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        legacy_pages(&root).len(),
        0,
        "canonical import must not create legacy page rows"
    );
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
    // backs both versions -- nothing was duplicated across the
    // two imports -- and the legacy page store is still empty.
    assert_eq!(legacy_pages(&root).len(), 0);
    let all: HashSet<&str> = ids_first.iter().map(|s| s.as_str()).collect();
    assert_eq!(canonical_fingerprints(&root, &all).len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal one-slide deck, generated (the file-layer scaffold's
// pattern: stored-zip entries, hand-written parts).
// ---------------------------------------------------------------------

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
