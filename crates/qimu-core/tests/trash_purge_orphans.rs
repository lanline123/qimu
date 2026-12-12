//! Trash purge coverage for the one surviving overlay
//! kind (retire batch 5): showroom items. The unit /
//! index / version overlay kinds retired with the old
//! model — canonical modules and versions purge through
//! their own bins, canonical indexes have no bin — so a
//! stock trash row of a retired kind refuses by name
//! instead of cascading into tables that no longer
//! exist, and the showroom cascade (library / share rows
//! die with the item) is the purge that remains.

use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-trashpurge-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn showroom_purge_takes_library_and_share_rows_along() {
    let root = temp_root("showroom");
    let store = Store::open(&root).unwrap();
    let item = store
        .insert_showroom("演示", "", None, None, "tester", "live", None, "org_public")
        .unwrap();
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO library_entries(id, user_id, item_kind, item_id, title, folder, added_ms)
           VALUES('lib1', 'u1', 'showroom', '{0}', '演示', '', 1);
         INSERT INTO shares(id, item_kind, item_id, title, from_user, target_kind, target_id, created_ms)
           VALUES('shr1', 'showroom', '{0}', '演示', 'tester', 'user', 'u1', 1);",
        item.id
    ))
    .unwrap();
    drop(conn);
    let row = store
        .trash_add("showroom", &item.id, "演示", "演示厅", "tester")
        .unwrap();
    store.trash_purge(&row.id).unwrap();
    assert!(store.trash_list().unwrap().is_empty());
    assert!(store.get_showroom_any(&item.id).unwrap().is_none());
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    for table in ["library_entries", "shares"] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "{table} rows die with the purged item");
    }
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn retired_kind_trash_row_refuses_purge_by_name() {
    let root = temp_root("retired");
    let store = Store::open(&root).unwrap();
    // A stock row from the old model: its kind's cascade
    // is gone, so the purge refuses and the row stays —
    // never a silent half-delete.
    let row = store
        .trash_add("unit", "u-gone", "旧模块", "", "tester")
        .unwrap();
    let err = store.trash_purge(&row.id).unwrap_err();
    assert!(err.contains("unit"), "refusal names the kind: {err}");
    assert_eq!(store.trash_list().unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
