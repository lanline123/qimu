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

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::pptx::Package;
use qimu_core::semver::Increment;
use qimu_core::store::Store;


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
