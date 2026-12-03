//! Regression coverage for the #30 card-drag MIXED-
//! LANGUAGE SPLIT (user ruling 2026-12-03): a source
//! group carrying both a language the target speaks and
//! a foreign one splits in one drop — shared lines are
//! born as new drafts of the target, foreign lines bind
//! by reference (split out into new blocks first where
//! they shared a unit with a shared line).
//!
//! * a mixed single unit: its Chinese line merges as a
//!   draft stamped Chinese, its English line is split
//!   out into a new block born formally published and
//!   binds to the target, and the source dissolves;
//! * the composite undo reverses all three effects in
//!   one entry and the redo re-applies them;
//! * a source GROUP splits per unit: the shared unit
//!   merges and dissolves, the foreign unit binds in
//!   place and survives;
//! * a line with a version stack, a page-bearing draft
//!   on a unit the gesture would dissolve, and a live
//!   showroom pin on the source each decline the whole
//!   gesture and write nothing (the caller then runs
//!   the standing merge).
//!
//! Fixtures follow the merge/drag-bind regressions'
//! pattern (the file-layer synthetic deck through the
//! real import path), so every page is a genuine entity.

use qimu_core::import::ImportBlockSpec;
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
        "qimu-dragbind-{tag}-{}-{stamp}",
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

/// Stamp the imported version with a language (the
/// per-version marking path) and return the updated row.
fn mark_lang(
    store: &Store,
    ver_id: &str,
    lang: &str,
) -> qimu_core::store::VersionRec {
    store.set_version_language(ver_id, lang).unwrap()
}

/// Give the rendition a SECOND published version over
/// the same pages (the publish path's own birth, the
/// merge regression's pattern) — the unit now stands
/// outside the single-card premise.
fn add_second_published(store: &Store, rend_id: &str, ver_id: &str) {
    let ver = store.get_version(ver_id).unwrap();
    let pkgs = store.version_page_packages(&ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs)
        .unwrap()
        .to_bytes()
        .unwrap();
    let n = ver.pages.len();
    store
        .insert_version_from_pages(
            rend_id,
            SemVer::new(2, 0, 0),
            ver.basis_revision,
            "tester",
            "",
            "normal",
            &ver.pages,
            &vec![String::new(); n],
            &vec![String::new(); n],
            Some(&frag),
        )
        .unwrap();
}


/// Add a second language line to a unit: a new rendition
/// born in `lang` whose published version holds the
/// source version's first `take` pages (the merge
/// regression's construction). Returns the new line's
/// (rendition_id, version_id).
fn add_line(
    store: &Store,
    unit_id: &str,
    src_rend_id: &str,
    src_ver_id: &str,
    lang: &str,
    take: usize,
) -> (String, String) {
    let src_rend = store.get_rendition(src_rend_id).unwrap();
    let rend = store
        .get_or_create_rendition(unit_id, &src_rend.form, lang)
        .unwrap();
    let src_ver = store.get_version(src_ver_id).unwrap();
    let pkgs = store.version_page_packages(&src_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..take])
        .unwrap()
        .to_bytes()
        .unwrap();
    let ver = store
        .insert_version_from_pages(
            &rend.id,
            SemVer::new(1, 0, 0),
            src_ver.basis_revision,
            "tester",
            "",
            "normal",
            &src_ver.pages[..take],
            &vec![String::new(); take],
            &vec![String::new(); take],
            Some(&frag),
        )
        .unwrap();
    assert_eq!(ver.lang, lang, "the line is born speaking its language");
    (rend.id, ver.id)
}

/// Build the mixed single unit: a Chinese deck of three
/// pages plus an English line holding its first two.
/// Returns (unit_id, zh_rend_id, zh_ver_id, en_ver_id).
fn mixed_source(store: &Store, group_id: &str) -> (String, String, String, String) {
    let (src_id, src_rend_id, zh_ver_id) = import_one_unit(
        store,
        group_id,
        "src.pptx",
        &["中文第一页", "中文第二页", "中文第三页"],
    );
    let (_en_rend, en_ver_id) = add_line(store, &src_id, &src_rend_id, &zh_ver_id, "en", 2);
    (src_id, src_rend_id, zh_ver_id, en_ver_id)
}

