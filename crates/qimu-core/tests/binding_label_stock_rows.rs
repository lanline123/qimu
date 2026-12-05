//! verlabel round 3 regression coverage: stock binding
//! rows whose frozen values predate the current read
//! rules. Two stock-row diseases, one per fix:
//!
//! * the row's `lang` stamp was frozen by the batch45
//!   backfill at the anchor version's own language (the
//!   far version was only marked afterwards) — the
//!   bound-language digest must read such a stamp as
//!   unstamped and resolve the far version's current
//!   language, while a stamp naming any other language
//!   (a deliberate #105 rebind attribution) is still
//!   read exactly as filed;
//! * the row's stored page ids went stale (the page at
//!   the recorded slot has changed since) — Store::open's
//!   alignment pass rewrites an end only when the
//!   (version, slot) resolution is deterministic and
//!   disagrees, leaves unresolvable ends byte-identical,
//!   and writes nothing on a second open.
//!
//! Seeding follows the store.rs unit tests' pattern:
//! the first open builds the schema, rows go in through
//! raw SQL, the next open runs the migration passes
//! over them.

use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-verlabel3-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One unit with a Chinese and an English version, one
/// page each (pg_zh1 / pg_en1).
fn seed_store(root: &Path) {
    let store = Store::open(root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-zh', 'r-zh', '1.0.0', 1, 0, 0, 1, 'tester', '', 1, '', 1, '[{\"id\":\"pg_zh1\",\"fp\":\"fp-zh\",\"title\":\"Z\"}]', 'normal', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-en', 'r-en', '1.0.0', 1, 0, 0, 1, 'tester', '', 2, '', 1, '[{\"id\":\"pg_en1\",\"fp\":\"fp-en\",\"title\":\"E\"}]', 'normal', 'en');",
    )
    .unwrap();
}

fn insert_binding(
    root: &Path,
    id: &str,
    from_vid: &str,
    from_slot: i64,
    from_pid: &str,
    to_vid: &str,
    to_slot: i64,
    to_pid: &str,
    lang: &str,
) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, lang, from_page_id, to_page_id, sort) VALUES(?1, 'u1', ?2, ?3, ?4, ?5, 'manual', 'tester', 1, ?6, ?7, ?8, 0)",
        params![id, from_vid, from_slot, to_vid, to_slot, lang, from_pid, to_pid],
    )
    .unwrap();
}

fn binding_page_ids(root: &Path, id: &str) -> (String, String) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT from_page_id, to_page_id FROM page_bindings WHERE id=?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

fn digest_entry(store: &Store, version_id: &str) -> Vec<String> {
    store
        .bound_langs_by_version("u1")
        .unwrap()
        .into_iter()
        .find(|(id, _)| id == version_id)
        .map(|(_, langs)| langs)
        .unwrap_or_default()
}

#[test]
fn frozen_own_language_stamp_reads_as_unstamped() {
    let root = temp_root("stamp");
    seed_store(&root);
    // The stock-row shape of channel B: the row was bound
    // while the English version was still unmarked, so
    // the backfill froze the stamp at the anchor's own
    // 'zh'; the far version has since been marked 'en'.
    insert_binding(&root, "b1", "v-zh", 0, "pg_zh1", "v-en", 0, "pg_en1", "zh");
    let store = Store::open(&root).unwrap();
    assert_eq!(digest_entry(&store, "v-zh"), vec!["en".to_string()]);
    // The reverse direction is the pre-existing read and
    // stays: the English version wears the Chinese label.
    assert_eq!(digest_entry(&store, "v-en"), vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn deliberate_rebind_stamp_is_read_as_filed() {
    let root = temp_root("rebind");
    seed_store(&root);
    // A stamp naming a language that is neither the
    // anchor's own nor the far version's is a deliberate
    // attribution (#105 rebind): read exactly as filed.
    insert_binding(&root, "b1", "v-zh", 0, "pg_zh1", "v-en", 0, "pg_en1", "ja");
    let store = Store::open(&root).unwrap();
    // The row's contribution is the stamp as filed
    // ("ja") — read as unstamped it would have resolved
    // the far version's "en" instead and "ja" would be
    // lost. Nothing else stands behind it: the digest
    // names rows only since the sibling layer retired
    // (user ruling 2026-12-05), so the block merely
    // holding v-en adds no "en" here.
    assert_eq!(digest_entry(&store, "v-zh"), vec!["ja".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_stamp_still_resolves_the_far_language() {
    let root = temp_root("unstamped");
    seed_store(&root);
    insert_binding(&root, "b1", "v-zh", 0, "pg_zh1", "v-en", 0, "pg_en1", "");
    let store = Store::open(&root).unwrap();
    assert_eq!(digest_entry(&store, "v-zh"), vec!["en".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn no_lines_stand_in_the_digest_without_any_rows() {
    let root = temp_root("sibling");
    seed_store(&root);
    let store = Store::open(&root).unwrap();
    // No binding rows at all: neither version wears the
    // other's language. The block-level sibling layer
    // that used to credit it (block-pair line, user
    // ruling 2026-12-03 16:45) retired with the
    // rows-only caliber (user ruling 2026-12-05) — the
    // digest names real binding rows and nothing else.
    assert_eq!(digest_entry(&store, "v-zh"), Vec::<String>::new());
    assert_eq!(digest_entry(&store, "v-en"), Vec::<String>::new());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn open_aligns_stale_page_ids_and_leaves_unresolvable_ends() {
    let root = temp_root("align");
    seed_store(&root);
    // Stale on both ends: the pages at the recorded slots
    // are pg_zh1 / pg_en1 now.
    insert_binding(&root, "b-stale", "v-zh", 0, "pg_gone", "v-en", 0, "pg_also_gone", "en");
    // Empty on both ends: the original fill case.
    insert_binding(&root, "b-empty", "v-zh", 0, "", "v-en", 0, "", "en");
    // From version gone: the stored id must survive
    // untouched; the to end still aligns.
    insert_binding(&root, "b-gone", "v-missing", 0, "pg_keep", "v-en", 0, "pg_stale", "en");
    // Slot out of bounds: unresolvable, kept as stored.
    insert_binding(&root, "b-oob", "v-zh", 9, "pg_keep2", "v-en", 0, "pg_en1", "en");

    let store = Store::open(&root).unwrap();
    drop(store);
    assert_eq!(
        binding_page_ids(&root, "b-stale"),
        ("pg_zh1".to_string(), "pg_en1".to_string())
    );
    assert_eq!(
        binding_page_ids(&root, "b-empty"),
        ("pg_zh1".to_string(), "pg_en1".to_string())
    );
    assert_eq!(
        binding_page_ids(&root, "b-gone"),
        ("pg_keep".to_string(), "pg_en1".to_string())
    );
    assert_eq!(
        binding_page_ids(&root, "b-oob"),
        ("pg_keep2".to_string(), "pg_en1".to_string())
    );

    // Idempotent: a second open writes nothing. An update
    // log trigger counts every write the pass makes.
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE binding_update_log(id TEXT);
         CREATE TRIGGER binding_update_count AFTER UPDATE ON page_bindings
         BEGIN INSERT INTO binding_update_log VALUES(OLD.id); END;",
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let logged: i64 = conn
        .query_row("SELECT COUNT(*) FROM binding_update_log", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(logged, 0);
    std::fs::remove_dir_all(&root).unwrap();
}
