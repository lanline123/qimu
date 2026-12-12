//! Line VP: the canonical presentation object, its fetch
//! bundle and its landing — the member-side distribution
//! channel's core half (plan VG, prerequisite P0).
//!
//! Acceptance:
//! - a published item's anchor reads through the unified
//!   resolution chain into the entry/page sequence the
//!   #20.1.3 published face presents (pin board first);
//! - the fetch bundle speaks format 2: the presentation's
//!   modules, the resolved formal versions carrying exactly
//!   the language groups the presentation presents, page
//!   bytes keyed by their SHA-256;
//! - landing the bundle into a fresh store mints local
//!   canonical stock presenting the SAME sequence (same
//!   fingerprints, same formal numbers, policies carried),
//!   reusing page entities by fingerprint on a repeat
//!   landing, and a tampered bundle lands nothing.

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::canon_presentation::CanonPresentation;
use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::Store;
use rusqlite::Connection;
use std::collections::HashMap;


fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Import one deck into a fresh module of `store`; returns
/// (module_id, formal version id) — imports are born formal.
fn import_module(store: &mut Store, name: &str, deck: &[u8]) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let opened = store.open_module_import(deck, Some("zh"), "deck").unwrap();
    let (version, _) = store.commit_module_import(&module.id, &opened, deck).unwrap();
    assert_eq!(version.kind, VersionKind::Formal);
    (module.id, version.id)
}

fn entry(version_id: &str, module_id: &str, mode: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: format!("{{\"mode\":\"{mode}\"}}"),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

struct Source {
    store: Store,
    index_id: String,
    commit_id: String,
    item_id: String,
    version_a: String,
    version_b: String,
}

/// Two modules (A: two zh pages, the first carrying speaker
/// notes; B: one zh page), one index presenting
/// [A latest, A fixed, B fixed], published live.
fn seed_source(tag: &str) -> Source {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    let deck_a = deck_bytes_with_notes(&[
        ("甲页", Some(vec!["讲稿甲"])),
        ("乙页", None),
    ]);
    let (module_a, version_a) = import_module(&mut store, "模块甲", &deck_a);
    let deck_b = deck_bytes_with_notes(&[("丙页", None)]);
    let (module_b, version_b) = import_module(&mut store, "模块乙", &deck_b);
    let index = store
        .create_module_index_in_group("源索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(&version_a, &module_a, "latest", "e-a-latest"),
        entry(&version_a, &module_a, "locked", "e-a-fixed"),
        entry(&version_b, &module_b, "locked", "e-b-fixed"),
    ];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit_id).unwrap();
    let item = store
        .insert_showroom_canonical(
            "演示甲",
            "",
            &index.id,
            &commit_id,
            "user-1",
            "live",
            None,
            "dept",
        )
        .unwrap();
    Source {
        store,
        index_id: index.id,
        commit_id,
        item_id: item.id,
        version_a,
        version_b,
    }
}

fn fingerprint_sequence(p: &CanonPresentation) -> Vec<String> {
    p.page_sequence()
        .into_iter()
        .map(|(_, page)| page.fingerprint.clone())
        .collect()
}

#[test]
fn presentation_reads_the_published_sequence_through_the_chain() {
    let src = seed_source("read");
    let p = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(p.index_name, "源索引");
    assert_eq!(p.entries.len(), 3);
    assert!(p.entries[0].follow_latest);
    assert!(!p.entries[1].follow_latest);
    assert_eq!(p.entries[0].module_name, "模块甲");
    assert_eq!(p.entries[0].version_id, src.version_a);
    assert_eq!(p.entries[2].version_id, src.version_b);
    assert!(p.entries[0].version_number.is_some());
    // A presents twice (latest + fixed on the same version),
    // B once: 2 + 2 + 1 pages.
    assert_eq!(p.page_count(), 5);
    assert_eq!(p.languages(), vec!["zh".to_string()]);
    let titles: Vec<&str> = p
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.title.as_str())
        .collect();
    assert_eq!(titles, vec!["甲页", "乙页", "甲页", "乙页", "丙页"]);
    assert!(p.entries[0].pages[0].notes_text.contains("讲稿甲"));
    assert!(!p.entries[0].pages[0].fingerprint.is_empty());
    let _ = src.item_id;
}

#[test]
fn fetch_bundle_speaks_format2_with_presented_groups_only() {
    let src = seed_source("fetch");
    let (manifest, files) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(manifest.format, 2);
    assert_eq!(manifest.index_name, "源索引");
    assert_eq!(manifest.modules.len(), 2);
    // Two distinct resolved versions; A's version is built
    // once although two entries present it.
    assert_eq!(manifest.versions.len(), 2);
    let va = manifest
        .versions
        .iter()
        .find(|v| v.id == src.version_a)
        .unwrap();
    assert_eq!(va.groups.len(), 1);
    assert_eq!(va.groups[0].language, "zh");
    assert_eq!(va.groups[0].pages.len(), 2);
    assert_eq!(manifest.commit.entries.len(), 3);
    // Three distinct pages travel, each keyed by the SHA-256
    // of its bytes.
    assert_eq!(files.len(), 3);
    for (hash, bytes) in &files {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(bytes);
        assert_eq!(&format!("{:x}", h.finalize()), hash);
    }
}

