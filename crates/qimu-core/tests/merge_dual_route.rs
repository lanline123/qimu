//! Coverage for the #30 card-drag merge's DUAL-ROUTE
//! form (user ruling 2026-12-03): each source language
//! line is judged against the target's languages, then
//! routed —
//!
//! * a published line in a language the target does
//!   not speak is absorbed whole as a FORMAL version of
//!   the target keeping the source version's number
//!   (block-level counterpart: the version's language
//!   stamp plus its home block — NO page_bindings rows
//!   are written);
//! * a colliding line lands as an unnumbered draft,
//!   exactly as `merge_unit_into_new_draft` lands it,
//!   so a same-language drag is the old merge verbatim;
//! * a mixed source runs both routes inside the one
//!   gesture, and ONE undo reverses both halves (the
//!   absorb half's created rendition goes with it);
//! * a source's working draft ALWAYS takes the draft
//!   route, even on a foreign line — unpublished work
//!   is never formalized by being dragged.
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
fn pure_foreign_line_absorbs_as_formal_version_keeping_number() {
    let (_root, store) = temp_store("absorb");
    let group = store.create_group("G").unwrap();
    let (src_id, _sr, src_ver_id) = import_one_unit(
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
    let tgt_rends_before = store.list_renditions(&tgt_id).unwrap().len();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1, "one line, one created version");
    let absorbed = &created[0];
    assert_eq!(
        absorbed.status, "normal",
        "a foreign published line is absorbed as a formal version, not a draft"
    );
    assert_eq!(
        absorbed.semver, src_ver.semver,
        "the absorbed version keeps the source version's number"
    );
    assert_eq!(absorbed.lang, "en");
    assert_eq!(page_ids(absorbed), page_ids(&src_ver));
    // The absorb route created the target's (form, en)
    // rendition and the version lives in it.
    assert_eq!(created_rends.len(), 1);
    assert_eq!(created_rends[0].unit_id, tgt_id);
    assert_eq!(created_rends[0].lang, "en");
    assert_eq!(absorbed.rendition_id, created_rends[0].id);
    // Block-level counterpart ONLY: no page binding rows
    // were written for the target.
    assert!(
        store.list_page_bindings(&tgt_id).unwrap().is_empty(),
        "the absorb route must not write page_bindings rows"
    );
    // The source dissolved; the target's own version is
    // untouched in its own rendition.
    assert!(store.get_unit(&src_id).is_err());
    let tgt_versions = store.list_versions(&tgt_rend_id).unwrap();
    assert_eq!(tgt_versions.len(), 1);
    assert_eq!(tgt_versions[0].id, tgt_ver_id);

    // One undo reverses the whole gesture: the absorbed
    // version AND its created rendition go, the source
    // comes back whole.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert!(store.get_version(&src_ver_id).is_ok());
    assert!(store.get_version(&absorbed.id).is_err());
    assert_eq!(
        store.list_renditions(&tgt_id).unwrap().len(),
        tgt_rends_before,
        "the created rendition goes with the undo"
    );

    // Redo: the absorb re-applies — rendition and formal
    // version back with the same ids and number, source
    // dissolved again.
    store
        .redo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let back = store.get_version(&absorbed.id).unwrap();
    assert_eq!(back.status, "normal");
    assert_eq!(back.semver, src_ver.semver);
    assert_eq!(back.lang, "en");
    assert_eq!(back.rendition_id, created_rends[0].id);
}

