//! Fault-injection coverage (test batch: 故障注入): the
//! library must refuse loudly — never silently repair,
//! replace or empty itself — when the bytes on disk are
//! damaged, the directory refuses writes, or another
//! holder owns the library. Existing neighbours already
//! cover corrupt *backups* (data_safety_restore.rs),
//! PPTX structural gates (pptx_integrity.rs) and the
//! migration swap (qimu-client migration.rs unit tests);
//! this file covers the standing library itself.
//!
//! Two cases are `#[ignore]`d known gaps, asserted in
//! their desired form so the gap is executable
//! documentation: a zero-byte `qimu.db` (truncation to
//! empty) currently opens as a brand-new library, and a
//! corrupt plain blob is returned unverified by
//! `file_get` / not repaired by a re-`file_put`.
//! Un-ignore them when those behaviours are ruled on.

mod common;

use common::{build_zip, deck_bytes_multi, temp_root};

use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

fn raw(root: &Path) -> Connection {
    Connection::open(root.join("qimu.db")).unwrap()
}

fn flip_first_byte(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    assert!(!bytes.is_empty(), "flip target must be non-empty");
    bytes[0] ^= 0xFF;
    std::fs::write(path, bytes).unwrap();
}

fn bin_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            bin_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "bin") {
            out.push(path);
        }
    }
}

// ---------- corrupt database file ----------

