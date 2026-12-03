//! Coverage for the #30 card-drag merge's formalize
//! route (user ruling 2026-12-03 18:51, option B,
//! revising the 16:26 sub-rule for FOREIGN lines
//! only): an unpublished line in a language the target
//! does not speak — a working draft, a parked draft
//! heading its line — is formalized by the drag,
//! exactly as the #31 in-page paths formalize an
//! involved draft:
//!
//! * it is born whole as a NORMAL version of the
//!   target's (form, language) rendition, numbered
//!   through the binding same-number channel (the
//!   target counterpart's published number borrowed
//!   first; the standing publish rule behind it), so
//!   every counterpart consumer — language switching,
//!   the #105 module list, the #31 fold — sees it at
//!   once instead of reporting it unbound;
//! * a mixed source still runs its routes side by
//!   side in the one gesture (Chinese published line
//!   drafts, English draft line formalizes), and ONE
//!   undo reverses the whole gesture, restoring the
//!   source WITH its draft form;
//! * the fence: a SAME-language working draft still
//!   takes the draft route — the 16:26 ruling stands
//!   for the colliding side.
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

use qimu_core::store::LangSwitchItem;

/// A module whose ONLY line is an English working draft
/// (its published head recalled, so the working draft is
/// the line's sole merge candidate) dragged onto a
/// Chinese module: the draft is formalized by the drag —
/// born as a NORMAL English version of the target,
/// numbered with the target counterpart's number — and
/// the counterpart consumers see it at once.
#[test]
fn pure_foreign_working_draft_formalizes_with_counterpart_number() {
    let (_root, store) = temp_store("purework");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let ver = store.get_version(&ver_id).unwrap();
    let ver = store.set_version_language(&ver.id, "en").unwrap();
    let working = store.seed_working_draft(&src_rend_id, "tester").unwrap();
    assert_eq!(working.status, "working");
    // Recall the published head: the working draft is
    // now the English line's only candidate.
    store.set_version_status(&ver.id, "recalled").unwrap();
    let (tgt_id, _tr, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();
    assert_eq!(tgt_ver.semver, "1.0.0");

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1, "one candidate, one birth");
    let born = &created[0];
    assert_eq!(
        born.status, "normal",
        "a foreign working draft is formalized by the drag, not born as a draft"
    );
    assert_eq!(born.lang, "en");
    assert_eq!(
        born.semver, tgt_ver.semver,
        "the binding same-number channel: the target counterpart's number, borrowed"
    );
    assert_eq!(page_ids(born), page_ids(&working));
    assert_eq!(created_rends.len(), 1);
    assert_eq!(born.rendition_id, created_rends[0].id);
    // The core fact the #105 module list reads: the
    // target's English rendition now HOLDS A PUBLISHED
    // version, so the English module appears.
    let en_versions = store.list_versions(&born.rendition_id).unwrap();
    assert!(en_versions
        .iter()
        .any(|v| v.id == born.id && v.status == "normal"));
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
    assert!(store.get_unit(&src_id).is_err());

    // Language switching reaches it at once: resolving
    // the target's Chinese head to English lands on the
    // formalized version as its home (same number
    // preferred, pages paired by position).
    let out = store.lang_switch_resolve(
        &[LangSwitchItem {
            version_id: tgt_ver_id.clone(),
            pages: None,
        }],
        "en",
    );
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(
        out.entries[0].home.as_ref().unwrap().version_id,
        born.id,
        "the formalized version is the switch's counterpart home"
    );

    // One undo reverses the gesture: the formalized
    // birth and its created rendition go, the source
    // comes back WITH its working draft (the source is
    // restored whole from its snapshot — the
    // formalization lives only in the born row the undo
    // removes, exactly like an absorbed birth).
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert!(store.get_version(&born.id).is_err());
    let back = store.working_version(&src_rend_id).unwrap();
    assert_eq!(back.map(|w| w.id), Some(working.id.clone()));

    // Redo re-applies: same born row, same number.
    store
        .redo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let born_back = store.get_version(&born.id).unwrap();
    assert_eq!(born_back.status, "normal");
    assert_eq!(born_back.semver, tgt_ver.semver);
    assert_eq!(born_back.lang, "en");
}

