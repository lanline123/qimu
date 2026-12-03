//! Import index pinning regression coverage (user
//! rulings 2026-12-03): when an imported deck contains a
//! page the library already holds, the deck's auto-built
//! index must pin the version — in the block the page
//! already lives in — that contains the page, NOT the
//! fresh one-page wrapper the import lands for it and NOT
//! the home block's latest version. The wrapper is a
//! duplicate block on the wall; the day it is deleted or
//! merged away, an entry pinned to it resolves to
//! nothing, while an entry pinned to the home version
//! keeps resolving.
//!
//! The home resolution's standing order (the same
//! resolver the language re-check upgrade lands on):
//! a single-page wrapper version first, then the
//! earliest created containing version; blocks deleted
//! or in the trash do not count, and neither do
//! unpublished (draft / working / recalled / rejected)
//! versions.
//!
//! Fixtures go through the real import path (the
//! file-layer tests' synthetic-deck pattern): a page
//! "already lives" somewhere because an earlier import
//! put it there.

use qimu_core::import::{ImportBlockSpec, ImportOutcome};
use qimu_core::store::Store;
use qimu_core::EntryPolicy;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const EN_TEXT: &str =
    "This is an English slide describing the whole plan and the results in detail";
const ZH_TEXT: &str = "这一页是中文内容，介绍整体计划与结果说明，供填充页面使用";

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-homepin-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    // Detection stays out of these tests entirely: the
    // pin question is language-blind, and an unlisted
    // English keeps every re-check gate shut.
    store
        .set_setting("languages", &serde_json::to_string(&["中文"]).unwrap())
        .unwrap();
    (root, store)
}

/// Import a deck folded into ONE block (a caller-supplied
/// full-deck spec), returning the block's unit.
fn import_folded(
    store: &Store,
    filename: &str,
    texts: &[&str],
) -> qimu_core::import::ImportedUnit {
    let outcome = store
        .import_blocks(
            filename,
            &deck_bytes(texts),
            None,
            "g1",
            "tester",
            Some(vec![ImportBlockSpec {
                name: "全稿".into(),
                pages: (0..texts.len()).collect(),
                form: None,
                lang: None,
            }]),
            Some("zh"),
            None,
            false,
        )
        .unwrap();
    assert_eq!(outcome.units.len(), 1, "one block must birth one unit");
    outcome.units.into_iter().next().unwrap()
}

/// Import a deck per-page (the button / paste plan),
/// returning the whole outcome.
fn import_per_page(store: &Store, filename: &str, texts: &[&str]) -> ImportOutcome {
    store
        .import_blocks(
            filename,
            &deck_bytes(texts),
            None,
            "g1",
            "tester",
            None,
            Some("zh"),
            None,
            true,
        )
        .unwrap()
}

/// The head entries of the index an import built.
fn head_entries(store: &Store, index_id: &str) -> Vec<qimu_core::IndexEntry> {
    let head = store.branch_head(index_id, "main").unwrap().unwrap();
    store.get_commit(&head).unwrap().entries
}

fn locked_version(entry: &qimu_core::IndexEntry) -> String {
    match &entry.policy {
        EntryPolicy::Locked { version_id } => version_id.0.clone(),
        other => panic!("expected a locked entry, got {other:?}"),
    }
}

#[test]
fn stock_page_entry_pins_home_block_version_and_survives_wrapper_deletion() {
    let (_root, store) = temp_store("survive");
    // The English page already lives in a folded
    // two-page block.
    let home = import_folded(&store, "b.pptx", &[EN_TEXT, ZH_TEXT]);
    // Re-importing the page alone lands a fresh wrapper…
    let outcome = import_per_page(&store, "c.pptx", &[EN_TEXT]);
    let wrapper = &outcome.units[0];
    assert_ne!(wrapper.unit_id, home.unit_id);
    // …but the deck's index pins the HOME version.
    let entries = head_entries(&store, outcome.index_id.as_deref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), home.version_id);
    assert_eq!(entries[0].unit_id.0, home.unit_id);
    assert_eq!(
        store
            .resolve_entry_version(&entries[0])
            .unwrap()
            .map(|v| v.id)
            .as_deref(),
        Some(home.version_id.as_str())
    );
    // The user tidies the duplicate wrapper away; the
    // entry must still resolve to the home version
    // (pinned to the wrapper, it would resolve to
    // nothing — the reported "index lost page 5").
    store.delete_unit_permanent(&wrapper.unit_id).unwrap();
    assert_eq!(
        store
            .resolve_entry_version(&entries[0])
            .unwrap()
            .map(|v| v.id)
            .as_deref(),
        Some(home.version_id.as_str())
    );
}