#[test]
fn garbage_database_is_refused_and_left_byte_identical() {
    let root = temp_root("fault-garbage-db");
    let garbage: Vec<u8> = (0..8192u32).map(|i| (i * 37 % 251) as u8).collect();
    std::fs::write(root.join("qimu.db"), &garbage).unwrap();

    let err = Store::open(&root).err().expect("garbage db must refuse");
    assert!(!err.is_empty());
    // The refusal must not "repair" by replacement: the
    // damaged bytes stand exactly as found, so a restore
    // (or a human) still sees the original evidence.
    assert_eq!(std::fs::read(root.join("qimu.db")).unwrap(), garbage);
    // And no half-initialised library was built around it.
    assert!(!root.join("files").exists());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn truncated_database_is_refused_not_opened_empty() {
    let root = temp_root("fault-truncated-db");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep", None, "library", None).unwrap();
    }
    // Cut the file inside its first page: the header
    // survives, the schema page does not.
    let db = root.join("qimu.db");
    let bytes = std::fs::read(&db).unwrap();
    assert!(bytes.len() > 512);
    std::fs::write(&db, &bytes[..512]).unwrap();
    for sidecar in ["qimu.db-wal", "qimu.db-shm"] {
        let _ = std::fs::remove_file(root.join(sidecar));
    }

    match Store::open(&root) {
        Err(_) => {}
        Ok(store) => {
            // Opening lazily is acceptable only if the
            // first real read refuses; silently presenting
            // an empty library over a truncated one is not.
            assert!(
                store.list_folders().is_err(),
                "truncated db must not present as an empty library"
            );
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "known gap: zero-byte qimu.db currently opens as a fresh library"]
fn zero_byte_database_is_refused() {
    let root = temp_root("fault-zero-db");
    std::fs::write(root.join("qimu.db"), b"").unwrap();
    assert!(
        Store::open(&root).is_err(),
        "a db truncated to zero bytes is damage, not a new library"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn foreign_tables_without_schema_stamp_are_refused_untouched() {
    let root = temp_root("fault-foreign-db");
    {
        let conn = raw(&root);
        conn.execute_batch("CREATE TABLE someone_elses(id INTEGER); INSERT INTO someone_elses VALUES(7);")
            .unwrap();
    }
    let err = Store::open(&root).err().expect("foreign db must refuse");
    assert!(err.contains("版本不匹配"), "unexpected refusal: {err}");
    // Nothing was installed over the foreign database.
    let conn = raw(&root);
    let kept: i64 = conn
        .query_row("SELECT id FROM someone_elses", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 7);
    let meta: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='module_model_meta'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(meta, 0);
    drop(conn);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn newer_schema_stamp_is_refused() {
    let root = temp_root("fault-newer-schema");
    {
        let conn = raw(&root);
        conn.execute_batch(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO module_model_meta VALUES('schema_version','99999');",
        )
        .unwrap();
    }
    let err = Store::open(&root).err().expect("newer schema must refuse");
    assert!(err.contains("99999"), "refusal names the stamp: {err}");
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- corrupt / missing blobs ----------

#[test]
fn corrupt_recipe_part_fails_the_read_and_reput_repairs_it() {
    let root = temp_root("fault-corrupt-part");
    let store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let hash = store.put_pptx(&deck).unwrap();
    assert_eq!(store.file_get(&hash).unwrap(), deck);

    // Damage every stored object in place, same lengths:
    // the recipe assembly's hash check is the only thing
    // standing between this and silently wrong bytes.
    let mut bins = Vec::new();
    bin_files(&root.join("files"), &mut bins);
    assert!(!bins.is_empty(), "put_pptx must store objects");
    for bin in &bins {
        flip_first_byte(bin);
    }
    assert!(
        store.file_get(&hash).is_err(),
        "corrupt parts must fail the read, never return wrong bytes"
    );

    // Re-presenting the original bytes repairs the
    // standing objects (ensure_object's contract).
    assert_eq!(store.put_pptx(&deck).unwrap(), hash);
    assert_eq!(store.file_get(&hash).unwrap(), deck);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn missing_blob_is_an_error_not_empty_bytes() {
    let root = temp_root("fault-missing-blob");
    let store = Store::open(&root).unwrap();
    let hash = store.file_put(b"present-then-gone").unwrap();
    std::fs::remove_file(store.file_path(&hash)).unwrap();
    assert!(store.file_get(&hash).is_err());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "known gap: plain file_get returns corrupt bytes unverified; file_put does not repair"]
fn corrupt_plain_blob_is_detected_or_repaired() {
    let root = temp_root("fault-corrupt-plain");
    let store = Store::open(&root).unwrap();
    let hash = store.file_put(b"plain-object-bytes").unwrap();
    flip_first_byte(&store.file_path(&hash));
    // Either the read verifies the content address, or
    // re-putting the true bytes repairs the object.
    let read_ok = store
        .file_get(&hash)
        .map(|b| b == b"plain-object-bytes")
        .unwrap_or(false);
    if !read_ok {
        store.file_put(b"plain-object-bytes").unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), b"plain-object-bytes");
    }
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- corrupt PPTX import ----------

#[test]
fn corrupt_pptx_imports_fail_and_land_nothing() {
    let root = temp_root("fault-corrupt-pptx");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("导入目标", "").unwrap();
    let deck = deck_bytes_multi(&["甲", "乙", "丙"]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("garbage.pptx", b"this is not a zip at all".to_vec()),
        ("truncated.pptx", deck[..deck.len() / 2].to_vec()),
        (
            "no-presentation.pptx",
            build_zip(&[("readme.txt".to_string(), b"hello".to_vec())]),
        ),
        ("empty.pptx", Vec::new()),
    ];
    for (name, bytes) in &cases {
        assert!(
            store
                .import_module_pptx(&module.id, name, bytes, Some("zh"))
                .is_err(),
            "{name} must be refused"
        );
    }
    // No partial landing: no version, no page entities.
    assert!(store.list_module_versions(&module.id).unwrap().is_empty());
    let pages: i64 = raw(&root)
        .query_row("SELECT COUNT(*) FROM module_pages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pages, 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- IO failure ----------

#[test]
fn root_path_that_is_a_file_is_refused() {
    let root = temp_root("fault-root-file");
    let file_root = root.join("not-a-directory");
    std::fs::write(&file_root, b"x").unwrap();
    assert!(Store::open(&file_root).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn database_path_that_is_a_directory_is_refused() {
    let root = temp_root("fault-db-dir");
    std::fs::create_dir_all(root.join("qimu.db")).unwrap();
    assert!(Store::open(&root).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn readonly_files_directory_fails_put_but_not_get() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("fault-readonly-files");
    let store = Store::open(&root).unwrap();
    let kept = store.file_put(b"already-stored").unwrap();
    let files = root.join("files");
    // Freeze the whole tree: a new object lands either
    // in a fresh prefix directory or an existing one,
    // and both doors must be shut for this to be a
    // deterministic IO failure rather than a coin flip
    // on hash prefixes.
    fn freeze(dir: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                freeze(&entry.path(), mode);
            }
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    freeze(&files, 0o555);

    // The write must surface as an error, not a
    // phantom hash.
    let put = store.file_put(b"brand-new-object-that-cannot-land");
    // Reads of standing objects are unaffected.
    let got = store.file_get(&kept);
    freeze(&files, 0o755);
    assert!(put.is_err(), "put into a readonly tree must fail");
    assert_eq!(got.unwrap(), b"already-stored");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn readonly_database_file_refuses_open() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("fault-readonly-db");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep", None, "library", None).unwrap();
    }
    for name in ["qimu.db", "qimu.db-wal", "qimu.db-shm"] {
        let path = root.join(name);
        if path.exists() {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        }
    }
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
    let opened = Store::open(&root);
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    for name in ["qimu.db", "qimu.db-wal", "qimu.db-shm"] {
        let path = root.join(name);
        if path.exists() {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
    assert!(
        opened.is_err(),
        "a readonly library must refuse the write open, not degrade silently"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- lock conflict / maintenance residue ----------

#[test]
fn maintenance_guard_excludes_open_and_reader_until_released() {
    let root = temp_root("fault-maintenance");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep", None, "library", None).unwrap();
    }
    let guard = Store::begin_library_maintenance(&root).unwrap();
    assert!(
        Store::open(&root).is_err(),
        "write open must refuse while maintenance holds the library"
    );
    assert!(
        Store::open_readonly(&root).is_err(),
        "reader must refuse while maintenance holds the library"
    );
    drop(guard);
    let store = Store::open(&root).unwrap();
    assert_eq!(store.list_folders().unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn interrupted_publish_and_migration_residue_do_not_block_open() {
    let root = temp_root("fault-residue");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("keep", None, "library", None).unwrap();
    }
    // Residue of interrupted work: a staged database
    // that never published, a pre-restore snapshot, and
    // a migration staging tree with no READY marker.
    // None of it is the library; open must read the
    // standing database and ignore the rest.
    std::fs::write(root.join(".qimu.db.partial-deadbeef"), b"half a database").unwrap();
    std::fs::write(root.join("qimu.db.bak-prerestore-1"), b"old snapshot").unwrap();
    std::fs::create_dir_all(root.join("migration-incoming")).unwrap();
    std::fs::write(root.join("migration-incoming/qimu.db"), b"never ready").unwrap();

    let store = Store::open(&root).unwrap();
    let names: Vec<String> = store
        .list_folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, vec!["keep".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
