//! Import language re-detection regression coverage (user
//! ruling 2026-12-03): re-importing a deck re-runs language
//! detection over pages the library already holds, but the
//! only change it may make is an upgrade — a page still
//! standing at the default language (Chinese) whose text
//! now confidently detects as a configured foreign language
//! takes that language for the birth version the re-import
//! lands. A page carrying any non-default mark is never
//! re-decided.
//!
//! The deck is generated in-file (the file-layer scaffold's
//! minimal-deck pattern): one slide whose only text is a
//! plainly English sentence, so detection has exactly one
//! possible verdict. The language list is steered through
//! the `languages` setting: the first import runs with
//! English not yet on the list, which is how a stock page
//! comes to stand at the default with no mark at all.

use qimu_core::import::ImportBlockSpec;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const EN_TEXT: &str =
    "This is an English slide describing the whole plan and the results in detail";
const ZH_TEXT: &str = "这一页是中文内容，介绍整体计划与结果说明，供填充页面使用";

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-relang-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn set_languages(store: &Store, names: &[&str]) {
    store
        .set_setting("languages", &serde_json::to_string(&names).unwrap())
        .unwrap();
}

fn version_lang(root: &Path, version_id: &str) -> String {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT lang FROM versions WHERE id=?1",
        params![version_id],
        |r| r.get(0),
    )
    .unwrap()
}

