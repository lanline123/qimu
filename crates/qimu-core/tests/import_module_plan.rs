//! Canonical import plans and section chunking, acceptance
//! (line P5-3, design §3 + V1 §11 P5-3 checklist): the open
//! phase produces a default plan from the deck's sections
//! and writes nothing; a planned commit lands one formal
//! version per block into an existing module, or one new
//! module per block on the module-creation path; plan adjustments
//! (remove / merge / rename) shape exactly what lands; the
//! plan's per-block fingerprint-hit counts match the reuse
//! the commit actually performs. All judged on the final DB
//! state.
//!
//! The deck scaffold is copied from
//! tests/import_module_notes.rs (generated minimal decks),
//! extended with a `p14:sectionLst` in presentation.xml so
//! decks can carry real sections.

use qimu_core::import::{
    default_import_plan, plan_merge_adjacent, plan_remove_block, plan_rename_block,
    ImportBlockSpec,
};
use qimu_core::module_model::VersionKind;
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
        "qimu-plan-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn db_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn db_content_record_count(root: &Path) -> i64 {
    db_count(root, "SELECT COUNT(*) FROM module_page_contents")
}

fn page_ids_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

fn page_titles_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.title)
        .collect()
}

/// Five slides in two sections: 第一章 = slides 0-1,
/// 第二章 = slides 2-4.
fn sectioned_deck() -> Vec<u8> {
    deck_bytes(
        &["甲一", "甲二", "乙一", "乙二", "乙三"],
        Some(&[
            ("第一章", vec![0, 1]),
            ("第二章", vec![2, 3, 4]),
        ]),
    )
}

