//! Version-set membership end to end (user ruling
//! 2026-12-05 15:56): a language's version joins a set
//! WHOLE — its page list is that language's list in
//! the set, in its own order, however long — and
//! leaves by renumbering out. The four scenarios the
//! ruling names: uneven page counts presenting in
//! full, the right-rail reorder moving the
//! presentation order, unbinding returning the
//! presentation to missing, and an unbound version
//! never being named. Versions carry real page
//! packages (imported decks), because the reorder
//! moves real fragments.

use qimu_core::import::ImportBlockSpec;
use qimu_core::semver::SemVer;
use qimu_core::store::{LangSwitchItem, Store};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-set-membership-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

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
fn item(version_id: &str) -> LangSwitchItem {
    LangSwitchItem {
        version_id: version_id.to_string(),
        pages: None,
        follow_latest: false,
    }
}

/// One module: a 1-page Chinese version and a 3-page
/// English version standing at 2.0.0 of its own. The
/// English version's pages come from a scratch import
/// whose packages are re-filed into this module's
/// English rendition, the way a translation build
/// files them. Returns (unit_id, zh_version_id,
/// en_version_id, en_page_ids_in_order).
fn build_pair(store: &Store, group_id: &str) -> (String, String, String, Vec<String>) {
    let (uid, rz, vz_id) = import_one_unit(store, group_id, "zh.pptx", &["中文唯一页"]);
    let zh_ver = store.get_version(&vz_id).unwrap();
    let zh_rend = store.get_rendition(&rz).unwrap();
    let (_u2, _r2, ve_src_id) = import_one_unit(
        store,
        group_id,
        "en.pptx",
        &["EN one", "EN two", "EN three"],
    );
    let ve_src = store.get_version(&ve_src_id).unwrap();
    let pkgs = store.version_page_packages(&ve_src).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..])
        .unwrap()
        .to_bytes()
        .unwrap();
    let en_rend = store
        .get_or_create_rendition(&uid, &zh_rend.form, "en")
        .unwrap();
    let en_ver = store
        .insert_version_from_pages(
            &en_rend.id,
            SemVer::new(2, 0, 0),
            zh_ver.basis_revision,
            "tester",
            "",
            "normal",
            &ve_src.pages,
            &vec![String::new(); 3],
            &vec![String::new(); 3],
            Some(&frag),
        )
        .unwrap();
    assert_eq!(en_ver.lang, "en");
    let en_pages = page_ids(&en_ver);
    assert_eq!(en_pages.len(), 3);
    (uid, vz_id, en_ver.id.clone(), en_pages)
}

/// Scenario 1: a 1-page Chinese version and a 3-page
/// English version bound into one set — the English
/// presentation is the member's whole 3-page list in
/// its own order, the Chinese presentation its single
/// page. No page is "unbound" inside a member.
#[test]
fn set_presentation_lists_each_language_in_full() {
    let root = temp_root("full");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (uid, vz, ve, en_pages) = build_pair(&store, &group.id);
    let zh_ver = store.get_version(&vz).unwrap();

    store.bind_version_into_set(&uid, &ve, &vz).unwrap();
    let en_ver = store.get_version(&ve).unwrap();
    assert_eq!(
        en_ver.semver, zh_ver.semver,
        "joining the set takes the set's number"
    );

    let out = store.lang_switch_resolve(&[item(&vz)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, ve);
    assert_eq!(
        r.entry.as_ref().unwrap().excerpt_slots.as_deref(),
        Some(en_pages.as_slice()),
        "all three English pages, in the member's own order"
    );
    assert!(r.missing_pages.is_empty());

    let back = store.lang_switch_resolve(&[item(&ve)], "zh");
    let rb = &back.entries[0];
    assert_eq!(rb.state, "bound");
    assert_eq!(rb.home.as_ref().unwrap().version_id, vz);
    let zh_pages = page_ids(&zh_ver);
    assert_eq!(zh_pages.len(), 1);
    assert_eq!(
        rb.entry.as_ref().unwrap().excerpt_slots.as_deref(),
        Some(zh_pages.as_slice())
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

/// Scenario 2: the right-rail drag reorders the member
/// version's own page order, and the set presentation
/// follows the new order.
#[test]
fn rail_reorder_moves_the_presentation_order() {
    let root = temp_root("reorder");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (uid, vz, ve, en_pages) = build_pair(&store, &group.id);
    store.bind_version_into_set(&uid, &ve, &vz).unwrap();

    let mut order = en_pages.clone();
    order.rotate_left(1);
    store.reorder_member_pages(&ve, &order).unwrap();
    assert_eq!(page_ids(&store.get_version(&ve).unwrap()), order);

    let out = store.lang_switch_resolve(&[item(&vz)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(
        r.entry.as_ref().unwrap().excerpt_slots.as_deref(),
        Some(order.as_slice()),
        "the presentation reads the member's pages in their new order"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

/// Scenario 3: unbinding renumbers the English version
/// out of the set; the English presentation falls back
/// to missing and the language union no longer names
/// English for the Chinese entry.
#[test]
fn unbind_renumbers_out_and_presentation_falls_back() {
    let root = temp_root("unbind");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (uid, vz, ve, _en_pages) = build_pair(&store, &group.id);
    let zh_ver = store.get_version(&vz).unwrap();
    store.bind_version_into_set(&uid, &ve, &vz).unwrap();

    store.unbind_version_from_set(&uid, &ve).unwrap();
    assert_ne!(
        store.get_version(&ve).unwrap().semver,
        zh_ver.semver,
        "the departed version left the set's number"
    );
    assert_eq!(store.bound_version_set(&vz).len(), 1);

    let out = store.lang_switch_resolve(&[item(&vz)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
    let probe = store.lang_switch_resolve(&[item(&vz)], "");
    assert_eq!(probe.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

/// Scenario 4: a version that was never bound into the
/// set (it stands at its own number) is no member —
/// the presentation never names it and the label
/// digest credits neither side.
#[test]
fn unbound_version_is_never_named_by_presentation() {
    let root = temp_root("unbound");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (uid, vz, ve, _en_pages) = build_pair(&store, &group.id);
    let zh_ver = store.get_version(&vz).unwrap();
    assert_ne!(store.get_version(&ve).unwrap().semver, zh_ver.semver);

    let out = store.lang_switch_resolve(&[item(&vz)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none(), "an unbound version is never the home");
    assert_eq!(out.available_langs, vec!["zh".to_string()]);

    let digest = store.bound_langs_by_version(&uid).unwrap();
    for (vid, langs) in &digest {
        assert!(
            langs.is_empty(),
            "{vid} wears no bound-language label while nothing is bound"
        );
    }
    let _ = ve;
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
