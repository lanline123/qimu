//! Coverage for the #30 card-drag merge under the
//! MERGE MODEL of user ruling 2026-12-05
//! 01:25/01:29/01:32 (this file's previous form covered
//! the retired 2026-12-03 dual-route per-line judgment;
//! its scenarios are re-asserted here under the new
//! model, with each changed assertion's reason stated
//! at the assertion):
//!
//! * ONE whole-merge judgment: the target holding
//!   exactly one language and one version, the source
//!   exactly one version, and the two versions'
//!   languages differing — and only then — binds
//!   directly: the source version MOVES into the
//!   target's (form, source-language) rendition, stands
//!   published at the TARGET version's number (binding
//!   same-number), and the pair's page bindings are
//!   written explicitly.
//! * Every other case: ALL source versions become
//!   drafts of the target — the ROWS move (ids, pages
//!   and identity preserved), live rows take draft
//!   status and lose their number, and a rendition
//!   whose (form, language) pair the target lacks is
//!   re-homed whole.
//! * One Ctrl+Z reverses the whole gesture either way.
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
        "qimu-dualroute-{tag}-{}-{stamp}",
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
fn pure_foreign_single_versions_directly_bind_at_target_number() {
    // Was: pure_foreign_line_absorbs_as_formal_version_
    // keeping_number — the absorb route kept the SOURCE
    // version's number and wrote no bindings. The new
    // model's simple case binds at the TARGET version's
    // number (binding same-number: the pair shares one
    // number) and writes the pair's page bindings
    // explicitly (entry resolution reads explicit
    // binding sets only, ruling 2026-12-05 01:37).
    let (_root, store) = temp_store("bind");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) = import_one_unit(
        &store,
        &group.id,
        "src.pptx",
        &["源稿第一页", "源稿第二页", "源稿第三页"],
    );
    let src_ver = store.get_version(&src_ver_id).unwrap();
    // The source card speaks English (the user's repro:
    // a pure-English card dragged onto a Chinese card).
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    assert_eq!(src_ver.status, "normal");
    assert!(!src_ver.semver.is_empty());
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    // Give the target its own distinct number so the
    // same-number rule is observable: the bound source
    // version must take THIS number, not keep its own.
    store
        .renumber_version(&tgt_ver_id, SemVer::new(2, 0, 0))
        .unwrap();
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();
    assert_eq!(tgt_ver.semver, "2.0.0");
    assert_ne!(src_ver.semver, tgt_ver.semver);
    let tgt_rends_before = store.list_renditions(&tgt_id).unwrap().len();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1, "one version moved");
    let bound = &created[0];
    // Identity: the moved row IS the source version —
    // the old absorb route BORN a new row with a new id.
    assert_eq!(bound.id, src_ver_id);
    assert_eq!(bound.status, "normal");
    assert_eq!(
        bound.semver, tgt_ver.semver,
        "binding same-number: the pair shares the target version's number"
    );
    assert_eq!(bound.lang, "en");
    assert_eq!(page_ids(bound), page_ids(&src_ver));
    // The bind created the target's (form, en) rendition
    // and the version lives in it.
    assert_eq!(created_rends.len(), 1);
    assert_eq!(created_rends[0].unit_id, tgt_id);
    assert_eq!(created_rends[0].lang, "en");
    assert_eq!(bound.rendition_id, created_rends[0].id);
    // The pair's page bindings stand EXPLICITLY (the
    // old absorb route wrote none): page by page in
    // position order over the overlap (2 of 3 pages).
    let bindings = store.list_page_bindings(&tgt_id).unwrap();
    assert_eq!(bindings.len(), 2, "the overlap binds page by page");
    for (i, b) in bindings.iter().enumerate() {
        assert_eq!(b.from_version_id, src_ver_id);
        assert_eq!(b.to_version_id, tgt_ver_id);
        assert_eq!(b.from_slot, i as i64);
        assert_eq!(b.to_slot, i as i64);
    }
    // The source dissolved; the target's own version is
    // untouched in its own rendition.
    assert!(store.get_unit(&src_id).is_err());
    let tgt_versions = store.list_versions(&tgt_rend_id).unwrap();
    assert_eq!(tgt_versions.len(), 1);
    assert_eq!(tgt_versions[0].id, tgt_ver_id);

    // One undo reverses the whole gesture: the moved row
    // returns to the source with its OWN number and
    // status, the created rendition and bindings go, the
    // source comes back whole.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    let restored = store.get_version(&src_ver_id).unwrap();
    assert_eq!(restored.rendition_id, src_rend_id);
    assert_eq!(restored.status, "normal");
    assert_eq!(
        restored.semver, src_ver.semver,
        "undo restores the source version's own number"
    );
    assert!(
        store.list_page_bindings(&tgt_id).unwrap().is_empty(),
        "the created bindings go with the undo"
    );
    assert_eq!(
        store.list_renditions(&tgt_id).unwrap().len(),
        tgt_rends_before,
        "the created rendition goes with the undo"
    );

    // Redo: the bind re-applies — same row, target's
    // number, twin rendition, bindings re-created;
    // source dissolved again.
    store
        .redo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let back = store.get_version(&src_ver_id).unwrap();
    assert_eq!(back.status, "normal");
    assert_eq!(back.semver, tgt_ver.semver);
    assert_eq!(back.lang, "en");
    assert_eq!(back.rendition_id, created_rends[0].id);
    assert_eq!(store.list_page_bindings(&tgt_id).unwrap().len(), 2);
}

