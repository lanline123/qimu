//! Recovery accepts current libraries only. Old databases must remain untouched.
//! The recycle bin never destroys data based on age.

mod common;

use common::temp_root;

use qimu_core::store::{restore_library_backup, Store};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

fn folder_names(store: &Store) -> Vec<String> {
    let mut names: Vec<String> = store
        .list_folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    names.sort();
    names
}

fn bak_files(root: &Path, tag: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().contains(&format!(".bak-{tag}-")))
                .unwrap_or(false)
                && !p.to_string_lossy().ends_with("-wal")
                && !p.to_string_lossy().ends_with("-shm")
        })
        .collect();
    out.sort();
    out
}

#[test]
fn backup_directory_restores_and_snapshots_the_current_library_first() {
    let root = temp_root("q3-restore-dir");
    let backup_dir = temp_root("q3-restore-src");
    let blob_hash;
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("before-backup", None, "library", None).unwrap();
        blob_hash = store.file_put(b"content-bytes").unwrap();
        // Referenced by a row: backups carry the snapshot's
        // referenced set, not every object on disk.
        store.insert_export(&delivery(&blob_hash)).unwrap();
        store.backup_to(&backup_dir).unwrap();
        // Mutate after the backup: a new folder, and the
        // content file deleted from the live library.
        store.create_folder("after-backup", None, "library", None).unwrap();
        std::fs::remove_file(store.file_path(&blob_hash)).unwrap();
    }
    let outcome = restore_library_backup(&root, &backup_dir).unwrap();
    assert!(outcome.files_copied >= 1, "content file merged back in");
    let pre = outcome
        .pre_restore_backup
        .expect("current library snapshotted before restore");
    assert!(pre.is_file());
    // The pre-restore snapshot still holds the mutated state:
    // restoring it would undo this restore.
    let pre_conn = Connection::open(&pre).unwrap();
    let after: i64 = pre_conn
        .query_row(
            "SELECT COUNT(*) FROM folders WHERE name='after-backup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after, 1);
    drop(pre_conn);

    let store = Store::open(&root).unwrap();
    assert_eq!(folder_names(&store), vec!["before-backup".to_string()]);
    assert!(store.file_path(&blob_hash).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&backup_dir).unwrap();
}

