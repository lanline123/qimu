//! Line A1t (A1 three-object split, independent regression
//! tests): a page-content edit in place must move the
//! follow-latest detector `Store::share_source_fingerprint`
//! for every shareable object kind — showroom （演示）,
//! module index （索引） and product （产品）.
//!
//! The edit under test changes nothing but the page's
//! content bytes: the page entity id, its reference, the
//! formal version id, the presented language and every
//! title stay exactly as they were, while the content
//! hash (and the canonical content record's fingerprint,
//! recomputed from the new bytes) changes. A fingerprint
//! built only from version ids, languages and page ids
//! therefore stands still across the edit and the shared
//! snapshot never refreshes — that is the defect these
//! tests pin. They fail on a fingerprint that omits page
//! content and pass once content identity joins the facts.
//!
//! `share_source_fingerprint` is `pub` on `Store`, so the
//! tests drive it directly through the public API; no
//! production file is touched by this line. The product
//! object is covered in both canonical ppt-material forms
//! (`module_index` and `module_version`) so a fix that
//! only walks one material chain cannot pass by accident.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::pptx::Package;
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::path::PathBuf;

const LANGUAGE: &str = "zh";
const PAGE_TITLE: &str = "A1t 页";

/// One seeded store: a module whose single formal version
/// holds one real zh page (canonical content bytes, not a
/// placeholder hash), plus a module index whose one locked
/// entry presents that version. Every object kind below
/// is built over this same seed, so the only moving part
/// in each test is the page-content edit.
struct Seed {
    root: PathBuf,
    store: Store,
    module_id: String,
    version_id: String,
    page_id: String,
    reference_id: String,
    content_hash_before: String,
    index_id: String,
    commit_id: String,
}

/// The slide fingerprint the canonical content record
/// carries for `bytes`, computed the same way the content
/// write entries compute it — the append entry stores the
/// caller's fingerprint, so the seed passes the real one
/// instead of a placeholder the edit could "change" by
/// recomputation alone.
fn real_fingerprint(bytes: &[u8]) -> String {
    let package = Package::load(bytes).unwrap();
    let slides = qimu_core::pptx::slides(&package).unwrap();
    assert_eq!(slides.len(), 1, "seed page is a single-page package");
    slides[0].fingerprint.clone()
}

