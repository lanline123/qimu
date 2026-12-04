//! Per-language object names (user ruling 2026-12-04): a
//! name lives once per content language. Renaming in one
//! language writes only that language's slot; the first
//! language additionally syncs the standing base column,
//! and a language with no slot falls back to the first
//! language (its slot, then the base column), so stock
//! objects without any slot present their base name in
//! every language.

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
    let group = store.create_group("Company").unwrap();
    let index = store
        .create_index("中文索引名", None, &group.id, "tester", "company", vec![])
        .unwrap();

    store
        .rename_index(&index.id, "English Title", Some("en"))
        .unwrap();

    assert_eq!(
        store
            .object_name("index", &index.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Title")
    );
    assert_eq!(
        store
            .object_name("index", &index.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("中文索引名")
    );
    // ja has no slot: falls back to the first language.
    assert_eq!(
        store
            .object_name("index", &index.id, Some("ja"))
            .unwrap()
            .as_deref(),
        Some("中文索引名")
    );
    // The base column still carries the first-language name.
    assert_eq!(store.get_index(&index.id).unwrap().name, "中文索引名");
    let map = store.object_names_map("index", &index.id).unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(
        map.get("en").and_then(|v| v.as_str()),
        Some("English Title")
    );

    // Same shape for a showroom row.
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
    assert_eq!(
        store
            .object_name("showroom", &item.id, Some("ja"))
            .unwrap()
            .as_deref(),
        Some("中文演示名")
    );
}

#[test]
fn first_language_rename_syncs_base_column() {
    let root = temp_root("first-sync");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("Company").unwrap();
    let index = store
        .create_index("中文索引名", None, &group.id, "tester", "company", vec![])
        .unwrap();
    store
        .rename_index(&index.id, "English Title", Some("en"))
        .unwrap();

    store
        .rename_index(&index.id, "新中文名", Some("zh"))
        .unwrap();

    assert_eq!(store.get_index(&index.id).unwrap().name, "新中文名");
    assert_eq!(
        store
            .object_name("index", &index.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("新中文名")
    );
    // The English slot survives the first-language rename.
    assert_eq!(
        store
            .object_name("index", &index.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Title")
    );
}

#[test]
fn foreign_born_unit_keeps_birth_name() {
    let root = temp_root("foreign-born");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("Company").unwrap();
    let unit = store
        .create_unit("English Name", None, &group.id, "tester", "en", "")
        .unwrap();
    // The birth name lands in the birth-language slot.
    assert_eq!(
        store
            .object_name("unit", &unit.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Name")
    );

    let updated = store
        .update_unit(&unit.id, Some("中文名"), None, None, None, Some("zh"))
        .unwrap();

    assert_eq!(
        store
            .object_name("unit", &unit.id, Some("en"))
            .unwrap()
            .as_deref(),
        Some("English Name")
    );
    assert_eq!(
        store
            .object_name("unit", &unit.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("中文名")
    );
    assert_eq!(updated.name, "中文名");
    assert_eq!(store.get_unit(&unit.id).unwrap().name, "中文名");
}

#[test]
fn lead_language_rename_syncs_base_when_first_language_differs() {
    let root = temp_root("lead-rename");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("Company").unwrap();
    // Born in Chinese (its lead language) under the default
    // zh-first configuration.
    let unit = store
        .create_unit("中文原名", None, &group.id, "tester", "zh", "")
        .unwrap();
    // The user then promotes English to the global first
    // language (the toolbar Swap writes this same setting).
    store
        .set_setting(
            "languages",
            &serde_json::to_string(&["英语", "中文"]).unwrap(),
        )
        .unwrap();

    // Renaming in the LEAD language — what #31 does while
    // the module is shown in Chinese — must move the base
    // column too: readers resolving head-slot-then-base
    // (the English head has no slot here) read the base,
    // the #30 wall card among them. Before the fix the new
    // name lived only in the zh slot and the card kept
    // showing 中文原名.
    let updated = store
        .update_unit(&unit.id, Some("中文新名"), None, None, None, Some("zh"))
        .unwrap();

    assert_eq!(updated.name, "中文新名");
    assert_eq!(store.get_unit(&unit.id).unwrap().name, "中文新名");
    assert_eq!(
        store
            .object_name("unit", &unit.id, None)
            .unwrap()
            .as_deref(),
        Some("中文新名")
    );
    assert_eq!(
        store
            .object_name("unit", &unit.id, Some("zh"))
            .unwrap()
            .as_deref(),
        Some("中文新名")
    );
    // The English head still has no name of its own: the
    // fallback presents the (renamed) lead name, per the
    // per-language model — no English slot was minted.
    assert!(store
        .object_names_map("unit", &unit.id)
        .unwrap()
        .get("en")
        .is_none());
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
    assert!(store.rename_index("idx_missing", "X", Some("en")).is_err());
}
