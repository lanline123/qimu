//! Line XM0: the module-index submission package — an index
//! packaged as SUBMITTED for review, straight from the
//! submitter's canonical objects (module index + frozen
//! commit), in the format-2 vocabulary `land_submission`
//! consumes.
//!
//! Acceptance:
//! - the frozen set is the pin board when one exists, else
//!   the caller's commit, else the main branch head — the
//!   same pin-first selection the published face reads;
//! - each resolved version travels WHOLE: every language
//!   group it owns (unlike the fetch bundle, which carries
//!   only the presented group), pages declared by
//!   fingerprint + the SHA-256 of their bytes, the file list
//!   covering exactly the hashes the manifest names;
//! - entries keep their version slots (a follow-latest entry
//!   and a fixed entry on the same version coexist, policies
//!   verbatim), with pin-board provenance keys dropped;
//! - the package lands through the standing submission
//!   chain (stage → insert → land) and the landed index
//!   presents the same sequence, its versions still carrying
//!   every language group.

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::{Store, SubmissionRec};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-xm0-{tag}-{}-{stamp}", std::process::id()));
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

struct Source {
    store: Store,
    index_id: String,
    commit_id: String,
    module_a: String,
    version_a: String,
    version_b: String,
    en_fingerprint: String,
}

/// Module A: one formal version with a zh group (two pages,
/// the first carrying speaker notes) and an en group (one
/// page, landed through the canonical per-page step).
/// Module B: one formal version, one zh page. One index
/// presenting [A latest, A fixed, B fixed] in commit "c1";
/// `pins` freezes that commit as the pin board.
fn seed_source(tag: &str, pins: bool) -> Source {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    let deck_a = deck_bytes_with_notes(&[("甲页", Some(vec!["讲稿甲"])), ("乙页", None)]);
    let (module_a, version_a) = import_module(&mut store, "模块甲", &deck_a);
    // The en group of the SAME formal version: a single-page
    // package landed through the standing per-page step.
    let en_deck = deck_bytes_with_notes(&[("Alpha", Some(vec!["note alpha"]))]);
    let en_package = qimu_core::pptx::Package::load(&en_deck).unwrap();
    let en_slides = qimu_core::pptx::slides(&en_package).unwrap();
    assert_eq!(en_slides.len(), 1);
    let en_fingerprint = en_slides[0].fingerprint.clone();
    store
        .land_page_package_into_version(&version_a, "en", &en_deck, &en_fingerprint, "note alpha")
        .unwrap();
    let deck_b = deck_bytes_with_notes(&[("丙页", None)]);
    let (module_b, version_b) = import_module(&mut store, "模块乙", &deck_b);
    let index = store
        .create_module_index_in_group("投稿源索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(&version_a, &module_a, "latest", "e-a-latest"),
        entry(&version_a, &module_a, "locked", "e-a-fixed"),
        entry(&version_b, &module_b, "locked", "e-b-fixed"),
    ];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    if pins {
        store.set_module_index_pins(&index.id, &commit_id).unwrap();
    }
    Source {
        store,
        index_id: index.id,
        commit_id,
        module_a,
        version_a,
        version_b,
        en_fingerprint,
    }
}

