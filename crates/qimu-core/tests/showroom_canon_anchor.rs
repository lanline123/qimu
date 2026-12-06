//! Line SR1-a: the showroom carrier switch to canonical
//! anchors. A showroom item published from a canonical module
//! index anchors on (module index, frozen commit) and presents
//! through the index's canonical pin board + the unified
//! resolution chain — the same read the #20.1.3 published
//! face serves — while the legacy pin table stays untouched
//! for it. Legacy items keep their legacy anchor fields and
//! never gain a canonical one.
//!
//! Acceptance (SR0 §1.5/§1.6, SR1-a scope):
//! - a canonical publish writes NO `showroom_pins` rows and
//!   freezes `module_index_pins` for the index instead;
//! - the showroom presentation of a canon-anchored item is
//!   entry-for-entry identical to the published face's pin
//!   read, in more than one language, and keeps agreeing
//!   after the pinned version is trashed (both land on the
//!   module's latest active formal version through the same
//!   chain);
//! - an anchor written without a pin board still presents
//!   through the same chain via the anchored commit.

use qimu_core::module_model::{
    append_page, create_version, delete_version, formalize_version, ModuleIndexEntry, VersionKind,
};
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-sr1a-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Open a real store and a plain connection to the same file
/// (the acceptance suite's pattern) for conn-level fixtures
/// and raw final-state assertions.
fn open_db(tag: &str) -> (Store, Connection) {
    let root = temp_root(tag);
    let store = Store::open(&root).unwrap();
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",
        [],
    )
    .unwrap();
    (store, conn)
}

/// One formal version of module `m` holding a single zh page;
/// returns the formal version's id.
fn seed_formal(conn: &mut Connection, content_hash: &str) -> String {
    let draft = create_version(conn, "m", VersionKind::Draft, None).unwrap();
    append_page(conn, &draft.id, "zh", content_hash, "页", "").unwrap();
    formalize_version(conn, &draft.id, Increment::Patch)
        .unwrap()
        .id
}

fn entry(version_id: &str, mode: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: format!("{{\"mode\":\"{mode}\"}}"),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": "m",
            "version_id": version_id,
        })
        .to_string(),
    }
}

/// An index over module `m` with [latest, fixed] entries on
/// `version_id`, committed on main; returns (index_id,
/// commit_id).
fn seed_index(store: &mut Store, version_id: &str) -> (String, String) {
    let index = store
        .create_module_index_in_group("演示索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(version_id, "latest", "e-latest"),
        entry(version_id, "fixed", "e-fixed"),
    ];
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    (index.id, commit)
}

fn count(conn: &Connection, sql: &str, arg: &str) -> i64 {
    conn.query_row(sql, params![arg], |r| r.get(0)).unwrap()
}

#[test]
fn canon_publish_writes_anchor_and_module_pins_but_no_legacy_showroom_pins() {
    let (mut store, mut conn) = open_db("publish");
    let v1 = seed_formal(&mut conn, "h-v1");
    let (index_id, commit_id) = seed_index(&mut store, &v1);

    // The publish freeze the submit route performs, then the
    // canon-anchored insert (SR1-a carrier).
    store.set_module_index_pins(&index_id, &commit_id).unwrap();
    let rec = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index_id,
            &commit_id,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    assert_eq!(rec.canon_index_id.as_deref(), Some(index_id.as_str()));
    assert_eq!(rec.canon_commit_id.as_deref(), Some(commit_id.as_str()));
    assert!(rec.source_index_id.is_none());
    assert!(rec.commit_id.is_none());

    // Criterion: no legacy pins for a canonical publish…
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            "showroom_pins"
        ),
        0,
        "a canonical publish must not write legacy showroom_pins"
    );
    // …and the canonical board holds both entries, frozen on v1.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM module_index_pins WHERE index_id=?1",
            &index_id
        ),
        2
    );
    let pinned: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT version_id FROM module_index_pins WHERE index_id=?1 ORDER BY position")
            .unwrap();
        let rows = stmt
            .query_map(params![index_id], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        rows
    };
    assert_eq!(pinned, vec![v1.clone(), v1.clone()]);

    // The anchor survives the read path (list/get share it).
    let fetched = store.get_showroom(&rec.id).unwrap().unwrap();
    assert_eq!(fetched.canon_index_id.as_deref(), Some(index_id.as_str()));
    assert_eq!(
        fetched.canon_commit_id.as_deref(),
        Some(commit_id.as_str())
    );

    // A legacy insert still carries no canonical anchor.
    let legacy = store
        .insert_showroom("旧演示", "", None, None, "tester", "live", None, "org_public")
        .unwrap();
    assert!(legacy.canon_index_id.is_none());
    assert!(legacy.canon_commit_id.is_none());
}

