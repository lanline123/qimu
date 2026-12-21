//! Manual page merge, end to end (line P5-7, design V2 §2 /
//! §7 P5-7 checklist): after two entities are merged by hand,
//! re-importing the loser's deck recreates the loser's exact
//! page as a fresh entity -- the fingerprint lookup excludes
//! merge losers (9133ee54 dedup design), so the winner is
//! never silently substituted for different exact content --
//! and the merge / undo cycle runs through the Store surface
//! the routes call. All judged on the final DB state.
//!
//! The deck scaffold is shared from
//! tests/common (generated minimal
//! decks with optional per-slide notes parts).

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::Path;


fn page_ids_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

fn db_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn import_after_merge_recreates_the_losers_exact_content() {
    let root = temp_root("e2e");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let module_c = store.create_module_record("模块丙", "").unwrap();

    // The loser is born from a real import; the winner from a
    // different deck in another module.
    let deck_loser = deck_bytes_with_notes(&[("重复页", None)]);
    let (va, _) = store
        .import_module_pptx(&module_a.id, "a.pptx", &deck_loser, Some("zh"))
        .unwrap();
    let loser = page_ids_of(&store, &va.id)[0].clone();
    let deck_winner = deck_bytes_with_notes(&[("正本页", None)]);
    let (vb, _) = store
        .import_module_pptx(&module_b.id, "b.pptx", &deck_winner, Some("zh"))
        .unwrap();
    let winner = page_ids_of(&store, &vb.id)[0].clone();
    assert_ne!(loser, winner);

    // The manual merge through the Store surface the routes
    // call: references repoint, the record is written, the
    // affected set names both modules.
    let outcome = store.merge_module_pages(&winner, &loser, "tester").unwrap();
    assert_eq!(outcome.record.winner_id, winner);
    assert_eq!(outcome.record.loser_id, loser);
    let mut expected_modules = vec![module_a.id.clone(), module_b.id.clone()];
    expected_modules.sort();
    assert_eq!(outcome.affected_module_ids, expected_modules);
    assert_eq!(page_ids_of(&store, &va.id), vec![winner.clone()]);
    assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_page_merges"), 1);
    assert_eq!(
        db_count(&root, "SELECT COUNT(*) FROM module_pages"),
        2,
        "the loser entity is kept as the traceable variant"
    );

    // Re-importing the loser's deck recreates the loser's
    // exact page as a fresh entity: the fingerprint lookup
    // excludes merge losers, and the winner's different bytes
    // must not be silently substituted for the exact content
    // being imported.
    let (vc, _) = store
        .import_module_pptx(&module_c.id, "c.pptx", &deck_loser, Some("zh"))
        .unwrap();
    let recreated = page_ids_of(&store, &vc.id);
    assert_eq!(recreated.len(), 1);
    assert_ne!(recreated[0], winner);
    assert_ne!(recreated[0], loser);
    assert_eq!(
        db_count(&root, "SELECT COUNT(*) FROM module_page_contents"),
        3,
        "the re-import created a third entity with the exact content"
    );

    // Undo through the same surface: module A's draft holds
    // the loser again (its recorded reference still pointed at
    // the winner); module C's import-born reference points at
    // the recreated entity and is NOT part of the recorded
    // merge, so it stays where it is.
    let undone = store.unmerge_module_pages(&outcome.record.id).unwrap();
    assert_eq!(undone.restored_reference_ids.len(), 1);
    assert_eq!(page_ids_of(&store, &va.id), vec![loser.clone()]);
    assert_eq!(page_ids_of(&store, &vc.id), recreated);
    assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_page_merges"), 0);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn store_merge_rejects_a_second_merge_of_the_same_loser() {
    let root = temp_root("dupe");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("一页", None), ("二页", None)]);
    let (v, _) = store
        .import_module_pptx(&module.id, "d.pptx", &deck, Some("zh"))
        .unwrap();
    let ids = page_ids_of(&store, &v.id);
    store.merge_module_pages(&ids[0], &ids[1], "tester").unwrap();
    let again = store.merge_module_pages(&ids[0], &ids[1], "tester");
    assert!(again.is_err(), "an already-merged loser must be refused");
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1, "the refused merge wrote nothing");
    let loser_alive: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM module_pages WHERE id=?1",
            params![ids[1]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(loser_alive, 1);
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
