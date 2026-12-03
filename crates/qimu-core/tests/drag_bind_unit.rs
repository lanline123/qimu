//! Regression coverage for the #30 card-drag DIRECT
//! BINDING (user ruling 2026-12-03): a foreign-language
//! single card dropped on a single card binds by
//! reference instead of merging.
//!
//! * a pure-foreign source binds, page by page in order,
//!   its extra pages landing on the target's last page —
//!   and the source block does NOT dissolve;
//! * a side holding more than one published version (or
//!   a group member that does) declines the whole
//!   gesture, so the caller falls back to the standing
//!   merge;
//! * a shared language declines too (the mixed case
//!   keeps the merge);
//! * binding onto a member of an existing group
//!   continues the group: the new language pairs against
//!   the group's highest-priority-language unit;
//! * a working draft on a side neither breaks the
//!   premise nor takes part — no row names it.
//!
//! Fixtures follow the merge regression's pattern (the
//! file-layer synthetic deck through the real import
//! path), so every page is a genuine entity.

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

#[test]
fn pure_foreign_single_cards_bind_and_source_survives() {
    let (_root, store) = temp_store("pure");
    let group = store.create_group("G").unwrap();
    let (tgt_id, _tr, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, _sr, src_ver_id) = import_one_unit(
        &store,
        &group.id,
        "src.pptx",
        &["Source one", "Source two", "Source three"],
    );
    let src_ver = mark_lang(&store, &src_ver_id, "en");
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();

    let outcome = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(outcome.bound, "pure foreign single cards must bind");
    assert_eq!(outcome.anchor_unit_id, tgt_id);
    assert_eq!(outcome.anchor_version_id, tgt_ver_id);
    assert_eq!(outcome.created.len(), 3, "one row per source page");
    // Pairing: in order; the extra source page lands on
    // the target's LAST page.
    let mut rows = store.list_page_bindings(&tgt_id).unwrap();
    rows.sort_by_key(|r| r.to_slot);
    assert_eq!(rows.len(), 3);
    let src_pages = page_ids(&src_ver);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.from_version_id, tgt_ver_id);
        assert_eq!(row.to_version_id, src_ver_id);
        assert_eq!(row.to_slot, i as i64);
        assert_eq!(row.to_page_id, src_pages[i]);
        assert_eq!(
            row.from_slot,
            (i as i64).min(1),
            "slot {i} pairs in order, the excess on the last page"
        );
        assert_eq!(row.lang, "en", "the row files under the bound page's language");
    }
    // Nothing moved: both units and both versions stand
    // exactly as they were — the source does NOT dissolve.
    assert!(store.get_unit(&src_id).is_ok(), "the source must survive");
    let src_after = store.get_version(&src_ver_id).unwrap();
    assert_eq!(page_ids(&src_after), src_pages);
    let tgt_after = store.get_version(&tgt_ver_id).unwrap();
    assert_eq!(page_ids(&tgt_after), page_ids(&tgt_ver));
    // The target version's bound-language digest gains
    // English — the derivation the #30 card label reads.
    let digest = store.bound_langs_by_version(&tgt_id).unwrap();
    let tgt_langs = digest
        .iter()
        .find(|(vid, _)| vid == &tgt_ver_id)
        .map(|(_, ls)| ls.clone())
        .unwrap_or_default();
    assert!(
        tgt_langs.iter().any(|l| l == "en"),
        "the target version must wear the en label: {tgt_langs:?}"
    );

    // Re-dragging the same pair is still a bind, with no
    // new rows — an undo built on `created` stays honest.
    let again = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(again.bound);
    assert!(again.created.is_empty(), "an idempotent re-drag creates nothing");
    assert_eq!(store.list_page_bindings(&tgt_id).unwrap().len(), 3);
}

