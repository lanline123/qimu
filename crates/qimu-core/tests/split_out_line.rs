//! Coverage for the module language-line split-out
//! (user ruling 2026-12-03, approved 17:11) — the mirror
//! of the #30 whole-unit merge: one language line of a
//! module moves WHOLE into a newborn module in the same
//! folder —
//!
//! * every published version of the language plus its
//!   parked drafts move, keeping version id, number and
//!   language stamp verbatim (a rendition whose rows all
//!   leave is re-homed whole; a mixed rendition gets a
//!   same-form / same-birth-language twin in the new
//!   module);
//! * the working draft follows only when ITS effective
//!   language is the leaving line, and stays otherwise;
//! * index / assembly entries follow the versions they
//!   resolve to (locked by pin, follow-latest by anchor
//!   language), entries on staying versions are
//!   byte-identical afterwards;
//! * use_sel and language mounts travel with the version
//!   rows they name;
//! * one composite undo dissolves the new module and
//!   restores everything; redo re-applies symmetrically;
//! * a module with a single language line refuses.
//!
//! Fixtures are built through the real import path (the
//! merge tests' synthetic-deck pattern), so every page is
//! a genuine entity with a stored package.

use qimu_core::import::ImportBlockSpec;
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::semver::SemVer;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-splitout-{tag}-{}-{stamp}",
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

/// Import one deck as ONE unit holding all its slides
/// (one caller-supplied block), returning the created
/// unit's (unit_id, rendition_id, version_id).
fn import_one_unit(
    store: &Store,
    group_id: &str,
    filename: &str,
    texts: &[&str],
) -> (String, String, String) {
    let bytes = deck_bytes(texts);
    let outcome = store
        .import_blocks(
            filename,
            &bytes,
            None,
            group_id,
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
    let u = &outcome.units[0];
    (
        u.unit_id.clone(),
        u.rendition_id.clone(),
        u.version_id.clone(),
    )
}

fn page_ids(ver: &qimu_core::store::VersionRec) -> Vec<String> {
    ver.pages.iter().map(|p| p.id.clone()).collect()
}

// ---------------------------------------------------------------------
// Split fixtures
// ---------------------------------------------------------------------

/// Add a published English line to `unit_id` in its OWN
/// rendition (the whole-unit merge test's construction):
/// a (form, "en") rendition holding a v2.0.0 built from
/// the first two pages of `src_ver`. (2.0.0, not the
/// 1.0.0 the zh line already holds: numbering is
/// module-unique since the 2026-12-05 model, and the
/// split tests assert the number is KEPT, not its
/// value.) Returns (rendition_id, version).
fn add_english_rendition(
    store: &Store,
    unit_id: &str,
    form: &str,
    src_ver: &qimu_core::store::VersionRec,
) -> (String, qimu_core::store::VersionRec) {
    let en_rend = store
        .get_or_create_rendition(unit_id, form, "en")
        .unwrap();
    let pkgs = store.version_page_packages(src_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..2])
        .unwrap()
        .to_bytes()
        .unwrap();
    let en_ver = store
        .insert_version_from_pages(
            &en_rend.id,
            SemVer::new(2, 0, 0),
            src_ver.basis_revision,
            "tester",
            "",
            "normal",
            &src_ver.pages[..2],
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            Some(&frag),
        )
        .unwrap();
    assert_eq!(en_ver.lang, "en");
    (en_rend.id, en_ver)
}

fn locked(
    unit_id: &str,
    rendition_id: &str,
    version: &qimu_core::store::VersionRec,
) -> IndexEntry {
    IndexEntry {
        unit_id: Id(unit_id.to_string()),
        rendition_id: Id(rendition_id.to_string()),
        lang: String::new(),
        policy: EntryPolicy::Locked {
            version_id: Id(version.id.clone()),
        },
        locked_semver: Some(version.semver.clone()),
        excerpt_slots: None,
        provisional: None,
    }
}

fn follow(unit_id: &str, rendition_id: &str, lang: &str) -> IndexEntry {
    IndexEntry {
        unit_id: Id(unit_id.to_string()),
        rendition_id: Id(rendition_id.to_string()),
        lang: lang.to_string(),
        policy: EntryPolicy::FollowLatest,
        locked_semver: None,
        excerpt_slots: None,
        provisional: None,
    }
}

fn index_entries(store: &Store, index_id: &str) -> Vec<IndexEntry> {
    let commits = store.list_commits(index_id, "main").unwrap();
    assert_eq!(commits.len(), 1, "fixture indexes carry one commit");
    commits[0].entries.clone()
}