/// A mixed source — a published Chinese line plus an
/// English line whose head is a PARKED draft (no
/// published English version): one gesture, two routes —
/// the Chinese line drafts (16:26 standing), the English
/// draft line formalizes with the counterpart's number.
#[test]
fn mixed_source_english_parked_draft_formalizes_while_chinese_drafts() {
    let (_root, store) = temp_store("mixedpark");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, zh_ver_id) = import_one_unit(
        &store,
        &group.id,
        "src.pptx",
        &["中文第一页", "中文第二页", "中文第三页"],
    );
    let zh_ver = store.get_version(&zh_ver_id).unwrap();
    // The English line: a parked draft only, born into
    // an English rendition of the source.
    let src_rend = store.get_rendition(&src_rend_id).unwrap();
    let en_rend = store
        .get_or_create_rendition(&src_id, &src_rend.form, "en")
        .unwrap();
    let pkgs = store.version_page_packages(&zh_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..2])
        .unwrap()
        .to_bytes()
        .unwrap();
    let parked = store
        .insert_draft_from_pages(
            &en_rend.id,
            zh_ver.basis_revision,
            "tester",
            "",
            &zh_ver.pages[..2],
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            &frag,
        )
        .unwrap();
    assert_eq!(parked.status, "draft");
    assert!(parked.semver.is_empty(), "drafts carry no number");
    // The target speaks Chinese only.
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2, "one birth per source line");
    // Chinese line: the draft route, verbatim.
    let draft = created.iter().find(|v| v.lang == "zh").unwrap();
    assert_eq!(draft.status, "draft");
    assert!(draft.semver.is_empty());
    assert_eq!(draft.rendition_id, tgt_rend_id);
    assert_eq!(page_ids(draft), page_ids(&zh_ver));
    // English parked draft: formalized by the drag,
    // numbered with the target counterpart's number.
    let born = created.iter().find(|v| v.lang == "en").unwrap();
    assert_eq!(born.status, "normal");
    assert_eq!(born.semver, tgt_ver.semver);
    assert_eq!(page_ids(born), page_ids(&parked));
    assert_eq!(created_rends.len(), 1);
    assert_eq!(born.rendition_id, created_rends[0].id);
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
    assert!(store.get_unit(&src_id).is_err());

    // One undo restores the whole source — the parked
    // draft back as a parked draft.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_dual_route(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    let parked_back = store.get_version(&parked.id).unwrap();
    assert_eq!(parked_back.status, "draft");
    assert!(store.get_version(&born.id).is_err());
    assert!(store.get_version(&draft.id).is_err());
}

/// A module whose only candidate is a parked English
/// draft (its imported Chinese head recalled, its
/// English rendition holding nothing else): the parked
/// draft formalizes, and nothing else is born.
#[test]
fn pure_foreign_parked_draft_formalizes() {
    let (_root, store) = temp_store("purepark");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let ver = store.get_version(&ver_id).unwrap();
    let src_rend = store.get_rendition(&src_rend_id).unwrap();
    let en_rend = store
        .get_or_create_rendition(&src_id, &src_rend.form, "en")
        .unwrap();
    let pkgs = store.version_page_packages(&ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs)
        .unwrap()
        .to_bytes()
        .unwrap();
    let parked = store
        .insert_draft_from_pages(
            &en_rend.id,
            ver.basis_revision,
            "tester",
            "",
            &ver.pages,
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            &frag,
        )
        .unwrap();
    assert_eq!(parked.status, "draft");
    // Recall the imported head: the parked English
    // draft is the module's only merge candidate.
    store.set_version_status(&ver.id, "recalled").unwrap();
    let (tgt_id, _tr, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();

    let (created, created_rends, _rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1, "the parked draft is the only candidate");
    let born = &created[0];
    assert_eq!(born.status, "normal");
    assert_eq!(born.lang, "en");
    assert_eq!(born.semver, tgt_ver.semver);
    assert_eq!(page_ids(born), page_ids(&parked));
    assert_eq!(created_rends.len(), 1);
    assert!(store.get_unit(&src_id).is_err());
}

/// The fence (16:26, standing for the colliding side):
/// a SAME-language working draft dragged with its line
/// still takes the draft route — it is NOT formalized,
/// and neither is its published head.
#[test]
fn same_language_working_draft_stays_a_draft() {
    let (_root, store) = temp_store("samework");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let working = store.seed_working_draft(&src_rend_id, "tester").unwrap();
    assert_eq!(working.status, "working");
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    let (created, created_rends, _rebinds) = store
        .merge_unit_dual_route(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2, "the head and its working draft both land");
    assert!(
        created.iter().all(|v| v.status == "draft" && v.semver.is_empty()),
        "a colliding line's work is never formalized by the drag: {created:?}"
    );
    assert!(created_rends.is_empty());
    assert!(created
        .iter()
        .any(|v| page_ids(v) == page_ids(&working)));
    assert!(store.get_unit(&src_id).is_err());
}
