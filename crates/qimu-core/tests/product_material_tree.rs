//! Server material tree (line T4): the per-product
//! material file tree's core guards, judged on the final
//! DB state — the same store the server face and the
//! local dispatch both stand on, so one verdict covers
//! own-on-server, admin-dispatched and local products:
//!
//! - folders nest, rename, reparent and delete (children
//!   and filed materials lift to the parent, nothing is
//!   deleted with a folder);
//! - a folder or material never files across products;
//! - reparenting into the own subtree (a cycle) refuses;
//! - empty folder names refuse on create and rename;
//! - the cover image hash parse accepts only the
//!   `img:<sha256>` form.

mod common;

use common::temp_root;

use qimu_core::store::Store;
use qimu_core::store_misc::product_cover_image_hash;

fn product(store: &Store, name: &str) -> String {
    store
        .create_product(name, "", "admin", "", None)
        .unwrap()
        .id
}

#[test]
fn material_tree_nests_moves_and_lifts_on_delete() {
    let root = temp_root("mat-tree");
    let store = Store::open(&root).unwrap();
    let pid = product(&store, "下发产品");
    let a = store
        .create_product_material_folder(&pid, "", "资料")
        .unwrap();
    let b = store
        .create_product_material_folder(&pid, &a.id, "规格")
        .unwrap();
    let m = store
        .add_product_material(&pid, "link", "官网", "", "", "", "https://example.com")
        .unwrap();
    let m = store.move_product_material(&m.id, &b.id).unwrap();
    assert_eq!(m.folder_id, b.id);

    store
        .rename_product_material_folder(&b.id, "规格书")
        .unwrap();
    assert_eq!(
        store.get_product_material_folder(&b.id).unwrap().name,
        "规格书"
    );

    // Reparent the child to the root, then delete the
    // former parent: the child and its material stand.
    let b = store.move_product_material_folder(&b.id, "").unwrap();
    assert_eq!(b.parent_id, "");
    store.delete_product_material_folder(&a.id).unwrap();
    let folders = store.list_product_material_folders(&pid).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].id, b.id);
    assert_eq!(
        store.list_product_materials(&pid).unwrap()[0].folder_id,
        b.id
    );

    // Deleting a folder lifts its materials to its
    // parent (here the root = unfiled), never deletes.
    store.delete_product_material_folder(&b.id).unwrap();
    assert!(store.list_product_material_folders(&pid).unwrap().is_empty());
    let mats = store.list_product_materials(&pid).unwrap();
    assert_eq!(mats.len(), 1);
    assert_eq!(mats[0].folder_id, "");
}

#[test]
fn material_tree_refuses_cross_product_and_cycles() {
    let root = temp_root("mat-tree-guard");
    let store = Store::open(&root).unwrap();
    let p1 = product(&store, "产品一");
    let p2 = product(&store, "产品二");
    let a = store
        .create_product_material_folder(&p1, "", "甲")
        .unwrap();
    let b = store
        .create_product_material_folder(&p1, &a.id, "乙")
        .unwrap();
    let other = store
        .create_product_material_folder(&p2, "", "丙")
        .unwrap();
    let m = store
        .add_product_material(&p1, "link", "官网", "", "", "", "https://example.com")
        .unwrap();

    // Cross-product filing refuses on every door.
    assert!(store
        .create_product_material_folder(&p1, &other.id, "丁")
        .is_err());
    assert!(store.move_product_material(&m.id, &other.id).is_err());
    assert!(store
        .move_product_material_folder(&a.id, &other.id)
        .is_err());

    // Cycles refuse: into itself, into its own subtree.
    assert!(store.move_product_material_folder(&a.id, &a.id).is_err());
    assert!(store.move_product_material_folder(&a.id, &b.id).is_err());

    // Empty names refuse; missing folders refuse.
    assert!(store.create_product_material_folder(&p1, "", "  ").is_err());
    assert!(store.rename_product_material_folder(&a.id, "").is_err());
    assert!(store.delete_product_material_folder("pmf-missing").is_err());
    assert!(store.move_product_material(&m.id, "pmf-missing").is_err());

    // Nothing moved: the tree stands as built.
    let folders = store.list_product_material_folders(&p1).unwrap();
    assert_eq!(folders.len(), 2);
    assert_eq!(
        store.get_product_material_folder(&b.id).unwrap().parent_id,
        a.id
    );
    assert_eq!(store.list_product_materials(&p1).unwrap()[0].folder_id, "");
}

#[test]
fn cover_image_hash_parse() {
    let hash = "a".repeat(64);
    assert_eq!(
        product_cover_image_hash(&format!("img:{hash}")),
        Some(hash.as_str())
    );
    assert_eq!(product_cover_image_hash(""), None);
    assert_eq!(product_cover_image_hash("ver-123"), None);
    assert_eq!(product_cover_image_hash("img:short"), None);
    assert_eq!(
        product_cover_image_hash(&format!("img:{}", "A".repeat(64))),
        None
    );
}
