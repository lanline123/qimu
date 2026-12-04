//! Orphan file sweep coverage (data-consistency audit
//! F9, 2026-12-04): the content-addressed file store
//! only ever grew; `store_gc` adds the strict
//! mark-and-sweep reclamation (fingerprint design
//! §7.5 — historical versions and trash-held objects
//! still count as references, a file goes only when
//! its last reference is gone, and only after a full
//! grace window of observed unreferencedness).
//!
//! Seeding follows the store.rs test pattern: the
//! first open builds the schema, files go in through
//! `file_put`, rows through raw SQL, and the sweep is
//! driven at explicit clocks via
//! `sweep_orphan_files_at`.

use qimu_core::store::Store;
use qimu_core::store_gc::FILE_GC_GRACE_MS;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A clock far from the real one, so the Store::open
/// hook's real-time pass can never interfere; the GC
/// settings rows are additionally reset after seeding.
const T0: i64 = 4_000_000_000_000;

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-filegc-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn raw(root: &Path) -> Connection {
    Connection::open(root.join("qimu.db")).unwrap()
}

/// The open hook runs a real-clock pass and records
/// its throttle/candidate state in settings; clear
/// both so the explicit-clock passes below start from
/// a blank ledger.
fn reset_gc_state(root: &Path) {
    raw(root)
        .execute_batch(
            "DELETE FROM settings WHERE key IN \
             ('file_gc_last_sweep_ms', 'file_gc_candidates_v1');",
        )
        .unwrap();
}

fn seed_unit_with_version(root: &Path, frag_hash: &str, status: &str) {
    raw(root)
        .execute_batch(&format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', 'std', 'zh');
             INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
               VALUES('v1', 'r1', '1.0.0', 1, 0, 0, 1, 'tester', '', 1, '{frag_hash}', 1, '[]', '{status}', 'zh');"
        ))
        .unwrap();
}

#[test]
fn history_version_reference_keeps_file() {
    let root = temp_root("history");
    let store = Store::open(&root).unwrap();
    // v1 is history: superseded by v2 on the same line.
    // Its fragment is reachable only through the old
    // version row — that must be enough to keep it.
    let old = store.file_put(b"old-version-fragment").unwrap();
    let new = store.file_put(b"new-version-fragment").unwrap();
    seed_unit_with_version(&root, &old, "normal");
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
               VALUES('v2', 'r1', '2.0.0', 2, 0, 0, 1, 'tester', '', 2, '{new}', 1, '[]', 'normal', 'zh');"
        ))
        .unwrap();
    reset_gc_state(&root);
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.deleted, 0);
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert!(store.file_path(&old).exists());
    assert!(store.file_path(&new).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn trash_held_reference_keeps_file() {
    let root = temp_root("trash");
    let store = Store::open(&root).unwrap();
    let frag = store.file_put(b"trashed-unit-fragment").unwrap();
    seed_unit_with_version(&root, &frag, "normal");
    // Into the bin: the version row stays (trash is a
    // marker), so the fragment must survive any sweep.
    store.trash_add("unit", "u1", "U1", "", "tester").unwrap();
    reset_gc_state(&root);
    store.sweep_orphan_files_at(T0).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 0);
    assert!(store.file_path(&frag).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn orphan_deleted_only_after_grace() {
    let root = temp_root("orphan");
    let store = Store::open(&root).unwrap();
    let orphan = store.file_put(b"orphan-bytes").unwrap();
    reset_gc_state(&root);
    // First sighting: recorded as a candidate, not
    // deleted — the put→register race window is exactly
    // what the grace exists to swallow.
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.deleted, 0);
    assert_eq!(r1.new_candidates, 1);
    assert!(store.file_path(&orphan).exists());
    // Still inside the window: survives.
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS - 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert!(store.file_path(&orphan).exists());
    // Window elapsed and still unreferenced: deleted,
    // with the bytes accounted.
    let r3 = store.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS).unwrap();
    assert_eq!(r3.deleted, 1);
    assert_eq!(r3.freed_bytes, b"orphan-bytes".len() as u64);
    assert!(!store.file_path(&orphan).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reference_appearing_rescues_candidate() {
    let root = temp_root("rescue");
    let store = Store::open(&root).unwrap();
    let frag = store.file_put(b"late-registered-fragment").unwrap();
    reset_gc_state(&root);
    // Orphan at first sight (the register step of a
    // put→register pair that a crash interrupted, or a
    // rollback's leftover)…
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.new_candidates, 1);
    // …then the reference lands. The next pass must
    // rescue the file no matter how much time passed.
    seed_unit_with_version(&root, &frag, "normal");
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert_eq!(r2.candidates, 0);
    assert!(store.file_path(&frag).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
