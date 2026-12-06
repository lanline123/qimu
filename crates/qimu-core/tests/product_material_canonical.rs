//! Canonical product materials (line SR2-a): a ppt
//! material may point at a canonical module index
//! (ref_kind = "module_index") or a canonical module
//! version (ref_kind = "module_version") beside the
//! legacy deck / index forms. The material's
//! presentation page sequence comes through the unified
//! resolution chain — the same chain the canonical index
//! face reads — judged here on the final DB state:
//!
//! - a module_index material's page sequence equals the
//!   flattening of the index head's resolved entries
//!   (per-language follow-latest + fixed), page for page;
//! - follow-latest follows a newly formalized version
//!   while the fixed entry stays pinned;
//! - a module_version material resolves through the
//!   consumption / recycle-bin chain: once its version
//!   is trashed, the sequence lands on the module's
//!   latest active formal version;
//! - legacy deck / index materials (and the neutral
//!   kinds) are not the canonical resolver's business:
//!   it returns None and their rows round-trip verbatim.

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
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
        "qimu-sr2a-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One module with two draft versions carrying distinct
/// zh pages: draft 1 has [a1, a2], draft 2 has [b1].
/// Returns (module_id, draft1, draft2, a1, a2, b1) with
/// the page ids in group order.
fn module_with_two_drafts(store: &mut Store) -> (String, String, String, String, String, String) {
    let module = store.create_module_record("模块甲", "").unwrap();
    let d1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let a1 = store
        .append_module_page(&d1.id, "zh", "hash-a1", "A1", "")
        .unwrap();
    let a2 = store
        .append_module_page(&d1.id, "zh", "hash-a2", "A2", "")
        .unwrap();
    let d2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let b1 = store
        .append_module_page(&d2.id, "zh", "hash-b1", "B1", "")
        .unwrap();
    (
        module.id,
        d1.id,
        d2.id,
        a1.id,
        a2.id,
        b1.id,
    )
}

fn entry(version_id: &str, policy: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: policy.to_string(),
        entry_json: "{}".to_string(),
    }
}

/// The canonical page sequence of one material, as page
/// entity ids (the resolver's row type is inferred — the
/// assertions only ever compare sequences).
fn page_ids(store: &Store, material: &qimu_core::store::ProductMaterialRec) -> Vec<String> {
    store
        .product_material_pages(material, Some("zh"))
        .unwrap()
        .expect("a canonical material resolves")
        .iter()
        .map(|p| p.page_id.clone())
        .collect()
}

#[test]
fn module_index_material_presents_the_resolved_index_sequence() {
    let root = temp_root("index");
    let mut store = Store::open(&root).unwrap();
    let (module_id, d1, d2, a1, a2, b1) = module_with_two_drafts(&mut store);
    let v1 = store.formalize_module_version(&d1, Increment::Patch).unwrap();
    assert_eq!(v1.id, d1);

    // The index: a follow-latest entry and a fixed entry
    // on the same version of the same module — the two
    // version slots coexist (ruling 2026-12-06 02:19).
    let index_id = store.create_module_index("产品索引").unwrap();
    store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "seed",
            &[
                entry(&d1, "{\"mode\":\"latest\"}"),
                entry(&d1, "{\"mode\":\"locked\"}"),
            ],
        )
        .unwrap();

    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let material = store
        .add_product_material(&product.id, "ppt", "新索引", "module_index", &index_id, "", "")
        .unwrap();

    // Before the second formal exists, both entries
    // present v1's pages.
    assert_eq!(
        page_ids(&store, &material),
        vec![a1.clone(), a2.clone(), a1.clone(), a2.clone()]
    );

    // Formalize the second version: follow-latest moves,
    // the fixed entry stays on v1.
    let v2 = store.formalize_module_version(&d2, Increment::Patch).unwrap();
    assert_eq!(v2.id, d2);
    assert_eq!(
        page_ids(&store, &material),
        vec![b1.clone(), a1.clone(), a2.clone()]
    );
    let pages = store
        .product_material_pages(&material, Some("zh"))
        .unwrap()
        .expect("a canonical material resolves");
    let versions: Vec<String> = pages.iter().map(|p| p.version_id.clone()).collect();
    assert_eq!(versions, vec![d2.clone(), d1.clone(), d1.clone()]);

    // The sequence is exactly the unified chain's own
    // flattening: resolved head entries, each entry's
    // landed-language group in order.
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let resolved = store
        .read_module_index_entries_resolved_for_language(&head, Some("zh"))
        .unwrap();
    let mut expected: Vec<String> = Vec::new();
    for e in &resolved {
        for page in store.list_module_pages(&e.version_id, &e.language).unwrap() {
            expected.push(page.id);
        }
    }
    assert_eq!(page_ids(&store, &material), expected);
    let _ = module_id;
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn module_version_material_resolves_through_the_trash_chain() {
    let root = temp_root("version");
    let mut store = Store::open(&root).unwrap();
    let (_module_id, d1, d2, a1, a2, b1) = module_with_two_drafts(&mut store);
    store.formalize_module_version(&d1, Increment::Patch).unwrap();
    store.formalize_module_version(&d2, Increment::Patch).unwrap();

    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let material = store
        .add_product_material(&product.id, "ppt", "模块版本", "module_version", &d1, "", "")
        .unwrap();

    assert_eq!(page_ids(&store, &material), vec![a1.clone(), a2.clone()]);
    let pages = store
        .product_material_pages(&material, Some("zh"))
        .unwrap()
        .expect("a canonical material resolves");
    assert!(pages.iter().all(|p| p.version_id == d1));

    // Trash the pointed-at version: trashed versions
    // count as gone for resolution, so the material's
    // sequence lands on the module's latest active
    // formal version (v2), exactly as an index entry's
    // read-time resolution would.
    store.delete_module_version(&d1).unwrap();
    assert_eq!(page_ids(&store, &material), vec![b1.clone()]);
    let pages = store
        .product_material_pages(&material, Some("zh"))
        .unwrap()
        .expect("a canonical material resolves");
    assert!(pages.iter().all(|p| p.version_id == d2));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn legacy_materials_are_not_the_canonical_resolvers_business() {
    let root = temp_root("legacy");
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let deck = store
        .add_product_material(&product.id, "ppt", "演示", "deck", "deck-1", "", "")
        .unwrap();
    let legacy_index = store
        .add_product_material(&product.id, "ppt", "索引", "index", "idx-1", "", "")
        .unwrap();
    let pdf = store
        .add_product_material(&product.id, "pdf", "文档", "", "", "/tmp/a.pdf", "")
        .unwrap();
    for m in [&deck, &legacy_index, &pdf] {
        assert_eq!(
            store.product_material_pages(m, Some("zh")).unwrap(),
            None,
            "legacy / neutral materials keep their standing presentation paths"
        );
    }
    // The rows themselves round-trip verbatim: stock
    // materials are never rewritten by the canonical
    // forms' arrival.
    let rows = store.list_product_materials(&product.id).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].ref_kind, "deck");
    assert_eq!(rows[0].ref_id, "deck-1");
    assert_eq!(rows[1].ref_kind, "index");
    assert_eq!(rows[1].ref_id, "idx-1");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
