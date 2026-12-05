//! Canonical PPTX import speaker-notes carriage (line N1,
//! phase-5 prerequisite gap found by the line-V import audit):
//! the legacy chain reads each slide's speaker notes
//! (`text::notes_text`) and stores them with the version, but
//! the canonical chain used to drop them. Now
//! `import_module_pptx` records every slide's notes on the page
//! entity's canonical content record (`module_page_contents`),
//! judged here on the final DB state: a slide with notes lands
//! with its notes in place, a slide without notes imports
//! cleanly with empty notes, and the notes never feed the
//! language decision (that keeps reading the slide's own text).

use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-modnotes-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// The notes recorded in the canonical content records, keyed by
/// page id, read straight from the DB file.
fn db_notes(root: &Path) -> Vec<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT page_id, notes_text FROM module_page_contents")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
}

fn legacy_page_count(root: &Path) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row("SELECT COUNT(*) FROM pages", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn canonical_import_records_speaker_notes_per_page() {
    let root = temp_root("notes");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("讲稿模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[
        ("第一页标题", Some(vec!["第一段讲稿", "第二段讲稿"])),
        ("第二页标题", None),
    ]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);

    // The pages read carries the notes per page, in deck order.
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].notes_text, "第一段讲稿\n第二段讲稿");
    assert_eq!(
        pages[1].notes_text, "",
        "a slide without notes imports with empty notes, not an error"
    );

    // DB final state: the notes live on each entity's canonical
    // content record, and the Store read entry agrees.
    let recorded: std::collections::HashMap<String, String> =
        db_notes(&root).into_iter().collect();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded.get(&pages[0].id).map(String::as_str),
        Some("第一段讲稿\n第二段讲稿")
    );
    assert_eq!(recorded.get(&pages[1].id).map(String::as_str), Some(""));
    assert_eq!(
        store
            .get_module_page_notes_text(&pages[0].id)
            .unwrap()
            .as_deref(),
        Some("第一段讲稿\n第二段讲稿")
    );
    assert_eq!(
        legacy_page_count(&root),
        0,
        "canonical import must not create legacy page rows"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn canonical_import_without_any_notes_keeps_notes_empty() {
    let root = temp_root("plain");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("无讲稿模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[("只有标题", None), ("第二页", None)]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert!(pages.iter().all(|p| p.notes_text.is_empty()));
    assert!(db_notes(&root).iter().all(|(_, n)| n.is_empty()));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_do_not_feed_the_import_language_decision() {
    // The language decision reads the slide's own full text only.
    // A Chinese deck whose notes are long English prose must
    // still land in the Chinese group, notes intact.
    let root = temp_root("lang");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("语言判定模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[(
        "中文标题页内容",
        Some(vec![
            "This speaker note is written entirely in English",
            "and it is long enough to dominate any naive text vote",
        ]),
    )]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, None)
        .unwrap();
    assert_eq!(imported, 1);
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(
        pages.len(),
        1,
        "the deck must resolve to the Chinese group from its slide text"
    );
    assert!(pages[0].notes_text.starts_with("This speaker note"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal deck with optional per-slide notes parts, generated
// (the file-layer scaffold's pattern: stored-zip entries,
// hand-written parts), extended from the import test scaffold
// with notesSlide parts wired through the slide rels.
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
