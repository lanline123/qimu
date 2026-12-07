//! Line YH: the module/version submission packages and the
//! local index freeze.
//!
//! The submission road takes four object kinds. Two of them
//! ride the index packager of line XM0 (its own test file
//! covers the form): the 索引 itself, and the 演示文稿 —
//! the same index named by the commit its showroom item
//! anchors, packaged by the explicit-commit form. This file
//! covers the two new forms and the freeze:
//!
//! - 模块 (no version named): the package is a one-entry
//!   format-2 package carrying the module's standing
//!   resolution (base-order walk, pin in front) WHOLE —
//!   every language group — with the single entry FROZEN
//!   (policy locked) on the carried version;
//! - 模块的某个具体版本 (a version named): the same
//!   one-entry frozen form, carrying exactly the named
//!   version; drafts, trashed versions, other modules'
//!   versions and missing objects are refused;
//! - 本地固定 (the freeze): an index packaged by the
//!   standing packager and landed back into the same store
//!   with every entry frozen — the landed index's entries
//!   are all fixed, presenting the same versions and page
//!   sequence the source resolves to, while the source
//!   index itself is never written; a follow-latest entry
//!   resolving to a version a fixed entry already pins
//!   collapses into that entry instead of colliding with
//!   its slot.

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-yh-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Import one deck into a fresh module of `store`; returns
/// (module_id, formal version id) — imports are born formal.
fn import_module(store: &mut Store, name: &str, deck: &[u8]) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let opened = store.open_module_import(deck, Some("zh"), "deck").unwrap();
    let (version, _) = store
        .commit_module_import(&module.id, &opened, deck)
        .unwrap();
    assert_eq!(version.kind, VersionKind::Formal);
    (module.id, version.id)
}

/// Land the single page of a one-slide deck into a version's
/// language group through the canonical per-page step.
fn land_single_page(store: &mut Store, version_id: &str, language: &str, deck: &[u8], notes: &str) {
    let package = qimu_core::pptx::Package::load(deck).unwrap();
    let slides = qimu_core::pptx::slides(&package).unwrap();
    assert_eq!(slides.len(), 1);
    store
        .land_page_package_into_version(version_id, language, deck, &slides[0].fingerprint, notes)
        .unwrap();
}

struct Seed {
    store: Store,
    module_a: String,
    version_a1: String,
    version_a2: String,
    draft_a: String,
    module_b: String,
    version_b: String,
}

/// Module A: formal v1 (zh two pages + en one page) and a
/// newer formal v2 (zh one page + en one page, formalized
/// from a draft), plus one standing draft. Module B: one
/// formal version, one zh page. Base order [zh, en], so the
/// standing resolution of A lands on v2 in zh.
fn seed(tag: &str) -> Seed {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    let deck_a1 = deck_bytes_with_notes(&[("甲页", Some(vec!["讲稿甲"])), ("乙页", None)]);
    let (module_a, version_a1) = import_module(&mut store, "模块甲", &deck_a1);
    let en_deck = deck_bytes_with_notes(&[("Alpha", Some(vec!["note alpha"]))]);
    land_single_page(&mut store, &version_a1, "en", &en_deck, "note alpha");
    // v2: a draft carrying one zh page and one en page,
    // formalized with a minor increment.
    let draft = store
        .create_module_version(&module_a, VersionKind::Draft, None)
        .unwrap();
    let deck_a2 = deck_bytes_with_notes(&[("新页", Some(vec!["讲稿新"]))]);
    land_single_page(&mut store, &draft.id, "zh", &deck_a2, "讲稿新");
    let en_deck2 = deck_bytes_with_notes(&[("New page", None)]);
    land_single_page(&mut store, &draft.id, "en", &en_deck2, "");
    let version_a2 = store
        .formalize_module_version(&draft.id, Increment::Minor)
        .unwrap();
    assert_eq!(version_a2.kind, VersionKind::Formal);
    let draft_a = store
        .create_module_version(&module_a, VersionKind::Draft, None)
        .unwrap()
        .id;
    let deck_b = deck_bytes_with_notes(&[("丙页", None)]);
    let (module_b, version_b) = import_module(&mut store, "模块乙", &deck_b);
    Seed {
        store,
        module_a,
        version_a1,
        version_a2: version_a2.id,
        draft_a,
        module_b,
        version_b,
    }
}

