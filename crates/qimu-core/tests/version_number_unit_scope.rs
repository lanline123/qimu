//! Module-unique version numbers (user model 2026-12-05
//! 13:31; scope ruling 13:46 — new assignments only, stock
//! untouched): one number names exactly one version set of
//! a module. An independent formalization takes the
//! MODULE's next number, not its own language line's next;
//! a matched (binding) formalization keeps the set's
//! shared number; an unbind that splits a set renumbers
//! the departed side and leaves the number with the set;
//! an unbind that shares no number renumbers nobody.
//!
//! Seeding follows the stock-rows pattern (raw SQL rows,
//! then the real publish / binding APIs on a reopened
//! store), the same shape as lang_switch_resolve.rs.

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
        "qimu-numuniq-{tag}-{}-{stamp}",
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

fn unit_sql() -> String {
    "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
     INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
     INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');"
        .to_string()
}

fn version_sql(
    id: &str,
    rendition: &str,
    semver: &str,
    created_ms: i64,
    pages: &[&str],
    lang: &str,
) -> String {
    let (maj, rest) = semver.split_once('.').unwrap();
    let (min, pat) = rest.split_once('.').unwrap();
    let pages_json: Vec<String> = pages
        .iter()
        .map(|p| format!("{{\"id\":\"{p}\",\"fp\":\"fp-{p}\",\"title\":\"{p}\"}}"))
        .collect();
    format!(
        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) \
         VALUES('{id}', '{rendition}', '{semver}', {maj}, {min}, {pat}, 1, 'tester', '', {created_ms}, '', {}, '[{}]', 'normal', '{lang}');",
        pages.len(),
        pages_json.join(",")
    )
}

/// An unnumbered row in the standing draft encoding
/// (semver '', parts -1), as every draft is born since
/// 2026-12-03.
fn draft_sql(id: &str, rendition: &str, created_ms: i64, pages: &[&str], lang: &str) -> String {
    let pages_json: Vec<String> = pages
        .iter()
        .map(|p| format!("{{\"id\":\"{p}\",\"fp\":\"fp-{p}\",\"title\":\"{p}\"}}"))
        .collect();
    format!(
        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) \
         VALUES('{id}', '{rendition}', '', -1, -1, -1, 1, 'tester', '', {created_ms}, '', {}, '[{}]', 'draft', '{lang}');",
        pages.len(),
        pages_json.join(",")
    )
}

fn working_sql(id: &str, rendition: &str, created_ms: i64, pages: &[&str], lang: &str) -> String {
    draft_sql(id, rendition, created_ms, pages, lang).replace("'draft'", "'working'")
}