#[test]
fn mixed_source_all_versions_become_drafts() {
    // Was: mixed_source_routes_each_line_and_one_undo_
    // reverses_both — the zh line collided into a born
    // draft and the en line absorbed as a formal version.
    // The new model makes ONE judgment for the whole
    // gesture: the source holds TWO versions, so there
    // is no direct bind — every version becomes a draft,
    // by identity.
    let (_root, store) = temp_store("mixed");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, zh_ver_id) = import_one_unit(
        &store,
        &group.id,
        "src.pptx",
        &["中文第一页", "中文第二页", "中文第三页"],
    );
    let zh_ver = store.get_version(&zh_ver_id).unwrap();
    store.set_version_language(&zh_ver.id, "zh").unwrap();
    // A second, English line on the same source.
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
    // The target speaks Chinese only.
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2, "both source versions moved");
    // The Chinese row moved into the target's own zh
    // rendition (the pair collides) as a draft — the
    // SAME row (the old route born a new draft and
    // dissolved the row).
    let zh_draft = created.iter().find(|v| v.id == zh_ver_id).unwrap();
    assert_eq!(zh_draft.status, "draft");
    assert!(zh_draft.semver.is_empty(), "drafts carry no number");
    assert_eq!(zh_draft.rendition_id, tgt_rend_id);
    assert_eq!(page_ids(zh_draft), page_ids(&zh_ver));
    // The English row is a draft too (the old absorb
    // route kept it formal at its own number) — and its
    // rendition was RE-HOMED whole (the target holds no
    // (form, en) pair), so no rendition was created.
    let en_draft = created.iter().find(|v| v.id == en_ver.id).unwrap();
    assert_eq!(en_draft.status, "draft");
    assert!(
        en_draft.semver.is_empty(),
        "a moved published row loses its number as a draft"
    );
    assert_eq!(en_draft.rendition_id, en_rend.id);
    assert_eq!(page_ids(en_draft), page_ids(&en_ver));
    assert!(
        created_rends.is_empty(),
        "a re-homed rendition is not a created one"
    );
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
    assert!(store.get_unit(&src_id).is_err());
    // The re-homed rendition now files under the target.
    assert_eq!(
        store.get_rendition(&en_rend.id).unwrap().unit_id,
        tgt_id
    );

    // ONE undo reverses the whole gesture and restores
    // the source with both lines formal again.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    let zh_back = store.get_version(&zh_ver_id).unwrap();
    assert_eq!(zh_back.status, "normal");
    assert_eq!(zh_back.semver, zh_ver.semver);
    assert_eq!(zh_back.rendition_id, src_rend_id);
    let en_back = store.get_version(&en_ver.id).unwrap();
    assert_eq!(en_back.status, "normal");
    assert_eq!(en_back.semver, "2.0.0");
    assert_eq!(en_back.rendition_id, en_rend.id);
    assert_eq!(store.get_rendition(&en_rend.id).unwrap().unit_id, src_id);
    assert_eq!(store.list_renditions(&tgt_id).unwrap().len(), 1);

    // Redo re-applies the draft move.
    store
        .redo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    assert_eq!(store.get_version(&zh_ver_id).unwrap().status, "draft");
    let en_again = store.get_version(&en_ver.id).unwrap();
    assert_eq!(en_again.status, "draft");
    assert_eq!(en_again.rendition_id, en_rend.id);
}