#[test]
fn landing_mints_local_stock_presenting_the_same_sequence() {
    let src = seed_source("land");
    let source_p = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let (manifest, files_vec) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let files: HashMap<String, Vec<u8>> = files_vec.into_iter().collect();

    let target_root = temp_root("land-target");
    let mut target = Store::open(&target_root).unwrap();
    let group = target.create_group("落地组").unwrap();
    let landing = target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .unwrap();
    assert_ne!(landing.index_id, src.index_id);
    assert_eq!(landing.module_ids.len(), 2);
    assert_eq!(landing.version_ids.len(), 2);

    // The landed index presents the same sequence: same
    // fingerprints in the same order, same formal numbers,
    // policies carried (latest stays latest, fixed stays
    // fixed).
    let landed_p = target
        .read_canon_presentation(&landing.index_id, Some(&landing.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(landed_p.index_name, "源索引");
    assert_eq!(landed_p.entries.len(), 3);
    assert_eq!(
        fingerprint_sequence(&landed_p),
        fingerprint_sequence(&source_p)
    );
    for (landed, source) in landed_p.entries.iter().zip(source_p.entries.iter()) {
        assert_eq!(landed.version_number, source.version_number);
        assert_eq!(landed.follow_latest, source.follow_latest);
        assert_eq!(landed.module_name, source.module_name);
        // Landed identities are the target's own.
        assert_ne!(landed.version_id, source.version_id);
    }

    // A repeat landing mints fresh modules/index again (a
    // landing is a copy, not a sync), but the page ENTITIES
    // are reused by fingerprint — no new module_pages rows.
    let conn = Connection::open(target_root.join("qimu.db")).unwrap();
    let pages_before = count(&conn, "module_pages");
    let modules_before = count(&conn, "modules");
    let landing2 = target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .unwrap();
    assert_ne!(landing2.index_id, landing.index_id);
    assert_eq!(count(&conn, "module_pages"), pages_before);
    assert_eq!(count(&conn, "modules"), modules_before + 2);
}

#[test]
fn copy_presentation_clones_the_entry_sequence_by_reference() {
    let mut src = seed_source("copy");
    let before = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), None)
        .unwrap();
    let (new_index, new_commit) = src
        .store
        .copy_canon_presentation(
            &src.index_id,
            Some(&src.commit_id),
            "演示甲 副本",
            "g1",
            "tester",
        )
        .unwrap();
    assert_ne!(new_index, src.index_id);
    assert_ne!(new_commit, src.commit_id);
    let copied = src
        .store
        .read_canon_presentation(&new_index, Some(&new_commit), None)
        .unwrap();
    assert_eq!(copied.index_name, "演示甲 副本");
    // The copy presents the identical page sequence and keeps
    // every entry's policy and follow-latest posture.
    assert_eq!(
        fingerprint_sequence(&copied),
        fingerprint_sequence(&before)
    );
    assert_eq!(copied.entries.len(), before.entries.len());
    for (source, copy) in before.entries.iter().zip(copied.entries.iter()) {
        // References only: the same module and version
        // identities — no module, version or page was minted.
        assert_eq!(copy.module_id, source.module_id);
        assert_eq!(copy.version_id, source.version_id);
        assert_eq!(copy.policy_json, source.policy_json);
        assert_eq!(copy.follow_latest, source.follow_latest);
        // But the entries themselves are new: fresh stable IDs.
        assert_ne!(copy.entry_id, source.entry_id);
        assert!(!copy.entry_id.is_empty());
    }
    // An anchor with no entries has nothing to copy.
    let empty = src
        .store
        .create_module_index_in_group("空索引", "g1", "")
        .unwrap();
    assert!(src
        .store
        .copy_canon_presentation(&empty.id, None, "空副本", "g1", "tester")
        .is_err());
}

#[test]
fn tampered_bundle_lands_nothing() {
    let src = seed_source("tamper");
    let (manifest, files_vec) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let mut files: HashMap<String, Vec<u8>> = files_vec.into_iter().collect();
    // Corrupt one file's bytes: its hash no longer matches
    // the manifest's declaration.
    let key = files.keys().next().unwrap().clone();
    files.get_mut(&key).unwrap().push(0xFF);

    let target_root = temp_root("tamper-target");
    let target = Store::open(&target_root).unwrap();
    let group = target.create_group("落地组").unwrap();
    let conn = Connection::open(target_root.join("qimu.db")).unwrap();
    let indexes_before = count(&conn, "module_indexes");
    assert!(target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .is_err());
    assert_eq!(count(&conn, "module_indexes"), indexes_before);
    assert_eq!(count(&conn, "modules"), 0);
}