#[test]
fn mixed_unit_shared_line_merges_foreign_line_splits_out_and_binds() {
    let (_root, store) = temp_store("mixed");
    let group = store.create_group("G").unwrap();
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, _sr, zh_ver_id, en_ver_id) = mixed_source(&store, &group.id);
    let zh_ver = store.get_version(&zh_ver_id).unwrap();
    let en_ver = store.get_version(&en_ver_id).unwrap();
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();
    let src_name = store.get_unit(&src_id).unwrap().name;

    let outcome = store
        .drag_mix_bind_unit(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(outcome.landed, "a mixed single-card source must split");
    assert_eq!(outcome.anchor_unit_id, tgt_id);
    assert_eq!(outcome.anchor_version_id, tgt_ver_id);
    assert_eq!(outcome.dissolved_unit_ids, vec![src_id.clone()]);

    // The shared (Chinese) line: one new numbered draft
    // of the target, stamped with its own language,
    // carrying exactly the Chinese line's pages.
    assert_eq!(outcome.created_versions.len(), 1);
    let draft = &outcome.created_versions[0];
    assert_eq!(draft.status, "draft");
    assert_eq!(draft.lang, "zh");
    assert_eq!(draft.rendition_id, tgt_rend_id);
    assert_eq!(page_ids(draft), page_ids(&zh_ver));

    // The foreign (English) line: split out into a new
    // block whose first version is born formally
    // published, referencing the same page entities.
    assert_eq!(outcome.created_units.len(), 1);
    let new_unit_id = outcome.created_units[0].unit_id.clone();
    let new_ver_id = outcome.created_units[0].version_id.clone();
    assert_ne!(new_unit_id, src_id);
    let new_unit = store.get_unit(&new_unit_id).unwrap();
    assert_eq!(new_unit.name, src_name, "the split-out block keeps the source's name");
    let new_ver = store.get_version(&new_ver_id).unwrap();
    assert_eq!(new_ver.status, "normal", "born formally published");
    assert_eq!(new_ver.lang, "en");
    assert_eq!(page_ids(&new_ver), page_ids(&en_ver));

    // The source dissolved; its page entities stay (the
    // new block and the draft both reference them).
    assert!(store.get_unit(&src_id).is_err(), "the source dissolves");
    // The target's own version is untouched.
    let tgt_after = store.get_version(&tgt_ver_id).unwrap();
    assert_eq!(page_ids(&tgt_after), page_ids(&tgt_ver));

    // The pairing: the new block's pages against the
    // target's pages in order, filed under the target.
    let rows = store.list_page_bindings(&tgt_id).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(outcome.created_bindings.len(), 2);
    let mut rows = rows;
    rows.sort_by_key(|r| r.to_slot);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.from_version_id, tgt_ver_id);
        assert_eq!(row.to_version_id, new_ver_id);
        assert_eq!(row.from_slot, i as i64);
        assert_eq!(row.to_slot, i as i64);
        assert_eq!(row.to_page_id, page_ids(&en_ver)[i]);
        assert_eq!(row.lang, "en");
    }
}

#[test]
fn composite_undo_reverses_all_three_effects_and_redo_reapplies() {
    let (_root, store) = temp_store("undo");
    let group = store.create_group("G").unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, _sr, _zh, _en) = mixed_source(&store, &group.id);

    // The undo pre-image, taken the way the client takes
    // it (every member of the source's binding group —
    // here the unit alone).
    let src_snap = store.snapshot_unit(&src_id).unwrap();
    let outcome = store
        .drag_mix_bind_unit(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(outcome.landed);
    let draft_id = outcome.created_versions[0].id.clone();
    let new_unit_id = outcome.created_units[0].unit_id.clone();
    let draft_snap = store.snapshot_version_row(&draft_id).unwrap();
    let new_unit_snap = store.snapshot_unit(&new_unit_id).unwrap();

    store
        .undo_drag_mix_bind(
            &[src_snap.clone()],
            &[draft_snap.clone()],
            &[new_unit_snap.clone()],
            &outcome.created_bindings,
        )
        .unwrap();
    // All three effects reversed: the source is back
    // exactly, the draft and the split-out block are
    // gone, and no binding row remains.
    assert!(
        store.unit_snapshot_intact(&src_snap).unwrap(),
        "the source returns exactly"
    );
    assert!(store.get_version(&draft_id).is_err(), "the draft is deleted");
    assert!(store.get_unit(&new_unit_id).is_err(), "the split-out block is deleted");
    assert!(
        store.list_page_bindings(&tgt_id).unwrap().is_empty(),
        "the binding rows are deleted"
    );

    // Redo re-applies the recorded gesture wholesale.
    store
        .redo_drag_mix_bind(
            &[src_snap.clone()],
            &[draft_snap],
            &[new_unit_snap],
            &outcome.created_bindings,
        )
        .unwrap();
    assert!(store.get_unit(&src_id).is_err(), "the source dissolves again");
    let draft = store.get_version(&draft_id).unwrap();
    assert_eq!(draft.status, "draft");
    assert!(store.get_unit(&new_unit_id).is_ok(), "the split-out block returns");
    assert_eq!(store.list_page_bindings(&tgt_id).unwrap().len(), 2);
}

