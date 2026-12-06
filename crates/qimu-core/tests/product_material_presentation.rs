//! Canonical product materials, presentation + export
//! (line SR2-b): the收尾 of the canonical material
//! forms SR2-a landed —
//!
//! - a canonical material's presentation facts come
//!   from its resolved sequence: the cover is the
//!   sequence's first page's version, and the review
//!   mark the face borrows is THAT version's own mark
//!   (marks live on versions alone, user ruling
//!   2026-12-04 22:38 — a marked cover version surfaces
//!   its mark through the material, an unmarked one
//!   surfaces nothing);
//! - a review mark can stand on a canonical module
//!   version at all (the one mark table, keyed by
//!   version id; the two models' id namespaces never
//!   collide);
//! - the export material of a canonical material is
//!   the canonical export snapshot itself
//!   (`canon_export_material` over the material's
//!   resolved entries): assembled, it carries the
//!   resolved pages' real bytes in presentation order
//!   — the same bytes a showroom export of the same
//!   content assembles;
//! - the fallback fact is reported, not hidden: a
//!   request for a language the version does not hold
//!   lands elsewhere and `all_in_language` says so
//!   (the faces mark that presentation 缺译）.

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::pptx::Package;
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-sr2b-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One formal version of a fresh module holding the
/// given (language, marker, fingerprint, notes) pages
/// with real one-page packages, built through the
/// canonical content channel. Returns (module_id,
/// version_id).
fn seed_formal(
    store: &mut Store,
    module_name: &str,
    pages: &[(&str, &str, &str, &str)],
) -> (String, String) {
    let module = store.create_module_record(module_name, "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    for (language, marker, fingerprint, notes) in pages {
        let bytes = deck_bytes_multi(&[marker]);
        store
            .append_module_page_content_with_notes(
                &draft.id,
                language,
                &bytes,
                fingerprint,
                marker,
                "",
                notes,
            )
            .unwrap();
    }
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    (module.id, formal.id)
}

fn entry(version_id: &str, policy: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: policy.to_string(),
        entry_json: "{}".to_string(),
    }
}

/// The slide texts of an assembled deck, in deck order.
fn deck_texts(deck: &Package) -> Vec<String> {
    let slides = qimu_core::pptx::slides(deck).unwrap();
    slides
        .iter()
        .map(|slide| {
            let xml = deck.get_text(&slide.part).unwrap();
            slide_text_of_xml(&xml)
        })
        .collect()
}

