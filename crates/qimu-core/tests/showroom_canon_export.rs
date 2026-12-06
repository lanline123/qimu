//! Line SR1-c: canonical showroom export assembly. A
//! canon-anchored showroom item (line SR1-a) exports the
//! presentation its pin board resolves — the export snapshot
//! (`Store::canon_export_material`) takes each resolved
//! entry's version, that version's page sequence in its
//! landed language and reference order, and the page bytes
//! from the canonical content channel, so the assembled deck
//! is page-for-page the deck the presentation shows. Before
//! this line the export funnels only knew the legacy carrier
//! (a commit's old entries + version fragments), and a
//! canonical item exported as an empty deck.
//!
//! Acceptance (SR0 §1.6 criterion 3, SR1-c scope):
//! - the material of a canonical item is non-empty and its
//!   assembled deck's pages match the resolved presentation
//!   page for page, in order, with the entries' speaker
//!   scripts and manifest bindings riding along;
//! - after the pinned version is trashed, the export follows
//!   the same unified chain the presentation follows and
//!   lands on the module's latest active formal version.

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
    let root = std::env::temp_dir().join(format!("qimu-sr1c-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One formal version of a fresh module holding the given zh
/// pages — (slide marker, fingerprint, speaker notes) — built
/// through the canonical content channel, exactly as an
/// import lands them. Returns (module_id, version_id,
/// version_number).
fn seed_formal(
    store: &mut Store,
    module_name: &str,
    pages: &[(&str, &str, &str)],
) -> (String, String, String) {
    let module = store.create_module_record(module_name, "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    for (marker, fingerprint, notes) in pages {
        let bytes = deck_bytes_multi(&[marker]);
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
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
    (
        module.id,
        formal.id,
        formal.number.expect("a formal version carries a number"),
    )
}

fn entry(module_id: &str, version_id: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: "{\"mode\":\"fixed\"}".to_string(),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

/// An index over the given (module, version) pairs, committed,
/// pin-frozen (the publish freeze) and anchored as a
/// canon-anchored showroom item. Returns (index_id,
/// commit_id, showroom_id).
fn seed_canonical_item(store: &mut Store, pairs: &[(&str, &str)]) -> (String, String, String) {
    let index = store
        .create_module_index_in_group("导出索引", "g1", "")
        .unwrap();
    let entries: Vec<ModuleIndexEntry> = pairs
        .iter()
        .enumerate()
        .map(|(i, (module_id, version_id))| entry(module_id, version_id, &format!("e-{i}")))
        .collect();
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let rec = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index.id,
            &commit,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    (index.id, commit, rec.id)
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
fn canon_export_material_matches_the_resolved_presentation_page_for_page() {
    let root = temp_root("pages");
    let mut store = Store::open(&root).unwrap();
    let (mod_a, ver_a, num_a) = seed_formal(
        &mut store,
        "模块甲",
        &[("SR1C-A1", "fp-a1", "讲稿甲一"), ("SR1C-A2", "fp-a2", "")],
    );
    let (mod_b, ver_b, num_b) = seed_formal(&mut store, "模块乙", &[("SR1C-B1", "fp-b1", "")]);
    let (index_id, commit_id, item_id) =
        seed_canonical_item(&mut store, &[(&mod_a, &ver_a), (&mod_b, &ver_b)]);
    let item = store.get_showroom(&item_id).unwrap().unwrap();
    assert_eq!(item.canon_index_id.as_deref(), Some(index_id.as_str()));

    // The presentation read the export must agree with.
    let entries = store
        .read_showroom_canon_entries(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].version_id, ver_a);
    assert_eq!(entries[1].version_id, ver_b);

    let (pkgs, bindings, binding_scripts) = store.canon_export_material(&entries).unwrap();

    // One package per presented page, in presentation order:
    // the assembled deck is page-for-page the presented deck.
    assert_eq!(pkgs.len(), 3);
    let deck = qimu_core::assemble::assemble(&pkgs).unwrap();
    let deck = Package::load(&deck.to_bytes().unwrap()).unwrap();
    assert_eq!(
        deck_texts(&deck),
        vec![
            "SR1C-A1".to_string(),
            "SR1C-A2".to_string(),
            "SR1C-B1".to_string()
        ],
        "the exported deck must carry the resolved pages in order"
    );

    // The bindings name the canonical versions the deck was
    // assembled from, with the pages' fingerprints in order.
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].version_id, ver_a);
    assert_eq!(bindings[0].version_semver, num_a);
    assert_eq!(
        bindings[0].page_fps,
        vec!["fp-a1".to_string(), "fp-a2".to_string()]
    );
    assert_eq!(bindings[1].version_id, ver_b);
    assert_eq!(bindings[1].version_semver, num_b);
    assert_eq!(bindings[1].page_fps, vec!["fp-b1".to_string()]);

    // The speaker scripts ride per entry, per page — the
    // funnel writes them back into the notes pages.
    assert_eq!(
        binding_scripts,
        vec![
            vec!["讲稿甲一".to_string(), String::new()],
            vec![String::new()]
        ]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn canon_export_follows_the_chain_after_the_pinned_version_is_trashed() {
    let root = temp_root("drift");
    let mut store = Store::open(&root).unwrap();
    let (mod_a, ver_a1, _) = seed_formal(&mut store, "模块甲", &[("SR1C-OLD", "fp-old", "")]);
    let (index_id, commit_id, _item_id) = seed_canonical_item(&mut store, &[(&mod_a, &ver_a1)]);

    // A newer formal version ships, then the pinned one is
    // trashed: the unified chain lands the presentation — and
    // with it the export — on the latest active formal.
    let draft = store
        .create_module_version(&mod_a, VersionKind::Draft, None)
        .unwrap();
    let bytes = deck_bytes_multi(&["SR1C-NEW"]);
    store
        .append_module_page_content_with_notes(
            &draft.id, "zh", &bytes, "fp-new", "SR1C-NEW", "", "",
        )
        .unwrap();
    let ver_a2 = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap()
        .id;
    store.delete_module_version(&ver_a1).unwrap();

    let entries = store
        .read_showroom_canon_entries(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, ver_a2);

    let (pkgs, bindings, _) = store.canon_export_material(&entries).unwrap();
    assert_eq!(pkgs.len(), 1);
    assert_eq!(bindings[0].version_id, ver_a2);
    let deck = qimu_core::assemble::assemble(&pkgs).unwrap();
    let deck = Package::load(&deck.to_bytes().unwrap()).unwrap();
    assert_eq!(deck_texts(&deck), vec!["SR1C-NEW".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Minimal multi-slide deck, generated (the file-layer scaffold's
// pattern: stored-zip entries, hand-written parts) — copied from
// crates/qimu-core/tests/module_page_content.rs.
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
