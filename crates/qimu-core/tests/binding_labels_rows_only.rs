//! Set-based bound-language digest (version-set
//! model, user ruling 2026-12-05 15:56): the digest
//! behind the version cards' language labels names a
//! language for a version when another version of the
//! SAME module carries the SAME number and speaks that
//! language — the shared number is the binding.
//! Page-binding rows define nothing here: a stock row
//! neither grants nor withholds a label. The regression
//! shape is the formalize incident restated: a Chinese
//! block with several published versions and an English
//! version formalized at its OWN number wears no
//! Chinese label, while one that takes a Chinese
//! version's number joins that set and labels both
//! ways at once.
//!
//! Seeding follows binding_label_stock_rows.rs' pattern:
//! the first open builds the schema, rows go in through
//! raw SQL.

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
        "qimu-rows-only-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// One unit: a Chinese line with three published
/// versions (distinct pages each) and an English line
/// with one published version — the shape an English
/// draft leaves behind the moment it is formalized
/// inside a multi-version Chinese block.
fn seed_store(root: &Path) {
    let store = Store::open(root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
         INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-zh1', 'r-zh', '1.0.0', 1, 0, 0, 1, 'tester', '', 1, '', 2, '[{\"id\":\"pg-zh1a\",\"fp\":\"fp-1a\",\"title\":\"Z1\"},{\"id\":\"pg-zh1b\",\"fp\":\"fp-1b\",\"title\":\"Z2\"}]', 'normal', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-zh2', 'r-zh', '2.0.0', 2, 0, 0, 1, 'tester', '', 2, '', 2, '[{\"id\":\"pg-zh2a\",\"fp\":\"fp-2a\",\"title\":\"Z3\"},{\"id\":\"pg-zh2b\",\"fp\":\"fp-2b\",\"title\":\"Z4\"}]', 'normal', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-zh3', 'r-zh', '3.0.0', 3, 0, 0, 1, 'tester', '', 3, '', 1, '[{\"id\":\"pg-zh3a\",\"fp\":\"fp-3a\",\"title\":\"Z5\"}]', 'normal', 'zh');
         INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
           VALUES('v-en', 'r-en', '1.0.0', 1, 0, 0, 1, 'tester', '', 4, '', 2, '[{\"id\":\"pg-ena\",\"fp\":\"fp-ea\",\"title\":\"E1\"},{\"id\":\"pg-enb\",\"fp\":\"fp-eb\",\"title\":\"E2\"}]', 'normal', 'en');",
    )
    .unwrap();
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
fn digest_names_set_members_by_number_without_rows() {
    let root = temp_root("norows");
    seed_store(&root);
    let store = Store::open(&root).unwrap();
    // No binding rows anywhere. The English version
    // carries 1.0.0 — the Chinese v-zh1's number — so
    // the two form a set and label each other; the
    // Chinese 2.0.0 / 3.0.0 stand at their own numbers
    // and wear nothing.
    assert_eq!(digest_entry(&store, "v-zh1"), vec!["en".to_string()]);
    assert_eq!(digest_entry(&store, "v-en"), vec!["zh".to_string()]);
    assert_eq!(digest_entry(&store, "v-zh2"), Vec::<String>::new());
    assert_eq!(digest_entry(&store, "v-zh3"), Vec::<String>::new());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_pairing_row_labels_nothing() {
    let root = temp_root("onerow");
    seed_store(&root);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO page_bindings(id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, lang, from_page_id, to_page_id, sort) VALUES('b1', 'u1', 'v-zh2', 0, 'v-en', 0, 'manual', 'tester', 1, 'en', 'pg-zh2a', 'pg-ena', 0)",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&root).unwrap();
    // The row ties v-zh2 to v-en, but rows define no
    // membership: v-zh2 (2.0.0, its own number) stays
    // unlabeled, and the labels that exist come from
    // the 1.0.0 set alone.
    assert_eq!(digest_entry(&store, "v-zh2"), Vec::<String>::new());
    assert_eq!(digest_entry(&store, "v-zh1"), vec!["en".to_string()]);
    assert_eq!(digest_entry(&store, "v-en"), vec!["zh".to_string()]);
    assert_eq!(digest_entry(&store, "v-zh3"), Vec::<String>::new());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