#[test]
fn presentation_carries_the_cover_versions_review_mark() {
    let root = temp_root("mark");
    let mut store = Store::open(&root).unwrap();
    let (_module_id, version_id) = seed_formal(
        &mut store,
        "模块甲",
        &[
            ("zh", "SR2B-A1", "fp-a1", ""),
            ("zh", "SR2B-A2", "fp-a2", ""),
            ("en", "SR2B-A1-EN", "fp-a1-en", ""),
        ],
    );
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let by_version = store
        .add_product_material(
            &product.id,
            "ppt",
            "模块版本",
            "module_version",
            &version_id,
            "",
            "",
        )
        .unwrap();

    // Unmarked: the presentation names the cover version
    // and borrows no mark.
    let pres = store
        .product_material_presentation(&by_version, Some("zh"))
        .unwrap()
        .expect("a canonical material presents");
    assert_eq!(pres.cover_version_id, version_id);
    assert_eq!(pres.page_count, 2);
    assert_eq!(pres.landed_language, "zh");
    assert!(pres.all_in_language);
    assert_eq!(pres.mark_source, None);
    let mut langs = pres.languages.clone();
    langs.sort();
    assert_eq!(langs, vec!["en".to_string(), "zh".to_string()]);

    // The mark stands on the version (set through the
    // one mark write, which accepts the canonical id),
    // and the material's presentation borrows it —
    // nothing is written onto the material or product.
    store.set_review_mark(&version_id, "manual").unwrap();
    let pres = store
        .product_material_presentation(&by_version, Some("zh"))
        .unwrap()
        .expect("a canonical material presents");
    assert_eq!(pres.mark_source.as_deref(), Some("manual"));
    store.set_review_mark(&version_id, "machine").unwrap();
    let pres = store
        .product_material_presentation(&by_version, Some("zh"))
        .unwrap()
        .expect("a canonical material presents");
    assert_eq!(pres.mark_source.as_deref(), Some("machine"));
    store.clear_review_mark(&version_id).unwrap();
    let pres = store
        .product_material_presentation(&by_version, Some("zh"))
        .unwrap()
        .expect("a canonical material presents");
    assert_eq!(pres.mark_source, None);

    // The same borrow through an index material whose
    // follow-latest entry resolves to this version.
    let index_id = store.create_module_index("产品索引").unwrap();
    store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "seed",
            &[entry(&version_id, "{\"mode\":\"latest\"}")],
        )
        .unwrap();
    let by_index = store
        .add_product_material(&product.id, "ppt", "新索引", "module_index", &index_id, "", "")
        .unwrap();
    store.set_review_mark(&version_id, "manual").unwrap();
    let pres = store
        .product_material_presentation(&by_index, Some("zh"))
        .unwrap()
        .expect("a canonical material presents");
    assert_eq!(pres.cover_version_id, version_id);
    assert_eq!(pres.page_count, 2);
    assert_eq!(pres.mark_source.as_deref(), Some("manual"));

    // A language the version does not hold lands by
    // fallback and the presentation says so.
    let pres = store
        .product_material_presentation(&by_version, Some("ja"))
        .unwrap()
        .expect("a canonical material presents");
    assert!(!pres.all_in_language);
    // The held language itself lands whole.
    let pres = store
        .product_material_presentation(&by_version, Some("en"))
        .unwrap()
        .expect("a canonical material presents");
    assert!(pres.all_in_language);
    assert_eq!(pres.landed_language, "en");
    assert_eq!(pres.page_count, 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn export_material_carries_the_real_page_bytes() {
    let root = temp_root("export");
    let mut store = Store::open(&root).unwrap();
    let (module_a, ver_a) = seed_formal(
        &mut store,
        "模块甲",
        &[
            ("zh", "SR2B-A1", "fp-a1", "讲稿甲一"),
            ("zh", "SR2B-A2", "fp-a2", ""),
        ],
    );
    let (_module_b, ver_b) = seed_formal(
        &mut store,
        "模块乙",
        &[("zh", "SR2B-B1", "fp-b1", "")],
    );
    let index_id = store.create_module_index("产品索引").unwrap();
    store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "seed",
            &[
                entry(&ver_a, "{\"mode\":\"latest\"}"),
                entry(&ver_b, "{\"mode\":\"locked\"}"),
            ],
        )
        .unwrap();
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let by_index = store
        .add_product_material(&product.id, "ppt", "新索引", "module_index", &index_id, "", "")
        .unwrap();
    let by_version = store
        .add_product_material(&product.id, "ppt", "模块版本", "module_version", &ver_a, "", "")
        .unwrap();
    let _ = module_a;

    // The index material exports both entries' pages in
    // presentation order, bindings naming the versions.
    let (pkgs, bindings, scripts) = store
        .product_material_export(&by_index, Some("zh"))
        .unwrap()
        .expect("a canonical material exports");
    assert_eq!(pkgs.len(), 3);
    let deck = qimu_core::assemble::assemble(&pkgs).unwrap();
    let deck = Package::load(&deck.to_bytes().unwrap()).unwrap();
    assert_eq!(
        deck_texts(&deck),
        vec![
            "SR2B-A1".to_string(),
            "SR2B-A2".to_string(),
            "SR2B-B1".to_string()
        ],
        "the assembled product deck must carry the resolved pages' real bytes in order"
    );
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].version_id, ver_a);
    assert_eq!(
        bindings[0].page_fps,
        vec!["fp-a1".to_string(), "fp-a2".to_string()]
    );
    assert_eq!(bindings[1].version_id, ver_b);
    assert_eq!(
        scripts,
        vec![
            vec!["讲稿甲一".to_string(), String::new()],
            vec![String::new()]
        ]
    );

    // The version material exports its own pages through
    // the same snapshot.
    let (pkgs, bindings, _) = store
        .product_material_export(&by_version, Some("zh"))
        .unwrap()
        .expect("a canonical material exports");
    assert_eq!(pkgs.len(), 2);
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].version_id, ver_a);
    let deck = qimu_core::assemble::assemble(&pkgs).unwrap();
    let deck = Package::load(&deck.to_bytes().unwrap()).unwrap();
    assert_eq!(
        deck_texts(&deck),
        vec!["SR2B-A1".to_string(), "SR2B-A2".to_string()]
    );

    // Legacy materials are not the canonical export's
    // business, for export and presentation alike.
    let deck_material = store
        .add_product_material(&product.id, "ppt", "演示", "deck", "deck-1", "", "")
        .unwrap();
    assert!(store
        .product_material_export(&deck_material, Some("zh"))
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .product_material_presentation(&deck_material, Some("zh"))
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .product_material_canon_entries(&deck_material, Some("zh"))
            .unwrap(),
        None
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal multi-slide deck, generated (the file-layer scaffold's
// pattern: stored-zip entries, hand-written parts) — copied from
// crates/qimu-core/tests/showroom_canon_export.rs.
// ---------------------------------------------------------------------

fn slide_text_of_xml(xml: &str) -> String {
    // The scaffold slides carry exactly one <a:t> run; extract it
    // without pulling the crate's text module into the test.
    let start = xml.find("<a:t>").map(|i| i + 5).unwrap_or(0);
    let end = xml[start..]
        .find("</a:t>")
        .map(|i| start + i)
        .unwrap_or(xml.len());
    xml[start..end].to_string()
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

/// The multi-slide deck scaffold (one slide part per text);
/// a single text yields the single-page package a canonical
/// page entity stores.
fn deck_bytes_multi(texts: &[&str]) -> Vec<u8> {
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
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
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