#[test]
fn showroom_canon_presentation_matches_the_published_face_chain() {
    let (mut store, mut conn) = open_db("present");
    let v1 = seed_formal(&mut conn, "h-v1");
    let (index_id, commit_id) = seed_index(&mut store, &v1);
    store.set_module_index_pins(&index_id, &commit_id).unwrap();
    let rec = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index_id,
            &commit_id,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    // Same index, same language: the showroom presentation is
    // the published face's pin read, entry for entry.
    for lang in ["zh", "en"] {
        let via_showroom = store
            .read_showroom_canon_entries(
                rec.canon_index_id.as_deref().unwrap(),
                rec.canon_commit_id.as_deref(),
                Some(lang),
            )
            .unwrap();
        let via_published_face = store
            .read_module_index_pins_resolved_for_language(&index_id, Some(lang))
            .unwrap();
        assert_eq!(via_showroom, via_published_face, "language {lang}");
        assert_eq!(via_showroom.len(), 2);
        assert!(via_showroom.iter().all(|e| e.version_id == v1));
    }

    // A second formal version ships, then the pinned v1 is
    // trashed: the unified chain lands both faces on the
    // module's latest active formal version — identically.
    let v2 = seed_formal(&mut conn, "h-v2");
    delete_version(&mut conn, &v1).unwrap();
    let via_showroom = store
        .read_showroom_canon_entries(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    let via_published_face = store
        .read_module_index_pins_resolved_for_language(&index_id, Some("zh"))
        .unwrap();
    assert_eq!(via_showroom, via_published_face);
    assert!(
        via_showroom.iter().all(|e| e.version_id == v2),
        "trashed pinned version must land on the latest active formal: {via_showroom:?}"
    );
}

#[test]
fn canon_anchor_without_pin_board_reads_through_the_anchored_commit() {
    let (mut store, mut conn) = open_db("fallback");
    let v1 = seed_formal(&mut conn, "h-v1");
    let (index_id, commit_id) = seed_index(&mut store, &v1);
    // No publish freeze: the board is absent.
    assert!(store.list_module_index_pins(&index_id).unwrap().is_none());
    let rec = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index_id,
            &commit_id,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    let via_showroom = store
        .read_showroom_canon_entries(
            rec.canon_index_id.as_deref().unwrap(),
            rec.canon_commit_id.as_deref(),
            Some("zh"),
        )
        .unwrap();
    let via_commit = store
        .read_module_index_entries_resolved_for_language(&commit_id, Some("zh"))
        .unwrap();
    assert_eq!(via_showroom, via_commit);
    assert_eq!(via_showroom.len(), 2);
    assert!(via_showroom.iter().all(|e| e.version_id == v1));
}

#[test]
fn canon_reanchor_updates_the_standing_row_and_refuses_legacy_rows() {
    let (mut store, mut conn) = open_db("reanchor");
    let v1 = seed_formal(&mut conn, "h-v1");
    let (index_id, commit1) = seed_index(&mut store, &v1);
    store.set_module_index_pins(&index_id, &commit1).unwrap();
    let rec = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index_id,
            &commit1,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    // A second commit lands on the index; the re-push
    // re-anchors the standing row at it and re-freezes the
    // board — no new row, no legacy pins, legacy columns
    // still empty.
    let commit2 = store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "c2",
            &[entry(&v1, "latest", "e-latest"), entry(&v1, "fixed", "e-fixed")],
        )
        .unwrap();
    store
        .update_showroom_canon_anchor(&rec.id, "演示·改名", &commit2)
        .unwrap();
    store.set_module_index_pins(&index_id, &commit2).unwrap();
    let after = store.get_showroom(&rec.id).unwrap().unwrap();
    assert_eq!(after.canon_commit_id.as_deref(), Some(commit2.as_str()));
    assert_eq!(after.title, "演示·改名");
    assert!(after.source_index_id.is_none());
    assert!(after.commit_id.is_none());
    assert_eq!(
        store.list_showroom(None).unwrap().len(),
        1,
        "a re-push must not duplicate the standing row"
    );
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            "showroom_pins"
        ),
        0
    );
    let board = store.list_module_index_pins(&index_id).unwrap().unwrap();
    assert_eq!(board.commit_id, commit2);

    // The legacy twin stays out of reach: a legacy row has
    // no canonical anchor to re-point, and a missing row is
    // the same refusal.
    let legacy = store
        .insert_showroom("旧演示", "", None, None, "tester", "live", None, "org_public")
        .unwrap();
    assert!(store
        .update_showroom_canon_anchor(&legacy.id, "x", &commit2)
        .is_err());
    assert!(store
        .update_showroom_canon_anchor("shr-missing", "x", &commit2)
        .is_err());
    let legacy_after = store.get_showroom(&legacy.id).unwrap().unwrap();
    assert!(legacy_after.canon_index_id.is_none());
    assert!(legacy_after.canon_commit_id.is_none());
}
