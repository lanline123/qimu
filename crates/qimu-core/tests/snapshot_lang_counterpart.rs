//! Snapshot language counterpart pick coverage (user
//! ruling 2026-12-04 01:01): the historical snapshot
//! face presents each entry's as-of anchor version by
//! its block counterpart in the view language — the
//! version carrying the anchor's own number when the
//! line has it, else the line's nearest number (equal
//! distance takes the higher), else the first-priority
//! language's pick when the block holds nothing in the
//! target language. Seeding follows the stock-rows
//! pattern of the lang-switch tests: schema on first
//! open, rows through raw SQL, pick on a reopened store.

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
        "qimu-snaplang-{tag}-{}-{stamp}",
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
    lang: &str,
) -> String {
    let (maj, rest) = semver.split_once('.').unwrap();
    let (min, pat) = rest.split_once('.').unwrap();
    format!(
        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) \
         VALUES('{id}', '{rendition}', '{semver}', {maj}, {min}, {pat}, 1, 'tester', '', {created_ms}, '', 1, '[{{\"id\":\"pg-{id}\",\"fp\":\"fp-{id}\",\"title\":\"{id}\"}}]', '{status}', '{lang}');"
    )
}

fn block_sql(versions: &[String]) -> String {
    format!(
        "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
         {}",
        versions.join("\n")
    )
}

/// (chosen version id, fell_back flag)
fn pick(root: &Path, anchor: &str, target: &str, top: &str) -> Option<(String, bool)> {
    let store = Store::open(root).unwrap();
    store
        .snapshot_lang_counterpart(anchor, target, top)
        .map(|(v, _, _, fell_back)| (v.id, fell_back))
}

#[test]
fn same_number_wins() {
    let root = temp_root("same");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh"),
            version_sql("v-en1", "r-en", "1.0.0", "normal", 2, "en"),
            version_sql("v-en2", "r-en", "2.0.0", "normal", 3, "en"),
            version_sql("v-en3", "r-en", "3.0.0", "normal", 4, "en"),
        ]),
    );
    assert_eq!(
        pick(&root, "v-zh2", "en", "zh"),
        Some(("v-en2".to_string(), false)),
        "the counterpart fixed by the same publish carries the anchor's number"
    );
}

#[test]
fn nearest_takes_higher_on_equal_distance() {
    let root = temp_root("tie");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh"),
            version_sql("v-en1", "r-en", "1.0.0", "normal", 2, "en"),
            version_sql("v-en3", "r-en", "3.0.0", "normal", 3, "en"),
        ]),
    );
    assert_eq!(
        pick(&root, "v-zh2", "en", "zh"),
        Some(("v-en3".to_string(), false)),
        "1.0.0 and 3.0.0 stand equally far from 2.0.0; the higher number wins"
    );
}

#[test]
fn nearest_by_weighted_distance() {
    let root = temp_root("dist");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh"),
            version_sql("v-en190", "r-en", "1.9.0", "normal", 2, "en"),
            version_sql("v-en210", "r-en", "2.1.0", "normal", 3, "en"),
        ]),
    );
    assert_eq!(
        pick(&root, "v-zh2", "en", "zh"),
        Some(("v-en210".to_string(), false)),
        "2.1.0 (one minor away) is nearer 2.0.0 than 1.9.0 (a major and nine minors)"
    );
}

#[test]
fn fallback_picks_top_language_line() {
    let root = temp_root("top");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh1", "r-zh", "1.0.0", "normal", 1, "zh"),
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 2, "zh"),
            version_sql("v-en2", "r-en", "2.0.0", "normal", 3, "en"),
        ]),
    );
    // The block holds no Japanese at all: the pick falls
    // back to the first-priority language's line, same
    // number first — and the pick is FLAGGED as a
    // fallback, so the face marks the presented row with
    // the standing missing-translation chip (user
    // correction 2026-12-04 01:09).
    assert_eq!(
        pick(&root, "v-en2", "ja", "zh"),
        Some(("v-zh2".to_string(), true))
    );
    // And when the anchor already stands in the top
    // language, the fallback lands on the anchor itself —
    // still a fallback presentation, flagged all the same.
    assert_eq!(
        pick(&root, "v-zh2", "ja", "zh"),
        Some(("v-zh2".to_string(), true))
    );
}

#[test]
fn none_when_neither_language_has_a_line() {
    let root = temp_root("none");
    seed(
        &root,
        &block_sql(&[version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh")]),
    );
    assert_eq!(pick(&root, "v-zh2", "ja", "fr"), None);
}

#[test]
fn identity_when_target_is_the_anchor_language() {
    let root = temp_root("own");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh"),
            version_sql("v-en2", "r-en", "2.0.0", "normal", 2, "en"),
        ]),
    );
    assert_eq!(
        pick(&root, "v-zh2", "zh", "en"),
        Some(("v-zh2".to_string(), false))
    );
}

#[test]
fn recalled_versions_are_not_candidates() {
    let root = temp_root("recalled");
    seed(
        &root,
        &block_sql(&[
            version_sql("v-zh2", "r-zh", "2.0.0", "normal", 1, "zh"),
            version_sql("v-en2", "r-en", "2.0.0", "recalled", 2, "en"),
            version_sql("v-en1", "r-en", "1.0.0", "normal", 3, "en"),
        ]),
    );
    assert_eq!(
        pick(&root, "v-zh2", "en", "zh"),
        Some(("v-en1".to_string(), false)),
        "a recalled same-number version is not standing; the nearest standing one presents"
    );
}
