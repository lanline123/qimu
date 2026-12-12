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

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::pptx::Package;
use qimu_core::semver::Increment;
use qimu_core::store::Store;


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
// Slide-text extraction for assertions on generated decks
// (the deck scaffold itself lives in tests/common).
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