#[test]
fn package_from_main_head_carries_every_language_group() {
    let src = seed_source("head", false);
    let (manifest, files) = src
        .store
        .build_module_index_submission_package(&src.index_id, None)
        .unwrap();
    assert_eq!(manifest.format, 2);
    assert_eq!(manifest.index_name, "投稿源索引");
    assert_eq!(manifest.commit.branch, "main");
    assert_eq!(manifest.commit.message, "c1");
    assert_eq!(manifest.modules.len(), 2);
    // Two distinct resolved versions; A's version is built
    // once although two entries present it.
    assert_eq!(manifest.versions.len(), 2);
    let va = manifest
        .versions
        .iter()
        .find(|v| v.id == src.version_a)
        .unwrap();
    let source_va = src
        .store
        .get_module_version(&src.version_a)
        .unwrap()
        .unwrap();
    assert_eq!(va.number, source_va.number.clone().unwrap());
    assert_eq!(va.module_id, src.module_a);
    // The whole version travels: BOTH language groups, not
    // only the zh group this read landed in.
    let group_langs: Vec<&str> = va.groups.iter().map(|g| g.language.as_str()).collect();
    assert_eq!(group_langs, vec!["en", "zh"]);
    let zh = va.groups.iter().find(|g| g.language == "zh").unwrap();
    let en = va.groups.iter().find(|g| g.language == "en").unwrap();
    assert_eq!(zh.pages.len(), 2);
    assert_eq!(en.pages.len(), 1);
    assert!(zh.pages[0].notes_text.contains("讲稿甲"));
    assert_eq!(en.pages[0].notes_text, "note alpha");
    assert_eq!(en.pages[0].fingerprint, src.en_fingerprint);
    // Declared fingerprints are the source entities' own.
    let source_zh = src.store.list_module_pages(&src.version_a, "zh").unwrap();
    let declared: Vec<&str> = zh.pages.iter().map(|p| p.fingerprint.as_str()).collect();
    let actual: Vec<&str> = source_zh.iter().map(|p| p.fingerprint.as_str()).collect();
    assert_eq!(declared, actual);
    // Entries keep their slots: follow-latest and fixed on
    // the same version coexist, policies verbatim.
    let entries = &manifest.commit.entries;
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].entry.policy_json, "{\"mode\":\"latest\"}");
    assert_eq!(entries[1].entry.policy_json, "{\"mode\":\"locked\"}");
    assert_eq!(entries[2].entry.policy_json, "{\"mode\":\"locked\"}");
    assert_eq!(entries[0].entry.version_id, src.version_a);
    assert_eq!(entries[1].entry.version_id, src.version_a);
    assert_eq!(entries[2].entry.version_id, src.version_b);
    assert!(entries.iter().all(|e| e.entry.language == "zh"));
    // Four distinct pages travel (甲/乙/Alpha/丙), each keyed
    // by the SHA-256 of its bytes, and the file list covers
    // exactly the hashes the manifest names.
    assert_eq!(files.len(), 4);
    let mut named: HashSet<&str> = HashSet::new();
    for v in &manifest.versions {
        for g in &v.groups {
            for p in &g.pages {
                named.insert(p.content_hash.as_str());
            }
        }
    }
    let carried: HashSet<&str> = files.iter().map(|(h, _)| h.as_str()).collect();
    assert_eq!(named, carried);
    for (hash, bytes) in &files {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(bytes);
        assert_eq!(&format!("{:x}", h.finalize()), hash);
    }
}

#[test]
fn package_from_pin_board_freezes_the_pinned_set() {
    let mut src = seed_source("pins", true);
    // The head moves on after the freeze: a second commit
    // with a single entry. The package must still carry the
    // PINNED set, whichever commit the caller names.
    let module_b = src
        .store
        .get_module_version(&src.version_b)
        .unwrap()
        .unwrap()
        .module_id;
    let entries = vec![entry(&src.version_b, &module_b, "locked", "e-b-only")];
    let commit2 = src
        .store
        .commit_module_index_entries(&src.index_id, "main", "tester", "c2", &entries)
        .unwrap();
    for commit_arg in [None, Some(commit2.as_str())] {
        let (manifest, _) = src
            .store
            .build_module_index_submission_package(&src.index_id, commit_arg)
            .unwrap();
        assert_eq!(manifest.commit.entries.len(), 3);
        assert_eq!(manifest.commit.message, "c1");
        // Pin-board provenance names this store's board; it
        // never leaves the store in a package.
        for e in &manifest.commit.entries {
            assert!(!e.entry.entry_json.contains("pin_commit_id"));
            assert!(!e.entry.entry_json.contains("pinned_version_id"));
        }
    }
    let _ = src.commit_id;
}

