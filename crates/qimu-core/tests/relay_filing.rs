//! Relay-model filing coverage (user ruling 2026-12-04):
//! content entering the server carries the folder NAME it
//! lived under on the submitter's side, and
//! `Store::folder_id_by_name` resolves that name against
//! the server's own tree of the matching scope. The three
//! entry channels (submission landing, reference
//! submission, admin import) all resolve through this one
//! primitive, so its semantics are pinned here: exact-name
//! match inside one scope only, surrounding whitespace
//! ignored, empty names resolve to nothing, and same-name
//! collisions pick deterministically (root level first,
//! then tree order) — a retry lands where the first try
//! landed, and a name no folder carries resolves to None
//! (the caller files the content in 「未分类」).

use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-relay-filing-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

#[test]
fn folder_id_by_name_matches_exactly_within_one_scope() {
    let (_root, store) = temp_store("scope");
    let showroom = store
        .create_folder("季度汇报", None, "showroom", None)
        .unwrap();
    let _index_dir = store
        .create_folder("季度汇报", None, "index", None)
        .unwrap();
    // Same name in two trees: each scope resolves its own.
    assert_eq!(
        store.folder_id_by_name("showroom", "季度汇报").unwrap(),
        Some(showroom.id.clone())
    );
    assert_eq!(
        store.folder_id_by_name("index", "季度汇报").unwrap(),
        Some(
            store
                .list_folders_in("index")
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
                .id
        )
    );
    // A scope that never grew the folder resolves nothing.
    assert_eq!(
        store.folder_id_by_name("content", "季度汇报").unwrap(),
        None
    );
    // A different name resolves nothing — no fuzzy filing.
    assert_eq!(
        store.folder_id_by_name("showroom", "季度").unwrap(),
        None
    );
    // Surrounding whitespace on the carried name is ignored.
    assert_eq!(
        store.folder_id_by_name("showroom", "  季度汇报 ").unwrap(),
        Some(showroom.id)
    );
    // Empty / blank names never resolve.
    assert_eq!(store.folder_id_by_name("showroom", "").unwrap(), None);
    assert_eq!(store.folder_id_by_name("showroom", "   ").unwrap(), None);
}

#[test]
fn folder_id_by_name_prefers_the_root_level_namesake() {
    let (_root, store) = temp_store("tie");
    let parent = store
        .create_folder("产品线", None, "showroom", None)
        .unwrap();
    let _child = store
        .create_folder("发布会", Some(&parent.id), "showroom", None)
        .unwrap();
    let root_level = store
        .create_folder("发布会", None, "showroom", None)
        .unwrap();
    // Two folders carry the name; the root-level one wins,
    // deterministically, on every call.
    for _ in 0..3 {
        assert_eq!(
            store.folder_id_by_name("showroom", "发布会").unwrap(),
            Some(root_level.id.clone())
        );
    }
}
