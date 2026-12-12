//! Per-language object names (user ruling 2026-12-04): a
//! name lives once per content language. Renaming in one
//! language writes only that language's slot; the first
//! language additionally syncs the standing base column,
//! and a language with no slot falls back to the first
//! language (its slot, then the base column), so stock
//! objects without any slot present their base name in
//! every language. The surviving name kinds are showroom
//! and folder (the unit / index kinds retired with the
//! old model in retire batch 5).

use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-langnames-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn english_rename_leaves_chinese_name_untouched() {
    let root = temp_root("en-rename");
    let store = Store::open(&root).unwrap();
    let item = store
        .insert_showroom(
            "中文演示名",
            "",
            None,
            None,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    store
        .rename_showroom(&item.id, "English Deck", Some("en"))
        .unwrap();
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Deck")
    );
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("中文演示名")
    );
    // ja has no slot: falls back to the first language.
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("ja"))
            .unwrap()
            .as_deref(),
        Some("中文演示名")
    );
    // The base column still carries the first-language name.
    assert_eq!(
        store.get_showroom_any(&item.id).unwrap().unwrap().title,
        "中文演示名"
    );
    let map = store.object_names_map("showroom", &item.id).unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(
        map.get("en").and_then(|v| v.as_str()),
        Some("English Deck")
    );
}

#[test]
fn first_language_rename_syncs_base_column() {
    let root = temp_root("first-sync");
    let store = Store::open(&root).unwrap();
    let item = store
        .insert_showroom(
            "中文演示名",
            "",
            None,
            None,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    store
        .rename_showroom(&item.id, "English Deck", Some("en"))
        .unwrap();
    store
        .rename_showroom(&item.id, "新中文名", Some("zh"))
        .unwrap();
    assert_eq!(
        store.get_showroom_any(&item.id).unwrap().unwrap().title,
        "新中文名"
    );
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("新中文名")
    );
    // The English slot survives the first-language rename.
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Deck")
    );
}

#[test]
fn stock_folder_without_slots_falls_back_to_base() {
    let root = temp_root("stock-folder");
    let store = Store::open(&root).unwrap();
    let folder = store
        .create_folder("基础文件夹", None, "content", None)
        .unwrap();

    // No slot was ever written: every language reads the base.
    assert_eq!(
        store
            .object_name("folder", &folder.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("基础文件夹")
    );
    assert!(store
        .object_names_map("folder", &folder.id)
        .unwrap()
        .is_empty());

    store
        .rename_folder(&folder.id, "English Folder", Some("en"))
        .unwrap();

    assert_eq!(
        store
            .object_name("folder", &folder.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("基础文件夹")
    );
    assert_eq!(
        store
            .object_name("folder", &folder.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Folder")
    );
    // A missing object resolves to None, and renaming one errs.
    assert_eq!(
        store
            .object_name("folder", "fld_missing", Some("en"))
            .unwrap(),
        None
    );
    assert!(store.rename_folder("fld_missing", "X", Some("en")).is_err());
}
