//! Canonical counterpart of the legacy `review_marks.rs`
//! coverage (line R12): the review mark lives in the ONE
//! `version_review_marks` table keyed by version id alone,
//! and a canonical module version carries its mark through
//! the same set / get / toggle / clear store API the
//! legacy versions use (line SR2-b: the existence check
//! accepts either version model). These tests pin the
//! scenarios of the legacy suite that survive the model
//! switch, seeded through the canonical content channel:
//!
//! - the toolbar seat's toggle discipline on a module
//!   version (unmarked -> manual mark -> cleared), on a
//!   formal version and on a draft alike;
//! - the `machine` birth mark reading back, a manual set
//!   overwriting it, and an idempotent clear;
//! - rejection of an unknown source wording and of a
//!   version id that exists in neither model.
//!
//! The legacy suite's fourth scenario — the mark dying
//! with `delete_version` — has NO canonical equivalent:
//! the cascade is a step of the legacy lifecycle
//! (`store_units/lifecycle.rs`), and module-version
//! deletion / trash does not touch the mark table. That
//! asymmetry is recorded here rather than papered over;
//! the mark table's own fate belongs to the phase-6
//! table disposition (batch 7).

use qimu_core::module_model::VersionKind;
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-rmcanon-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

// ---------------------------------------------------------------------
// Minimal synthetic deck builder (stored-zip, the file-layer
// tests' pattern), parameterized by slide texts.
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
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")])
                .into_bytes(),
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

/// One module with a one-page draft, formalized.
/// Returns (draft_version_id, formal_version_id).
fn seed_canonical_versions(store: &mut Store) -> (String, String) {
    let module = store.create_module_record("模块甲", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let bytes = deck_bytes(&["第一页"]);
    store
        .append_module_page_content_with_notes(
            &draft.id, "zh", &bytes, "fp-rmcanon-1", "第一页", "", "",
        )
        .unwrap();
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    (draft.id, formal.id)
}

#[test]
fn toggle_flips_on_canonical_module_versions() {
    let (_root, mut store) = temp_store("toggle");
    let (draft_id, formal_id) = seed_canonical_versions(&mut store);

    // Born unmarked, formal and draft alike.
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&draft_id).unwrap().is_none());

    // First flip: gains the manual mark.
    let mark = store
        .toggle_review_mark(&formal_id)
        .unwrap()
        .expect("an unmarked version gains a mark");
    assert_eq!(mark.source, "manual");
    assert!(mark.marked_ms > 0);
    assert_eq!(
        store.get_review_mark(&formal_id).unwrap().unwrap().source,
        "manual"
    );

    // Second flip: clears.
    assert!(store.toggle_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());

    // The flip works on a draft version too (the mark's
    // existence check spans both version kinds).
    let mark = store
        .toggle_review_mark(&draft_id)
        .unwrap()
        .expect("a draft version gains a mark");
    assert_eq!(mark.source, "manual");
    assert!(store.toggle_review_mark(&draft_id).unwrap().is_none());
}

#[test]
fn machine_mark_and_rejections_on_canonical_versions() {
    let (_root, mut store) = temp_store("machine");
    let (_draft_id, formal_id) = seed_canonical_versions(&mut store);

    // The translation landing's birth mark reads back.
    let mark = store.set_review_mark(&formal_id, "machine").unwrap();
    assert_eq!(mark.source, "machine");
    assert_eq!(
        store.get_review_mark(&formal_id).unwrap().unwrap().source,
        "machine"
    );

    // A human review clears even a machine mark (the
    // seat's flip does not distinguish wordings).
    assert!(store.toggle_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());

    // Unknown wordings and ids that exist in neither
    // version model are refused; clearing an unmarked
    // version is NOT an error.
    assert!(store.set_review_mark(&formal_id, "bogus").is_err());
    assert!(store.set_review_mark("no-such-version", "manual").is_err());
    assert!(store.toggle_review_mark("no-such-version").is_err());
    store.clear_review_mark(&formal_id).unwrap();
}

#[test]
fn container_marks_flip_the_container_alone() {
    // Bottom-to-top ladder (user ruling 2026-12-12): an
    // index / product mark lives on the container row and
    // flips without touching any version mark under it.
    let (_root, mut store) = temp_store("container");
    let (_draft_id, formal_id) = seed_canonical_versions(&mut store);
    let index_id = store.create_module_index("标记索引").unwrap();

    assert!(store
        .get_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());
    let mark = store
        .toggle_object_review_mark("index", &index_id)
        .unwrap()
        .unwrap();
    assert_eq!(mark.source, "manual");
    // The versions inside the index gained nothing.
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());
    assert!(store
        .toggle_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());
    assert!(store
        .get_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());

    // Unknown kinds and objects this library does not hold
    // are refused; clearing an unmarked container is fine.
    assert!(store.toggle_object_review_mark("bogus", &index_id).is_err());
    assert!(store.toggle_object_review_mark("deck", "no-such-deck").is_err());
    assert!(store
        .toggle_object_review_mark("product", "no-such-product")
        .is_err());
    store.clear_object_review_mark("index", &index_id).unwrap();
}
