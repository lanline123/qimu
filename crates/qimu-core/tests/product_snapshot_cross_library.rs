//! Cross-library product snapshot landing (2026-12-19):
//! a PPT material's reference names an index / version
//! in the SOURCE library. Before this line the snapshot
//! landing copied that reference verbatim while the
//! merged deck imported beside the product under fresh
//! local ids — the material list looked complete on the
//! receiving computer and every PPT row was dead. Now
//! each PPT material carries its own deck in the
//! manifest and the landing rebuilds a local reference
//! from it; what cannot be rebuilt is named by the
//! integrity check, and a row whose deck blob stands
//! locally is repairable.

mod common;

use common::{deck_bytes, temp_root};

use qimu_core::store::Store;

fn page_count(store: &Store, material: &qimu_core::store::ProductMaterialRec) -> usize {
    store
        .product_material_pages(material, None)
        .unwrap()
        .map(|pages| pages.len())
        .unwrap_or(0)
}

#[test]
fn snapshot_landing_rebuilds_foreign_ppt_references() {
    // Source library: two modules, one product citing
    // both versions (2 pages + 1 page).
    let root_a = temp_root("snap-src");
    let mut a = Store::open(&root_a).unwrap();
    let module_a = a.create_module_record("模块甲", "").unwrap();
    let (version_a, _) = a
        .import_module_pptx(
            &module_a.id,
            "a.pptx",
            &deck_bytes(&["甲一", "甲二"], None),
            Some("zh"),
        )
        .unwrap();
    let module_b = a.create_module_record("模块乙", "").unwrap();
    let (version_b, _) = a
        .import_module_pptx(
            &module_b.id,
            "b.pptx",
            &deck_bytes(&["乙一"], None),
            Some("zh"),
        )
        .unwrap();
    let product = a
        .create_product("储能柜", "", "personal", "alice", None)
        .unwrap();
    a.add_product_material(
        &product.id,
        "ppt",
        "甲演示",
        "module_version",
        &version_a.id,
        "",
        "",
    )
    .unwrap();
    a.add_product_material(
        &product.id,
        "ppt",
        "乙演示",
        "module_version",
        &version_b.id,
        "",
        "",
    )
    .unwrap();

    let (manifest, blobs) = a
        .product_snapshot_manifest(&product.id)
        .unwrap()
        .unwrap();
    // Each PPT material carries its own deck.
    let mats = manifest["materials"].as_array().unwrap();
    assert_eq!(mats.len(), 2);
    for m in mats {
        assert!(
            !m["deck_hash"].as_str().unwrap_or("").is_empty(),
            "per-material deck rides the manifest: {m}"
        );
    }
    let blob_bytes: Vec<(String, Vec<u8>)> = blobs
        .iter()
        .map(|h| (h.clone(), a.file_get(h).unwrap()))
        .collect();

    // Receiving library: none of the source ids exist.
    let root_b = temp_root("snap-dst");
    let mut b = Store::open(&root_b).unwrap();
    let landed = b
        .land_product_snapshot_manifest(&manifest, &blob_bytes, "bob")
        .unwrap();
    let landed_mats = b.list_product_materials(&landed.id).unwrap();
    assert_eq!(landed_mats.len(), 2);
    let first = landed_mats.iter().find(|m| m.title == "甲演示").unwrap();
    let second = landed_mats.iter().find(|m| m.title == "乙演示").unwrap();
    // References were rebuilt locally, not copied foreign.
    assert_ne!(first.ref_id, version_a.id);
    assert_ne!(second.ref_id, version_b.id);
    assert_ne!(first.ref_id, second.ref_id);
    assert_eq!(page_count(&b, first), 2);
    assert_eq!(page_count(&b, second), 1);
    assert!(
        b.product_material_issues(&landed.id).unwrap().is_empty(),
        "a whole landing has no integrity issues"
    );

    // Re-landing the same snapshot (a cache refresh /
    // re-claim) reuses the versions the first landing
    // rebuilt instead of minting duplicate modules.
    let landed_again = b
        .land_product_snapshot_manifest(&manifest, &blob_bytes, "bob")
        .unwrap();
    let again_mats = b.list_product_materials(&landed_again.id).unwrap();
    let first_again = again_mats
        .iter()
        .find(|m| m.title == "甲演示")
        .unwrap();
    let second_again = again_mats
        .iter()
        .find(|m| m.title == "乙演示")
        .unwrap();
    assert_eq!(first_again.ref_id, first.ref_id);
    assert_eq!(second_again.ref_id, second.ref_id);

    drop(a);
    drop(b);
    std::fs::remove_dir_all(root_a).unwrap();
    std::fs::remove_dir_all(root_b).unwrap();
}

