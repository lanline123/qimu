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

use qimu_core::module_model::ModuleIndexEntry;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-sr1d-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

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

// ---------------------------------------------------------------------
// Deck scaffold (copied from tests/import_module_fingerprint_reuse.rs).
// ---------------------------------------------------------------------
// Deck scaffold (copied from tests/import_module_notes.rs).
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

/// One slide per entry: the slide's text plus, when present, its
/// speaker-notes paragraphs (each becomes one notes paragraph).
fn deck_bytes_with_notes(slides: &[(&str, Option<Vec<&str>>)]) -> Vec<u8> {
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
        if slides[i - 1].1.is_some() {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/notesSlides/notesSlide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
            ));
        }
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
    for (i, (text, notes)) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        let mut slide_rels_owned: Vec<(String, String, String)> = vec![(
            "rId1".to_string(),
            "slideLayout".to_string(),
            "../slideLayouts/slideLayout1.xml".to_string(),
        )];
        if notes.is_some() {
            slide_rels_owned.push((
                "rId2".to_string(),
                "notesSlide".to_string(),
                format!("../notesSlides/notesSlide{idx}.xml"),
            ));
        }
        let slide_rels_refs: Vec<(&str, &str, &str)> = slide_rels_owned
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&slide_rels_refs).into_bytes(),
        ));
        if let Some(paras) = notes {
            let mut body = String::new();
            for para in paras {
                body.push_str(&format!("<a:p><a:r><a:t>{para}</a:t></a:r></a:p>"));
            }
            let notes_xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:notes xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder\"/><p:cNvSpPr/>\
                 <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
                 <p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:notes>"
            );
            parts.push((
                format!("ppt/notesSlides/notesSlide{idx}.xml"),
                notes_xml.into_bytes(),
            ));
        }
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
