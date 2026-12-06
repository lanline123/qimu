//! Canonical import fingerprint reuse, acceptance (line
//! P5-1, design V2 §7 P5-1 checklist): cross-import partial
//! reuse, multi-hit earliest-entity choice, fingerprint
//! freshness on the content-edit and notes-edit chains,
//! snapshot fingerprint carriage, and file-GC consistency
//! for canonical content. All judged on the final DB state.
//!
//! The deck scaffold is copied from
//! tests/import_module_notes.rs (generated minimal decks
//! with optional per-slide notes parts).

use qimu_core::module_model::VersionKind;
use qimu_core::pptx::{slides, Package};
use qimu_core::store::{page_loose_fp, page_text_fp, Store};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-fp-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// (content_hash, fingerprint, text_fp, loose_fp) of one
/// entity's canonical content record, read straight from the
/// DB file.
fn db_record(root: &Path, page_id: &str) -> (String, String, String, String) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT content_hash, fingerprint, text_fp, loose_fp FROM module_page_contents WHERE page_id=?1",
        params![page_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

fn db_content_record_count(root: &Path) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row("SELECT COUNT(*) FROM module_page_contents", [], |r| r.get(0))
        .unwrap()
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
fn mixed_deck_partially_reuses_entities_across_imports() {
    let root = temp_root("mixed");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck1 = deck_bytes_with_notes(&[("甲页", None), ("乙页", None)]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "d1.pptx", &deck1, Some("zh"))
        .unwrap();
    let deck2 = deck_bytes_with_notes(&[("甲页", None), ("丙页", None)]);
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "d2.pptx", &deck2, Some("zh"))
        .unwrap();

    let ids1 = page_ids_of(&store, &v1.id);
    let ids2 = page_ids_of(&store, &v2.id);
    assert_eq!(ids1.len(), 2);
    assert_eq!(ids2.len(), 2);
    assert_eq!(ids1[0], ids2[0], "the shared slide reuses the first import's entity");
    assert_ne!(ids1[1], ids2[1], "the differing slides stay distinct entities");
    assert_eq!(
        db_content_record_count(&root),
        3,
        "three distinct pages exist across the two imports, not four"
    );
    let pages2 = store.list_module_pages(&v2.id, "zh").unwrap();
    assert_eq!(pages2[0].reference_count, 2, "the shared entity is referenced by both imported versions");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fingerprint_hit_with_multiple_stock_entities_takes_the_earliest() {
    let root = temp_root("earliest");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("存量模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("独一页", None)]);
    let package = Package::load(&deck).unwrap();
    let fp = slides(&package).unwrap()[0].fingerprint.clone();

    // Two stock entities carrying the deck slide's fingerprint
    // (the line-B era residue): the import must pick the
    // earliest-created one and create no third.
    let mut stock_ids = Vec::new();
    for _ in 0..2 {
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        let page = store
            .append_module_page_content_with_notes(&draft.id, "zh", &deck, &fp, "独一页", "", "")
            .unwrap();
        stock_ids.push(page.id);
    }
    let expected = {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.query_row(
            "SELECT id FROM module_pages WHERE id IN (?1, ?2) ORDER BY created_ms ASC, id ASC LIMIT 1",
            params![stock_ids[0], stock_ids[1]],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };

    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    assert_eq!(imported, 1);
    let ids = page_ids_of(&store, &version.id);
    assert_eq!(ids, vec![expected], "the earliest stock entity is the reuse target");
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let same_fp: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM module_page_contents WHERE fingerprint=?1",
            params![fp],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(same_fp, 2, "no third entity was created for the known fingerprint");
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn content_edit_recomputes_all_three_fingerprints() {
    let root = temp_root("edit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("编辑模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("原页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);
    assert!(!fp_before.is_empty());

    // The client sends NO fingerprint: the stored fingerprints
    // must still be recomputed from the new bytes (design V2
    // §1.3 -- an empty client fingerprint must not leave the
    // old values standing).
    let new_bytes = deck_bytes_with_notes(&[("改后页", None)]);
    store
        .update_module_page_content(&page_id, &new_bytes, "", "改后页", "")
        .unwrap();
    let (_, fp, tfp, lfp) = db_record(&root, &page_id);
    let expected_fp = slides(&Package::load(&new_bytes).unwrap()).unwrap()[0]
        .fingerprint
        .clone();
    assert_eq!(fp, expected_fp);
    assert_ne!(fp, fp_before);
    assert_eq!(tfp, page_text_fp(&new_bytes));
    assert_eq!(lfp, page_loose_fp(&new_bytes));
    assert!(!tfp.is_empty() && !lfp.is_empty());

    // A WRONG non-empty client fingerprint is likewise not
    // trusted: editing back to the original bytes restores the
    // original fingerprint, not the caller's claim.
    store
        .update_module_page_content(&page_id, &deck, "bogus-client-fingerprint", "原页", "")
        .unwrap();
    let (_, fp_back, _, _) = db_record(&root, &page_id);
    assert_eq!(fp_back, fp_before);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_edit_rebuilds_package_and_recomputes_fingerprints() {
    let root = temp_root("notes");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("讲稿模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("讲稿页", Some(vec!["旧讲稿"]))]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);

    assert!(store.set_module_page_notes_text(&page_id, "新讲稿").unwrap());
    assert_eq!(
        store.get_module_page_notes_text(&page_id).unwrap().as_deref(),
        Some("新讲稿")
    );
    // The stored package itself carries the new notes, and the
    // recorded fingerprints describe the rebuilt package
    // (design V2 §1.4: notes are part of the content identity).
    let stored = store.get_module_page_content(&page_id).unwrap().unwrap();
    let package = Package::load(&stored).unwrap();
    let slide = slides(&package).unwrap()[0].clone();
    assert_eq!(qimu_core::text::notes_text(&package, &slide.part), "新讲稿");
    let (_, fp, tfp, lfp) = db_record(&root, &page_id);
    assert_eq!(fp, slide.fingerprint, "the record fingerprint matches the rebuilt package");
    assert_ne!(fp, fp_before, "changing the notes changes the fingerprint");
    assert_eq!(tfp, page_text_fp(&stored));
    assert_eq!(lfp, page_loose_fp(&stored));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_created_on_a_noteless_slide_rebuild_and_recompute() {
    let root = temp_root("notesnew");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("新建讲稿模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("无讲稿页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);

    assert!(store.set_module_page_notes_text(&page_id, "后加讲稿").unwrap());
    let stored = store.get_module_page_content(&page_id).unwrap().unwrap();
    let package = Package::load(&stored).unwrap();
    let slide = slides(&package).unwrap()[0].clone();
    assert_eq!(
        qimu_core::text::notes_text(&package, &slide.part),
        "后加讲稿",
        "the created notes page is readable through the normal notes path"
    );
    let (_, fp, _, _) = db_record(&root, &page_id);
    assert_eq!(fp, slide.fingerprint);
    assert_ne!(fp, fp_before);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn snapshot_restore_writes_back_fingerprints() {
    let root = temp_root("snap");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("快照模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("快照页", Some(vec!["快照讲稿"]))]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    let page = &pages[0];
    let (_, fp, tfp, lfp) = db_record(&root, &page.id);
    assert!(!fp.is_empty() && !tfp.is_empty() && !lfp.is_empty());

    let snap = store
        .snapshot_module_page_reference(&page.reference_id)
        .unwrap()
        .unwrap();
    assert_eq!(snap.fingerprint, fp);
    assert_eq!(snap.text_fp, tfp);
    assert_eq!(snap.loose_fp, lfp);

    store.delete_module_page_reference(&page.reference_id).unwrap();
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 1);
    store.restore_module_page_references(&[snap]).unwrap();
    let (_, fp2, tfp2, lfp2) = db_record(&root, &page.id);
    assert_eq!(
        (fp2, tfp2, lfp2),
        (fp, tfp, lfp),
        "the resurrected entity re-enters exact fingerprint reuse with its recorded fingerprints"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn file_gc_mark_set_covers_canonical_content_and_sweeps_true_orphans() {
    let root = temp_root("gc");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("回收模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("回收页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (content_hash, _, _, _) = db_record(&root, &page_id);

    // The GC mark set (line GC1) covers the canonical tables:
    // every live canonical content hash is referenced.
    let refs = store.referenced_file_hashes().unwrap();
    assert!(refs.contains(&content_hash));
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn.prepare("SELECT content_hash FROM module_pages").unwrap();
    let entity_hashes = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(!entity_hashes.is_empty());
    for h in &entity_hashes {
        assert!(refs.contains(h), "entity row hash {h} must be in the GC mark set");
    }
    drop(stmt);
    drop(conn);

    // A blob no row references (what a rolled-back commit or
    // an abandoned open leaves behind) is swept after the
    // grace window, while the canonical content survives.
    let stray = store.file_put(b"p51-orphan-blob").unwrap();
    let t0 = now_ms();
    store.sweep_orphan_files_at(t0).unwrap();
    assert!(store.file_get(&stray).is_ok(), "grace window protects a fresh orphan");
    let report = store
        .sweep_orphan_files_at(t0 + qimu_core::store_gc::FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert!(report.deleted >= 1, "the stray blob is collected after the grace window");
    assert!(store.file_get(&stray).is_err());
    assert!(
        store.file_get(&content_hash).is_ok(),
        "referenced canonical content is never swept"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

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