/// Drive one lazy import (the funnel every import channel
/// shares) to completion and return the opened face: its
/// pages' wrapper version ids are the birth versions this
/// import landed.
fn lazy_import_all(store: &Store, bytes: &[u8]) -> qimu_core::import::LazyOpened {
    let opened = store
        .lazy_open("deck.pptx", bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    for i in 0..opened.slide_count {
        store.lazy_split_page(&opened.pending_id, i).unwrap();
    }
    opened
}

#[test]
fn stock_default_page_upgrades_on_reimport_lazy() {
    let root = temp_root("lazy");
    let store = Store::open(&root).unwrap();
    let bytes = deck_bytes(EN_TEXT);
    // English is not on the list yet: the page lands at the
    // default, unmarked — the stock state the ruling heals.
    set_languages(&store, &["中文"]);
    let first = lazy_import_all(&store, &bytes);
    assert_eq!(version_lang(&root, &first.pages[0].version_id), "zh");
    // English joins the list; the same deck re-imports and
    // the page's new birth version takes the detected
    // language.
    set_languages(&store, &["中文", "英语", "日语"]);
    let second = lazy_import_all(&store, &bytes);
    assert_eq!(version_lang(&root, &second.pages[0].version_id), "en");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn stock_default_page_upgrades_on_reimport_staged_and_counts() {
    let root = temp_root("staged");
    let store = Store::open(&root).unwrap();
    let bytes = deck_bytes(EN_TEXT);
    set_languages(&store, &["中文"]);
    let first = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert!(first.lang_marks.is_empty());
    assert_eq!(version_lang(&root, &first.units[0].version_id), "zh");
    set_languages(&store, &["中文", "英语", "日语"]);
    let second = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    // The upgrade lands on the new birth version AND the
    // completion count reports the correction.
    assert_eq!(version_lang(&root, &second.units[0].version_id), "en");
    assert_eq!(second.lang_marks, vec![("英语".to_string(), 1)]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn marked_page_is_never_redecided() {
    let root = temp_root("marked");
    let store = Store::open(&root).unwrap();
    let bytes = deck_bytes(EN_TEXT);
    set_languages(&store, &["中文", "英语", "日语"]);
    let first = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert_eq!(version_lang(&root, &first.units[0].version_id), "en");
    // A human marks the page's version Japanese.
    store
        .set_version_language(&first.units[0].version_id, "ja")
        .unwrap();
    // Re-import: the import does not re-decide the page —
    // no mark is applied, the new wrapper takes the standing
    // base resolution, and the human's mark is untouched.
    let second = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert!(second.lang_marks.is_empty());
    assert_eq!(version_lang(&root, &second.units[0].version_id), "zh");
    assert_eq!(version_lang(&root, &first.units[0].version_id), "ja");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn chinese_standing_upgrades_because_no_provenance_exists() {
    // The disclosed edge of the ruling: the data model
    // keeps no provenance for a version's language, so a
    // Chinese mark set BY HAND is indistinguishable from
    // the never-marked default — a page a human deliberately
    // marked Chinese (here: marked English, then marked
    // back) still upgrades on re-import. This test pins
    // that behavior as the accepted caliber, not an
    // accident.
    let root = temp_root("zhmark");
    let store = Store::open(&root).unwrap();
    let bytes = deck_bytes(EN_TEXT);
    set_languages(&store, &["中文"]);
    let first = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert_eq!(version_lang(&root, &first.units[0].version_id), "zh");
    set_languages(&store, &["中文", "英语", "日语"]);
    store
        .set_version_language(&first.units[0].version_id, "en")
        .unwrap();
    store
        .set_version_language(&first.units[0].version_id, "zh")
        .unwrap();
    let second = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert_eq!(version_lang(&root, &second.units[0].version_id), "en");
    assert_eq!(second.lang_marks, vec![("英语".to_string(), 1)]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

/// The head entries of an index, read back typed.
fn head_entries(store: &Store, index_id: &str) -> Vec<qimu_core::IndexEntry> {
    let head = store.branch_head(index_id, "main").unwrap().unwrap();
    store.get_commit(&head).unwrap().entries
}

fn locked_version(entry: &qimu_core::IndexEntry) -> String {
    match &entry.policy {
        qimu_core::EntryPolicy::Locked { version_id } => version_id.0.clone(),
        other => panic!("expected a locked entry, got {other:?}"),
    }
}

#[test]
fn upgrade_also_stamps_the_home_version_and_the_index_pins_it() {
    // The two halves of the 2026-12-03 rulings share one
    // resolver (importpinfix): the English page already
    // lives in a folded multi-page block when it is
    // re-imported, so the re-check upgrade must land on
    // THAT block's version too — the version the new
    // import's index pins — not only on the fresh wrapper.
    // Otherwise the index would go on reading the page at
    // Chinese while the page wall reads it in English.
    let root = temp_root("home");
    let store = Store::open(&root).unwrap();
    // English unlisted: the page lands in the folded
    // block at the default, unmarked.
    set_languages(&store, &["中文"]);
    let folded = store
        .import_blocks(
            "b.pptx",
            &deck_bytes_multi(&[EN_TEXT, ZH_TEXT]),
            None,
            "g1",
            "tester",
            Some(vec![ImportBlockSpec {
                name: "全稿".into(),
                pages: vec![0, 1],
                form: None,
                lang: None,
            }]),
            None,
            None,
            false,
        )
        .unwrap();
    assert_eq!(folded.units.len(), 1);
    let home_unit = folded.units[0].unit_id.clone();
    let home_version = folded.units[0].version_id.clone();
    assert_eq!(version_lang(&root, &home_version), "zh");
    // English joins the list; the page re-imports alone.
    set_languages(&store, &["中文", "英语", "日语"]);
    let second = store
        .import_blocks("c.pptx", &deck_bytes(EN_TEXT), None, "g1", "tester", None, None, None, true)
        .unwrap();
    // The wrapper takes the upgrade (the standing half)…
    assert_eq!(version_lang(&root, &second.units[0].version_id), "en");
    // …and so does the home version in the folded block.
    assert_eq!(version_lang(&root, &home_version), "en");
    assert_eq!(second.lang_marks, vec![("英语".to_string(), 1)]);
    // The re-import's index pins the home version, not
    // the wrapper it just landed.
    let entries = head_entries(&store, second.index_id.as_deref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), home_version);
    assert_eq!(entries[0].unit_id.0, home_unit);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn explicit_deck_language_suppresses_the_recheck() {
    let root = temp_root("explicit");
    let store = Store::open(&root).unwrap();
    let bytes = deck_bytes(EN_TEXT);
    set_languages(&store, &["中文"]);
    let first = store
        .import_blocks("deck.pptx", &bytes, None, "g1", "tester", None, None, None, true)
        .unwrap();
    assert_eq!(version_lang(&root, &first.units[0].version_id), "zh");
    set_languages(&store, &["中文", "英语", "日语"]);
    // Re-import under an explicit deck language: a human
    // choice outranks the detector, as on the fresh path.
    let second = store
        .import_blocks(
            "deck.pptx",
            &bytes,
            None,
            "g1",
            "tester",
            None,
            Some("zh"),
            None,
            true,
        )
        .unwrap();
    assert!(second.lang_marks.is_empty());
    assert_eq!(version_lang(&root, &second.units[0].version_id), "zh");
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

fn deck_bytes(text: &str) -> Vec<u8> {
    let ct = "\
        <?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
        <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
        <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
        <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
        <Override PartName=\"/ppt/slides/slide1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>\
        <Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
        <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
        <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
        </Types>"
        .to_string();
    let pres = "\
        <?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
        <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
        xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
        <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
        <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId2\"/></p:sldIdLst>\
        <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        .to_string();
    let slide = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
         <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sld>"
    );
    let parts: Vec<(String, String)> = vec![
        ("[Content_Types].xml".into(), ct),
        (
            "_rels/.rels".into(),
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]),
        ),
        ("ppt/presentation.xml".into(), pres),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            rels_xml(&[
                ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
                ("rId2", "slide", "slides/slide1.xml"),
            ]),
        ),
        ("ppt/slides/slide1.xml".into(), slide),
        (
            "ppt/slides/_rels/slide1.xml.rels".into(),
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .into(),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .into(),
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]),
        ),
        (
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>".into(),
        ),
    ];
    let entries: Vec<(String, Vec<u8>)> = parts
        .into_iter()
        .map(|(n, c)| (n, c.into_bytes()))
        .collect();
    build_zip(&entries)
}