/// ① Chinese v1–v3 stand in the module; an English draft
/// formalized on its own takes the MODULE's next number
/// (3.1.0), not the English line's own first number.
#[test]
fn independent_publish_takes_the_module_next_number() {
    let root = temp_root("pub");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-zh2", "r-zh", "2.0.0", 2, &["pg_a"], "zh"),
            version_sql("v-zh3", "r-zh", "3.0.0", 3, &["pg_a"], "zh"),
            draft_sql("v-en-d", "r-en", 4, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let published = store
        .publish_draft("v-en-d", None, "tester", None, None)
        .unwrap();
    assert_eq!(published.semver, "3.1.0");
}

/// ①′ The working-draft formalization goes through the
/// same mint: module scope, not line scope.
#[test]
fn working_draft_publish_takes_the_module_next_number() {
    let root = temp_root("pubw");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-zh2", "r-zh", "2.0.0", 2, &["pg_a"], "zh"),
            version_sql("v-zh3", "r-zh", "3.0.0", 3, &["pg_a"], "zh"),
            working_sql("v-en-w", "r-en", 4, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let published = store
        .publish_working_draft("v-en-w", "", "tester", None, None)
        .unwrap();
    assert_eq!(published.semver, "3.1.0");
}

/// ③ A formalization matched to a binding counterpart
/// keeps the set's shared number — the alignment path is
/// not broken by the module scope.
#[test]
fn matched_publish_keeps_the_set_number() {
    let root = temp_root("match");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh2", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            draft_sql("v-en-d", "r-en", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let published = store
        .publish_draft("v-en-d", None, "tester", None, Some("v-zh2"))
        .unwrap();
    assert_eq!(published.semver, "2.0.0");
}

/// ② A set member is unbound (version-set model,
/// user ruling 2026-12-05 15:56): the departed version
/// takes a fresh module number, the version left
/// behind keeps the shared number. Membership is the
/// shared number itself — no binding row is written
/// or read anywhere in this.
#[test]
fn unbind_renumbers_the_departed_side_only() {
    let root = temp_root("unbind");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store.unbind_version_from_set("u1", "v-en").unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "2.1.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
    assert_eq!(store.bound_version_set("v-en").len(), 1);
    // The renumber left a ledger record on the departed row.
    assert_eq!(store.list_renumbers("v-en").unwrap().len(), 1);
    assert!(store.list_renumbers("v-zh").unwrap().is_empty());
}

/// departed (counterpart) side takes a fresh module
/// number, the set side keeps the shared number.
#[test]
fn unbind_renumbers_the_departed_side_only() {
    let root = temp_root("unbind");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let b = store
        .add_page_binding("u1", "v-zh", 0, "v-en", 0, "manual", "tester")
        .unwrap();
    store.delete_page_binding("u1", &b.id).unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "2.1.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
    assert_eq!(store.bound_version_set("v-en").len(), 1);
    // The renumber left a ledger record on the departed row.
    assert_eq!(store.list_renumbers("v-en").unwrap().len(), 1);
    assert!(store.list_renumbers("v-zh").unwrap().is_empty());
}

/// ④ A version whose number nobody else carries is
/// not in a set at all: unbinding it is a no-op and
/// nobody is renumbered.
#[test]
fn unbind_without_a_shared_number_renumbers_nobody() {
    let root = temp_root("unbinddiff");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let rec = store.unbind_version_from_set("u1", "v-en").unwrap();
    assert_eq!(rec.semver, "1.0.0");
    assert_eq!(store.get_version("v-en").unwrap().semver, "1.0.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
    assert!(store.list_renumbers("v-en").unwrap().is_empty());
}

/// (the old-scope stock shape): unbinding shares no
/// number, so nobody is renumbered.
#[test]
fn unbind_without_a_shared_number_renumbers_nobody() {
    let root = temp_root("unbinddiff");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let b = store
        .add_page_binding("u1", "v-zh", 0, "v-en", 0, "manual", "tester")
        .unwrap();
    store.delete_page_binding("u1", &b.id).unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "1.0.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
}

/// ②′ Unbinding is a version-level act: stock pairing
/// rows between the two versions neither create the
/// membership nor gate its end — ONE unbind call
/// departs the whole version, rows or no rows.
#[test]
fn unbind_is_version_level_rows_do_not_gate_it() {
    let root = temp_root("unbindpartial");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a", "pg_b"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_a_en", "pg_b_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-zh", 1, "v-en", 1, "manual", "tester")
        .unwrap();
    store.unbind_version_from_set("u1", "v-en").unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "2.1.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
    assert_eq!(store.bound_version_set("v-zh").len(), 1);
}

/// page rows between the pair, deleting the first leaves
/// the set (and the number) standing; only the last row's
/// deletion renumbers the departed side.
#[test]
fn partial_unbind_renumbers_only_when_the_last_row_goes() {
    let root = temp_root("unbindpartial");
    seed(
        &root,
        &format!(
            "{}\n{}\n{}",
            unit_sql(),
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_a", "pg_b"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_a_en", "pg_b_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let b1 = store
        .add_page_binding("u1", "v-zh", 0, "v-en", 0, "manual", "tester")
        .unwrap();
    let b2 = store
        .add_page_binding("u1", "v-zh", 1, "v-en", 1, "manual", "tester")
        .unwrap();
    store.delete_page_binding("u1", &b1.id).unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "2.0.0");
    store.delete_page_binding("u1", &b2.id).unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "2.1.0");
    assert_eq!(store.get_version("v-zh").unwrap().semver, "2.0.0");
}
