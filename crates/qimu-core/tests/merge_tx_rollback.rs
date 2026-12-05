//! Rollback coverage for the merge / language-move
//! transaction guards (data-consistency audit F1/F5):
//! the mutation segments of `merge_unit_page_into`,
//! `merge_unit_into_new_draft`, `merge_unit_into_target`
//! and `move_pages_to_language` run under one
//! transaction, so a failure injected at the LAST step
//! (a trigger that aborts the source dissolve, resp.
//! the landing insert) must leave the world exactly as
//! it was before the call — source intact, no half-born
//! drafts, no seeded working draft, no pages lost —
//! and the same call must succeed once the fault is
//! removed.
//!
//! Fixtures follow the merge tests' pattern: a
//! minimal synthetic deck imported with `import_blocks`,
//! so every page is a genuine entity. The fault is
//! injected through a second rusqlite connection to the
//! same database file (triggers persist in the schema).

use qimu_core::import::ImportBlockSpec;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-mergeinto-{tag}-{}-{stamp}",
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

// ---------------------------------------------------------------------
// Fault injection + state probes
// ---------------------------------------------------------------------

fn inject_trigger(root: &PathBuf, sql: &str) {
    let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(sql).unwrap();
}

fn arm_dissolve_fault(root: &PathBuf) {
    inject_trigger(
        root,
        "CREATE TRIGGER qimu_fail_dissolve BEFORE DELETE ON units \
         BEGIN SELECT RAISE(ABORT, 'injected dissolve failure'); END;",
    );
}

fn arm_version_insert_fault(root: &PathBuf) {
    inject_trigger(
        root,
        "CREATE TRIGGER qimu_fail_version_insert BEFORE INSERT ON versions \
         BEGIN SELECT RAISE(ABORT, 'injected landing failure'); END;",
    );
}

fn disarm(root: &PathBuf, name: &str) {
    let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {name};"))
        .unwrap();
}

fn unit_version_count(store: &Store, unit_id: &str) -> usize {
    store
        .list_renditions(unit_id)
        .unwrap()
        .iter()
        .map(|r| store.list_versions(&r.id).unwrap().len())
        .sum()
}

// ---------------------------------------------------------------------
// F1: the three merges roll back whole
// ---------------------------------------------------------------------

#[test]
fn page_into_rolls_back_when_the_dissolve_fails() {
    let (root, store) = temp_store("pageinto");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, _sv) =
        import_one_unit(&store, &group.id, "src.pptx", &["源唯一页"]);
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_versions_before = unit_version_count(&store, &tgt_id);

    arm_dissolve_fault(&root);
    let res = store.merge_unit_page_into(&tgt_id, &src_id, "tester");
    assert!(res.is_err(), "the injected dissolve failure must surface");
    disarm(&root, "qimu_fail_dissolve");

    // Nothing happened: the source stands, the target
    // holds exactly what it held — in particular the
    // working draft the landing would have seeded was
    // rolled back with everything else.
    assert!(store.get_unit(&src_id).is_ok(), "source must survive");
    assert_eq!(unit_version_count(&store, &tgt_id), tgt_versions_before);
    assert!(
        store.working_version(&tgt_rend_id).unwrap().is_none(),
        "no seeded working draft may remain"
    );

    // And the merge itself is unharmed by the episode.
    let (draft, _rebinds) = store
        .merge_unit_page_into(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(draft.pages.len(), 3);
    assert!(store.get_unit(&src_id).is_err(), "source dissolves on success");
}

#[test]
fn into_new_draft_rolls_back_when_the_dissolve_fails() {
    let (root, store) = temp_store("newdraft");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, _sv) =
        import_one_unit(&store, &group.id, "src.pptx", &["源第一页", "源第二页"]);
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页"]);
    let tgt_versions_before = unit_version_count(&store, &tgt_id);

    arm_dissolve_fault(&root);
    let res = store.merge_unit_into_new_draft(&tgt_id, &src_id, "tester");
    assert!(res.is_err());
    disarm(&root, "qimu_fail_dissolve");

    assert!(store.get_unit(&src_id).is_ok(), "source must survive");
    assert_eq!(
        unit_version_count(&store, &tgt_id),
        tgt_versions_before,
        "the drafts born before the failure must be rolled back"
    );

    let (created, _rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    assert!(store.get_unit(&src_id).is_err());
}

#[test]
fn merge_into_target_rolls_back_when_the_dissolve_fails() {
    let (root, store) = temp_store("mergeinto");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, _sv) =
        import_one_unit(&store, &group.id, "src.pptx", &["源第一页", "源第二页"]);
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页"]);
    let tgt_versions_before = unit_version_count(&store, &tgt_id);

    arm_dissolve_fault(&root);
    let res = store.merge_unit_into_target(&tgt_id, &src_id, "tester");
    assert!(res.is_err());
    disarm(&root, "qimu_fail_dissolve");

    assert!(store.get_unit(&src_id).is_ok(), "source must survive");
    assert_eq!(unit_version_count(&store, &tgt_id), tgt_versions_before);

    let (created, _rends, _rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    assert!(store.get_unit(&src_id).is_err());
}

// ---------------------------------------------------------------------
// F5: the language move rolls the removal back with the landing
// ---------------------------------------------------------------------

#[test]
fn move_pages_to_language_rolls_back_when_the_landing_fails() {
    let (root, store) = temp_store("langmove");
    let group = store.create_group("G").unwrap();
    let (unit_id, rend_id, _v) = import_one_unit(
        &store,
        &group.id,
        "deck.pptx",
        &["第一页", "第二页", "第三页"],
    );
    // A working draft is a move source (its pages are
    // given up, not copied).
    let working = store.seed_working_draft(&rend_id, "tester").unwrap();
    assert_eq!(working.pages.len(), 3);
    let moved_page = working.pages[1].id.clone();
    let rends_before = store.list_renditions(&unit_id).unwrap().len();

    arm_version_insert_fault(&root);
    let res = store.move_pages_to_language(
        &unit_id,
        &working.id,
        &[moved_page.clone()],
        "en",
        "tester",
    );
    assert!(res.is_err(), "the injected landing failure must surface");
    disarm(&root, "qimu_fail_version_insert");

    // The removal was rolled back with the landing: the
    // draft keeps all three pages and no English line
    // was born.
    let after = store.get_version(&working.id).unwrap();
    assert_eq!(after.pages.len(), 3, "no page may be lost to the fault");
    assert!(after.pages.iter().any(|p| p.id == moved_page));
    assert_eq!(store.list_renditions(&unit_id).unwrap().len(), rends_before);

    // The same move succeeds once the fault is gone.
    let outcome = store
        .move_pages_to_language(&unit_id, &working.id, &[moved_page], "en", "tester")
        .unwrap();
    assert_eq!(outcome.moved, 1);
    assert!(!outcome.copied, "a draft source moves, not copies");
    let after = store.get_version(&working.id).unwrap();
    assert_eq!(after.pages.len(), 2);
}