#[test]
fn package_from_explicit_commit_and_head_without_pins() {
    let mut src = seed_source("commits", false);
    let module_b = src
        .store
        .get_module_version(&src.version_b)
        .unwrap()
        .unwrap()
        .module_id;
    let entries = vec![entry(&src.version_b, &module_b, "locked", "e-b-only")];
    src.store
        .commit_module_index_entries(&src.index_id, "main", "tester", "c2", &entries)
        .unwrap();
    // An explicit commit packages that commit's set.
    let (at_c1, _) = src
        .store
        .build_module_index_submission_package(&src.index_id, Some(&src.commit_id))
        .unwrap();
    assert_eq!(at_c1.commit.entries.len(), 3);
    assert_eq!(at_c1.commit.message, "c1");
    // No commit named: the main head (c2) is the frozen set.
    let (at_head, _) = src
        .store
        .build_module_index_submission_package(&src.index_id, None)
        .unwrap();
    assert_eq!(at_head.commit.entries.len(), 1);
    assert_eq!(at_head.commit.entries[0].entry.version_id, src.version_b);
    assert_eq!(at_head.commit.message, "c2");
    // A commit of another index is refused, as is an index
    // with nothing to submit.
    let other = src
        .store
        .create_module_index_in_group("别的索引", "g1", "")
        .unwrap();
    assert!(src
        .store
        .build_module_index_submission_package(&other.id, Some(&src.commit_id))
        .is_err());
    assert!(src
        .store
        .build_module_index_submission_package(&other.id, None)
        .is_err());
    assert!(src
        .store
        .build_module_index_submission_package("idx-missing", None)
        .is_err());
}

#[test]
fn package_lands_through_the_submission_chain() {
    let src = seed_source("land", true);
    let (manifest, files) = src
        .store
        .build_module_index_submission_package(&src.index_id, None)
        .unwrap();

    let target_root = temp_root("land-target");
    let target = Store::open(&target_root).unwrap();
    let rec = SubmissionRec {
        id: "sub-xm0".to_string(),
        title: "投稿演示".to_string(),
        intro: String::new(),
        submitter_id: "user-1".to_string(),
        submitter_name: "成员丙".to_string(),
        state: "pending_dept".to_string(),
        note: String::new(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: 1,
        supersedes: None,
        source_index_id: Some(src.index_id.clone()),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: 0,
        page_count: 0,
        land_error: String::new(),
        folder_id: None,
        folder_name: String::new(),
        scope: "dept".to_string(),
    };
    for (hash, bytes) in &files {
        target.stage_submission_file(&rec.id, hash, bytes).unwrap();
    }
    target
        .insert_submission(&rec, &serde_json::to_string(&manifest).unwrap())
        .unwrap();
    let (landed_index, _) = target
        .land_submission("sub-xm0", &manifest, "admin-1")
        .unwrap();
    let landed_rec = target.get_submission("sub-xm0").unwrap().unwrap();
    assert_eq!(landed_rec.state, "landed");
    assert_eq!(
        landed_rec.landed_index_id.as_deref(),
        Some(landed_index.as_str())
    );

    // The landed index presents the same zh sequence and
    // keeps the entry slots (latest stays latest).
    let head = target
        .get_module_index_branch_head(&landed_index, "main")
        .unwrap()
        .unwrap();
    let landed_p = target
        .read_canon_presentation(&landed_index, Some(&head), Some("zh"))
        .unwrap();
    assert_eq!(landed_p.index_name, "投稿源索引");
    assert_eq!(landed_p.entries.len(), 3);
    assert!(landed_p.entries[0].follow_latest);
    assert!(!landed_p.entries[1].follow_latest);
    let landed_seq: Vec<String> = landed_p
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.fingerprint.clone())
        .collect();
    let zh_a = src.store.list_module_pages(&src.version_a, "zh").unwrap();
    let zh_b = src.store.list_module_pages(&src.version_b, "zh").unwrap();
    let expected = vec![
        zh_a[0].fingerprint.clone(),
        zh_a[1].fingerprint.clone(),
        zh_a[0].fingerprint.clone(),
        zh_a[1].fingerprint.clone(),
        zh_b[0].fingerprint.clone(),
    ];
    assert_eq!(landed_seq, expected);

    // The landed counterpart of A's version still carries
    // BOTH language groups — the package's whole-version
    // shape survived the landing.
    let landed_va = &landed_p.entries[0].version_id;
    let langs: Vec<String> = target
        .list_module_languages(landed_va)
        .unwrap()
        .iter()
        .map(|l| l.language.clone())
        .collect();
    assert_eq!(langs, vec!["en".to_string(), "zh".to_string()]);
    let landed_en = target.list_module_pages(landed_va, "en").unwrap();
    assert_eq!(landed_en.len(), 1);
    assert_eq!(landed_en[0].fingerprint, src.en_fingerprint);
    assert_eq!(landed_en[0].notes_text, "note alpha");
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