#[test]
fn multi_version_target_declines_and_writes_nothing() {
    let (_root, store) = temp_store("multitgt");
    let group = store.create_group("G").unwrap();
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    add_second_published(&store, &tgt_rend_id, &tgt_ver_id);
    let (src_id, _sr, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Source one", "Source two"]);
    mark_lang(&store, &src_ver_id, "en");

    let outcome = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(!outcome.bound, "a two-version target is outside the premise");
    assert!(outcome.created.is_empty());
    assert!(
        store.list_page_bindings(&tgt_id).unwrap().is_empty(),
        "a decline writes no rows"
    );
    assert!(store.get_unit(&src_id).is_ok(), "and the source stands");
}

#[test]
fn multi_version_source_declines_and_writes_nothing() {
    let (_root, store) = temp_store("multisrc");
    let group = store.create_group("G").unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Source one", "Source two"]);
    mark_lang(&store, &src_ver_id, "en");
    add_second_published(&store, &src_rend_id, &src_ver_id);

    let outcome = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(!outcome.bound, "a two-version source is outside the premise");
    assert!(outcome.created.is_empty());
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
    assert!(store.get_unit(&src_id).is_ok());
}

#[test]
fn shared_language_declines() {
    let (_root, store) = temp_store("shared");
    let group = store.create_group("G").unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (src_id, _sr, _sv) =
        import_one_unit(&store, &group.id, "src.pptx", &["同源第一页", "同源第二页"]);

    // Both sides Chinese: the gesture is a merge case,
    // never a bind.
    let outcome = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(!outcome.bound, "a shared language declines to the merge");
    assert!(outcome.created.is_empty());
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
}

#[test]
fn binding_into_a_group_pairs_against_its_top_language_unit() {
    let (_root, store) = temp_store("group");
    let group = store.create_group("G").unwrap();
    // A: the Chinese unit (2 pages). B: English (2 pages),
    // already bound to A by one cross row — the group
    // {A, B} stands before the drag.
    let (a_id, _ar, a_ver_id) =
        import_one_unit(&store, &group.id, "a.pptx", &["甲第一页", "甲第二页"]);
    let (b_id, _br, b_ver_id) =
        import_one_unit(&store, &group.id, "b.pptx", &["B one", "B two"]);
    let b_ver = mark_lang(&store, &b_ver_id, "en");
    store
        .add_cross_page_binding(
            &a_id,
            &a_ver_id,
            0,
            &b_ver_id,
            0,
            &b_ver.pages[0].id,
            "tester",
        )
        .unwrap();
    // C: Japanese (3 pages), dropped onto B — a group
    // member, not the anchor.
    let (c_id, _cr, c_ver_id) = import_one_unit(
        &store,
        &group.id,
        "c.pptx",
        &["丙第一页", "丙第二页", "丙第三页"],
    );
    mark_lang(&store, &c_ver_id, "ja");

    let outcome = store.drag_bind_unit(&b_id, &c_id, "tester").unwrap();
    assert!(outcome.bound, "a new language binds into the group");
    assert_eq!(
        outcome.anchor_unit_id, a_id,
        "the group's highest-priority-language unit anchors the pairing"
    );
    assert_eq!(outcome.created.len(), 3, "one row per Japanese page");
    for row in &outcome.created {
        assert_eq!(row.unit_id, a_id, "rows are filed under the anchor");
        assert_eq!(row.from_version_id, a_ver_id);
        assert_eq!(row.to_version_id, c_ver_id);
        assert_eq!(row.lang, "ja");
    }
    // C belongs to the group now: its related rows reach A.
    let related = store.list_related_page_bindings(&c_id).unwrap();
    assert!(
        related.iter().any(|r| r.from_version_id == a_ver_id),
        "C's related rows must reach the anchor unit"
    );
    assert!(store.get_unit(&c_id).is_ok(), "the source survives");
}

#[test]
fn working_draft_neither_breaks_premise_nor_takes_part() {
    let (_root, store) = temp_store("draft");
    let group = store.create_group("G").unwrap();
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    // A working draft on the target, seeded from its
    // published version: not a published version, so the
    // premise still holds — and it is no pairing surface.
    let working = store.seed_working_draft(&tgt_rend_id, "tester").unwrap();
    let (src_id, _sr, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["S one", "S two"]);
    mark_lang(&store, &src_ver_id, "en");

    let outcome = store.drag_bind_unit(&tgt_id, &src_id, "tester").unwrap();
    assert!(outcome.bound, "a working draft must not break the premise");
    assert_eq!(outcome.created.len(), 2);
    assert!(
        outcome
            .created
            .iter()
            .all(|r| r.from_version_id == tgt_ver_id && r.from_version_id != working.id),
        "no row may name the working draft"
    );
}
