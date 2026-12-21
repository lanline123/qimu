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

mod common;

use common::temp_root;

use qimu_core::store::Store;
use qimu_core::store_gc::FILE_GC_GRACE_MS;
use rusqlite::Connection;
use std::path::Path;

/// A clock far from the real one, so the Store::open
/// hook's real-time pass can never interfere; the GC
/// settings rows are additionally reset after seeding.
const T0: i64 = 4_000_000_000_000;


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
             ('file_gc_last_sweep_ms', 'file_gc_candidates_v2');",
        )
        .unwrap();
}

/// Register one canonical page entity whose content
/// package is `hash` (the mark set's canonical sources;
/// the old unit/version seed retired with its tables in
/// retire batch 5).
fn seed_page_content(root: &Path, hash: &str) {
    let id = format!("pg-{}", &hash[..12]);
    raw(root)
        .execute_batch(&format!(
            "INSERT INTO module_pages(id, content_hash, title) VALUES('{id}', '{hash}', 'Seed page');
             INSERT INTO module_page_contents(page_id, content_hash, fingerprint) VALUES('{id}', '{hash}', 'fp-{id}');"
        ))
        .unwrap();
}

#[test]
fn page_content_reference_keeps_file() {
    let root = temp_root("history");
    let store = Store::open(&root).unwrap();
    // Both packages are referenced only by their page
    // entities' content records — that must be enough to
    // keep them.
    let old = store.file_put(b"old-version-fragment").unwrap();
    let new = store.file_put(b"new-version-fragment").unwrap();
    seed_page_content(&root, &old);
    seed_page_content(&root, &new);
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
fn export_ledger_reference_keeps_file() {
    let root = temp_root("export");
    let store = Store::open(&root).unwrap();
    let deck = store.file_put(b"exported-deck-bytes").unwrap();
    // The export ledger (retained, pending its own ruling)
    // is a mark source: a deck it names survives any sweep.
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO exports(id, index_id, branch, commit_id, user_id, created_ms, deck_hash, page_count)
               VALUES('exp1', 'idx1', 'main', 'c1', 'tester', 1, '{deck}', 1);"
        ))
        .unwrap();
    reset_gc_state(&root);
    store.sweep_orphan_files_at(T0).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 0);
    assert!(store.file_path(&deck).exists());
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
fn canonical_page_content_blob_survives_sweep() {
    let root = temp_root("canonical");
    let store = Store::open(&root).unwrap();
    // A canonical page entity's content package (line C
    // ownership): the blob is registered ONLY in the
    // canonical tables — module_pages.content_hash and
    // the entity's own module_page_contents record. No
    // legacy row points at it. Before hazard line GC1
    // the mark set had no canonical sources at all, so
    // this blob read as an orphan and was deleted once
    // the grace window lapsed.
    let content = store.file_put(b"canonical-page-content-package").unwrap();
    // A genuinely unreferenced blob in the same store:
    // the sweep must still reclaim it on schedule.
    let orphan = store.file_put(b"canonical-era-orphan-bytes").unwrap();
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO module_pages(id, content_hash, title) VALUES('cp1', '{content}', 'Canonical page');
             INSERT INTO module_page_contents(page_id, content_hash, fingerprint) VALUES('cp1', '{content}', 'fp-cp1');"
        ))
        .unwrap();
    reset_gc_state(&root);
    // Mark level: the canonical hash is a reference.
    let refs = store.referenced_file_hashes().unwrap();
    assert!(refs.contains(&content));
    assert!(!refs.contains(&orphan));
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.deleted, 0);
    assert_eq!(r1.new_candidates, 1);
    // Past the grace window: the canonical blob is
    // still referenced and survives; the true orphan
    // is reclaimed with its bytes accounted.
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 1);
    assert_eq!(r2.freed_bytes, b"canonical-era-orphan-bytes".len() as u64);
    assert!(store.file_path(&content).exists());
    assert!(!store.file_path(&orphan).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn each_canonical_content_hash_column_alone_protects() {
    let root = temp_root("canonical-either");
    let store = Store::open(&root).unwrap();
    // Held only by module_pages.content_hash: the
    // record-less shape (a record-less entity has a
    // module_pages row but no module_page_contents
    // record of its own).
    let pages_only = store.file_put(b"pages-column-only-package").unwrap();
    // Held only by module_page_contents.content_hash:
    // the entity row's own column is empty, the content
    // record carries the registration.
    let contents_only = store.file_put(b"contents-column-only-package").unwrap();
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO module_pages(id, content_hash, title) VALUES('pp1', '{pages_only}', 'Pages only');
             INSERT INTO module_pages(id, content_hash, title) VALUES('pp2', '', 'Contents only');
             INSERT INTO module_page_contents(page_id, content_hash, fingerprint) VALUES('pp2', '{contents_only}', 'fp-pp2');"
        ))
        .unwrap();
    reset_gc_state(&root);
    let refs = store.referenced_file_hashes().unwrap();
    assert!(refs.contains(&pages_only));
    assert!(refs.contains(&contents_only));
    store.sweep_orphan_files_at(T0).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 0);
    assert_eq!(r.candidates, 0);
    assert!(store.file_path(&pages_only).exists());
    assert!(store.file_path(&contents_only).exists());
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
    seed_page_content(&root, &frag);
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert_eq!(r2.candidates, 0);
    assert!(store.file_path(&frag).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn saved_library_snapshot_and_delivered_package_survive_sweep() {
    // Q3: a snapshot named only by library_entries (the
    // share was withdrawn, deleting the shares row) and a
    // package named only by link_share_deliveries.delivered_hash
    // are live references. The sweep must keep both blobs
    // and the snapshot manifest's inner blobs past grace.
    let root = temp_root("saved-snapshot");
    let store = Store::open(&root).unwrap();
    let inner = store.file_put(b"snapshot-inner-deck").unwrap();
    let manifest = serde_json::json!({
        "format": "qimu-product-snapshot",
        "blobs": [inner],
    });
    let snapshot = store
        .file_put(manifest.to_string().as_bytes())
        .unwrap();
    let delivered = store.file_put(b"delivered-package").unwrap();
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO library_entries(id, user_id, item_kind, item_id, title, added_ms, share_id, snapshot_hash)
               VALUES('le1', 'u1', 'product', 'p1', 'Saved', 1, 'gone-share', '{snapshot}');
             INSERT INTO link_share_deliveries(token_hash, user_id, delivered_ms, delivered_hash)
               VALUES('tok1', 'u1', 1, '{delivered}');"
        ))
        .unwrap();
    reset_gc_state(&root);
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.deleted, 0);
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert!(store.file_path(&snapshot).exists());
    assert!(store.file_path(&inner).exists());
    assert!(store.file_path(&delivered).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn grace_is_thirty_seconds() {
    // User ruling 2026-12-21 21:20: all orphaned bytes,
    // 30 seconds — pinned so the constant cannot drift
    // back to a longer window unnoticed (the relative
    // boundary tests above cannot see the absolute).
    assert_eq!(FILE_GC_GRACE_MS, 30_000);
}

#[test]
fn patrol_gate_skips_until_discovery_or_expiry() {
    let root = temp_root("patrol-gate");
    let store = Store::open(&root).unwrap();
    let orphan = store.file_put(b"patrol-orphan").unwrap();
    reset_gc_state(&root);
    // No discovery due and no expired candidate: the
    // gate skips the full sweep and stamps nothing.
    assert!(store
        .sweep_orphan_files_patrol_at(T0, false)
        .unwrap()
        .is_none());
    // Discovery stamps the candidate, deletes nothing.
    let r = store
        .sweep_orphan_files_patrol_at(T0, true)
        .unwrap()
        .expect("discovery runs the sweep");
    assert_eq!(r.new_candidates, 1);
    assert_eq!(r.deleted, 0);
    // Inside the grace, no discovery: still gated.
    assert!(store
        .sweep_orphan_files_patrol_at(T0 + FILE_GC_GRACE_MS - 1, false)
        .unwrap()
        .is_none());
    assert!(store.file_path(&orphan).exists());
    // Expired: the gate opens on the ledger alone.
    let r = store
        .sweep_orphan_files_patrol_at(T0 + FILE_GC_GRACE_MS, false)
        .unwrap()
        .expect("expired candidate runs the sweep");
    assert_eq!(r.deleted, 1);
    assert!(!store.file_path(&orphan).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn patrol_batch_caps_deletions_and_reports_remaining() {
    let root = temp_root("patrol-batch");
    let store = Store::open(&root).unwrap();
    let total = qimu_core::store_gc::FILE_GC_PATROL_BATCH + 5;
    for i in 0..total {
        store
            .file_put(format!("patrol-batch-orphan-{i}").as_bytes())
            .unwrap();
    }
    reset_gc_state(&root);
    store.sweep_orphan_files_at(T0).unwrap();
    let r = store
        .sweep_orphan_files_patrol_at(T0 + FILE_GC_GRACE_MS, false)
        .unwrap()
        .expect("expired candidates run the sweep");
    assert_eq!(r.deleted, qimu_core::store_gc::FILE_GC_PATROL_BATCH);
    assert_eq!(r.remaining_expired, 5);
    // The next patrol pass drains the rest.
    let r = store
        .sweep_orphan_files_patrol_at(T0 + FILE_GC_GRACE_MS, false)
        .unwrap()
        .expect("remaining expired run the sweep");
    assert_eq!(r.deleted, 5);
    assert_eq!(r.remaining_expired, 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn migration_incoming_suspends_sweep() {
    let root = temp_root("migration-guard");
    let store = Store::open(&root).unwrap();
    let orphan = store.file_put(b"migration-era-orphan").unwrap();
    reset_gc_state(&root);
    store.sweep_orphan_files_at(T0).unwrap();
    // A migration staging directory stands: received
    // blobs sit in the live store unreferenced by the
    // standing database, so nothing may be deleted.
    std::fs::create_dir_all(root.join("migration-incoming")).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 0);
    assert!(store.file_path(&orphan).exists());
    // Migration resolved: the expired candidate goes.
    std::fs::remove_dir_all(root.join("migration-incoming")).unwrap();
    let r = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 1);
    assert!(!store.file_path(&orphan).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
