//! Multi-client concurrency coverage (test batch:
//! 多用户协作/并发压力): several clients — here, one
//! `Store` per thread on one library root, the same
//! shape as several client processes under the
//! multi-open ruling — writing at once. Determinism
//! rules for this file: threads rendezvous on a
//! `Barrier`, interleavings that must be exact are
//! staged with explicit clocks / held locks / channels,
//! and nothing sleeps to guess at timing (the retry
//! backoff below is the product throat's behaviour, not
//! a timing guess). Where the product contract is "busy
//! surfaces and the client throat retries" (store.rs
//! concurrency posture), the test retries the same way
//! and asserts the landed state, not the absence of
//! contention.
//!
//! Known boundary (CI 2026-12-23: 6 of these 8 tests
//! red): the 30s `busy_timeout` does not absorb every
//! concurrent write. A deferred transaction that read a
//! snapshot and then upgrades to write after another
//! client committed fails immediately with
//! SQLITE_BUSY_SNAPSHOT — the busy handler is not
//! consulted for snapshot upgrades — surfacing as
//! `DB_BUSY_MESSAGE` ("数据库忙，请稍后重试"), or as the raw
//! "database is locked" on the few paths that do not map
//! through `db_err`. That is the product contract, not a
//! test artifact: a concurrent writer must retry the
//! whole operation, exactly as the client dispatch
//! throat does. Every contended write below therefore
//! goes through `retry_busy` (busy verdicts only,
//! bounded, with backoff; non-busy errors fail fast),
//! re-running the whole operation so no stale snapshot
//! is carried into the retry, and the assertions stay on
//! the landed state. Fixing this in the product would
//! mean changing transaction modes wholesale
//! (BEGIN IMMEDIATE everywhere); that is deliberately
//! not done here.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{VersionKind, ORPHAN_PAGE_GRACE_MS};
use qimu_core::store::{Store, DB_BUSY_MESSAGE};
use qimu_core::store_gc::FILE_GC_GRACE_MS;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

/// A clock far from the real one, so Store::open hooks
/// cannot interfere with explicit-clock sweeps.
const T0: i64 = 4_000_000_000_000;

fn raw(root: &Path) -> Connection {
    Connection::open(root.join("qimu.db")).unwrap()
}

fn count(root: &Path, sql: &str) -> i64 {
    raw(root).query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Whether an error string is a SQLite contention
/// failure — the same predicate the client dispatch
/// throat retries on (local_dispatch/dispatch.rs):
/// `db_err` maps busy/locked failures to the distinct
/// `DB_BUSY_MESSAGE` wording, and the raw SQLite texts
/// are matched too, for the few core paths that surface
/// a rusqlite error without going through `db_err`.
/// Nothing else is ever retried.
fn is_busy_error(error: &str) -> bool {
    error == DB_BUSY_MESSAGE
        || error.contains("database is locked")
        || error.contains("database table is locked")
}

/// Run one whole operation the way a client does under
/// contention: a busy verdict (see the file header —
/// SQLITE_BUSY_SNAPSHOT bypasses the 30s busy timeout)
/// re-runs the operation from the top, with backoff so
/// snapshot losers do not retry in lockstep and collide
/// again. Bounded so a real deadlock fails the test
/// instead of hanging CI; non-busy errors fail fast so
/// a genuine defect is never retried into a pass.
fn retry_busy<T>(mut op: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let mut last = String::new();
    for attempt in 0..200u32 {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) if is_busy_error(&error) => {
                last = error;
                let backoff_ms = (1u64 << attempt.min(5)).min(32);
                std::thread::sleep(std::time::Duration::from_millis(backoff_ms));
            }
            Err(error) => return Err(error),
        }
    }
    Err(format!("operation stayed busy after 200 attempts: {last}"))
}