#[test]
fn group_source_merges_shared_unit_and_binds_foreign_unit_in_place() {
    let (_root, store) = temp_store("group");
    let group = store.create_group("G").unwrap();
    let (a_id, _ar, _av) =
        import_one_unit(&store, &group.id, "a.pptx", &["甲第一页", "甲第二页"]);
    let (b_id, _br, b_ver_id) =
        import_one_unit(&store, &group.id, "b.pptx", &["Bee one", "Bee two"]);
    mark_lang(&store, &b_ver_id, "en");
    // A and B bound into one group (the pure bind): the
    // dragged card for the mixed gesture is the group.
    let bind = store.drag_bind_unit(&a_id, &b_id, "tester").unwrap();
    assert!(bind.bound);
    let (c_id, _cr, c_ver_id) =
        import_one_unit(&store, &group.id, "c.pptx", &["丙第一页", "丙第二页"]);

    let outcome = store.drag_mix_bind_unit(&c_id, &a_id, "tester").unwrap();
    assert!(outcome.landed, "the group is genuinely mixed and must split");
    assert_eq!(outcome.dissolved_unit_ids, vec![a_id.clone()]);
    assert_eq!(outcome.created_versions.len(), 1, "A's Chinese line merges as a draft");
    assert!(
        outcome.created_units.is_empty(),
        "B is already its own block — it binds in place, no split-out"
    );
    assert!(store.get_unit(&a_id).is_err(), "A dissolves");
    assert!(store.get_unit(&b_id).is_ok(), "B survives in place");
    // The pairing now stands under C, addressed at B's
    // standing version.
    let rows = store.list_page_bindings(&c_id).unwrap();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.from_version_id, c_ver_id);
        assert_eq!(row.to_version_id, b_ver_id);
        assert_eq!(row.lang, "en");
    }
}

#[test]
fn stacked_line_declines_and_writes_nothing() {
    let (_root, store) = temp_store("stacked");
    let group = store.create_group("G").unwrap();
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, src_rend_id, zh_ver_id, _en) = mixed_source(&store, &group.id);
    // The Chinese line gains a second published version:
    // a stack is outside the premise (which version
    // would anything bind?).
    add_second_published(&store, &src_rend_id, &zh_ver_id);
    let units_before = store.list_units(None).unwrap().len();
    let tgt_versions_before = store.list_versions(&tgt_rend_id).unwrap().len();

    let outcome = store
        .drag_mix_bind_unit(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(!outcome.landed, "a stacked line declines the whole gesture");
    assert!(outcome.created_versions.is_empty());
    assert!(outcome.created_units.is_empty());
    assert!(outcome.created_bindings.is_empty());
    assert_eq!(store.list_units(None).unwrap().len(), units_before);
    assert_eq!(
        store.list_versions(&tgt_rend_id).unwrap().len(),
        tgt_versions_before
    );
    assert!(store.get_unit(&src_id).is_ok(), "the source stands");
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
}

#[test]
fn page_bearing_draft_on_dissolving_source_declines() {
    let (_root, store) = temp_store("draftguard");
    let group = store.create_group("G").unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, src_rend_id, _zh, _en) = mixed_source(&store, &group.id);
    // A working draft seeded on the Chinese line carries
    // pages; the merge would carry it along as its own
    // draft line, so the split must not dissolve the
    // unit from under it.
    store.seed_working_draft(&src_rend_id, "tester").unwrap();

    let outcome = store
        .drag_mix_bind_unit(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(!outcome.landed, "a page-bearing draft on a dissolving unit declines");
    assert!(store.get_unit(&src_id).is_ok(), "the source stands");
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
}

#[test]
fn live_pinned_source_declines_and_writes_nothing() {
    let (_root, store) = temp_store("pinned");
    let group = store.create_group("G").unwrap();
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, _sr, zh_ver_id, _en) = mixed_source(&store, &group.id);
    // A live showroom item pins the source's Chinese
    // version: the merge's publish-pin guard refuses the
    // dissolve, so the split declines and lets the merge
    // report the guard in its own words.
    let item = store
        .insert_showroom("演示", "", None, Some("c1"), "tester", "live", None, "company")
        .unwrap();
    store
        .set_showroom_pins(&item.id, "c1", &[zh_ver_id])
        .unwrap();
    let tgt_versions_before = store.list_versions(&tgt_rend_id).unwrap().len();

    let outcome = store
        .drag_mix_bind_unit(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(!outcome.landed, "a pinned source declines the whole gesture");
    assert!(outcome.created_versions.is_empty());
    assert!(outcome.created_units.is_empty());
    assert_eq!(
        store.list_versions(&tgt_rend_id).unwrap().len(),
        tgt_versions_before
    );
    assert!(store.get_unit(&src_id).is_ok(), "the source stands");
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
}