#[test]
fn mixed_source_routes_each_line_and_one_undo_reverses_both() {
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
    let en_ver = store
        .insert_version_from_pages(
            &en_rend.id,
            SemVer::new(1, 0, 0),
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
    assert_eq!(created.len(), 2, "one birth per source line");
    // The Chinese line collided: an unnumbered draft in
    // the target's lead rendition, the old merge's form.
    let draft = created.iter().find(|v| v.lang == "zh").unwrap();
    assert_eq!(draft.status, "draft");
    assert!(draft.semver.is_empty(), "drafts carry no number");
    assert_eq!(draft.rendition_id, tgt_rend_id);
    assert_eq!(page_ids(draft), page_ids(&zh_ver));
    // The English line did not collide: absorbed as a
    // formal version keeping its number, in a rendition
    // created for it.
    let absorbed = created.iter().find(|v| v.lang == "en").unwrap();
    assert_eq!(absorbed.status, "normal");
    assert_eq!(absorbed.semver, "1.0.0");
    assert_eq!(page_ids(absorbed), page_ids(&en_ver));
    assert_eq!(created_rends.len(), 1);
    assert_eq!(absorbed.rendition_id, created_rends[0].id);
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
    assert!(store.get_unit(&src_id).is_err());

    // ONE undo reverses both halves and restores the
    // whole source (both lines).
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert!(store.get_version(&zh_ver_id).is_ok());
    assert!(store.get_version(&en_ver.id).is_ok());
    assert!(store.get_version(&draft.id).is_err());
    assert!(store.get_version(&absorbed.id).is_err());
    assert_eq!(store.list_renditions(&tgt_id).unwrap().len(), 1);

    // Redo re-applies both halves.
    store
        .redo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let draft_back = store.get_version(&draft.id).unwrap();
    assert_eq!(draft_back.status, "draft");
    let absorbed_back = store.get_version(&absorbed.id).unwrap();
    assert_eq!(absorbed_back.status, "normal");
    assert_eq!(absorbed_back.semver, "1.0.0");
}

#[test]
fn same_language_drag_is_the_draft_route_verbatim() {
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
fn working_draft_of_foreign_line_formalizes_beside_its_absorbed_head() {
    // User ruling 2026-12-03 18:51 (option B) revised
    // the 16:26 sub-rule this test used to guard: a
    // FOREIGN line's working draft no longer stays a
    // draft when dragged — it is formalized by the drag
    // (the same-language working draft still drafts;
    // see the fence in dual_route_formalize.rs).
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
    let (tgt_id, _tr, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(
        created.len(),
        2,
        "the head absorbs, the working draft formalizes"
    );
    assert!(
        created.iter().all(|v| v.status == "normal"),
        "no draft is born for a foreign line anymore: {created:?}"
    );
    // The published head took the absorb route.
    let absorbed = created
        .iter()
        .find(|v| page_ids(v) == page_ids(&ver))
        .unwrap();
    assert_eq!(absorbed.semver, ver.semver);
    assert_eq!(absorbed.lang, "en");
    // The working draft was formalized by the drag: a
    // NORMAL version holding the working draft's pages,
    // numbered through the binding same-number channel —
    // the target counterpart's number (the Chinese
    // head's) borrowed first; the absorbed head already
    // holds that number in this rendition, so the
    // borrowed number steps one minor along the bump
    // chain (the absorb route's standing deviation).
    let formalized = created
        .iter()
        .find(|v| page_ids(v) == page_ids(&working) && v.id != absorbed.id)
        .unwrap();
    assert_eq!(formalized.lang, "en");
    assert_eq!(formalized.rendition_id, absorbed.rendition_id);
    let borrowed = SemVer::parse(&tgt_ver.semver).unwrap();
    let expected = if borrowed.to_string() == ver.semver {
        borrowed.bumped(qimu_core::semver::Increment::Minor)
    } else {
        borrowed
    };
    assert_eq!(formalized.semver, expected.to_string());
    assert_eq!(created_rends.len(), 1);

    // Undo restores the source WITH its working draft
    // (as a working draft — the source comes back whole
    // from its snapshot; the formalized birth in the
    // target goes like any absorbed birth).
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_version(&absorbed.id).is_err());
    assert!(store.get_version(&formalized.id).is_err());
    let back = store.working_version(&src_rend_id).unwrap();
    assert_eq!(back.map(|w| w.id), Some(working.id.clone()));
}