/// Import under contention: fresh open, fresh import on
/// every attempt, so no stale snapshot survives a busy
/// verdict.
fn import_with_retry(root: &Path, module_id: &str, deck: &[u8]) -> Result<(), String> {
    retry_busy(|| {
        let mut store = Store::open(root)?;
        store.import_module_pptx(module_id, "deck.pptx", deck, Some("zh"))?;
        Ok(())
    })
}

#[test]
fn eight_clients_writing_folders_concurrently_all_land() {
    let root = temp_root("conc-folders");
    drop(Store::open(&root).unwrap());
    let barrier = Arc::new(Barrier::new(8));
    let mut joins = Vec::new();
    for client in 0..8 {
        let root = root.clone();
        let barrier = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            let store = retry_busy(|| Store::open(&root)).unwrap();
            barrier.wait();
            for i in 0..25 {
                retry_busy(|| {
                    store.create_folder(
                        &format!("client{client}-folder{i}"),
                        None,
                        "library",
                        None,
                    )
                })
                .unwrap();
            }
        }));
    }
    for join in joins {
        join.join().unwrap();
    }
    let store = Store::open(&root).unwrap();
    let folders = store.list_folders().unwrap();
    assert_eq!(folders.len(), 200, "no concurrent write may be lost");
    let ids: HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids.len(), 200, "folder ids stay unique under contention");
    let names: HashSet<&str> = folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.len(), 200);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn concurrent_same_deck_into_separate_modules_dedups_page_entities() {
    let root = temp_root("conc-import-separate");
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let module_ids: Vec<String> = {
        let store = Store::open(&root).unwrap();
        (0..4)
            .map(|i| store.create_module_record(&format!("模块{i}"), "").unwrap().id)
            .collect()
    };
    let barrier = Arc::new(Barrier::new(4));
    let mut joins = Vec::new();
    for module_id in module_ids.clone() {
        let root = root.clone();
        let deck = deck.clone();
        let barrier = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            barrier.wait();
            import_with_retry(&root, &module_id, &deck)
        }));
    }
    for join in joins {
        join.join().unwrap().unwrap();
    }
    // One entity per distinct page, however the four
    // imports interleaved: fingerprint dedup is a
    // library-wide invariant, not a per-import one.
    assert_eq!(count(&root, "SELECT COUNT(*) FROM module_pages"), 3);
    let store = Store::open(&root).unwrap();
    for module_id in &module_ids {
        let versions = store.list_module_versions(module_id).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].kind, VersionKind::Formal);
    }
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn concurrent_same_deck_into_one_module_reuses_one_formal_version() {
    let root = temp_root("conc-import-same");
    let deck = deck_bytes_multi(&["甲页", "乙页"]);
    let module_id = {
        let store = Store::open(&root).unwrap();
        store.create_module_record("同一模块", "").unwrap().id
    };
    let barrier = Arc::new(Barrier::new(4));
    let mut joins = Vec::new();
    for _ in 0..4 {
        let root = root.clone();
        let deck = deck.clone();
        let module_id = module_id.clone();
        let barrier = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            barrier.wait();
            import_with_retry(&root, &module_id, &deck)
        }));
    }
    for join in joins {
        join.join().unwrap().unwrap();
    }
    // Same content re-imported occupies no new formal
    // number (ruling 2026-12-21) — also when the four
    // imports race: exactly one formal version stands.
    let store = Store::open(&root).unwrap();
    let versions = store.list_module_versions(&module_id).unwrap();
    let formals: Vec<_> = versions
        .iter()
        .filter(|v| v.kind == VersionKind::Formal)
        .collect();
    assert_eq!(formals.len(), 1, "racing re-imports reuse one formal");
    assert_eq!(count(&root, "SELECT COUNT(*) FROM module_pages"), 2);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn held_write_lock_blocks_writer_but_not_snapshot_reader() {
    let root = temp_root("conc-held-lock");
    {
        let store = Store::open(&root).unwrap();
        store.create_folder("before", None, "library", None).unwrap();
    }
    // Client A holds an uncommitted write transaction.
    let holder = raw(&root);
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    holder
        .execute(
            "INSERT INTO folders(id,name,parent_id,sort,scope,dept_id)
             VALUES('fld-held','uncommitted',NULL,99,'library',NULL)",
            [],
        )
        .unwrap();

    // A snapshot reader (the #106 seat) sees the last
    // committed state, not A's uncommitted row, and
    // does not queue behind the writer.
    let reader = Store::open_readonly(&root).unwrap();
    let seen: Vec<String> = reader
        .list_folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(seen, vec!["before".to_string()]);
    drop(reader);

    // Client B's write cannot complete while A holds
    // the lock — that is a logical fact, not a timing
    // guess, so an empty channel here is deterministic.
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let writer_root: PathBuf = root.clone();
    let writer = std::thread::spawn(move || {
        // Whole operation retried on a busy verdict, per
        // the file-header contract; while A holds the
        // lock it can neither queue through nor land, so
        // the empty channel below stays deterministic.
        retry_busy(|| -> Result<_, String> {
            let store = Store::open(&writer_root)?;
            store.create_folder("after", None, "library", None)
        })
        .unwrap();
        done_tx.send(()).unwrap();
    });
    assert!(
        done_rx.try_recv().is_err(),
        "writer must not complete behind a held write lock"
    );

    // A commits; B's write lands (queued by the busy
    // timeout or retried whole on a busy verdict —
    // either way nothing is lost).
    holder.execute_batch("COMMIT").unwrap();
    drop(holder);
    writer.join().unwrap();
    done_rx.recv().unwrap();

    let store = Store::open(&root).unwrap();
    let mut names: Vec<String> = store
        .list_folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "after".to_string(),
            "before".to_string(),
            "uncommitted".to_string()
        ]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn file_gc_candidate_referenced_by_another_client_inside_grace_is_rescued() {
    let root = temp_root("conc-gc-file-rescue");
    let sweeper = Store::open(&root).unwrap();
    let hash = sweeper.file_put(b"soon-referenced").unwrap();
    raw(&root)
        .execute_batch(
            "DELETE FROM settings WHERE key IN
               ('file_gc_last_sweep_ms', 'file_gc_candidates_v2');",
        )
        .unwrap();
    // First sighting: stamped as an orphan candidate.
    let r = retry_busy(|| sweeper.sweep_orphan_files_at(T0)).unwrap();
    assert_eq!(r.deleted, 0);

    // Inside the grace window another client references
    // the object (a page entity lands naming it).
    {
        let other = Store::open(&root).unwrap();
        drop(other);
        raw(&root)
            .execute_batch(&format!(
                "INSERT INTO module_pages(id,content_hash,title)
                   VALUES('pg-rescue','{hash}','Seed');
                 INSERT INTO module_page_contents(page_id,content_hash,fingerprint)
                   VALUES('pg-rescue','{hash}','fp-rescue');"
            ))
            .unwrap();
    }

    // Past the grace, the sweep must rescue, not delete.
    let r = retry_busy(|| sweeper.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)).unwrap();
    assert_eq!(r.deleted, 0, "referenced inside grace: never deleted");
    assert!(sweeper.file_path(&hash).exists());
    assert_eq!(sweeper.file_get(&hash).unwrap(), b"soon-referenced");
    drop(sweeper);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn orphan_page_referenced_by_another_client_inside_grace_is_rescued() {
    let root = temp_root("conc-gc-page-rescue");
    let mut sweeper = Store::open(&root).unwrap();
    let hash = sweeper.file_put(b"page-package").unwrap();
    raw(&root)
        .execute_batch(&format!(
            "INSERT INTO module_pages(id,content_hash,title)
               VALUES('pg-orphan','{hash}','Seed');
             INSERT INTO module_page_contents(page_id,content_hash,fingerprint)
               VALUES('pg-orphan','{hash}','fp-orphan');"
        ))
        .unwrap();
    let r = retry_busy(|| sweeper.sweep_orphaned_module_pages_at(T0)).unwrap();
    assert_eq!(r.deleted, 0);
    assert_eq!(r.new_candidates, 1);

    // Another client references the page inside the
    // 30-second grace (the full reference chain).
    {
        let other = Store::open(&root).unwrap();
        drop(other);
        raw(&root)
            .execute_batch(
                "INSERT INTO modules(id,name,description,created_ms)
                   VALUES('m-rescue','M','',1);
                 INSERT INTO module_versions(id,module_id,kind,number,created_ms)
                   VALUES('v-rescue','m-rescue','formal','1.0.0',1);
                 INSERT INTO module_language_contents(id,version_id,language)
                   VALUES('lc-rescue','v-rescue','zh');
                 INSERT INTO module_page_groups(id,language_content_id)
                   VALUES('g-rescue','lc-rescue');
                 INSERT INTO module_page_references(id,group_id,page_id,position,created_ms)
                   VALUES('r-rescue','g-rescue','pg-orphan',0,1);",
            )
            .unwrap();
    }

    let r = retry_busy(|| sweeper.sweep_orphaned_module_pages_at(T0 + ORPHAN_PAGE_GRACE_MS))
        .unwrap();
    assert_eq!(r.deleted, 0, "re-referenced inside grace: rescued");
    assert!(r.rescued >= 1);
    assert_eq!(
        count(&root, "SELECT COUNT(*) FROM module_pages WHERE id='pg-orphan'"),
        1
    );
    drop(sweeper);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn two_sweepers_racing_one_expired_orphan_both_succeed_file_gone() {
    let root = temp_root("conc-gc-two-sweepers");
    let hash = {
        let store = Store::open(&root).unwrap();
        let hash = store.file_put(b"expired-orphan").unwrap();
        raw(&root)
            .execute_batch(
                "DELETE FROM settings WHERE key IN
                   ('file_gc_last_sweep_ms', 'file_gc_candidates_v2');",
            )
            .unwrap();
        store.sweep_orphan_files_at(T0).unwrap();
        hash
    };
    // Both clients' patrols fire past the grace at the
    // same instant. Deletion is idempotent: both passes
    // succeed, the object is gone, and at least one
    // pass accounts the deletion.
    let barrier = Arc::new(Barrier::new(2));
    let mut joins = Vec::new();
    for _ in 0..2 {
        let root = root.clone();
        let barrier = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            let store = retry_busy(|| Store::open(&root)).unwrap();
            barrier.wait();
            retry_busy(|| store.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1))
                .map(|r| r.deleted)
        }));
    }
    let mut total_deleted = 0;
    for join in joins {
        total_deleted += join.join().unwrap().unwrap();
    }
    assert!(total_deleted >= 1);
    let store = Store::open(&root).unwrap();
    assert!(!store.file_path(&hash).exists());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn concurrent_identical_blob_puts_converge_on_one_object() {
    let root = temp_root("conc-blob-put");
    drop(Store::open(&root).unwrap());
    let barrier = Arc::new(Barrier::new(8));
    let mut joins = Vec::new();
    for _ in 0..8 {
        let root = root.clone();
        let barrier = Arc::clone(&barrier);
        joins.push(std::thread::spawn(move || {
            let store = retry_busy(|| Store::open(&root)).unwrap();
            barrier.wait();
            retry_busy(|| store.file_put(b"same-bytes-from-eight-clients")).unwrap()
        }));
    }
    let hashes: HashSet<String> = joins
        .into_iter()
        .map(|j| j.join().unwrap())
        .collect();
    assert_eq!(hashes.len(), 1, "content addressing converges");
    let hash = hashes.into_iter().next().unwrap();
    let store = Store::open(&root).unwrap();
    assert_eq!(
        store.file_get(&hash).unwrap(),
        b"same-bytes-from-eight-clients"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