fn seed(tag: &str) -> Seed {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("A1t 模块", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let before = deck_bytes_multi(&["A1t 页面内容·改前"]);
    let page = store
        .append_module_page_content(
            &draft.id,
            LANGUAGE,
            &before,
            &real_fingerprint(&before),
            PAGE_TITLE,
            "",
        )
        .unwrap();
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    assert_eq!(formal.id, draft.id, "formalizing keeps the version id");

    let index_id = store.create_module_index("A1t 索引").unwrap();
    let entry = ModuleIndexEntry {
        version_id: formal.id.clone(),
        language: LANGUAGE.to_string(),
        policy_json: "{\"mode\":\"locked\"}".to_string(),
        entry_json: format!(
            "{{\"entry_id\":\"a1t-entry\",\"module_id\":\"{}\",\"version_id\":\"{}\"}}",
            module.id, formal.id
        ),
    };
    let commit_id = store
        .commit_module_index_entries(&index_id, "main", "tester", "seed", &[entry])
        .unwrap();

    Seed {
        root,
        store,
        module_id: module.id,
        version_id: formal.id,
        page_id: page.id,
        reference_id: page.reference_id,
        content_hash_before: page.content_hash,
        index_id,
        commit_id,
    }
}

/// (version_id, language) of every resolved entry — the
/// identity facts the fingerprint already had before this
/// line. Asserting the vector is unchanged across the
/// edit proves the fingerprint moved (or not) on content
/// alone, never on a version/language drift.
fn resolved_identity(entries: &[ModuleIndexEntry]) -> Vec<(String, String)> {
    entries
        .iter()
        .map(|e| (e.version_id.clone(), e.language.clone()))
        .collect()
}

/// The in-place content edit: same page entity, same
/// reference, same title, new bytes. Returns the new
/// content hash after asserting identity stood still and
/// the hash really moved.
fn edit_page_content_in_place(seed: &mut Seed) -> String {
    let listed_before = seed
        .store
        .list_module_pages(&seed.version_id, LANGUAGE)
        .unwrap();
    assert_eq!(listed_before.len(), 1);
    assert_eq!(listed_before[0].id, seed.page_id);
    assert_eq!(listed_before[0].reference_id, seed.reference_id);
    assert_eq!(listed_before[0].content_hash, seed.content_hash_before);

    let after = deck_bytes_multi(&["A1t 页面内容·改后"]);
    let new_hash = seed
        .store
        .update_module_page_content(
            &seed.page_id,
            &after,
            &real_fingerprint(&after),
            PAGE_TITLE,
            "",
        )
        .unwrap();
    assert_ne!(
        new_hash, seed.content_hash_before,
        "the edit must really change the content hash"
    );

    let listed_after = seed
        .store
        .list_module_pages(&seed.version_id, LANGUAGE)
        .unwrap();
    assert_eq!(listed_after.len(), 1);
    assert_eq!(
        listed_after[0].id, seed.page_id,
        "page entity id is unchanged by a content edit"
    );
    assert_eq!(
        listed_after[0].reference_id, seed.reference_id,
        "page reference is unchanged by a content edit"
    );
    assert_eq!(listed_after[0].content_hash, new_hash);
    assert_eq!(listed_after[0].title, PAGE_TITLE);
    new_hash
}

/// A fingerprint worth comparing: present (the object
/// really presents the seeded page) and stable across
/// back-to-back reads (no clock/random fact sneaks in).
fn stable_fingerprint(store: &Store, item_kind: &str, item_id: &str) -> String {
    let first = store.share_source_fingerprint(item_kind, item_id);
    assert!(
        !first.is_empty(),
        "{item_kind} {item_id} must present the seeded page"
    );
    let second = store.share_source_fingerprint(item_kind, item_id);
    assert_eq!(first, second, "fingerprint is stable without an edit");
    first
}

fn finish(seed: Seed) {
    let root = seed.root.clone();
    drop(seed);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn opt_a1t_showroom_fingerprint_changes_on_page_content_edit() {
    let mut seed = seed("a1t-showroom");
    // The publish freeze + canon-anchored insert, exactly
    // as a published 演示 stands.
    seed.store
        .set_module_index_pins(&seed.index_id, &seed.commit_id)
        .unwrap();
    let showroom = seed
        .store
        .insert_showroom_canonical(
            "A1t 演示",
            "",
            &seed.index_id,
            &seed.commit_id,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    let identity_before = resolved_identity(
        &seed
            .store
            .read_showroom_canon_entries(&seed.index_id, Some(&seed.commit_id), None)
            .unwrap(),
    );
    assert_eq!(
        identity_before,
        vec![(seed.version_id.clone(), LANGUAGE.to_string())]
    );
    let fingerprint_before = stable_fingerprint(&seed.store, "showroom", &showroom.id);

    edit_page_content_in_place(&mut seed);

    let identity_after = resolved_identity(
        &seed
            .store
            .read_showroom_canon_entries(&seed.index_id, Some(&seed.commit_id), None)
            .unwrap(),
    );
    assert_eq!(
        identity_after, identity_before,
        "version/language identity is unchanged by the edit"
    );
    let fingerprint_after = seed.store.share_source_fingerprint("showroom", &showroom.id);
    assert!(!fingerprint_after.is_empty());
    assert_ne!(
        fingerprint_after, fingerprint_before,
        "showroom fingerprint must move when a presented page's content changes"
    );
    finish(seed);
}

#[test]
fn opt_a1t_module_index_fingerprint_changes_on_page_content_edit() {
    let mut seed = seed("a1t-index");

    let head = seed
        .store
        .get_module_index_branch_head(&seed.index_id, "main")
        .unwrap()
        .unwrap();
    assert_eq!(head, seed.commit_id);
    let identity_before = resolved_identity(
        &seed
            .store
            .read_module_index_entries_resolved_for_language(&head, None)
            .unwrap(),
    );
    assert_eq!(
        identity_before,
        vec![(seed.version_id.clone(), LANGUAGE.to_string())]
    );
    let fingerprint_before =
        stable_fingerprint(&seed.store, "module_index", &seed.index_id);

    edit_page_content_in_place(&mut seed);

    let identity_after = resolved_identity(
        &seed
            .store
            .read_module_index_entries_resolved_for_language(&head, None)
            .unwrap(),
    );
    assert_eq!(
        identity_after, identity_before,
        "version/language identity is unchanged by the edit"
    );
    let fingerprint_after = seed
        .store
        .share_source_fingerprint("module_index", &seed.index_id);
    assert!(!fingerprint_after.is_empty());
    assert_ne!(
        fingerprint_after, fingerprint_before,
        "module_index fingerprint must move when a presented page's content changes"
    );
    finish(seed);
}

#[test]
fn opt_a1t_product_fingerprint_changes_on_page_content_edit_via_module_index_material() {
    let mut seed = seed("a1t-product-index");
    let product = seed
        .store
        .create_product("A1t 产品", "", "personal", "u1", None)
        .unwrap();
    let material = seed
        .store
        .add_product_material(
            &product.id,
            "ppt",
            "A1t 材料",
            "module_index",
            &seed.index_id,
            "",
            "",
        )
        .unwrap();

    let identity_before = resolved_identity(
        &seed
            .store
            .product_material_canon_entries(&material, None)
            .unwrap()
            .expect("a canonical material resolves"),
    );
    assert_eq!(
        identity_before,
        vec![(seed.version_id.clone(), LANGUAGE.to_string())]
    );
    let fingerprint_before = stable_fingerprint(&seed.store, "product", &product.id);

    edit_page_content_in_place(&mut seed);

    let identity_after = resolved_identity(
        &seed
            .store
            .product_material_canon_entries(&material, None)
            .unwrap()
            .expect("a canonical material resolves"),
    );
    assert_eq!(
        identity_after, identity_before,
        "version/language identity is unchanged by the edit"
    );
    let fingerprint_after = seed.store.share_source_fingerprint("product", &product.id);
    assert!(!fingerprint_after.is_empty());
    assert_ne!(
        fingerprint_after, fingerprint_before,
        "product fingerprint must move when a material page's content changes"
    );
    finish(seed);
}

#[test]
fn opt_a1t_product_fingerprint_changes_on_page_content_edit_via_module_version_material() {
    let mut seed = seed("a1t-product-version");
    let product = seed
        .store
        .create_product("A1t 产品", "", "personal", "u1", None)
        .unwrap();
    let material = seed
        .store
        .add_product_material(
            &product.id,
            "ppt",
            "A1t 材料",
            "module_version",
            &seed.version_id,
            "",
            "",
        )
        .unwrap();

    let identity_before = resolved_identity(
        &seed
            .store
            .product_material_canon_entries(&material, None)
            .unwrap()
            .expect("a canonical material resolves"),
    );
    assert_eq!(
        identity_before,
        vec![(seed.version_id.clone(), LANGUAGE.to_string())]
    );
    let fingerprint_before = stable_fingerprint(&seed.store, "product", &product.id);

    edit_page_content_in_place(&mut seed);

    let identity_after = resolved_identity(
        &seed
            .store
            .product_material_canon_entries(&material, None)
            .unwrap()
            .expect("a canonical material resolves"),
    );
    assert_eq!(
        identity_after, identity_before,
        "version/language identity is unchanged by the edit"
    );
    let fingerprint_after = seed.store.share_source_fingerprint("product", &product.id);
    assert!(!fingerprint_after.is_empty());
    assert_ne!(
        fingerprint_after, fingerprint_before,
        "product fingerprint must move when a material page's content changes"
    );
    // The seed's module identity never moved either; the
    // field is asserted here so the fixture's module leg
    // is read, not dead weight.
    assert!(
        seed.store
            .get_module_record(&seed.module_id)
            .unwrap()
            .is_some()
    );
    finish(seed);
}
