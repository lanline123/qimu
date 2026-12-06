//! trash-delete fix regression coverage (2026-12-03):
//! trash rows that used to be undeletable forever.
//!
//! * A version sat in the bin as a version row while its
//!   unit was purged (or dissolved by a merge): the
//!   unit cascade deleted the version but never the
//!   version's own trash row, leaving an orphan. The
//!   orphan's own purge then hit "版本不存在", rolled
//!   back, and kept the row — every later attempt, by
//!   any route, failed the same way. `delete_unit_rows`
//!   now clears the unit's version rows along with the
//!   unit.
//! * A bin already carrying such an orphan (written
//!   before the fix) must still heal: the version-arm
//!   purge treats a missing version as the state a
//!   purge wants anyway and drops the row instead of
//!   refusing.
//!
//! Seeding follows the store.rs test pattern: the
//! first open builds the schema, rows go in through
//! raw SQL, the Store API does the rest.

use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-trashfix-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One unit with two versions (v1, v2) on one rendition.
fn seed_store(root: &Path) {
    let store = Store::open(root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', 'std', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v1', 'r1', '1.0.0', 1, 0, 0, 1, 'tester', '', 1, '', 1, '[{\"id\":\"pg1\",\"fp\":\"fp-1\",\"title\":\"P1\"}]', 'normal', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v2', 'r1', '2.0.0', 2, 0, 0, 1, 'tester', '', 2, '', 1, '[{\"id\":\"pg2\",\"fp\":\"fp-2\",\"title\":\"P2\"}]', 'normal', 'zh');",
    )
    .unwrap();
}

#[test]
fn unit_purge_takes_its_versions_trash_rows_along() {
    let root = temp_root("unitpurge");
    seed_store(&root);
    let store = Store::open(&root).unwrap();
    // v1 sits in the bin as a version row; then the unit
    // itself is trashed and purged. The version row must
    // not survive as an orphan.
    store
        .trash_add("version", "v1", "U1 1.0.0", "", "tester")
        .unwrap();
    let urow = store.trash_add("unit", "u1", "U1", "", "tester").unwrap();
    store.trash_purge(&urow.id).unwrap();
    assert!(store.trash_list().unwrap().is_empty());
    // And the versions really are gone with the unit.
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM versions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn delete_unit_permanent_clears_version_trash_rows() {
    let root = temp_root("dissolve");
    seed_store(&root);
    let store = Store::open(&root).unwrap();
    // The merge-dissolve face of the same cascade: a
    // version of the dissolved unit is in the bin.
    store
        .trash_add("version", "v1", "U1 1.0.0", "", "tester")
        .unwrap();
    store.delete_unit_permanent("u1").unwrap();
    assert!(store.trash_list().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn pre_existing_orphan_version_row_purges() {
    let root = temp_root("orphan");
    seed_store(&root);
    let store = Store::open(&root).unwrap();
    let vrow = store
        .trash_add("version", "v1", "U1 1.0.0", "", "tester")
        .unwrap();
    drop(store);
    // Recreate the pre-fix orphan by hand: the unit and
    // its versions vanish without touching the trash row
    // (exactly what the old cascade left behind).
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "DELETE FROM versions WHERE rendition_id IN (SELECT id FROM renditions WHERE unit_id = 'u1');
         DELETE FROM renditions WHERE unit_id = 'u1';
         DELETE FROM units WHERE id = 'u1';",
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&root).unwrap();
    // Before the fix this was Err("版本不存在") with the
    // row kept; now the purge succeeds and drops the row.
    store.trash_purge(&vrow.id).unwrap();
    assert!(store.trash_list().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