#[test]
fn open_of_sectioned_deck_yields_the_default_plan_and_writes_nothing() {
    let root = temp_root("open-sections");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();

    let sections = opened.sections.clone().expect("sections read at open");
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].name, "第一章");
    assert_eq!(sections[0].pages, vec![0, 1]);
    assert_eq!(sections[1].pages, vec![2, 3, 4]);

    assert_eq!(opened.plan.len(), 2, "one block per section");
    assert_eq!(opened.plan[0].name, "第一章");
    assert_eq!(opened.plan[0].pages, vec![0, 1]);
    assert_eq!(opened.plan[1].name, "第二章");
    assert_eq!(opened.plan[1].pages, vec![2, 3, 4]);
    assert_eq!(opened.known_pages, 0);
    assert_eq!(opened.known_count(&opened.plan[0].pages.clone()), 0);

    // The open phase is a pure read of the library: no
    // module, no version, no page entity, no content record.
    assert_eq!(db_count(&root, "SELECT COUNT(*) FROM modules"), 0);
    assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_versions"), 0);
    assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_pages"), 0);
    assert_eq!(db_content_record_count(&root), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn open_of_sectionless_deck_plans_one_block_named_after_the_stem() {
    let root = temp_root("open-plain");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "无章稿")
        .unwrap();
    assert!(opened.sections.is_none());
    assert_eq!(opened.plan.len(), 1, "a sectionless deck is one block");
    assert_eq!(opened.plan[0].name, "无章稿");
    assert_eq!(opened.plan[0].pages, vec![0, 1, 2]);

    // The plan helper itself: no sections -> single block;
    // an unnamed span falls back to the stem.
    let plan = default_import_plan(&None, 2, "稿");
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].pages, vec![0, 1]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn planned_commit_into_a_module_lands_one_formal_version_per_block() {
    let root = temp_root("planned-module");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    let landed = store
        .commit_module_import_planned(&module.id, &opened, &opened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(landed.len(), 2, "one formal version per block");
    assert_eq!(landed[0].1, 2);
    assert_eq!(landed[1].1, 3);
    assert_ne!(landed[0].0.id, landed[1].0.id, "each block is its own version");
    // Line UJ: both blocks are born formal inside the one
    // commit transaction, taking the module's formal
    // numbers in plan order.
    assert_eq!(landed[0].0.kind, VersionKind::Formal);
    assert_eq!(landed[0].0.number.as_deref(), Some("1.0.0"));
    assert_eq!(landed[1].0.kind, VersionKind::Formal);
    assert_eq!(landed[1].0.number.as_deref(), Some("1.1.0"));
    assert_eq!(
        page_titles_of(&store, &landed[0].0.id),
        vec!["甲一", "甲二"],
        "the first version holds exactly the first section's pages, in order"
    );
    assert_eq!(
        page_titles_of(&store, &landed[1].0.id),
        vec!["乙一", "乙二", "乙三"]
    );
    let versions = store.list_module_versions(&module.id).unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(db_content_record_count(&root), 5);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn planned_commit_new_modules_lands_one_module_per_block() {
    let root = temp_root("planned-new");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &opened,
            &opened.plan.clone(),
            &deck,
            "分章稿",
            "grp-plan",
            "fld-plan",
        )
        .unwrap();
    assert_eq!(landed.len(), 2, "one module per block");
    assert_eq!(landed[0].0.name, "第一章");
    assert_eq!(landed[1].0.name, "第二章");
    // Line UJ: each new module's version is born formal
    // with its own first formal number.
    assert_eq!(landed[0].1.kind, VersionKind::Formal);
    assert_eq!(landed[0].1.number.as_deref(), Some("1.0.0"));
    assert_eq!(landed[1].1.kind, VersionKind::Formal);
    assert_eq!(landed[1].1.number.as_deref(), Some("1.0.0"));
    assert_eq!(landed[0].0.group_id, "grp-plan");
    assert_eq!(landed[0].0.folder_id, "fld-plan");
    assert_eq!(landed[0].2, 2);
    assert_eq!(landed[1].2, 3);
    assert_eq!(
        page_titles_of(&store, &landed[0].1.id),
        vec!["甲一", "甲二"]
    );
    assert_eq!(
        page_titles_of(&store, &landed[1].1.id),
        vec!["乙一", "乙二", "乙三"]
    );
    let modules = store.list_module_records().unwrap();
    assert_eq!(modules.len(), 2);
    assert_eq!(db_content_record_count(&root), 5);
    // The list read's follow-latest resolution (the #30
    // wall's latest_resolution) finds the imported version
    // immediately — no draft-cover fallback is involved.
    let resolution = store
        .latest_active_formal_module_version_for_language(&landed[0].0.id, "zh")
        .unwrap()
        .expect("the imported formal version resolves at once");
    assert_eq!(resolution.version.id, landed[0].1.id);
    assert_eq!(resolution.language, "zh");
    assert!(!resolution.fell_back);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn adjusted_plan_remove_merge_rename_shapes_what_commit_lands() {
    let root = temp_root("adjusted");
    let mut store = Store::open(&root).unwrap();
    // Three sections of two slides each.
    let deck = deck_bytes(
        &["一甲", "一乙", "二甲", "二乙", "三甲", "三乙"],
        Some(&[
            ("第一章", vec![0, 1]),
            ("第二章", vec![2, 3]),
            ("第三章", vec![4, 5]),
        ]),
    );
    let opened = store
        .open_module_import(&deck, Some("zh"), "三章稿")
        .unwrap();
    assert_eq!(opened.plan.len(), 3);

    // Remove the middle block and rename the first: the
    // commit must land exactly the adjusted plan -- the
    // removed block's pages are never created.
    let mut plan = opened.plan.clone();
    let removed = plan_remove_block(&mut plan, 1).unwrap();
    assert_eq!(removed.name, "第二章");
    plan_rename_block(&mut plan, 0, "开篇").unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &plan, &deck, "三章稿", "", "")
        .unwrap();
    assert_eq!(landed.len(), 2);
    assert_eq!(landed[0].0.name, "开篇", "the rename reaches the module name");
    assert_eq!(landed[1].0.name, "第三章");
    assert_eq!(
        db_content_record_count(&root),
        4,
        "only the two kept blocks' pages exist; the removed block landed nothing"
    );

    // Merge the first two blocks of a fresh plan: one
    // version holding both sections' pages in deck order,
    // then the remaining block as its own version.
    let module = store.create_module_record("合并目标", "").unwrap();
    let mut plan = opened.plan.clone();
    plan_merge_adjacent(&mut plan, 0).unwrap();
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].name, "第一章");
    assert_eq!(plan[0].pages, vec![0, 1, 2, 3]);
    let landed = store
        .commit_module_import_planned(&module.id, &opened, &plan, &deck)
        .unwrap();
    assert_eq!(landed.len(), 2);
    assert_eq!(landed[0].1, 4);
    assert_eq!(
        page_titles_of(&store, &landed[0].0.id),
        vec!["一甲", "一乙", "二甲", "二乙"]
    );
    assert_eq!(landed[1].1, 2);
    assert_eq!(
        db_content_record_count(&root),
        6,
        "the merged commit reused the four entities the first commit \
         created and created only the removed block's two pages"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn plan_known_counts_match_the_reuse_commit_actually_does() {
    let root = temp_root("known-counts");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("先导模块", "").unwrap();
    let module_b = store.create_module_record("复用模块", "").unwrap();
    let deck = sectioned_deck();
    let (first_version, _) = store
        .import_module_pptx(&module_a.id, "分章稿.pptx", &deck, Some("zh"))
        .unwrap();
    let first_ids = page_ids_of(&store, &first_version.id);
    assert_eq!(first_ids.len(), 5);
    let records_before = db_content_record_count(&root);
    assert_eq!(records_before, 5);

    // Reopen the same deck: every page of every block is
    // known, and the plan reports it per block.
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    assert_eq!(opened.known_pages, 5);
    assert_eq!(opened.known_count(&opened.plan[0].pages.clone()), 2);
    assert_eq!(opened.known_count(&opened.plan[1].pages.clone()), 3);

    // The planned commit then creates NO new entity: each
    // block's version references exactly the first import's
    // entities at the block's positions.
    let landed = store
        .commit_module_import_planned(&module_b.id, &opened, &opened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(
        db_content_record_count(&root),
        records_before,
        "full fingerprint hits create no new content records"
    );
    assert_eq!(page_ids_of(&store, &landed[0].0.id), first_ids[0..2].to_vec());
    assert_eq!(page_ids_of(&store, &landed[1].0.id), first_ids[2..5].to_vec());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn invalid_plans_fail_before_any_write() {
    let root = temp_root("invalid");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("校验模块", "").unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    let block = |pages: Vec<usize>| ImportBlockSpec {
        name: "块".to_string(),
        pages,
        form: None,
        lang: None,
    };
    let cases: Vec<Vec<ImportBlockSpec>> = vec![
        vec![],                                  // empty plan
        vec![block(vec![])],                     // empty block
        vec![block(vec![0, 1]), block(vec![1, 2])], // page in two blocks
        vec![block(vec![0, 99])],                // out of range
    ];
    for plan in &cases {
        let err = store
            .commit_module_import_planned(&module.id, &opened, plan, &deck)
            .unwrap_err();
        assert!(!err.is_empty());
        let err = store
            .commit_module_import_new_modules(&opened, plan, &deck, "分章稿", "", "")
            .unwrap_err();
        assert!(!err.is_empty());
    }
    // Nothing landed for any rejected plan, on either carrier.
    assert_eq!(store.list_module_versions(&module.id).unwrap().len(), 0);
    assert_eq!(store.list_module_records().unwrap().len(), 1);
    assert_eq!(db_content_record_count(&root), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal deck with optional real sections, generated (the
// stored-zip scaffold copied from tests/import_module_notes.rs,
// with a p14:sectionLst wired into presentation.xml).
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

/// One slide per text; `sections`, when given, names the
/// deck's real sections as (name, 0-based slide indices) --
/// they are written as a p14:sectionLst over the same slide
/// ids the presentation lists (256 + index).
fn deck_bytes(slides: &[&str], sections: Option<&[(&str, Vec<usize>)]>) -> Vec<u8> {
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
    let mut ext = String::new();
    if let Some(sections) = sections {
        let mut secs = String::new();
        for (k, (name, pages)) in sections.iter().enumerate() {
            let mut ids = String::new();
            for &p in pages {
                ids.push_str(&format!("<p14:sldId id=\"{}\"/>", 256 + p));
            }
            secs.push_str(&format!(
                "<p14:section name=\"{name}\" id=\"{{00000000-0000-0000-0000-{:012}}}\"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>",
                k + 1
            ));
        }
        ext = format!(
            "<p:extLst><p:ext uri=\"{{E76CE94A-603C-4142-B9EB-6D13700156E4}}\"><p14:sectionLst>{secs}</p14:sectionLst></p:ext></p:extLst>"
        );
    }
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">\
         <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{sld_ids}</p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"5143500\"/>{ext}</p:presentation>"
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
    for (i, text) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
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
