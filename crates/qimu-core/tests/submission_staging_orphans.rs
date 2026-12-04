//! Submission staging orphan sweep coverage
//! (data-consistency audit F10, 2026-12-04).
//!
//! Row-driven staging cleanup (`delete_submission`, the
//! land/reject handler clears, `sweep_expired_submissions`)
//! can only see staging whose submission row exists. The
//! orphan sweep covers the two debris classes outside that
//! net: directories whose row never existed (crash between
//! stage and insert) and directories left behind a row that
//! is already terminal (crash between the state flip and
//! the clear). These tests pin the conservative shape of
//! the sweep:
//!
//! * a terminal row's staging is removed once it is older
//!   than the grace window;
//! * a pending row's staging is live and is never touched,
//!   however old;
//! * a row-less directory is removed only after the grace
//!   window — a fresh one (an upload possibly in flight,
//!   in this or another process) always survives, including
//!   across the Store::open best-effort pass;
//! * a row in a state this build does not recognize keeps
//!   its staging (uncertainty resolves to "keep").
//!
//! Seeding follows the store.rs test pattern: the first
//! open builds the schema, rows go in through raw SQL,
//! staging directories are plain files on disk, and the
//! sweep's `now` is a synthetic future timestamp so the
//! grace arithmetic is deterministic without touching
//! real mtimes.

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
        "qimu-f10-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// 48h past the fixtures' real mtimes: beyond the 24h
/// orphan grace, so age alone never decides these cases —
/// the row state does.
fn after_grace() -> i64 {
    now_ms() + 48 * 3_600_000
}

fn seed_submission(root: &Path, id: &str, state: &str) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO submissions(id, title, submitter_id, submitter_name, state, created_ms) VALUES(?1, 'T', 'u1', 'Tester', ?2, 1)",
        rusqlite::params![id, state],
    )
    .unwrap();
}

/// A staging directory shaped like a real staged package:
/// `<root>/staging/<id>/files/ab/<hash>.bin`.
fn seed_staging(root: &Path, id: &str) -> PathBuf {
    let dir = root.join("staging").join(id);
    let files = dir.join("files").join("ab");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("deadbeef.bin"), b"package bytes").unwrap();
    dir
}

#[test]
fn terminal_rows_staging_is_swept_pending_is_untouched() {
    let root = temp_root("terminal");
    drop(Store::open(&root).unwrap());
    for (id, state) in [
        ("sub-landed", "landed"),
        ("sub-rejected", "rejected"),
        ("sub-expired", "expired"),
        ("sub-pending", "pending"),
    ] {
        seed_submission(&root, id, state);
        seed_staging(&root, id);
    }
    let store = Store::open(&root).unwrap();
    let removed = store.sweep_orphan_submission_staging(after_grace());
    for id in ["sub-landed", "sub-rejected", "sub-expired"] {
        assert!(
            removed.iter().any(|n| n == id),
            "terminal staging {id} should be swept, removed={removed:?}"
        );
        assert!(
            !root.join("staging").join(id).exists(),
            "terminal staging {id} should be gone from disk"
        );
    }
    assert!(
        !removed.iter().any(|n| n == "sub-pending"),
        "pending staging must never be swept, removed={removed:?}"
    );
    assert!(
        root.join("staging").join("sub-pending").exists(),
        "pending staging must stay on disk"
    );
}

#[test]
fn rowless_orphan_is_swept_only_after_grace() {
    let root = temp_root("rowless");
    drop(Store::open(&root).unwrap());
    let dir = seed_staging(&root, "sub-ghost");
    let store = Store::open(&root).unwrap();
    // Within the grace window the directory may belong to
    // a create-submission request still staging its bytes
    // (in this or another process): it survives.
    let removed = store.sweep_orphan_submission_staging(now_ms());
    assert!(
        removed.is_empty(),
        "fresh row-less staging must survive the grace window, removed={removed:?}"
    );
    assert!(dir.exists());
    // Past the grace window, with no row ever appearing, it
    // is crash debris and is removed.
    let removed = store.sweep_orphan_submission_staging(after_grace());
    assert_eq!(removed, vec!["sub-ghost".to_string()]);
    assert!(!dir.exists());
}

#[test]
fn fresh_orphan_survives_store_open() {
    let root = temp_root("open");
    drop(Store::open(&root).unwrap());
    let dir = seed_staging(&root, "sub-inflight");
    // Reopening runs the open-tier best-effort sweep with
    // the real clock: a just-staged directory is far inside
    // the grace window and must come through untouched.
    drop(Store::open(&root).unwrap());
    assert!(
        dir.exists(),
        "fresh staging must survive the Store::open sweep"
    );
}

#[test]
fn unknown_state_row_keeps_its_staging() {
    let root = temp_root("unknown");
    drop(Store::open(&root).unwrap());
    seed_submission(&root, "sub-future", "archived");
    let dir = seed_staging(&root, "sub-future");
    let store = Store::open(&root).unwrap();
    let removed = store.sweep_orphan_submission_staging(after_grace());
    assert!(
        removed.is_empty(),
        "an unrecognized state must resolve to keep, removed={removed:?}"
    );
    assert!(dir.exists());
}
