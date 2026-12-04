//! As-of version line coverage (snapshot design §1.3,
//! the #20.1.6 quick strip's data): `version_line_at`
//! returns one rendition's versions that stood as
//! published content at the given moment — the same
//! candidate rule `resolve_entry_version_at` resolves
//! over (published_ms stamp set and not after the
//! moment, status normal or recalled) — in
//! `list_versions` order (number descending). A version
//! first published after the moment never joins, so a
//! historical face filled from the line cannot leak the
//! rendition's present into its past; the one presented
//! version named by the caller rides regardless of the
//! window. Seeding follows the stock-rows pattern of
//! the snapshot tests: schema on first open, rows
//! through raw SQL (the open-time backfill stamps
//! published_ms = created_ms for normal / recalled
//! rows), line read on a reopened store.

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
        "qimu-verline-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn seed(root: &Path, sql: &str) {
    let store = Store::open(root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(sql).unwrap();
    drop(conn);
}

fn version_sql(
    id: &str,
    rendition: &str,
    semver: &str,
    status: &str,
    created_ms: i64,
) -> String {
    let (maj, rest) = semver.split_once('.').unwrap();
    let (min, pat) = rest.split_once('.').unwrap();
    format!(
        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) \
         VALUES('{id}', '{rendition}', '{semver}', {maj}, {min}, {pat}, 1, 'tester', '', {created_ms}, '', 1, '[{{\\\"id\\\":\\\"pg-{id}\\\",\\\"fp\\\":\\\"fp-{id}\\\",\\\"title\\\":\\\"{id}\\\"}}]', '{status}', 'zh');"
    )
}

fn line(root: &Path, rendition: &str, as_of: i64, present: Option<&str>) -> Vec<String> {
    let store = Store::open(root).unwrap();
    store
        .version_line_at(rendition, as_of, present)
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect()
}

fn seed_line(root: &Path) {
    seed(
        root,
        &[
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);".to_string(),
            "INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', 'std', 'zh');".to_string(),
            version_sql("v1", "r1", "1.0.0", "normal", 100),
            version_sql("v2", "r1", "2.0.0", "normal", 200),
            version_sql("v3", "r1", "3.0.0", "normal", 300),
        ]
        .join("\n"),
    );
}

#[test]
fn only_versions_published_by_the_moment() {
    let root = temp_root("window");
    seed_line(&root);
    // At 250 the line held v1 and v2, newest first; v3
    // (published at 300) is the rendition's future and
    // stays out.
    assert_eq!(line(&root, "r1", 250, None), vec!["v2", "v1"]);
    // At 300 the whole line stands.
    assert_eq!(line(&root, "r1", 300, None), vec!["v3", "v2", "v1"]);
    // Before anything was published the line is empty.
    assert_eq!(line(&root, "r1", 50, None), Vec::<String>::new());
}

#[test]
fn recalled_counts_drafts_never_do() {
    let root = temp_root("status");
    seed(
        &root,
        &[
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);".to_string(),
            "INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', 'std', 'zh');".to_string(),
            version_sql("v1", "r1", "1.0.0", "normal", 100),
            // Published at 150, recalled since: it WAS
            // the live version at 250 and counts.
            version_sql("v2", "r1", "2.0.0", "recalled", 150),
            // A draft is never published content (its
            // stamp stays 0 through the backfill).
            version_sql("vd", "r1", "3.0.0", "draft", 120),
        ]
        .join("\n"),
    );
    assert_eq!(line(&root, "r1", 250, None), vec!["v2", "v1"]);
}

#[test]
fn presented_version_rides_outside_the_window() {
    let root = temp_root("present");
    seed_line(&root);
    // A locked pin / counterpart the face presents even
    // though it was first published after the moment:
    // it rides the line, in list order, so the strip
    // can mark what is on screen.
    assert_eq!(
        line(&root, "r1", 250, Some("v3")),
        vec!["v3", "v2", "v1"]
    );
    // A stranger's id (another rendition's version)
    // admits nothing.
    assert_eq!(line(&root, "r1", 250, Some("v-other")), vec!["v2", "v1"]);
}