fn version_number(store: &Store, version_id: &str) -> String {
    store
        .get_module_version(version_id)
        .unwrap()
        .unwrap()
        .number
        .clone()
        .unwrap()
}

#[test]
fn module_package_carries_in_use_version_whole_and_frozen() {
    let seed = seed("module");
    let (manifest, files) = seed
        .store
        .build_module_submission_package(&seed.module_a, None)
        .unwrap();
    assert_eq!(manifest.format, 2);
    assert_eq!(manifest.index_name, "模块甲");
    assert_eq!(manifest.commit.branch, "main");
    assert_eq!(manifest.modules.len(), 1);
    assert_eq!(manifest.modules[0].id, seed.module_a);
    // The standing resolution is the newer formal version.
    assert_eq!(manifest.versions.len(), 1);
    let carried = &manifest.versions[0];
    assert_eq!(carried.id, seed.version_a2);
    assert_eq!(carried.number, version_number(&seed.store, &seed.version_a2));
    // The whole version travels: both language groups.
    let mut group_langs: Vec<&str> = carried.groups.iter().map(|g| g.language.as_str()).collect();
    group_langs.sort_unstable();
    assert_eq!(group_langs, vec!["en", "zh"]);
    // One entry, frozen on the carried version.
    assert_eq!(manifest.commit.entries.len(), 1);
    let entry = &manifest.commit.entries[0].entry;
    assert_eq!(entry.version_id, seed.version_a2);
    assert_eq!(entry.policy_json, "{\"mode\":\"locked\"}");
    assert_eq!(entry.language, "zh");
    // The file list covers exactly the hashes named.
    let mut named: HashSet<&str> = HashSet::new();
    for v in &manifest.versions {
        for g in &v.groups {
            for p in &g.pages {
                named.insert(p.content_hash.as_str());
            }
        }
    }
    let carried_hashes: HashSet<&str> = files.iter().map(|(h, _)| h.as_str()).collect();
    assert_eq!(named, carried_hashes);

    // The package lands through the standing landing and
    // presents the carried version, fixed.
    let files_map: std::collections::HashMap<String, Vec<u8>> = files.into_iter().collect();
    let landing = seed
        .store
        .land_canon_presentation(&manifest, &files_map, "g1", "tester")
        .unwrap();
    let head = seed
        .store
        .get_module_index_branch_head(&landing.index_id, "main")
        .unwrap()
        .unwrap();
    let presented = seed
        .store
        .read_canon_presentation(&landing.index_id, Some(&head), Some("zh"))
        .unwrap();
    assert_eq!(presented.index_name, "模块甲");
    assert_eq!(presented.entries.len(), 1);
    assert!(!presented.entries[0].follow_latest);
    assert_eq!(
        version_number(&seed.store, &presented.entries[0].version_id),
        version_number(&seed.store, &seed.version_a2)
    );
    let zh_a2 = seed.store.list_module_pages(&seed.version_a2, "zh").unwrap();
    let seq: Vec<String> = presented
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.fingerprint.clone())
        .collect();
    assert_eq!(seq, vec![zh_a2[0].fingerprint.clone()]);
}

#[test]
fn version_package_carries_the_named_version_and_refuses_bad_ones() {
    let seed = seed("version");
    // The named version is v1 even though v2 stands in use.
    let (manifest, _) = seed
        .store
        .build_module_submission_package(&seed.module_a, Some(&seed.version_a1))
        .unwrap();
    assert_eq!(manifest.versions.len(), 1);
    assert_eq!(manifest.versions[0].id, seed.version_a1);
    assert_eq!(
        manifest.versions[0].number,
        version_number(&seed.store, &seed.version_a1)
    );
    let mut group_langs: Vec<&str> = manifest.versions[0]
        .groups
        .iter()
        .map(|g| g.language.as_str())
        .collect();
    group_langs.sort_unstable();
    assert_eq!(group_langs, vec!["en", "zh"]);
    assert_eq!(manifest.commit.entries.len(), 1);
    let entry = &manifest.commit.entries[0].entry;
    assert_eq!(entry.version_id, seed.version_a1);
    assert_eq!(entry.policy_json, "{\"mode\":\"locked\"}");
    // Refusals: a draft, another module's version, a missing
    // version, a missing module.
    assert!(seed
        .store
        .build_module_submission_package(&seed.module_a, Some(&seed.draft_a))
        .is_err());
    assert!(seed
        .store
        .build_module_submission_package(&seed.module_b, Some(&seed.version_a1))
        .is_err());
    assert!(seed
        .store
        .build_module_submission_package(&seed.module_a, Some("ver-missing"))
        .is_err());
    assert!(seed
        .store
        .build_module_submission_package("mod-missing", None)
        .is_err());
    let _ = seed.version_b;
}

