//! Product photo album (line C): a product carries
//! many photos as `photo` materials — one row per
//! photo, blob-carried like every file material —
//! beside its single 16:9 cover, which photo
//! materials never write. Judged on the final DB
//! state: multi-add order, reorder, delete,
//! duplicate, the standard-card cover reference, and
//! the snapshot manifest carrying every photo blob.

mod common;

use common::temp_root;

use qimu_core::store::Store;
use qimu_core::store_misc::{
    product_material_blob_path, product_material_is_file_kind,
    product_photo_cover_ref,
};

fn add_photo(store: &Store, product_id: &str, name: &str, bytes: &[u8]) -> (String, String) {
    let hash = store.file_put(bytes).unwrap();
    let path = product_material_blob_path(&hash, name);
    let m = store
        .add_product_material(product_id, "photo", name, "", "", &path, "")
        .unwrap();
    (m.id, hash)
}

#[test]
fn photo_is_a_file_kind_with_a_card_cover_ref() {
    assert!(product_material_is_file_kind("photo"));
    assert!(!product_material_is_file_kind("link"));
    assert!(!product_material_is_file_kind("intro"));
    let hash = "a".repeat(64);
    assert_eq!(
        product_photo_cover_ref(&format!("blob:{hash}:front.jpg")),
        Some(format!("img:{hash}"))
    );
    // The legacy path form has no blob to paint.
    assert_eq!(product_photo_cover_ref("/tmp/front.jpg"), None);
    assert_eq!(product_photo_cover_ref(""), None);
}

#[test]
fn album_add_reorder_delete_duplicate_keeps_cover() {
    let root = temp_root("photo-album");
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    // The single 16:9 cover stands before the album.
    let cover_hash = store.file_put(b"cover-bytes").unwrap();
    let cover_ref = format!("img:{cover_hash}");
    store
        .update_product(&product.id, None, None, Some(&cover_ref), None)
        .unwrap();

    // Multi-add: three photos land in pick order.
    let (a, hash_a) = add_photo(&store, &product.id, "a.jpg", b"photo-a");
    let (b, hash_b) = add_photo(&store, &product.id, "b.jpg", b"photo-b");
    let (c, _hash_c) = add_photo(&store, &product.id, "c.jpg", b"photo-c");
    let rows = store.list_product_materials(&product.id).unwrap();
    assert_eq!(
        rows.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        vec![a.clone(), b.clone(), c.clone()]
    );
    assert!(rows.iter().all(|m| m.kind == "photo"));
    assert_eq!(
        product_photo_cover_ref(&rows[0].path),
        Some(format!("img:{hash_a}"))
    );

    // Reorder is the shared material sort rewrite.
    store
        .reorder_product_materials(&product.id, &[c.clone(), a.clone(), b.clone()])
        .unwrap();
    let rows = store.list_product_materials(&product.id).unwrap();
    assert_eq!(
        rows.iter().map(|m| m.title.clone()).collect::<Vec<_>>(),
        vec!["c.jpg", "a.jpg", "b.jpg"]
    );

    // Duplicate copies the row whole (same blob).
    let copy = store.duplicate_product_material(&b, &product.id).unwrap();
    assert_eq!(copy.kind, "photo");
    assert_eq!(copy.path, rows[2].path);
    assert_ne!(copy.id, b);

    // Delete removes only that photo row.
    store.delete_product_material(&a).unwrap();
    let rows = store.list_product_materials(&product.id).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|m| m.id != a));

    // The cover never moved.
    let product = store.get_product(&product.id).unwrap();
    assert_eq!(product.cover_ref, cover_ref);
    let _ = hash_b;
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn snapshot_manifest_carries_every_photo_blob() {
    let root = temp_root("photo-snapshot");
    let mut store = Store::open(&root).unwrap();
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let (_a, hash_a) = add_photo(&store, &product.id, "a.jpg", b"photo-a");
    let (_b, hash_b) = add_photo(&store, &product.id, "b.jpg", b"photo-b");

    let (manifest, blobs) = store
        .product_snapshot_manifest(&product.id)
        .unwrap()
        .expect("snapshot assembles");
    assert!(blobs.contains(&hash_a), "photo a blob travels");
    assert!(blobs.contains(&hash_b), "photo b blob travels");
    let kinds: Vec<&str> = manifest["materials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["photo", "photo"]);

    // Landing the manifest restores the album rows.
    let blob_bytes: Vec<(String, Vec<u8>)> = blobs
        .iter()
        .map(|h| (h.clone(), store.file_get(h).unwrap()))
        .collect();
    let landed = store
        .land_product_snapshot_manifest(&manifest, &blob_bytes, "u2")
        .unwrap();
    let rows = store.list_product_materials(&landed.id).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|m| m.kind == "photo"));
    assert_eq!(
        product_photo_cover_ref(&rows[0].path),
        Some(format!("img:{hash_a}"))
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
