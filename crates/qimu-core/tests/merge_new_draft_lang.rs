//! Regression coverage for the #30 card-drag merge's
//! language handling (user ruling 2026-12-03, option A):
//!
//! * a single-line source's draft is stamped with the
//!   SOURCE version's language, never the target
//!   rendition's birth language (the reported bug: an
//!   English card dragged into a Chinese card came out
//!   Chinese);
//! * a multi-line source births ONE numbered draft per
//!   language line, each stamped with its own line's
//!   language, and no source page is lost when the
//!   source dissolves;
//! * a source's unnumbered working draft merges in as a
//!   draft of its own, speaking its seed version's
//!   language;
//! * the undo restores the whole source unit (every
//!   line, the working draft included) and removes the
//!   created drafts; the redo re-applies the merge.
//!
//! Fixtures are built through the real import path: a
//! minimal synthetic deck (the file-layer tests' zip
//! pattern) imported with `import_blocks`, so every
//! page is a genuine entity with a stored package — the
//! merge's assembly discipline needs exactly that.

use qimu_core::import::ImportBlockSpec;
use qimu_core::semver::SemVer;
use qimu_core::store::Store;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-mergelang-{tag}-{}-{stamp}",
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

#[test]
fn single_line_source_draft_keeps_source_language() {
    let (_root, store) = temp_store("single");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页", "源稿第三页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    assert_eq!(src_ver.pages.len(), 3);
    // The source card is marked English (the user's repro).
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    assert_eq!(src_ver.lang, "en");
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let (created, rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1, "a single-line source births one draft");
    let draft = &created[0];
    assert_eq!(draft.status, "draft");
    assert_eq!(
        draft.lang, "en",
        "the draft must speak the source's language, not the target's"
    );
    assert_eq!(page_ids(draft), page_ids(&src_ver));
    // The source dissolved; the target's own version is untouched.
    assert!(store.get_unit(&src_id).is_err());
    let tgt_versions = store.list_versions(&tgt_rend_id).unwrap();
    assert_eq!(tgt_versions.len(), 2);
    assert!(tgt_versions.iter().any(|v| v.id == tgt_ver_id));
}

#[test]
fn multi_line_source_births_one_draft_per_line_and_loses_no_page() {
    let (_root, store) = temp_store("multi");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, zh_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["中文第一页", "中文第二页", "中文第三页"]);
    let zh_ver = store.get_version(&zh_ver_id).unwrap();
    store.set_version_language(&zh_ver.id, "zh").unwrap();
    // A second language line on the same source: an
    // English rendition whose version holds the first
    // two pages.
    let src_rend = store.get_rendition(&src_rend_id).unwrap();
    let en_rend = store
        .get_or_create_rendition(&src_id, &src_rend.form, "en")
        .unwrap();
    let pkgs = store.version_page_packages(&zh_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..2])
        .unwrap()
        .to_bytes()
        .unwrap();
    // Numbering is module-unique since the 2026-12-05
    // model: the zh line already holds 1.0.0 in this
    // unit, so the English line is seeded at 2.0.0 (the
    // exact value is not what this test is about).
    let en_ver = store
        .insert_version_from_pages(
            &en_rend.id,
            SemVer::new(2, 0, 0),
            zh_ver.basis_revision,
            "tester",
            "",
            "normal",
            &zh_ver.pages[..2],
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            Some(&frag),
        )
        .unwrap();
    assert_eq!(en_ver.lang, "en");
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    // The undo pre-image, taken the way the client takes it.
    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2, "one draft per language line");
    let langs: BTreeSet<&str> = created.iter().map(|d| d.lang.as_str()).collect();
    assert_eq!(langs, BTreeSet::from(["en", "zh"]));
    // Each draft carries exactly its own line's pages;
    // together they cover every source page.
    let en_draft = created.iter().find(|d| d.lang == "en").unwrap();
    let zh_draft = created.iter().find(|d| d.lang == "zh").unwrap();
    assert_eq!(page_ids(en_draft), page_ids(&en_ver));
    assert_eq!(page_ids(zh_draft), page_ids(&zh_ver));
    let covered: BTreeSet<String> = created
        .iter()
        .flat_map(|d| d.pages.iter().map(|p| p.id.clone()))
        .collect();
    let expected: BTreeSet<String> = zh_ver
        .pages
        .iter()
        .chain(en_ver.pages.iter())
        .map(|p| p.id.clone())
        .collect();
    assert_eq!(covered, expected, "no source page may be lost");
    assert!(store.get_unit(&src_id).is_err());

    // Undo: the whole source comes back (both lines),
    // the created drafts go.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|d| store.snapshot_version_row(&d.id).unwrap())
        .collect();
    store.undo_merge_new_draft(&snap, &created_snaps, &rebinds).unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    let en_back = store.get_version(&en_ver.id).unwrap();
    assert_eq!(en_back.lang, "en");
    assert!(store.get_version(&created[0].id).is_err());
    assert!(store.get_version(&created[1].id).is_err());
    assert_eq!(store.list_versions(&tgt_rend_id).unwrap().len(), 1);

    // Redo: the merge re-applies — drafts back with their
    // languages, source dissolved again.
    store.redo_merge_new_draft(&snap, &created_snaps, &rebinds).unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let redone_langs: BTreeSet<String> = created_snaps
        .iter()
        .map(|snap_row| {
            let back = store.get_version(&snap_row.id).unwrap();
            assert_eq!(back.status, "draft");
            assert_eq!(back.lang, snap_row.lang);
            back.lang.clone()
        })
        .collect();
    assert_eq!(
        redone_langs,
        BTreeSet::from(["en".to_string(), "zh".to_string()])
    );
}

#[test]
fn working_draft_merges_as_its_own_draft_with_seed_language() {
    let (_root, store) = temp_store("working");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let ver = store.get_version(&ver_id).unwrap();
    let ver = store.set_version_language(&ver.id, "en").unwrap();
    // The source's unnumbered working draft, seeded from
    // the English head: it follows its seed's language.
    let working = store.seed_working_draft(&src_rend_id, "tester").unwrap();
    assert_eq!(working.status, "working");
    assert_eq!(working.lang, "en");
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(
        created.len(),
        2,
        "the line's version and its working draft birth one draft each"
    );
    assert!(created.iter().all(|d| d.lang == "en"));
    let total_pages: usize = created.iter().map(|d| d.pages.len()).sum();
    assert_eq!(total_pages, ver.pages.len() + working.pages.len());

    // Undo restores the source WITH its working draft.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|d| store.snapshot_version_row(&d.id).unwrap())
        .collect();
    store.undo_merge_new_draft(&snap, &created_snaps, &rebinds).unwrap();
    let back = store.working_version(&src_rend_id).unwrap();
    assert_eq!(back.map(|w| w.id), Some(working.id.clone()));
}