#[test]
fn integrity_check_names_and_repairs_dead_ppt_rows() {
    let root = temp_root("snap-issues");
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "bob", None)
        .unwrap();
    // A foreign reference with its deck blob standing
    // locally (the landed path form): repairable.
    let deck = deck_bytes(&["修复页"], None);
    let hash = store.file_put(&deck).unwrap();
    let blob_path = qimu_core::store_misc::product_material_blob_path(
        &hash,
        "演示.pptx",
    );
    store
        .add_product_material(
            &product.id,
            "ppt",
            "可修复演示",
            "module_version",
            "foreign-version-id",
            &blob_path,
            "",
        )
        .unwrap();
    // A foreign reference with no deck: report-only.
    store
        .add_product_material(
            &product.id,
            "ppt",
            "无包演示",
            "module_index",
            "foreign-index-id",
            "",
            "",
        )
        .unwrap();

    let issues = store.product_material_issues(&product.id).unwrap();
    assert_eq!(issues.len(), 2);
    let repairable = issues
        .iter()
        .find(|i| i.title == "可修复演示")
        .unwrap();
    assert!(repairable.repairable);
    let dead = issues.iter().find(|i| i.title == "无包演示").unwrap();
    assert!(!dead.repairable);

    let (repaired, remaining) =
        store.repair_product_materials(&product.id).unwrap();
    assert_eq!(repaired, 1);
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].title, "无包演示");
    let mats = store.list_product_materials(&product.id).unwrap();
    let fixed = mats.iter().find(|m| m.title == "可修复演示").unwrap();
    assert_ne!(fixed.ref_id, "foreign-version-id");
    assert_eq!(page_count(&store, fixed), 1);

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn material_rejects_filesystem_paths_before_snapshot() {
    let root = temp_root("snap-confined");
    let outside = root.with_file_name(format!(
        "{}-outside-secret.pdf",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::write(&outside, b"server-secret-bytes").unwrap();
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "alice", None)
        .unwrap();
    assert!(store
        .add_product_material(
            &product.id,
            "pdf",
            "外置文件",
            "",
            "",
            outside.to_str().unwrap(),
            "",
        )
        .is_err());
    assert!(store.list_product_materials(&product.id).unwrap().is_empty());
    drop(store);
    std::fs::remove_file(&outside).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn snapshot_doors_reject_legacy_ppt_ref_kinds() {
    // Fix-forward D1: the unified material gate stands on
    // every door. A PPT row naming a retired reference
    // form (deck / index / empty) is refused by snapshot
    // import and by manifest landing exactly as `add`
    // refuses it, and the refusal leaves no half-landed
    // product or material behind.
    let root = temp_root("snap-gate");
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "alice", None)
        .unwrap();
    let good = store
        .add_product_material(
            &product.id,
            "ppt",
            "演示",
            "module_version",
            "foreign-version-id",
            "",
            "",
        )
        .unwrap();

    for ref_kind in ["deck", "index", ""] {
        let mut bad = good.clone();
        bad.ref_kind = ref_kind.to_string();
        assert!(
            store.import_product_snapshot(&product, &[bad]).is_err(),
            "import must refuse ppt ref_kind {ref_kind:?}"
        );
        let mats = store.list_product_materials(&product.id).unwrap();
        assert_eq!(mats.len(), 1, "refused import writes nothing");
        assert_eq!(mats[0].ref_kind, "module_version");

        let manifest = serde_json::json!({
            "format": "qimu-product-snapshot",
            "version": 1,
            "product": {"name": "旧快照", "intro": "", "cover_ref": ""},
            "materials": [{
                "kind": "ppt",
                "title": "旧演示",
                "ref_kind": ref_kind,
                "ref_id": "legacy-id",
                "path": "",
                "url": "",
                "body": "",
                "folder_id": "",
                "sort": 1,
            }],
            "material_folders": [],
            "deck_hash": "",
            "blobs": [],
        });
        assert!(
            store
                .land_product_snapshot_manifest(&manifest, &[], "bob")
                .is_err(),
            "landing must refuse ppt ref_kind {ref_kind:?}"
        );
        assert_eq!(
            store.list_products().unwrap().len(),
            1,
            "refused landing creates no product"
        );
    }

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn snapshot_assembly_soft_degrades_missing_file_blob() {
    // Fix-forward D2: a file material in blob form whose
    // bytes are not in this library must not sink the
    // whole snapshot — the row travels without its blob,
    // like the PPT deck and cover legs, and the
    // receiver's integrity check names it.
    let root = temp_root("snap-soft-file");
    let store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "alice", None)
        .unwrap();
    let missing_hash = "0".repeat(64);
    store
        .add_product_material(
            &product.id,
            "pdf",
            "缺失手册",
            "",
            "",
            &qimu_core::store_misc::product_material_blob_path(
                &missing_hash,
                "manual.pdf",
            ),
            "",
        )
        .unwrap();

    let (manifest, blobs) = store
        .product_snapshot_manifest(&product.id)
        .unwrap()
        .unwrap();
    assert_eq!(manifest["materials"].as_array().unwrap().len(), 1);
    assert!(
        !blobs.iter().any(|h| h == &missing_hash),
        "missing bytes are not claimed in the blob list"
    );

    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