#[test]
fn single_file_snapshot_restores() {
    let root = temp_root("q3-restore-file");
    let snapshot;
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("snapshotted", None, "library", None).unwrap();
        drop(store);
        snapshot = root.join("qimu.db.bak-v19-20261219-000000");
        std::fs::copy(root.join("qimu.db"), &snapshot).unwrap();
        let store = Store::open(&root).unwrap();
        store.create_folder("later", None, "library", None).unwrap();
    }
    let outcome = restore_library_backup(&root, &snapshot).unwrap();
    assert_eq!(outcome.files_copied, 0);
    let store = Store::open(&root).unwrap();
    assert_eq!(folder_names(&store), vec!["snapshotted".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn old_schema_is_rejected_before_writing_or_restoring() {
    let root = temp_root("schema-current");
    let old = temp_root("schema-old");
    let db = old.join("qimu.db");
    std::fs::create_dir_all(&old).unwrap();
    Connection::open(&db).unwrap().execute_batch(
        "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO module_model_meta VALUES('schema_version','23');"
    ).unwrap();
    let before = std::fs::read(&db).unwrap();
    for result in [Store::open_readonly(&old), Store::open(&old)] {
        let message = result.err().expect("old database must be rejected");
        assert!(message.contains("数据库版本不匹配"), "{message}");
    }
    assert!(!old.join("files").exists());
    assert_eq!(std::fs::read(&db).unwrap(), before);
    Store::open(&root).unwrap().create_folder("keep", None, "library", None).unwrap();
    assert!(restore_library_backup(&root, &db).is_err());
    assert_eq!(folder_names(&Store::open(&root).unwrap()), vec!["keep".to_string()]);
    assert!(bak_files(&root, "prerestore").is_empty());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(old).unwrap();
}

#[test]
fn corrupt_or_newer_backup_is_refused_and_current_library_untouched() {
    let root = temp_root("q3-restore-refuse");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep-me", None, "library", None).unwrap();
    }
    let garbage = root.join("garbage.bak");
    std::fs::write(&garbage, b"definitely not sqlite").unwrap();
    assert!(restore_library_backup(&root, &garbage).is_err());

    // A library stamped by a newer build is refused by name.
    let newer = root.join("newer.bak");
    std::fs::copy(root.join("qimu.db"), &newer).unwrap();
    Connection::open(&newer)
        .unwrap()
        .execute(
            "UPDATE module_model_meta SET value='99' WHERE key='schema_version'",
            [],
        )
        .unwrap();
    assert!(restore_library_backup(&root, &newer).is_err());

    // Restoring the live database onto itself is refused.
    assert!(restore_library_backup(&root, &root.join("qimu.db")).is_err());

    let store = Store::open(&root).unwrap();
    assert_eq!(folder_names(&store), vec!["keep-me".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn open_leaves_unrelated_tables_untouched() {
    let root = temp_root("q3-preopen");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("live", None, "library", None).unwrap();
    }
    Connection::open(root.join("qimu.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE units(id TEXT PRIMARY KEY, name TEXT NOT NULL);
             INSERT INTO units VALUES('u1','legacy unit');",
        )
        .unwrap();
    assert!(bak_files(&root, "preopen").is_empty());
    let store = Store::open(&root).unwrap();
    assert_eq!(folder_names(&store), vec!["live".to_string()]);
    drop(store);
    let db = Connection::open(root.join("qimu.db")).unwrap();
    let name: String = db.query_row("SELECT name FROM units WHERE id='u1'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "legacy unit");
    drop(db);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ancient_trash_items_survive_open_and_restore() {
    // No automatic expiry for the overlay bin either: an
    // item deleted at the epoch is still listed after a
    // reopen (which runs every open-time sweep) and the
    // restore road still works.
    let root = temp_root("q3-trash-ancient");
    let rec_id;
    {
        let store = Store::open(&root).unwrap();
        let rec = store
            .trash_add("product", "p1", "Old product", "local", "tester")
            .unwrap();
        rec_id = rec.id.clone();
    }
    Connection::open(root.join("qimu.db"))
        .unwrap()
        .execute("UPDATE trash_items SET deleted_ms=1", [])
        .unwrap();
    let store = Store::open(&root).unwrap();
    let listed = store.trash_list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, rec_id);
    store.trash_restore(&rec_id).unwrap();
    assert!(store.trash_list().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn backup_into_the_library_itself_is_refused() {
    let root = temp_root("q3-backup-inside");
    let store = Store::open(&root).unwrap();
    assert!(store.backup_to(&root.join("backup")).is_err());
    assert!(store.backup_to(&root).is_err());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_or_foreign_backup_is_refused_and_library_untouched() {
    // Q3 audit fix-forward: an empty file and a foreign
    // SQLite database both pass integrity_check with no
    // stamp; restoring either would blank the library.
    let root = temp_root("q3-restore-foreign");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep-me", None, "library", None).unwrap();
    }
    let empty = root.with_file_name(format!(
        "{}-empty.bak",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::write(&empty, b"").unwrap();
    assert!(restore_library_backup(&root, &empty).is_err());
    let foreign = root.with_file_name(format!(
        "{}-foreign.bak",
        root.file_name().unwrap().to_string_lossy()
    ));
    {
        let conn = Connection::open(&foreign).unwrap();
        conn.execute_batch("CREATE TABLE other_app(id INTEGER);")
            .unwrap();
    }
    assert!(restore_library_backup(&root, &foreign).is_err());
    let store = Store::open(&root).unwrap();
    assert_eq!(folder_names(&store), vec!["keep-me".to_string()]);
    drop(store);
    std::fs::remove_file(&empty).unwrap();
    std::fs::remove_file(&foreign).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
}

fn delivery(hash: &str) -> qimu_core::store::ExportRec {
    qimu_core::store::ExportRec {
        id: "delivery".into(), index_id: "idx".into(), branch: "main".into(),
        commit_id: "commit".into(), tag: None, user_id: "owner".into(), created_ms: 1,
        deck_hash: hash.into(), page_count: 1, kind: "pptx".into(),
        deck_id: "deck".into(), manifest_json: "{}".into(),
    }
}

#[test]
fn delivery_rolls_back_on_io_error_and_does_not_overwrite_on_duplicate() {
    let root = temp_root("delivery-rollback");
    let store = Store::open(&root).unwrap();
    let rec = delivery(&store.file_put(b"content").unwrap());
    assert!(store.deliver_export(&rec, &root, b"content").is_err());
    assert!(store.list_exports(None).unwrap().is_empty());
    let path = root.join("out.pptx");
    store.deliver_export(&rec, &path, b"content").unwrap();
    assert!(store.deliver_export(&rec, &path, b"replacement").is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"content");
    assert_eq!(store.list_exports(None).unwrap().len(), 1);
}

#[test]
fn restore_checks_references_repairs_corruption_and_requires_exclusive_access() {
    let root = temp_root("restore-excl");
    let backup = temp_root("backup-excl");
    let store = Store::open(&root).unwrap();
    let hash = store.file_put(b"content").unwrap();
    let path = store.file_path(&hash);
    store.insert_export(&delivery(&hash)).unwrap();
    store.backup_to(&backup).unwrap();
    assert!(restore_library_backup(&root, &backup).is_err());
    store.create_folder("keep", None, "library", None).unwrap();
    let src = backup.join(path.strip_prefix(&root).unwrap());
    drop(store);
    std::fs::remove_file(&src).unwrap();
    assert!(restore_library_backup(&root, &backup).is_err());
    std::fs::write(&src, b"broken").unwrap();
    assert!(restore_library_backup(&root, &backup).is_err());
    assert!(folder_names(&Store::open(&root).unwrap()).contains(&"keep".to_string()));
    std::fs::write(&src, b"content").unwrap();
    std::fs::write(&path, b"broken").unwrap();
    restore_library_backup(&root, &backup).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"content");
}

#[test]
fn cancelled_or_incomplete_backup_preserves_previous_snapshot() {
    let root = temp_root("backup-fail");
    let backup = temp_root("backup-good");
    let store = Store::open(&root).unwrap();
    store.backup_to(&backup).unwrap();
    let db = backup.join("qimu.db");
    let before = std::fs::read(&db).unwrap();
    let hash = store.file_put(b"new").unwrap();
    store.insert_export(&delivery(&hash)).unwrap();
    let job = store.prepare_backup(&backup).unwrap();
    assert!(job.finish(|_| Err("cancel".into())).is_err());
    std::fs::remove_file(store.file_path(&hash)).unwrap();
    assert!(store.backup_to(&backup).is_err());
    assert_eq!(std::fs::read(&db).unwrap(), before);
}

#[test]
fn backend_failure_never_publishes_a_partial_backup_or_writes_to_the_source() {
    use qimu_core::blob::BlobStore;
    use std::sync::Arc;
    struct Unavailable;
    impl BlobStore for Unavailable {
        fn put(&self, _: &str, _: &[u8]) -> Result<(), String> { panic!("unexpected backfill") }
        fn get(&self, _: &str) -> Result<Vec<u8>, String> { Err("offline".into()) }
        fn exists(&self, _: &str) -> Result<bool, String> { Ok(false) }
        fn delete(&self, _: &str) -> Result<(), String> { panic!("unexpected delete") }
        fn list(&self) -> Result<Vec<String>, String> { Err("offline".into()) }
        fn describe(&self) -> String { "remote-test".into() }
    }
    let root = temp_root("offline-root");
    let backup = temp_root("offline-backup");
    let store = Store::open(&root).unwrap();
    let hash = store.file_put(b"fallback").unwrap();
    let local = store.file_path(&hash);
    store.insert_export(&delivery(&hash)).unwrap();
    store.replace_blob_backend(Arc::new(Unavailable));
    store.backup_to(&backup).unwrap();
    std::fs::remove_file(local).unwrap();
    let empty = temp_root("offline-missing");
    assert!(store.backup_to(&empty).unwrap_err().contains("offline"));
    assert!(!empty.join("qimu.db").exists());
}

#[cfg(windows)]
#[test]
fn a_locked_windows_delivery_keeps_the_original_and_rolls_back_history() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = temp_root("locked-export");
    let store = Store::open(&root).unwrap();
    let rec = delivery(&store.file_put(b"replacement").unwrap());
    let path = root.join("existing.pptx");
    std::fs::write(&path, b"old presentation").unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert!(store.deliver_export(&rec, &path, b"replacement").is_err());
    drop(lock);
    assert_eq!(std::fs::read(path).unwrap(), b"old presentation");
    assert!(store.list_exports(None).unwrap().is_empty());
}

#[test]
fn prepared_snapshot_survives_a_second_writer_and_sweeper() {
    let root = temp_root("backup-parallel");
    let backup = temp_root("backup-parallel-dest");
    let source = Store::open(&root).unwrap();
    let hash = source.file_put(b"export").unwrap();
    source.insert_export(&delivery(&hash)).unwrap();
    let job = source.prepare_backup(&backup).unwrap();
    let other = Store::open(&root).unwrap();
    Connection::open(root.join("qimu.db")).unwrap()
        .execute("DELETE FROM exports", []).unwrap();
    let now = qimu_core::auth::now_ms();
    other.sweep_orphan_files_at(now).unwrap();
    other.sweep_orphan_files_at(now + 365 * 86_400_000).unwrap();
    job.finish(|_| Ok(())).unwrap();
    let copy = Store::open_readonly(&backup).unwrap();
    assert_eq!(copy.list_exports(None).unwrap().len(), 1);
    assert_eq!(copy.file_get(&hash).unwrap(), b"export");
    assert!(other.list_exports(None).unwrap().is_empty());
}

#[test]
fn corrupt_unreferenced_orphan_blocks_neither_backup_nor_restore() {
    let root = temp_root("orphan-root");
    let backup = temp_root("orphan-backup");
    let orphan_in_backup;
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("before", None, "library", None).unwrap();
        let hash = store.file_put(b"referenced").unwrap();
        store.insert_export(&delivery(&hash)).unwrap();
        // An unreferenced object whose bytes no longer hash to
        // its address: the local backup copies the snapshot's
        // referenced set only, so this orphan is never read.
        let orphan = store.file_put(b"orphan-bytes").unwrap();
        let orphan_path = store.file_path(&orphan);
        std::fs::write(&orphan_path, b"corrupt").unwrap();
        store.backup_to(&backup).unwrap();
        orphan_in_backup = backup.join(orphan_path.strip_prefix(&root).unwrap());
        assert!(
            !orphan_in_backup.exists(),
            "unreferenced orphan must not be carried into the backup"
        );
        // The same corrupt orphan planted in the backup must
        // not block the restore either.
        std::fs::create_dir_all(orphan_in_backup.parent().unwrap()).unwrap();
        std::fs::write(&orphan_in_backup, b"corrupt").unwrap();
        store.create_folder("after", None, "library", None).unwrap();
    }
    restore_library_backup(&root, &backup).unwrap();
    assert_eq!(
        folder_names(&Store::open(&root).unwrap()),
        vec!["before".to_string()]
    );
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&backup).unwrap();
}

#[test]
fn corrupt_referenced_object_fails_backup_even_when_destination_copy_is_good() {
    let root = temp_root("refcorrupt-root");
    let backup = temp_root("refcorrupt-backup");
    let store = Store::open(&root).unwrap();
    let hash = store.file_put(b"referenced").unwrap();
    store.insert_export(&delivery(&hash)).unwrap();
    store.backup_to(&backup).unwrap();
    let published = std::fs::read(backup.join("qimu.db")).unwrap();
    std::fs::write(store.file_path(&hash), b"corrupt").unwrap();
    assert!(store.backup_to(&backup).is_err());
    assert_eq!(
        std::fs::read(backup.join("qimu.db")).unwrap(),
        published,
        "failed backup must not replace the previous snapshot"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&backup).unwrap();
}

/// Leave `root` as a crash would: the main database file does
/// not hold the `wal-only` folder, the returned WAL bytes do.
fn stage_wal_only_folder(root: &Path) -> Vec<u8> {
    let db = root.join("qimu.db");
    let saved_db = std::fs::read(&db).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO folders(id, name, scope) VALUES('fld-wal', 'wal-only', 'library')",
        [],
    )
    .unwrap();
    let wal = std::fs::read(root.join("qimu.db-wal")).unwrap();
    assert!(!wal.is_empty(), "insert must land in the WAL");
    drop(conn);
    // Undo the checkpoint-on-close: restore the pre-insert
    // database file and drop any sidecars it left.
    std::fs::write(&db, saved_db).unwrap();
    let _ = std::fs::remove_file(root.join("qimu.db-wal"));
    let _ = std::fs::remove_file(root.join("qimu.db-shm"));
    wal
}

fn snapshot_has_wal_only_folder(outcome: &qimu_core::store::LibraryRestoreOutcome) {
    let pre = outcome.pre_restore_backup.as_ref().unwrap();
    let conn = Connection::open(pre).unwrap();
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM folders WHERE name='wal-only'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1, "pre-restore snapshot must hold the WAL transaction");
}

#[test]
fn restore_checkpoints_a_leftover_wal_instead_of_displacing_it() {
    let root = temp_root("walckpt-root");
    let backup = temp_root("walckpt-backup");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("before", None, "library", None).unwrap();
        store.backup_to(&backup).unwrap();
    }
    let wal = stage_wal_only_folder(&root);
    std::fs::write(root.join("qimu.db-wal"), &wal).unwrap();
    let outcome = restore_library_backup(&root, &backup).unwrap();
    snapshot_has_wal_only_folder(&outcome);
    assert!(
        !root.join("qimu.db-wal").exists(),
        "no stale WAL may sit beside the restored database"
    );
    assert_eq!(
        folder_names(&Store::open(&root).unwrap()),
        vec!["before".to_string()]
    );
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&backup).unwrap();
}

#[test]
fn restore_recovers_a_wal_displaced_by_an_interrupted_old_publish() {
    let root = temp_root("walold-root");
    let backup = temp_root("walold-backup");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("before", None, "library", None).unwrap();
        store.backup_to(&backup).unwrap();
    }
    // The old publish moved the WAL aside, then crashed before
    // the rename: staged file and displaced WAL side by side,
    // old database still in place without its transactions.
    let wal = stage_wal_only_folder(&root);
    std::fs::write(root.join(".qimu.db.partial_deadbeef"), b"staged").unwrap();
    std::fs::write(root.join(".qimu.db.partial_deadbeef-wal.old"), &wal).unwrap();
    let outcome = restore_library_backup(&root, &backup).unwrap();
    snapshot_has_wal_only_folder(&outcome);
    assert!(
        !root.join(".qimu.db.partial_deadbeef-wal.old").exists(),
        "displaced WAL must be put back and merged, not left aside"
    );
    assert_eq!(
        folder_names(&Store::open(&root).unwrap()),
        vec!["before".to_string()]
    );
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&backup).unwrap();
}