#[test]
fn same_language_drag_moves_the_row_as_a_draft() {
    // Was: same_language_drag_is_the_draft_route_verbatim
    // — the landing is still a draft in the target's lead
    // rendition, but it is now the source ROW itself
    // moved (identity), not a fresh draft born from its
    // pages.
    let (_root, store) = temp_store("samlang");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, src_ver_id) = import_one_unit(
        &store,
        &group.id,
        "src.pptx",
        &["源稿第一页", "源稿第二页", "源稿第三页"],
    );
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let (created, created_rends, _rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    assert!(
        created_rends.is_empty(),
        "a same-language drag creates no rendition"
    );
    let draft = &created[0];
    assert_eq!(draft.id, src_ver_id, "the row itself moved");
    assert_eq!(draft.status, "draft");
    assert!(draft.semver.is_empty());
    assert_eq!(draft.lang, "zh");
    assert_eq!(draft.rendition_id, tgt_rend_id);
    assert_eq!(page_ids(draft), page_ids(&src_ver));
    assert!(store.get_unit(&src_id).is_err());
    // The target's own version is untouched.
    let tgt_versions = store.list_versions(&tgt_rend_id).unwrap();
    assert_eq!(tgt_versions.len(), 2);
    assert!(tgt_versions.iter().any(|v| v.id == tgt_ver_id));
}

#[test]
fn working_draft_of_foreign_line_becomes_a_draft_too() {
    // Was: working_draft_of_foreign_line_formalizes_
    // beside_its_absorbed_head (the 2026-12-03 18:51
    // option-B formalization). The new model knows no
    // per-line routing: a source holding TWO live rows
    // (the published head and its working draft) takes
    // the else branch — BOTH rows become drafts of the
    // target, by identity; nothing is formalized by a
    // drag anymore.
    let (_root, store) = temp_store("workguard");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let ver = store.get_version(&ver_id).unwrap();
    let ver = store.set_version_language(&ver.id, "en").unwrap();
    // The source's unnumbered working draft, seeded from
    // the English head.
    let working = store.seed_working_draft(&src_rend_id, "tester").unwrap();
    assert_eq!(working.status, "working");
    let (tgt_id, _tr, _tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2, "both live rows moved");
    assert!(
        created.iter().all(|v| v.status == "draft"),
        "no row is formalized by the drag: {created:?}"
    );
    assert!(created.iter().all(|v| v.semver.is_empty()));
    let head = created.iter().find(|v| v.id == ver.id).unwrap();
    assert_eq!(page_ids(head), page_ids(&ver));
    assert_eq!(head.lang, "en");
    let work = created.iter().find(|v| v.id == working.id).unwrap();
    assert_eq!(page_ids(work), page_ids(&working));
    // Both rows landed in the one (form, en) rendition
    // the merge created in the target.
    assert_eq!(created_rends.len(), 1);
    assert_eq!(head.rendition_id, created_rends[0].id);
    assert_eq!(work.rendition_id, created_rends[0].id);

    // Undo restores the source WITH its working draft
    // standing as the working draft again and its head
    // formal — the source comes back whole.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    let back_head = store.get_version(&ver.id).unwrap();
    assert_eq!(back_head.status, "normal");
    assert_eq!(back_head.semver, ver.semver);
    let back = store.working_version(&src_rend_id).unwrap();
    assert_eq!(back.map(|w| w.id), Some(working.id.clone()));
    assert_eq!(
        store.list_renditions(&tgt_id).unwrap().len(),
        1,
        "the created rendition goes with the undo"
    );
}