#[test]
fn whole_line_split_rehomes_rendition_and_keeps_ids_numbers() {
    let (_root, store) = temp_store("rehome");
    let group = store.create_group("G").unwrap();
    let (uid, rz, vz_id) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页", "中文第三页"]);
    let vz = store.get_version(&vz_id).unwrap();
    let src_unit = store.get_unit(&uid).unwrap();
    let rz_rec = store.get_rendition(&rz).unwrap();
    let (re, ve) = add_english_rendition(&store, &uid, &rz_rec.form, &vz);
    // Version-level records on both lines.
    store.set_use_sel(&uid, &re, Some(&ve.id)).unwrap();
    store.set_use_sel(&uid, &rz, Some(&vz.id)).unwrap();
    store.set_lang_mount(&uid, &ve.id, "ja", "missing").unwrap();
    // Index + assembly entries on both lines.
    let entries = vec![
        locked(&uid, &re, &ve),
        locked(&uid, &rz, &vz),
        follow(&uid, &re, "en"),
        follow(&uid, &rz, ""),
    ];
    let idx = store
        .create_index("索引", None, &group.id, "tester", "private", entries.clone())
        .unwrap();
    let asm = store
        .save_assembly("tester", "组装", &[locked(&uid, &re, &ve)])
        .unwrap();
    // The committed rows are the split's baseline:
    // creation-time language stamping (user ruling
    // 2026-12-03) filled the fixtures' empty entry
    // stamps from the versions they were created
    // against, so the "untouched" comparisons below
    // run against the committed entries, not the raw
    // fixtures.
    let committed = index_entries(&store, &idx.id);

    let record = store
        .split_out_language_line(&uid, "en", "全稿·英文")
        .unwrap();
    let new_id = record.new_unit.id.clone();
    assert_ne!(new_id, uid);
    assert_eq!(record.new_unit.name, "全稿·英文");
    assert_eq!(record.new_unit.folder_id, src_unit.folder_id);
    assert_eq!(record.new_unit.group_id, src_unit.group_id);
    assert_eq!(record.new_unit.lead_lang, "en");
    assert_eq!(record.lang, "en");
    // The whole English rendition was re-homed; nothing
    // was created.
    assert!(record.created_renditions.is_empty());
    assert_eq!(record.rehomed_renditions.len(), 1);
    assert_eq!(record.rehomed_renditions[0].id, re);
    assert_eq!(record.rehomed_renditions[0].unit_id, new_id);
    // The version row kept id, number, stamp and pages.
    let ve_after = store.get_version(&ve.id).unwrap();
    assert_eq!(ve_after.rendition_id, re);
    assert_eq!(ve_after.semver, ve.semver);
    assert_eq!(ve_after.lang, "en");
    assert_eq!(ve_after.status, "normal");
    assert_eq!(page_ids(&ve_after), page_ids(&ve));
    assert_eq!(store.get_rendition(&re).unwrap().unit_id, new_id);
    // The source keeps exactly its Chinese line.
    let src_rends = store.list_renditions(&uid).unwrap();
    assert_eq!(src_rends.len(), 1);
    assert_eq!(src_rends[0].id, rz);
    let vz_after = store.get_version(&vz.id).unwrap();
    assert_eq!(vz_after.rendition_id, rz);
    // use_sel traveled with the English rendition; the
    // Chinese selection is untouched.
    assert_eq!(
        store.get_use_sel(&new_id, &re).unwrap(),
        Some(ve.id.clone())
    );
    assert_eq!(store.get_use_sel(&uid, &re).unwrap(), None);
    assert_eq!(
        store.get_use_sel(&uid, &rz).unwrap(),
        Some(vz.id.clone())
    );
    // The language mount traveled with its version.
    assert_eq!(record.mounts_before.len(), 1);
    assert_eq!(record.mounts_before[0].unit_id, uid);
    assert_eq!(record.mounts_after.len(), 1);
    assert_eq!(record.mounts_after[0].unit_id, new_id);
    assert_eq!(record.mounts_after[0].version_id, ve.id);
    // Entries: the English ones followed (locked AND
    // follow-latest), the Chinese ones are untouched.
    let after = index_entries(&store, &idx.id);
    assert_eq!(after.len(), 4);
    assert_eq!(after[0].unit_id.0, new_id);
    assert_eq!(after[0].rendition_id.0, re);
    assert_eq!(after[1], committed[1], "the staying locked entry is untouched");
    assert_eq!(after[2].unit_id.0, new_id);
    assert_eq!(after[2].rendition_id.0, re);
    assert_eq!(after[3], committed[3], "the staying follow entry is untouched");
    // Resolution still lands on the very same versions.
    assert_eq!(
        store.resolve_entry_version(&after[0]).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
    assert_eq!(
        store.resolve_entry_version(&after[2]).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
    assert_eq!(
        store.resolve_entry_version(&after[1]).unwrap().map(|v| v.id),
        Some(vz.id.clone())
    );
    // The assembly followed too.
    let asm_after = store.assembly_entries(&asm).unwrap();
    assert_eq!(asm_after.len(), 1);
    assert_eq!(asm_after[0].unit_id.0, new_id);
    // In-use derivation on both modules after the split:
    // each rendition's line uses its own head.
    assert_eq!(
        store.line_using_version(&uid, &rz).unwrap().map(|v| v.id),
        Some(vz.id.clone())
    );
    assert_eq!(
        store.line_using_version(&new_id, &re).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
}

#[test]
fn mixed_rendition_split_creates_twin_and_judges_the_working_draft() {
    let (_root, store) = temp_store("mixed");
    let group = store.create_group("G").unwrap();
    let (uid, rz, vz_id) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页", "中文第三页"]);
    let vz = store.get_version(&vz_id).unwrap();
    store.set_version_language(&vz.id, "zh").unwrap();
    // An English-stamped published version INSIDE the
    // Chinese rendition (the shape merged drafts and
    // language re-marking produce).
    let pkgs = store.version_page_packages(&vz).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..2])
        .unwrap()
        .to_bytes()
        .unwrap();
    let ve = store
        .insert_version_from_pages(
            &rz,
            SemVer::new(2, 0, 0),
            vz.basis_revision,
            "tester",
            "",
            "normal",
            &vz.pages[..2],
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            Some(&frag),
        )
        .unwrap();
    let ve = store.set_version_language(&ve.id, "en").unwrap();
    // A parked English draft in the same rendition.
    let draft = store
        .insert_draft_from_pages(
            &rz,
            vz.basis_revision,
            "tester",
            "",
            &vz.pages[..1],
            &vec![String::new(); 1],
            &vec![String::new(); 1],
            &frag,
        )
        .unwrap();
    let draft = store.set_version_language(&draft.id, "en").unwrap();
    assert_eq!(draft.status, "draft");
    // The rendition's working draft, stamped English:
    // its source language is the leaving line, so it
    // follows the split.
    let working = store.seed_working_draft(&rz, "tester").unwrap();
    let working = store.set_version_language(&working.id, "en").unwrap();
    assert_eq!(working.status, "working");
    // The manual selection names the English version.
    store.set_use_sel(&uid, &rz, Some(&ve.id)).unwrap();
    // Entries over the mixed rendition: both policies,
    // both anchors.
    let entries = vec![
        locked(&uid, &rz, &ve),
        locked(&uid, &rz, &vz),
        follow(&uid, &rz, "en"),
        follow(&uid, &rz, "zh"),
    ];
    let idx = store
        .create_index("索引", None, &group.id, "tester", "private", entries.clone())
        .unwrap();
    // Baseline as in the whole-line test: the committed
    // entries carry creation-time language stamps.
    let committed = index_entries(&store, &idx.id);

    let record = store
        .split_out_language_line(&uid, "en", "全稿·英文")
        .unwrap();
    let new_id = record.new_unit.id.clone();
    // The mixed rendition stayed; a twin was born in the
    // new module with the same form and birth language.
    assert!(record.rehomed_renditions.is_empty());
    assert_eq!(record.created_renditions.len(), 1);
    let twin = &record.created_renditions[0];
    assert_eq!(twin.unit_id, new_id);
    let rz_rec = store.get_rendition(&rz).unwrap();
    assert_eq!(twin.form, rz_rec.form);
    assert_eq!(twin.lang, rz_rec.lang);
    // All three English rows live in the twin now, with
    // ids, numbers and stamps intact.
    for (row, semver) in [(&ve, "2.0.0"), (&draft, ""), (&working, "")] {
        let after = store.get_version(&row.id).unwrap();
        assert_eq!(after.rendition_id, twin.id);
        assert_eq!(after.semver, semver);
        assert_eq!(after.lang, "en");
    }
    assert_eq!(store.get_version(&draft.id).unwrap().status, "draft");
    assert_eq!(store.get_version(&working.id).unwrap().status, "working");
    // The Chinese version never moved.
    assert_eq!(store.get_version(&vz.id).unwrap().rendition_id, rz);
    assert!(store.working_version(&rz).unwrap().is_none());
    assert_eq!(
        store
            .working_version(&twin.id)
            .unwrap()
            .map(|w| w.id),
        Some(working.id.clone())
    );
    // The selection followed its version to the twin.
    assert_eq!(
        store.get_use_sel(&new_id, &twin.id).unwrap(),
        Some(ve.id.clone())
    );
    assert_eq!(store.get_use_sel(&uid, &rz).unwrap(), None);
    // Entries: locked-on-English and follow-English moved
    // to the twin; the Chinese pair is untouched.
    let after = index_entries(&store, &idx.id);
    assert_eq!(after[0].unit_id.0, new_id);
    assert_eq!(after[0].rendition_id.0, twin.id);
    assert_eq!(after[1], committed[1]);
    assert_eq!(after[2].unit_id.0, new_id);
    assert_eq!(after[2].rendition_id.0, twin.id);
    assert_eq!(after[3], committed[3]);
    assert_eq!(
        store.resolve_entry_version(&after[0]).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
    assert_eq!(
        store.resolve_entry_version(&after[2]).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
    assert_eq!(
        store.resolve_entry_version(&after[3]).unwrap().map(|v| v.id),
        Some(vz.id.clone())
    );
}

#[test]
fn working_draft_of_a_staying_language_stays() {
    let (_root, store) = temp_store("workstay");
    let group = store.create_group("G").unwrap();
    let (uid, rz, vz_id) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页"]);
    let vz = store.get_version(&vz_id).unwrap();
    let rz_rec = store.get_rendition(&rz).unwrap();
    let (_re, _ve) = add_english_rendition(&store, &uid, &rz_rec.form, &vz);
    // The working draft lives in the Chinese rendition
    // and speaks Chinese: splitting English must not
    // take it.
    let working = store.seed_working_draft(&rz, "tester").unwrap();
    let record = store
        .split_out_language_line(&uid, "en", "全稿·英文")
        .unwrap();
    assert!(
        record
            .moved_versions
            .iter()
            .all(|m| m.after.id != working.id),
        "the Chinese working draft is not part of the English line"
    );
    let still = store.working_version(&rz).unwrap();
    assert_eq!(still.map(|w| w.id), Some(working.id.clone()));
    assert_eq!(
        store.get_version(&working.id).unwrap().rendition_id,
        rz
    );
}

#[test]
fn split_undo_redo_roundtrip_restores_everything() {
    let (_root, store) = temp_store("roundtrip");
    let group = store.create_group("G").unwrap();
    let (uid, rz, vz_id) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页", "中文第三页"]);
    let vz = store.get_version(&vz_id).unwrap();
    let rz_rec = store.get_rendition(&rz).unwrap();
    let (re, ve) = add_english_rendition(&store, &uid, &rz_rec.form, &vz);
    store.set_use_sel(&uid, &re, Some(&ve.id)).unwrap();
    store.set_lang_mount(&uid, &ve.id, "ja", "missing").unwrap();
    // One binding wholly inside the English line (it is
    // re-filed under the new module) and one crossing
    // zh -> en (it keeps the source's filing and becomes
    // a cross-module binding).
    let b_in = store
        .add_page_binding(&uid, &ve.id, 0, &ve.id, 1, "manual", "tester")
        .unwrap();
    let b_cross = store
        .add_page_binding(&uid, &vz.id, 0, &ve.id, 0, "manual", "tester")
        .unwrap();
    let entries = vec![locked(&uid, &re, &ve), follow(&uid, &rz, "")];
    let idx = store
        .create_index("索引", None, &group.id, "tester", "private", entries.clone())
        .unwrap();
    let asm = store
        .save_assembly("tester", "组装", &[locked(&uid, &re, &ve)])
        .unwrap();
    let pre = store.snapshot_unit(&uid).unwrap();
    // Baseline as in the whole-line test: undo/redo must
    // restore the COMMITTED entries (with their
    // creation-time language stamps), not the raw
    // fixtures.
    let committed = index_entries(&store, &idx.id);

    let record = store
        .split_out_language_line(&uid, "en", "全稿·英文")
        .unwrap();
    let new_id = record.new_unit.id.clone();
    // Post-split filing: the in-line binding moved, the
    // crossing one stayed.
    assert_eq!(record.bindings_moved.len(), 1);
    assert_eq!(record.bindings_moved[0].binding_id, b_in.id);
    let filed_new = store.list_page_bindings(&new_id).unwrap();
    assert!(filed_new.iter().any(|b| b.id == b_in.id));
    let filed_src = store.list_page_bindings(&uid).unwrap();
    assert!(filed_src.iter().any(|b| b.id == b_cross.id));
    assert!(!filed_src.iter().any(|b| b.id == b_in.id));

    // Undo: the new module dissolves, everything returns.
    store.undo_split_out_language_line(&record).unwrap();
    assert!(store.get_unit(&new_id).is_err());
    assert_eq!(store.get_rendition(&re).unwrap().unit_id, uid);
    assert_eq!(store.get_version(&ve.id).unwrap().rendition_id, re);
    assert_eq!(
        store.get_use_sel(&uid, &re).unwrap(),
        Some(ve.id.clone())
    );
    assert_eq!(index_entries(&store, &idx.id), committed);
    assert_eq!(
        store.assembly_entries(&asm).unwrap(),
        vec![locked(&uid, &re, &ve)]
    );
    let restored = store.snapshot_unit(&uid).unwrap();
    assert_eq!(restored.versions.len(), pre.versions.len());
    for pv in &pre.versions {
        let rv = restored
            .versions
            .iter()
            .find(|v| v.id == pv.id)
            .expect("every pre-split version is back");
        assert_eq!(rv.rendition_id, pv.rendition_id);
        assert_eq!(rv.semver, pv.semver);
        assert_eq!(rv.lang, pv.lang);
    }
    assert_eq!(restored.bindings.len(), pre.bindings.len());
    assert!(
        restored
            .bindings
            .iter()
            .all(|b| b.unit_id == uid),
        "both bindings are filed under the source again"
    );

    // Redo: the split re-applies with the same new module
    // id and the same re-pointing.
    store.redo_split_out_language_line(&record).unwrap();
    let reborn = store.get_unit(&new_id).unwrap();
    assert_eq!(reborn.name, "全稿·英文");
    assert_eq!(store.get_rendition(&re).unwrap().unit_id, new_id);
    assert_eq!(
        store.get_use_sel(&new_id, &re).unwrap(),
        Some(ve.id.clone())
    );
    let re_entries = index_entries(&store, &idx.id);
    assert_eq!(re_entries[0].unit_id.0, new_id);
    assert_eq!(re_entries[1], committed[1]);

    // And the redo's own undo works off the same record.
    store.undo_split_out_language_line(&record).unwrap();
    assert!(store.get_unit(&new_id).is_err());
    assert_eq!(index_entries(&store, &idx.id), committed);
}

#[test]
fn single_language_module_refuses_to_split() {
    let (_root, store) = temp_store("single");
    let group = store.create_group("G").unwrap();
    let (uid, _rz, _vz) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页"]);
    // Splitting the only line out is refused...
    let err = store
        .split_out_language_line(&uid, "zh", "全稿·中文")
        .unwrap_err();
    assert!(
        err.contains("只有一种语言"),
        "single-line refusal names the reason: {err}"
    );
    // ...and so is a line the module does not hold.
    let err = store
        .split_out_language_line(&uid, "en", "全稿·英文")
        .unwrap_err();
    assert!(
        err.contains("只有一种语言"),
        "a one-line module refuses any split: {err}"
    );
    // Nothing was created or moved.
    assert_eq!(store.list_renditions(&uid).unwrap().len(), 1);
    assert!(store.get_unit(&uid).is_ok());
}

#[test]
fn splitting_the_lead_language_out_rederives_the_staying_module() {
    let (_root, store) = temp_store("leadout");
    let group = store.create_group("G").unwrap();
    let (uid, rz, vz_id) =
        import_one_unit(&store, &group.id, "deck.pptx", &["中文第一页", "中文第二页", "中文第三页"]);
    let vz = store.get_version(&vz_id).unwrap();
    let rz_rec = store.get_rendition(&rz).unwrap();
    let (re, ve) = add_english_rendition(&store, &uid, &rz_rec.form, &vz);
    // Split the module's LEAD (Chinese) line out: equally
    // allowed — the staying module re-derives its in-use
    // from what remains.
    let record = store
        .split_out_language_line(&uid, "zh", "全稿·中文")
        .unwrap();
    let new_id = record.new_unit.id.clone();
    assert_eq!(record.new_unit.lead_lang, "zh");
    assert_eq!(store.get_rendition(&rz).unwrap().unit_id, new_id);
    assert_eq!(store.get_version(&vz.id).unwrap().rendition_id, rz);
    // The staying module now holds only the English line,
    // whose in-use is its own head.
    let staying = store.list_renditions(&uid).unwrap();
    assert_eq!(staying.len(), 1);
    assert_eq!(staying[0].id, re);
    assert_eq!(
        store.line_using_version(&uid, &re).unwrap().map(|v| v.id),
        Some(ve.id.clone())
    );
    assert_eq!(
        store.line_using_version(&new_id, &rz).unwrap().map(|v| v.id),
        Some(vz.id.clone())
    );
}