#[test]
fn single_page_wrapper_home_wins_over_earlier_multipage_block() {
    let (_root, store) = temp_store("order");
    // The page's earliest home is a multi-page block…
    let folded = import_folded(&store, "b.pptx", &[EN_TEXT, ZH_TEXT]);
    // …but a later import left it a dedicated one-page
    // wrapper, which is its canonical home.
    let first = import_per_page(&store, "c.pptx", &[EN_TEXT]);
    let wrapper = first.units[0].clone();
    // The next re-import resolves the wrapper, not the
    // older block and not the wrapper it lands itself.
    let second = import_per_page(&store, "c2.pptx", &[EN_TEXT]);
    let entries = head_entries(&store, second.index_id.as_deref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), wrapper.version_id);
    assert_ne!(locked_version(&entries[0]), folded.version_id);
    assert_ne!(locked_version(&entries[0]), second.units[0].version_id);
}

#[test]
fn trashed_blocks_are_skipped_by_home_resolution() {
    let (_root, store) = temp_store("trash");
    // The page's only home starts as a one-page wrapper…
    let first = import_per_page(&store, "c.pptx", &[EN_TEXT]);
    let wrapper = first.units[0].clone();
    // …and gains a second home in a folded block.
    let folded = import_folded(&store, "b.pptx", &[EN_TEXT, ZH_TEXT]);
    // The wrapper block goes to the trash: it must stop
    // counting as a home even though its version row
    // still stands.
    store
        .trash_add("unit", &wrapper.unit_id, "页", "", "tester")
        .unwrap();
    let second = import_per_page(&store, "c2.pptx", &[EN_TEXT]);
    let entries = head_entries(&store, second.index_id.as_deref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), folded.version_id);
}

#[test]
fn page_living_only_in_a_historical_version_pins_that_version() {
    let (_root, store) = temp_store("history");
    let bytes_b = deck_bytes(&[EN_TEXT, ZH_TEXT]);
    let home = import_folded(&store, "b.pptx", &[EN_TEXT, ZH_TEXT]);
    // The block moves on: its newest version no longer
    // holds the English page at all. (The fragment bytes
    // are a stand-in — nothing in the pin reads them; the
    // page sequence is what the resolution walks.)
    let unit = store.get_unit(&home.unit_id).unwrap();
    let v100 = store.get_version(&home.version_id).unwrap();
    let zh_info = v100.pages[1].clone();
    let v110 = store
        .insert_version_from_pages(
            &home.rendition_id,
            qimu_core::SemVer::new(1, 1, 0),
            unit.current_revision,
            "tester",
            "",
            "normal",
            &[zh_info],
            &[ZH_TEXT.to_string()],
            &[String::new()],
            Some(&bytes_b),
        )
        .unwrap();
    // Re-importing the page pins the HISTORICAL version
    // that holds it — never the block's latest.
    let outcome = import_per_page(&store, "c.pptx", &[EN_TEXT]);
    let entries = head_entries(&store, outcome.index_id.as_deref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), home.version_id);
    assert_ne!(locked_version(&entries[0]), v110.id);
    assert_eq!(
        store
            .resolve_entry_version(&entries[0])
            .unwrap()
            .map(|v| v.id)
            .as_deref(),
        Some(home.version_id.as_str())
    );
}

#[test]
fn lazy_import_pins_home_too() {
    let (_root, store) = temp_store("lazy");
    let home = import_folded(&store, "b.pptx", &[EN_TEXT, ZH_TEXT]);
    // The lazy funnel (button / paste / drop) resolves
    // the home at open and carries it on the pending
    // record to the completion that builds the index.
    let opened = store
        .lazy_open("c.pptx", &deck_bytes(&[EN_TEXT]), None, "g1", "tester", None, None, None, true)
        .unwrap();
    let alive = store
        .lazy_states()
        .unwrap()
        .iter()
        .any(|s| s.pending_id == opened.pending_id);
    if alive {
        for i in 0..opened.slide_count {
            store.lazy_split_page(&opened.pending_id, i).unwrap();
        }
    }
    let idx = store
        .list_indexes(None)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "c")
        .expect("the lazy import must build its index");
    let entries = head_entries(&store, &idx.id);
    assert_eq!(entries.len(), 1);
    assert_eq!(locked_version(&entries[0]), home.version_id);
}

// ---------------------------------------------------------------------
// Minimal synthetic deck builder (stored-zip, the
// file-layer tests' pattern), parameterized by slide
// texts.
// ---------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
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

fn slide_xml(text: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
         <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sld>"
    )
}

fn deck_bytes(texts: &[&str]) -> Vec<u8> {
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
        parts.push((
            format!("ppt/slides/slide{}.xml", i + 1),
            slide_xml(text).into_bytes(),
        ));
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
