//! Acceptance backfill for handover scenarios T01 / T06 / T18 / T19
//! (line G1). These four scenarios were only partially covered by the
//! canonical test suite: the underlying operations were tested, but
//! the specific end-state the handover promises was never asserted.
//! Every assertion here judges the final database state, per the
//! handover's acceptance rule (T-table preamble, HANDOVER §14).
//!
//! Scope notes:
//! - T01: several drafts on one module must coexist independently;
//!   the older formalization test only ever held one live draft.
//! - T06: reordering one page group must leave another group's order
//!   untouched; the older sharing test's second group held one page,
//!   so a multi-page order could not be proven stable there.
//! - T18: editing page content/title must not change the containing
//!   formal version's number.
//! - T19: reordering a page group must not change the containing
//!   formal version's number.

use qimu_core::module_model::{
    append_page, create_version, ensure_language_group, formalize_version, get_version, list_pages,
    list_versions, reorder_pages, update_page, VersionKind,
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
        "qimu-acceptance-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Open a real on-disk store (schema installed by Store::open) and a
/// plain connection to the same database file for conn-level
/// module_model calls and raw final-state assertions.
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

fn version_number_in_db(conn: &Connection, version_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT number FROM module_versions WHERE id=?1",
        params![version_id],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn t01_multiple_drafts_coexist_independently_on_one_module() {
    let (_store, mut conn) = open_db("t01");
    let d1 = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let d2 = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let d3 = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    assert_ne!(d1.id, d2.id);
    assert_ne!(d2.id, d3.id);
    assert_ne!(d1.id, d3.id);
    // All three drafts are alive at once, unnumbered, in the DB.
    let draft_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM module_versions WHERE module_id='m' AND kind='draft' AND number IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(draft_rows, 3, "three independent drafts must coexist");
    // Formalizing one leaves the other two untouched as drafts.
    let formal = formalize_version(&mut conn, &d2.id, Increment::Patch).unwrap();
    assert_eq!(formal.kind, VersionKind::Formal);
    let listed = list_versions(&conn, "m").unwrap();
    let by_id = |id: &str| listed.iter().find(|v| v.id == id).unwrap().clone();
    assert_eq!(by_id(&d1.id).kind, VersionKind::Draft);
    assert_eq!(by_id(&d1.id).number, None);
    assert_eq!(by_id(&d3.id).kind, VersionKind::Draft);
    assert_eq!(by_id(&d3.id).number, None);
    assert_eq!(by_id(&d2.id).kind, VersionKind::Formal);
}

#[test]
fn t06_reordering_one_group_leaves_the_other_groups_order_untouched() {
    let (_store, mut conn) = open_db("t06");
    let v1 = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let p1 = append_page(&mut conn, &v1.id, "zh", "h1", "one", "").unwrap();
    let p2 = append_page(&mut conn, &v1.id, "zh", "h2", "two", "").unwrap();
    let p3 = append_page(&mut conn, &v1.id, "zh", "h3", "three", "").unwrap();
    // Second version references the SAME entities in a different order.
    let v2 = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let (_, group2) = ensure_language_group(&conn, &v2.id, "zh").unwrap();
    for (idx, page) in [&p3, &p1, &p2].iter().enumerate() {
        conn.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms) VALUES(?1,?2,?3,?4,1)",
            params![format!("v2-ref-{idx}"), group2.id, page.id, idx as i64],
        )
        .unwrap();
    }
    let order_of = |conn: &Connection, version_id: &str| {
        list_pages(conn, version_id, "zh")
            .unwrap()
            .iter()
            .map(|p| p.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        order_of(&conn, &v2.id),
        vec![p3.id.clone(), p1.id.clone(), p2.id.clone()]
    );
    // Reorder v1's group: [p1,p2,p3] -> [p3,p1,p2].
    reorder_pages(
        &mut conn,
        &v1.id,
        "zh",
        &[
            p3.reference_id.clone(),
            p1.reference_id.clone(),
            p2.reference_id.clone(),
        ],
    )
    .unwrap();
    assert_eq!(
        order_of(&conn, &v1.id),
        vec![p3.id.clone(), p1.id.clone(), p2.id.clone()]
    );
    // v2's order is untouched, proven at the raw reference rows.
    assert_eq!(
        order_of(&conn, &v2.id),
        vec![p3.id.clone(), p1.id.clone(), p2.id.clone()]
    );
    let mut stmt = conn
        .prepare(
            "SELECT page_id, position FROM module_page_references WHERE group_id=?1 ORDER BY position",
        )
        .unwrap();
    let rows = stmt
        .query_map(params![group2.id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![(p3.id.clone(), 0), (p1.id.clone(), 1), (p2.id.clone(), 2)],
        "the other group's stored positions must not move"
    );
}

#[test]
fn t18_editing_page_content_and_title_keeps_the_version_number() {
    let (_store, mut conn) = open_db("t18");
    let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
    assert_eq!(formal.number.as_deref(), Some("1.0.0"));
    let page = append_page(&mut conn, &formal.id, "zh", "hash-1", "title-1", "desc-1").unwrap();
    update_page(&conn, &page.id, "hash-2", "title-2", "desc-2").unwrap();
    // The edit really landed on the entity...
    let stored_title: String = conn
        .query_row(
            "SELECT title FROM module_pages WHERE id=?1",
            params![page.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_title, "title-2");
    // ...and the containing version's number and kind did not move.
    let after = get_version(&conn, &formal.id).unwrap().unwrap();
    assert_eq!(after.kind, VersionKind::Formal);
    assert_eq!(after.number.as_deref(), Some("1.0.0"));
    assert_eq!(
        version_number_in_db(&conn, &formal.id).as_deref(),
        Some("1.0.0")
    );
}

#[test]
fn t19_reordering_a_page_group_keeps_the_version_number() {
    let (_store, mut conn) = open_db("t19");
    let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
    let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
    assert_eq!(formal.number.as_deref(), Some("1.0.0"));
    let p1 = append_page(&mut conn, &formal.id, "zh", "h1", "one", "").unwrap();
    let p2 = append_page(&mut conn, &formal.id, "zh", "h2", "two", "").unwrap();
    let p3 = append_page(&mut conn, &formal.id, "zh", "h3", "three", "").unwrap();
    reorder_pages(
        &mut conn,
        &formal.id,
        "zh",
        &[
            p3.reference_id.clone(),
            p2.reference_id.clone(),
            p1.reference_id.clone(),
        ],
    )
    .unwrap();
    // The reorder really landed...
    let ordered = list_pages(&conn, &formal.id, "zh").unwrap();
    assert_eq!(
        ordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        vec![p3.id.as_str(), p2.id.as_str(), p1.id.as_str()]
    );
    // ...and the version number stayed put.
    let after = get_version(&conn, &formal.id).unwrap().unwrap();
    assert_eq!(after.kind, VersionKind::Formal);
    assert_eq!(after.number.as_deref(), Some("1.0.0"));
    assert_eq!(
        version_number_in_db(&conn, &formal.id).as_deref(),
        Some("1.0.0")
    );
}
