//! Orphan page-entity sweep coverage (ruling
//! 2026-12-21): a page with no reference at all is
//! deleted after a 30-second grace; its exclusive blob
//! then leaves through the existing file GC, while a
//! blob shared with a surviving page stays marked and
//! is never swept.
//!
//! Seeding follows the file_gc.rs pattern: first open
//! builds the schema, blobs go in through `file_put`,
//! entities through raw SQL, sweeps run at explicit
//! clocks.

mod common;

use common::temp_root;

use qimu_core::module_model::ORPHAN_PAGE_GRACE_MS;
use qimu_core::store::Store;
use qimu_core::store_gc::FILE_GC_GRACE_MS;
use rusqlite::Connection;
use std::path::Path;

/// A clock far from the real one, so the Store::open
/// hooks' real-time passes cannot interfere.
const T0: i64 = 4_000_000_000_000;

fn raw(root: &Path) -> Connection {
    Connection::open(root.join("qimu.db")).unwrap()
}

fn seed_page(root: &Path, id: &str, hash: &str) {
    raw(root)
        .execute_batch(&format!(
            "INSERT INTO module_pages(id, content_hash, title) VALUES('{id}', '{hash}', 'Seed');
             INSERT INTO module_page_contents(page_id, content_hash, fingerprint)
             VALUES('{id}', '{hash}', 'fp-{id}');"
        ))
        .unwrap();
}

fn page_exists(root: &Path, id: &str) -> bool {
    raw(root)
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn shared_blob_survives_orphan_page_deletion_exclusive_blob_is_collected() {
    let root = temp_root("orphan-page-gc");
    let mut store = Store::open(&root).unwrap();
    // One blob shared by an orphan entity and a second
    // entity that keeps a version reference; one blob
    // owned by an orphan alone.
    let shared = store.file_put(b"shared-page-package").unwrap();
    let exclusive = store.file_put(b"exclusive-page-package").unwrap();
    seed_page(&root, "pg-orphan-shared", &shared);
    seed_page(&root, "pg-orphan-exclusive", &exclusive);
    seed_page(&root, "pg-survivor", &shared);
    raw(&root)
        .execute_batch(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1);
             INSERT INTO module_versions(id,module_id,kind,number,created_ms)
             VALUES('v1','m','formal','1.0.0',1);
             INSERT INTO module_language_contents(id,version_id,language) VALUES('lc1','v1','zh');
             INSERT INTO module_page_groups(id,language_content_id) VALUES('g1','lc1');
             INSERT INTO module_page_references(id,group_id,page_id,position,created_ms)
             VALUES('r1','g1','pg-survivor',0,1);
             DELETE FROM settings WHERE key IN
               ('file_gc_last_sweep_ms', 'file_gc_candidates_v1');",
        )
        .unwrap();

    // First sweep stamps both orphans, deletes nothing.
    let r = store.sweep_orphaned_module_pages_at(T0).unwrap();
    assert_eq!(r.deleted, 0);
    assert_eq!(r.new_candidates, 2);
    // Inside the grace: still standing.
    let r = store
        .sweep_orphaned_module_pages_at(T0 + ORPHAN_PAGE_GRACE_MS - 1)
        .unwrap();
    assert_eq!(r.deleted, 0);
    assert!(page_exists(&root, "pg-orphan-shared"));
    // Grace elapsed: both orphan entities go, the
    // referenced survivor stays.
    let r = store
        .sweep_orphaned_module_pages_at(T0 + ORPHAN_PAGE_GRACE_MS)
        .unwrap();
    assert_eq!(r.deleted, 2);
    assert!(!page_exists(&root, "pg-orphan-shared"));
    assert!(!page_exists(&root, "pg-orphan-exclusive"));
    assert!(page_exists(&root, "pg-survivor"));

    // Blobs leave through the existing file GC: the
    // exclusive blob is now unmarked and is collected
    // after its grace; the shared blob stays marked by
    // the survivor and is never deleted.
    store.sweep_orphan_files_at(T0).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 1, "only the exclusive blob is collected");
    assert!(!store.file_path(&exclusive).exists());
    assert!(store.file_path(&shared).exists(), "shared blob must survive");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
