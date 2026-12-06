//! Whole-deck duplicate prompt, acceptance (line P5-2,
//! design V2 §3): the canonical import's open phase checks
//! the deck's page sequence against the resolved page
//! sequences of the library's canonical indexes. Judged on
//! the final DB state and on the check's own report.
//!
//! The deck scaffold is copied from the local dispatch
//! tests (generated minimal decks, one text run per slide).

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-dup-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Import `deck` into a fresh module and build an index
/// holding one follow-latest entry on the module — the
/// shape the auto-index port (line P5-5) produces from an
/// import. The import is born formal (line UJ), so the
/// imported version anchors the entry directly. Returns
/// (module_id, index_id).
fn import_and_index(
    store: &mut Store,
    deck: &[u8],
    index_name: &str,
) -> (String, String) {
    import_and_index_language(store, deck, index_name, "zh")
}

fn import_and_index_language(
    store: &mut Store,
    deck: &[u8],
    index_name: &str,
    language: &str,
) -> (String, String) {
    let module = store.create_module_record("源模块", "").unwrap();
    let (formal, _) = store
        .import_module_pptx(&module.id, "deck.pptx", deck, Some(language))
        .unwrap();
    assert_eq!(formal.kind, VersionKind::Formal);
    let index_id = store.create_module_index(index_name).unwrap();
    store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "entries",
            &[ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: language.to_string(),
                policy_json: "{\"mode\":\"latest\"}".to_string(),
                entry_json: "{}".to_string(),
            }],
        )
        .unwrap();
    (module.id, index_id)
}

#[test]
fn reimporting_the_same_deck_hits_the_index_it_built() {
    let root = temp_root("same");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let (_module_id, index_id) = import_and_index(&mut store, &deck, "季度索引");

    // The very deck that produced the index hits it — the
    // deck side and the index side flatten through the one
    // global sort (design V2 §3.2).
    let opened = store.open_module_import(&deck, Some("zh"), "deck").unwrap();
    let report = store.check_module_import_duplicate(&opened).unwrap();
    let matched = report.matched.expect("the same deck must hit its own index");
    assert_eq!(matched.index_id, index_id);
    assert_eq!(matched.index_name, "季度索引");
    assert_eq!(matched.page_count, 3);
    assert!(!matched.published);
    assert_eq!(report.incomparable_indexes, 0);

    // "仍导入新的": after the hit, the commit lands anyway —
    // the prompt is not a veto at any layer (design V2 §3.3).
    let other = store.create_module_record("目标模块", "").unwrap();
    let (version, page_count) = store
        .commit_module_import(&other.id, &opened, &deck)
        .unwrap();
    assert_eq!(page_count, 3);
    assert_eq!(version.module_id, other.id);
    let versions = store.list_module_versions(&other.id).unwrap();
    assert_eq!(versions.len(), 1, "exactly one new version landed");
    assert_eq!(
        versions[0].kind,
        VersionKind::Formal,
        "the still-imported version is born formal (line UJ)"
    );

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reimport_check_uses_the_recheck_landing_language_for_known_pages() {
    let root = temp_root("recheck");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    // The standing library fact: these pages live in an en
    // group (the first import named the language explicitly).
    let (_module_id, index_id) =
        import_and_index_language(&mut store, &deck, "英文索引", "en");

    // Re-importing without an explicit language detects the
    // Chinese text as zh at open time, but the commit's
    // recheck landing rule would place the known pages back
    // in their standing en group — so the duplicate check,
    // which mirrors that landing, still hits the en index.
    let opened = store.open_module_import(&deck, None, "deck").unwrap();
    assert!(opened.pages.iter().all(|p| p.language == "zh"));
    let report = store.check_module_import_duplicate(&opened).unwrap();
    let matched = report.matched.expect("the recheck landing must hit the en index");
    assert_eq!(matched.index_id, index_id);
    assert_eq!(matched.page_count, 2);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn changing_one_page_breaks_the_whole_deck_match() {
    let root = temp_root("changed");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let (_module_id, _index_id) = import_and_index(&mut store, &deck, "季度索引");

    // One page differs: no whole-deck hit (page-level reuse
    // still applies inside the commit — a separate mechanism,
    // covered by the fingerprint-reuse acceptance tests).
    let changed = deck_bytes_multi(&["第一页", "改动页"]);
    let opened = store.open_module_import(&changed, Some("zh"), "deck").unwrap();
    let report = store.check_module_import_duplicate(&opened).unwrap();
    assert!(report.matched.is_none());

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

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

fn deck_bytes_multi(texts: &[&str]) -> Vec<u8> {
    let n = texts.len();
    let mut ct = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>             <Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    ct.push_str(
        "<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>"
    );
    for i in 1..=n {
        ct.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    ct.push_str(
        "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>             </Types>"
    );
    let mut sld_ids = String::new();
    let mut pres_rels: Vec<(String, String, String)> = vec![(
        "rId1".into(),
        "slideMaster".into(),
        "slideMasters/slideMaster1.xml".into(),
    )];
    for i in 1..=n {
        sld_ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, i + 1));
        pres_rels.push((format!("rId{}", i + 1), "slide".into(), format!("slides/slide{i}.xml")));
    }
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"              xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>             <p:sldIdLst>{sld_ids}</p:sldIdLst>             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
    );
    let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), ct.into_bytes()),
        ("_rels/.rels".into(), rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes()),
        ("ppt/presentation.xml".into(), pres.into_bytes()),
        ("ppt/_rels/presentation.xml.rels".into(), rels_xml(&pres_rels_refs).into_bytes()),
    ];
    for (i, text) in texts.iter().enumerate() {
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"                  xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>                 </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into_bytes(),
        ));
    }
    parts.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>".as_bytes().to_vec(),
    ));
    parts.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>".as_bytes().to_vec(),
    ));
    parts.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/theme/theme1.xml".into(),
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>".as_bytes().to_vec(),
    ));
    build_zip(&parts)
}