fn entry(version_id: &str, module_id: &str, mode: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: format!("{{\"mode\":\"{mode}\"}}"),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

/// The frozen copy's presentation fingerprint: (entry count,
/// all-fixed, resolved version numbers in order, page
/// fingerprint sequence).
fn presentation_shape(store: &Store, index_id: &str) -> (usize, bool, Vec<String>, Vec<String>) {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .unwrap();
    let presented = store
        .read_canon_presentation(index_id, Some(&head), Some("zh"))
        .unwrap();
    let all_fixed = presented.entries.iter().all(|e| !e.follow_latest);
    let numbers: Vec<String> = presented
        .entries
        .iter()
        .map(|e| version_number(store, &e.version_id))
        .collect();
    let seq: Vec<String> = presented
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.fingerprint.clone())
        .collect();
    (presented.entries.len(), all_fixed, numbers, seq)
}

#[test]
fn frozen_copy_freezes_every_entry_and_leaves_the_source_alone() {
    let mut seed = seed("freeze");
    let index = seed
        .store
        .create_module_index_in_group("待固定索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(&seed.version_a2, &seed.module_a, "latest", "e-a-latest"),
        entry(&seed.version_b, &seed.module_b, "locked", "e-b-fixed"),
    ];
    let source_commit = seed
        .store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    let source_head_before = seed
        .store
        .get_module_index_branch_head(&index.id, "main")
        .unwrap()
        .unwrap();
    assert_eq!(source_head_before, source_commit);
    let (_, source_all_fixed, source_numbers, source_seq) = presentation_shape(&seed.store, &index.id);
    assert!(!source_all_fixed);

    let landing = seed
        .store
        .land_module_index_frozen_copy(&index.id, None, "g1", "tester")
        .unwrap();
    assert_ne!(landing.index_id, index.id);

    // The frozen copy: every entry fixed, the same versions
    // and the same page sequence the source resolves to.
    let (count, all_fixed, numbers, seq) = presentation_shape(&seed.store, &landing.index_id);
    assert_eq!(count, 2);
    assert!(all_fixed);
    assert_eq!(numbers, source_numbers);
    assert_eq!(seq, source_seq);

    // The source index is untouched: same head, and its
    // follow-latest entry still follows.
    let source_head_after = seed
        .store
        .get_module_index_branch_head(&index.id, "main")
        .unwrap()
        .unwrap();
    assert_eq!(source_head_after, source_commit);
    let (_, source_all_fixed_after, _, _) = presentation_shape(&seed.store, &index.id);
    assert!(!source_all_fixed_after);
}

#[test]
fn frozen_copy_collapses_latest_duplicating_a_fixed_entry() {
    let mut seed = seed("collapse");
    let index = seed
        .store
        .create_module_index_in_group("同版双条目索引", "g1", "")
        .unwrap();
    // Follow-latest on A resolves to v2; a fixed entry pins
    // the same v2. Freezing the latest entry onto v2 would
    // collide with the fixed entry's slot, so the frozen
    // copy keeps ONE fixed entry presenting v2.
    let entries = vec![
        entry(&seed.version_a2, &seed.module_a, "latest", "e-a-latest"),
        entry(&seed.version_a2, &seed.module_a, "locked", "e-a-fixed"),
    ];
    seed.store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    let landing = seed
        .store
        .land_module_index_frozen_copy(&index.id, None, "g1", "tester")
        .unwrap();
    let (count, all_fixed, numbers, _) = presentation_shape(&seed.store, &landing.index_id);
    assert_eq!(count, 1);
    assert!(all_fixed);
    assert_eq!(numbers, vec![version_number(&seed.store, &seed.version_a2)]);
}

// ---------------------------------------------------------------------
// Deck scaffold (copied from tests/canon_presentation.rs, itself
// copied from tests/showroom_paste_canonical.rs).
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
