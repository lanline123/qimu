//! Line A6b (A6 split by scenario: delete / merge /
//! rollback): one global page entity referenced from many
//! places at once — several versions, several modules,
//! several language groups — and what each destructive or
//! combining operation must update versus what it must
//! leave exactly as it was.
//!
//! The standing semantics these tests pin down (page
//! reference spec, 2026-12-06; fingerprint port design V2
//! §2; rulings 2026-12-05/06 on trash, merge and restore):
//!
//! - A reference is a use of a shared entity: deleting one
//!   use (one reference, one version into the recycle bin,
//!   even purging that version) never touches the entity,
//!   its canonical content record or the sibling uses
//!   while another reference anywhere still stands.
//!   References held by binned versions still count and
//!   protect the entity; only the purge of the LAST
//!   referencing version lets the storage layer collect it.
//! - Rollback restores structure, never content: restoring
//!   a binned version, undoing a page merge and restoring a
//!   deleted reference all bring back identities, groups
//!   and positions, but an edit made to the shared entity
//!   in the meantime is never rolled back (§2.2), and a
//!   use created or deleted after the recorded operation
//!   is not part of the undo.
//! - Merging never copies or deduplicates the shared
//!   entity: a page merge repoints the loser's references
//!   (identities, groups, positions, provenance unmoved)
//!   and keeps the loser as the traceable variant; a
//!   version merge appends the consumed version's
//!   references after the subject's — the same entity may
//!   legitimately stand twice in the merged group; a
//!   module merge preserves every transferred version's
//!   kind (formal stays formal, ruling 2026-12-20) and
//!   leaves every reference byte-identical.
//! - A refused operation (last-formal guard, undo
//!   conflict) changes nothing at all: the whole
//!   transaction rolls back, sibling uses included.
//!
//! All assertions judge the final DB state through the
//! Store surface the routes call, plus direct row counts
//! where the entity / content-record lifecycle is the
//! point. No index is created anywhere in this file, so
//! fixed-entry conversion and the published-pin merge
//! guard are deliberately out of scope here.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleMergeRequest, Page, VersionKind, VersionMergeRequest};
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::Path;

/// The full observable shape of one language group: every
/// placement's entity, reference identity, group, position,
/// content pointer, provenance and the entity's global
/// reference count. Comparing two of these is the
/// "this group did not change" assertion.
type GroupShape = Vec<(String, String, String, i64, String, String, i64)>;

fn group_shape(store: &Store, version_id: &str, language: &str) -> GroupShape {
    store
        .list_module_pages(version_id, language)
        .unwrap()
        .into_iter()
        .map(|p| {
            (
                p.id,
                p.reference_id,
                p.group_id,
                p.position,
                p.content_hash,
                p.provenance,
                p.reference_count,
            )
        })
        .collect()
}

fn page_ids(store: &Store, version_id: &str, language: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, language)
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

fn db_count(root: &Path, sql: &str, arg: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, params![arg], |r| r.get(0)).unwrap()
}

fn entity_rows(root: &Path, page_id: &str) -> i64 {
    db_count(root, "SELECT COUNT(*) FROM module_pages WHERE id=?1", page_id)
}

fn content_record_rows(root: &Path, page_id: &str) -> i64 {
    db_count(
        root,
        "SELECT COUNT(*) FROM module_page_contents WHERE page_id=?1",
        page_id,
    )
}

fn reference_rows(root: &Path, page_id: &str) -> i64 {
    db_count(
        root,
        "SELECT COUNT(*) FROM module_page_references WHERE page_id=?1",
        page_id,
    )
}

/// (content_hash, title) of the entity row itself.
fn entity_state(root: &Path, page_id: &str) -> Option<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT content_hash, title FROM module_pages WHERE id=?1",
        params![page_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

fn draft(store: &mut Store, module_id: &str) -> String {
    store
        .create_module_version(module_id, VersionKind::Draft, None)
        .unwrap()
        .id
}

/// A draft formalized in place; returns (version_id, number).
fn formal(store: &mut Store, module_id: &str) -> (String, String) {
    let id = draft(store, module_id);
    let version = store.formalize_module_version(&id, Increment::Patch).unwrap();
    (version.id, version.number.unwrap())
}

/// A canonical-content page born in one group; the entity
/// owns its bytes through `module_page_contents`.
fn content_page(store: &mut Store, version_id: &str, language: &str, text: &str) -> Page {
    let bytes = deck_bytes_multi(&[text]);
    store
        .append_module_page_content(version_id, language, &bytes, "fp-a6b", text, "")
        .unwrap()
}

fn reference(store: &mut Store, version_id: &str, language: &str, page_id: &str) -> Page {
    store.reference_module_page(version_id, language, page_id).unwrap()
}

// ---------------------------------------------------------------------
// Delete: version into the recycle bin, then rollback (restore)
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_trashing_one_referencing_version_keeps_shared_page_and_siblings_then_restore_rolls_back() {
    let root = temp_root("a6b-trash");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();

    // The shared entity stands in three versions across two
    // modules; v1 also carries a page nobody else uses.
    let (v1, v1_number) = formal(&mut store, &module_a.id);
    let shared = content_page(&mut store, &v1, "zh", "共享页");
    let _only_v1 = content_page(&mut store, &v1, "zh", "甲一独有页");
    let (v2, _v2_number) = formal(&mut store, &module_a.id);
    reference(&mut store, &v2, "zh", &shared.id);
    let w1 = draft(&mut store, &module_b.id);
    reference(&mut store, &w1, "zh", &shared.id);
    reference(&mut store, &w1, "en", &shared.id);

    let v1_before = group_shape(&store, &v1, "zh");
    let v2_before = group_shape(&store, &v2, "zh");
    let w1_zh_before = group_shape(&store, &w1, "zh");
    let w1_en_before = group_shape(&store, &w1, "en");
    let entity_before = entity_state(&root, &shared.id);
    let bytes_before = store.get_module_page_content(&shared.id).unwrap();
    assert_eq!(reference_rows(&root, &shared.id), 4);

    // Trash is a state change, not a removal.
    store.delete_module_version(&v1).unwrap();

    // What updates: v1 leaves the active listing and stands
    // in the bin under its own identity and number.
    let active: Vec<String> = store
        .list_module_versions(&module_a.id)
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(active, vec![v2.clone()]);
    let trashed = store.list_trashed_module_versions(&module_a.id).unwrap();
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].id, v1);
    assert_eq!(trashed[0].number.as_deref(), Some(v1_number.as_str()));
    assert!(trashed[0].trashed_ms.is_some());

    // What must not change: the binned version's own group
    // (references stay intact for restore), every sibling
    // use, the entity row, its content record and bytes.
    // The reference count still includes the binned use —
    // that is what protects the entity from collection.
    assert_eq!(group_shape(&store, &v1, "zh"), v1_before);
    assert_eq!(group_shape(&store, &v2, "zh"), v2_before);
    assert_eq!(group_shape(&store, &w1, "zh"), w1_zh_before);
    assert_eq!(group_shape(&store, &w1, "en"), w1_en_before);
    assert_eq!(entity_state(&root, &shared.id), entity_before);
    assert_eq!(content_record_rows(&root, &shared.id), 1);
    assert_eq!(store.get_module_page_content(&shared.id).unwrap(), bytes_before);
    assert_eq!(reference_rows(&root, &shared.id), 4);
    assert_eq!(
        store.collect_orphaned_module_pages().unwrap(),
        0,
        "a binned reference still protects the shared entity"
    );

    // Rollback: restore brings the version back with its
    // original number (nobody took it) and its group
    // exactly as it left; siblings never moved.
    let outcome = store.restore_module_version(&v1).unwrap();
    assert!(!outcome.renumbered);
    assert_eq!(outcome.original_number.as_deref(), Some(v1_number.as_str()));
    assert_eq!(outcome.version.number.as_deref(), Some(v1_number.as_str()));
    assert!(outcome.version.trashed_ms.is_none());
    assert!(store.list_trashed_module_versions(&module_a.id).unwrap().is_empty());
    assert_eq!(group_shape(&store, &v1, "zh"), v1_before);
    assert_eq!(group_shape(&store, &v2, "zh"), v2_before);
    assert_eq!(group_shape(&store, &w1, "zh"), w1_zh_before);
    assert_eq!(entity_state(&root, &shared.id), entity_before);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Delete: purge, one referencing version at a time
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_purging_referencing_versions_collects_shared_page_only_with_the_last_reference() {
    let root = temp_root("a6b-purge");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();

    let (v1, _) = formal(&mut store, &module_a.id);
    let shared = content_page(&mut store, &v1, "zh", "共享页");
    let exclusive = content_page(&mut store, &v1, "zh", "甲一独有页");
    let (v2, _) = formal(&mut store, &module_a.id);
    reference(&mut store, &v2, "zh", &shared.id);
    // A keeper formal so v2 may later be deleted too.
    let (keeper, _) = formal(&mut store, &module_a.id);
    let keeper_page = content_page(&mut store, &keeper, "zh", "守门页");
    let w1 = draft(&mut store, &module_b.id);
    reference(&mut store, &w1, "zh", &shared.id);

    let v2_before = group_shape(&store, &v2, "zh");
    let w1_before = group_shape(&store, &w1, "zh");
    let keeper_before = group_shape(&store, &keeper, "zh");
    let entity_before = entity_state(&root, &shared.id);
    let bytes_before = store.get_module_page_content(&shared.id).unwrap();
    assert_eq!(reference_rows(&root, &shared.id), 3);

    // Purge v1: the version and its references are gone,
    // its exclusive page is collected with its content
    // record — but the shared entity survives untouched
    // because v2 and w1 still reference it.
    store.delete_module_version(&v1).unwrap();
    store.purge_module_version(&v1).unwrap();
    assert_eq!(store.get_module_version(&v1).unwrap(), None);
    assert_eq!(entity_rows(&root, &exclusive.id), 0);
    assert_eq!(content_record_rows(&root, &exclusive.id), 0);
    assert_eq!(entity_rows(&root, &shared.id), 1);
    assert_eq!(content_record_rows(&root, &shared.id), 1);
    assert_eq!(entity_state(&root, &shared.id), entity_before);
    assert_eq!(store.get_module_page_content(&shared.id).unwrap(), bytes_before);
    assert_eq!(reference_rows(&root, &shared.id), 2);
    // Sibling placements keep identity, group and position;
    // only the entity's global reference count moved 3 -> 2.
    let v2_after = group_shape(&store, &v2, "zh");
    assert_eq!(v2_after.len(), 1);
    assert_eq!(v2_after[0].0, v2_before[0].0);
    assert_eq!(v2_after[0].1, v2_before[0].1);
    assert_eq!(v2_after[0].2, v2_before[0].2);
    assert_eq!(v2_after[0].3, v2_before[0].3);
    assert_eq!(v2_after[0].6, 2);
    assert_eq!(group_shape(&store, &keeper, "zh"), keeper_before);
    assert_eq!(entity_rows(&root, &keeper_page.id), 1);

    // Purge v2 as well: w1's single reference is now the
    // only thing keeping the entity alive.
    store.delete_module_version(&v2).unwrap();
    store.purge_module_version(&v2).unwrap();
    assert_eq!(entity_rows(&root, &shared.id), 1);
    assert_eq!(reference_rows(&root, &shared.id), 1);
    let w1_after = group_shape(&store, &w1, "zh");
    assert_eq!(w1_after[0].1, w1_before[0].1, "w1's reference identity unmoved");
    assert_eq!(w1_after[0].6, 1);
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 0);

    // Purge the last referencing version: now — and only
    // now — the entity and its content record are
    // collected in the same operation. The keeper module
    // stock is not collateral damage.
    store.delete_module_version(&w1).unwrap();
    store.purge_module_version(&w1).unwrap();
    assert_eq!(entity_rows(&root, &shared.id), 0);
    assert_eq!(content_record_rows(&root, &shared.id), 0);
    assert_eq!(reference_rows(&root, &shared.id), 0);
    assert_eq!(store.get_module_page_content(&shared.id).unwrap(), None);
    assert_eq!(group_shape(&store, &keeper, "zh"), keeper_before);
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 0);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Delete: one reference; rollback restores structure, not content
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_deleting_one_reference_compacts_only_that_group_and_rollback_does_not_revert_the_shared_edit() {
    let root = temp_root("a6b-delref");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("模块甲", "").unwrap();
    let other = store.create_module_record("模块乙", "").unwrap();

    let x = draft(&mut store, &module.id);
    let p0 = content_page(&mut store, &x, "zh", "前页");
    let shared = content_page(&mut store, &x, "zh", "共享页原文");
    let p2 = content_page(&mut store, &x, "zh", "后页");
    reference(&mut store, &x, "en", &shared.id);
    let y = draft(&mut store, &other.id);
    reference(&mut store, &y, "zh", &shared.id);
    let q1 = content_page(&mut store, &y, "zh", "乙页");

    let x_en_before = group_shape(&store, &x, "en");
    let y_before = group_shape(&store, &y, "zh");
    let snapshot = store
        .snapshot_module_page_reference(&shared.reference_id)
        .unwrap()
        .expect("the reference to delete is captured first");

    store.delete_module_page_reference(&shared.reference_id).unwrap();

    // What updates: only x/zh — the gap closes, survivors
    // keep their reference identities and compact to 0,1.
    let x_zh = store.list_module_pages(&x, "zh").unwrap();
    assert_eq!(
        x_zh.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        vec![p0.id.clone(), p2.id.clone()]
    );
    assert_eq!(
        x_zh.iter().map(|p| p.reference_id.clone()).collect::<Vec<_>>(),
        vec![p0.reference_id.clone(), p2.reference_id.clone()]
    );
    assert_eq!(
        x_zh.iter().map(|p| p.position).collect::<Vec<_>>(),
        vec![0, 1]
    );

    // What must not change: the other language group of the
    // same version, the other module's group, the entity
    // and its content. Reference deletion never collects.
    // (The one field that does move everywhere is the
    // entity's global reference count: 3 -> 2.)
    let x_en_after = group_shape(&store, &x, "en");
    assert_eq!(x_en_after.len(), x_en_before.len());
    for (after, before) in x_en_after.iter().zip(x_en_before.iter()) {
        assert_eq!(after.0, before.0);
        assert_eq!(after.1, before.1);
        assert_eq!(after.2, before.2);
        assert_eq!(after.3, before.3);
        assert_eq!(after.4, before.4);
        assert_eq!(after.5, before.5);
        assert_eq!(after.6, 2);
    }
    let y_after = group_shape(&store, &y, "zh");
    assert_eq!(y_after.len(), y_before.len());
    for (after, before) in y_after.iter().zip(y_before.iter()) {
        assert_eq!(after.0, before.0);
        assert_eq!(after.1, before.1);
        assert_eq!(after.3, before.3);
    }
    assert_eq!(page_ids(&store, &y, "zh"), vec![shared.id.clone(), q1.id.clone()]);
    assert_eq!(entity_rows(&root, &shared.id), 1);
    assert_eq!(content_record_rows(&root, &shared.id), 1);
    assert_eq!(reference_rows(&root, &shared.id), 2);
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 0);

    // Edit the shared entity while the reference is gone,
    // then roll the deletion back from the snapshot.
    let edited = deck_bytes_multi(&["共享页改后"]);
    let new_hash = store
        .update_module_page_content(&shared.id, &edited, "", "共享页改后", "")
        .unwrap();
    store.restore_module_page_references(&[snapshot]).unwrap();

    // Structure rolls back: original reference identity,
    // original slot between p0 and p2, positions compact.
    let restored = store.list_module_pages(&x, "zh").unwrap();
    assert_eq!(
        restored.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        vec![p0.id.clone(), shared.id.clone(), p2.id.clone()]
    );
    assert_eq!(restored[1].reference_id, shared.reference_id);
    assert_eq!(
        restored.iter().map(|p| p.position).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    // Content does NOT roll back (§2.2): the restored use
    // and every sibling use read the edited entity.
    assert_eq!(restored[1].content_hash, new_hash);
    assert_eq!(store.get_module_page_content(&shared.id).unwrap().unwrap(), edited);
    assert_eq!(store.list_module_pages(&y, "zh").unwrap()[0].content_hash, new_hash);
    assert_eq!(store.list_module_pages(&x, "en").unwrap()[0].content_hash, new_hash);
    assert_eq!(reference_rows(&root, &shared.id), 3);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Delete: refused batch rolls back whole
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_batch_delete_of_the_last_formals_empties_the_module() {
    let root = temp_root("a6b-refused");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("模块甲", "").unwrap();

    let (v1, _) = formal(&mut store, &module.id);
    let shared = content_page(&mut store, &v1, "zh", "共享页");
    let (v2, _) = formal(&mut store, &module.id);
    reference(&mut store, &v2, "zh", &shared.id);

    let v1_before = group_shape(&store, &v1, "zh");
    let v2_before = group_shape(&store, &v2, "zh");
    let entity_before = entity_state(&root, &shared.id);

    // 65ee4981: deleting both formals is allowed and
    // leaves an empty module — both versions bin in one
    // transaction, and neither group nor the shared page
    // entity is touched by the move.
    store
        .delete_module_versions(&[v1.clone(), v2.clone()])
        .unwrap();
    assert!(store.list_module_versions(&module.id).unwrap().is_empty());
    assert_eq!(store.list_trashed_module_versions(&module.id).unwrap().len(), 2);
    assert_eq!(group_shape(&store, &v1, "zh"), v1_before);
    assert_eq!(group_shape(&store, &v2, "zh"), v2_before);
    assert_eq!(entity_state(&root, &shared.id), entity_before);
    assert_eq!(reference_rows(&root, &shared.id), 2);

    // Restoring both restocks the module byte-identically.
    store.restore_module_version(&v1).unwrap();
    store.restore_module_version(&v2).unwrap();
    assert_eq!(store.list_module_versions(&module.id).unwrap().len(), 2);
    assert!(store.list_trashed_module_versions(&module.id).unwrap().is_empty());
    assert_eq!(group_shape(&store, &v1, "zh"), v1_before);
    assert_eq!(group_shape(&store, &v2, "zh"), v2_before);

    // A duplicate ID in the batch is still refused whole,
    // before anything is binned.
    assert!(store.delete_module_versions(&[v1.clone(), v1.clone()]).is_err());
    assert!(store.list_trashed_module_versions(&module.id).unwrap().is_empty());
    assert_eq!(group_shape(&store, &v1, "zh"), v1_before);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Merge: page entity merge over many references, then undo
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_page_merge_repoints_every_loser_reference_and_undo_restores_only_the_recorded_ones() {
    let root = temp_root("a6b-pagemerge");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let module_c = store.create_module_record("模块丙", "").unwrap();

    // Winner stands in module A; loser stands three times
    // across modules B and C and two languages, beside an
    // unrelated page that must never be touched.
    let va = draft(&mut store, &module_a.id);
    let winner = content_page(&mut store, &va, "zh", "正本页");
    let vb = draft(&mut store, &module_b.id);
    let unrelated = content_page(&mut store, &vb, "zh", "无关页");
    let loser = content_page(&mut store, &vb, "zh", "重复页");
    let loser_en = reference(&mut store, &vb, "en", &loser.id);
    let vc = draft(&mut store, &module_c.id);
    let loser_c = reference(&mut store, &vc, "zh", &loser.id);

    let va_before = group_shape(&store, &va, "zh");
    let vb_zh_before = group_shape(&store, &vb, "zh");
    let vb_en_before = group_shape(&store, &vb, "en");
    let vc_before = group_shape(&store, &vc, "zh");
    let winner_entity_before = entity_state(&root, &winner.id);
    let loser_entity_before = entity_state(&root, &loser.id);
    let loser_bytes_before = store.get_module_page_content(&loser.id).unwrap();

    let outcome = store.merge_module_pages(&winner.id, &loser.id, "tester").unwrap();

    // The record names exactly the loser's three references
    // and every module the merge touched (both sides).
    let mut recorded = outcome.record.reference_ids.clone();
    recorded.sort();
    let mut expected_recorded = vec![
        loser.reference_id.clone(),
        loser_en.reference_id.clone(),
        loser_c.reference_id.clone(),
    ];
    expected_recorded.sort();
    assert_eq!(recorded, expected_recorded);
    let mut expected_modules = vec![module_a.id.clone(), module_b.id.clone(), module_c.id.clone()];
    expected_modules.sort();
    assert_eq!(outcome.affected_module_ids, expected_modules);

    // What updates: the three loser placements now read
    // the winner entity — reference identity, group,
    // position and provenance unmoved.
    for (version, language, before) in [
        (&vb, "zh", &vb_zh_before),
        (&vb, "en", &vb_en_before),
        (&vc, "zh", &vc_before),
    ] {
        let after = group_shape(&store, version, language);
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(before.iter()) {
            assert_eq!(a.1, b.1, "reference identity unmoved");
            assert_eq!(a.2, b.2, "group unmoved");
            assert_eq!(a.3, b.3, "position unmoved");
            assert_eq!(a.5, b.5, "provenance unmoved");
            if b.0 == loser.id {
                assert_eq!(a.0, winner.id);
                assert_eq!(a.4, winner.content_hash);
            } else {
                assert_eq!(a.0, b.0, "unrelated placement untouched");
                assert_eq!(a.4, b.4);
            }
        }
    }
    assert_eq!(page_ids(&store, &vb, "zh"), vec![unrelated.id.clone(), winner.id.clone()]);

    // What must not change: the winner's own placement,
    // both entities and both content records. The loser
    // stays as the traceable variant with zero references,
    // and orphan collection must not reclaim it while the
    // merge record stands.
    let va_after = group_shape(&store, &va, "zh");
    assert_eq!(va_after[0].0, va_before[0].0);
    assert_eq!(va_after[0].1, va_before[0].1);
    assert_eq!(entity_state(&root, &winner.id), winner_entity_before);
    assert_eq!(entity_state(&root, &loser.id), loser_entity_before);
    assert_eq!(store.get_module_page_content(&loser.id).unwrap(), loser_bytes_before);
    assert_eq!(reference_rows(&root, &winner.id), 4);
    assert_eq!(reference_rows(&root, &loser.id), 0);
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 0);
    assert_eq!(entity_rows(&root, &loser.id), 1);

    // Life goes on after the merge: the winner is edited,
    // a brand-new use of the winner is created, and one
    // recorded reference is deleted. None of that is part
    // of the recorded merge.
    let edited = deck_bytes_multi(&["正本页改后"]);
    let new_hash = store
        .update_module_page_content(&winner.id, &edited, "", "正本页改后", "")
        .unwrap();
    let vd = draft(&mut store, &module_a.id);
    let post_merge_use = reference(&mut store, &vd, "zh", &winner.id);
    store.delete_module_page_reference(&loser_c.reference_id).unwrap();

    // Undo: the two recorded references still standing go
    // back to the loser; the deleted one stays deleted;
    // the post-merge use stays on the winner.
    let undone = store.unmerge_module_pages(&outcome.record.id).unwrap();
    let mut restored = undone.restored_reference_ids.clone();
    restored.sort();
    let mut expected_restored = vec![loser.reference_id.clone(), loser_en.reference_id.clone()];
    expected_restored.sort();
    assert_eq!(restored, expected_restored);
    assert_eq!(page_ids(&store, &vb, "zh"), vec![unrelated.id.clone(), loser.id.clone()]);
    assert_eq!(page_ids(&store, &vb, "en"), vec![loser.id.clone()]);
    assert!(page_ids(&store, &vc, "zh").is_empty(), "the deleted use is not resurrected");
    assert_eq!(page_ids(&store, &vd, "zh"), vec![winner.id.clone()]);
    assert_eq!(
        store.list_module_pages(&vd, "zh").unwrap()[0].reference_id,
        post_merge_use.reference_id
    );

    // The winner's post-merge edit is not rolled back, the
    // loser's content is exactly what it always was, and
    // the merge record is gone.
    assert_eq!(store.get_module_page_content(&winner.id).unwrap().unwrap(), edited);
    assert_eq!(store.list_module_pages(&va, "zh").unwrap()[0].content_hash, new_hash);
    assert_eq!(store.get_module_page_content(&loser.id).unwrap(), loser_bytes_before);
    assert_eq!(entity_state(&root, &loser.id), loser_entity_before);
    assert_eq!(reference_rows(&root, &winner.id), 2);
    assert_eq!(reference_rows(&root, &loser.id), 2);
    assert_eq!(store.get_module_page_merge(&outcome.record.id).unwrap(), None);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn opt_a6b_unmerge_conflict_refuses_the_whole_rollback_and_snapshot_restore_lands_on_the_winner() {
    let root = temp_root("a6b-unmerge-conflict");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();

    let va = draft(&mut store, &module_a.id);
    let winner = content_page(&mut store, &va, "zh", "正本页");
    let third = content_page(&mut store, &va, "zh", "第三方页");
    let vb = draft(&mut store, &module_b.id);
    let loser = content_page(&mut store, &vb, "zh", "重复页");
    let loser_second = reference(&mut store, &vb, "en", &loser.id);

    // A snapshot of a loser reference taken before the
    // merge: restoring it afterwards must land on the
    // winner (merge mapping first), never resurrect a
    // reference to the consumed loser.
    let snapshot = store
        .snapshot_module_page_reference(&loser.reference_id)
        .unwrap()
        .unwrap();
    let outcome = store.merge_module_pages(&winner.id, &loser.id, "tester").unwrap();
    store.restore_module_page_references(&[snapshot]).unwrap();
    assert_eq!(page_ids(&store, &vb, "zh"), vec![winner.id.clone()]);
    assert_eq!(reference_rows(&root, &loser.id), 0);

    // A later operation repoints one recorded reference at
    // a third entity (raw row, standing in for that later
    // user decision — there is no public repoint seat).
    {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.execute(
            "UPDATE module_page_references SET page_id=?1 WHERE id=?2",
            params![third.id, loser_second.reference_id],
        )
        .unwrap();
    }

    // The undo refuses whole and names the conflict:
    // nothing is partially restored, the merge record
    // stands, every placement is as the refusal found it.
    let err = store.unmerge_module_pages(&outcome.record.id).unwrap_err();
    assert!(err.contains(&loser_second.reference_id), "err: {err}");
    assert_eq!(page_ids(&store, &vb, "zh"), vec![winner.id.clone()]);
    assert_eq!(page_ids(&store, &vb, "en"), vec![third.id.clone()]);
    assert_eq!(reference_rows(&root, &loser.id), 0);
    assert!(store.get_module_page_merge(&outcome.record.id).unwrap().is_some());

    // Put the reference back on the winner and the same
    // undo now succeeds — proof the refusal left the
    // recorded state intact rather than half-applied.
    {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.execute(
            "UPDATE module_page_references SET page_id=?1 WHERE id=?2",
            params![winner.id, loser_second.reference_id],
        )
        .unwrap();
    }
    let undone = store.unmerge_module_pages(&outcome.record.id).unwrap();
    assert_eq!(undone.restored_reference_ids.len(), 2);
    assert_eq!(page_ids(&store, &vb, "zh"), vec![loser.id.clone()]);
    assert_eq!(page_ids(&store, &vb, "en"), vec![loser.id.clone()]);
    assert_eq!(page_ids(&store, &va, "zh"), vec![winner.id.clone(), third.id.clone()]);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Merge: version merge — the shared entity is never deduplicated
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_version_merge_appends_shared_references_without_dedup_or_copy() {
    let root = temp_root("a6b-versionmerge");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("模块甲", "").unwrap();
    let other = store.create_module_record("模块乙", "").unwrap();

    // Subject and consumed version both reference the
    // shared entity in zh; the consumed version also
    // carries it in en, a language the subject lacks. A
    // second module references it too and is not a party.
    let (subject, subject_number) = formal(&mut store, &module.id);
    let shared = content_page(&mut store, &subject, "zh", "共享页");
    let s1 = content_page(&mut store, &subject, "zh", "主体页");
    let (consumed, _consumed_number) = formal(&mut store, &module.id);
    let c1 = content_page(&mut store, &consumed, "zh", "被合并页");
    let consumed_shared_zh = reference(&mut store, &consumed, "zh", &shared.id);
    let consumed_shared_en = reference(&mut store, &consumed, "en", &shared.id);
    let w1 = draft(&mut store, &other.id);
    reference(&mut store, &w1, "zh", &shared.id);

    let subject_before = group_shape(&store, &subject, "zh");
    let consumed_en_before = group_shape(&store, &consumed, "en");
    let w1_before = group_shape(&store, &w1, "zh");
    let entity_before = entity_state(&root, &shared.id);
    assert_eq!(reference_rows(&root, &shared.id), 4);

    let outcome = store
        .merge_module_versions(&VersionMergeRequest {
            subject_version_id: subject.clone(),
            consumed_version_ids: vec![consumed.clone()],
        })
        .unwrap();
    assert_eq!(outcome.survivor_version_id, subject);
    assert_eq!(outcome.consumed_version_ids, vec![consumed.clone()]);
    assert_eq!(outcome.merged_language_count, 2);
    assert_eq!(outcome.merged_page_count, 3);

    // What updates: the consumed zh references append
    // after the subject's own, in their original order and
    // with their original reference identities. The shared
    // entity now legitimately stands twice in one group —
    // merging references never deduplicates the entity.
    let merged = store.list_module_pages(&subject, "zh").unwrap();
    assert_eq!(
        merged.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        vec![shared.id.clone(), s1.id.clone(), c1.id.clone(), shared.id.clone()]
    );
    assert_eq!(
        merged.iter().map(|p| p.reference_id.clone()).collect::<Vec<_>>(),
        vec![
            shared.reference_id.clone(),
            s1.reference_id.clone(),
            c1.reference_id.clone(),
            consumed_shared_zh.reference_id.clone(),
        ]
    );
    assert_eq!(
        merged.iter().map(|p| p.position).collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );
    // The subject's original placements did not move.
    assert_eq!(merged[0].group_id, subject_before[0].2);
    assert_eq!(merged[1].group_id, subject_before[1].2);

    // The language the subject lacked moves intact: same
    // group, same reference, same slot.
    let merged_en = group_shape(&store, &subject, "en");
    assert_eq!(merged_en.len(), 1);
    assert_eq!(merged_en[0].0, shared.id);
    assert_eq!(merged_en[0].1, consumed_shared_en.reference_id);
    assert_eq!(merged_en[0].2, consumed_en_before[0].2);
    assert_eq!(merged_en[0].3, 0);

    // What must not change: one entity, one content
    // record, the same four references in total, the
    // bystander module's placement, and the subject's
    // kind and number. The consumed identity resolves to
    // the survivor and leaves the active listing.
    assert_eq!(entity_rows(&root, &shared.id), 1);
    assert_eq!(content_record_rows(&root, &shared.id), 1);
    assert_eq!(entity_state(&root, &shared.id), entity_before);
    assert_eq!(reference_rows(&root, &shared.id), 4);
    assert_eq!(group_shape(&store, &w1, "zh"), w1_before);
    let survivor = store.get_module_version(&subject).unwrap().unwrap();
    assert_eq!(survivor.kind, VersionKind::Formal);
    assert_eq!(survivor.number.as_deref(), Some(subject_number.as_str()));
    assert_eq!(store.get_module_version(&consumed).unwrap(), None);
    assert_eq!(
        store.get_resolved_module_version(&consumed).unwrap().unwrap().id,
        subject
    );
    let active: Vec<String> = store
        .list_module_versions(&module.id)
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(active, vec![subject.clone()]);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------------------------------------------------------------------
// Merge: module merge — versions keep kind, references do not move
// ---------------------------------------------------------------------

#[test]
fn opt_a6b_module_merge_preserves_transferred_versions_and_leaves_every_shared_reference_untouched() {
    let root = temp_root("a6b-modulemerge");
    let mut store = Store::open(&root).unwrap();
    let source = store.create_module_record("源模块", "").unwrap();
    let target = store.create_module_record("目标模块", "").unwrap();

    // The shared entity stands in the source's formal and
    // draft versions and in the target's formal version.
    let (source_formal, source_number) = formal(&mut store, &source.id);
    let shared = content_page(&mut store, &source_formal, "zh", "共享页");
    let source_draft = draft(&mut store, &source.id);
    reference(&mut store, &source_draft, "zh", &shared.id);
    reference(&mut store, &source_draft, "en", &shared.id);
    let (target_formal, target_number) = formal(&mut store, &target.id);
    reference(&mut store, &target_formal, "zh", &shared.id);
    let target_own = content_page(&mut store, &target_formal, "zh", "目标独有页");

    // Make the revision timeline deterministic even on low resolution clocks.
    let db = Connection::open(root.join("qimu.db")).unwrap();
    db.execute("UPDATE module_number_edits SET edited_ms=1 WHERE version_id=?1", [&source_formal]).unwrap();
    db.execute("UPDATE module_versions SET created_ms=2 WHERE id=?1", [&source_draft]).unwrap();
    db.execute("UPDATE module_number_edits SET edited_ms=3 WHERE version_id=?1", [&target_formal]).unwrap();
    drop(db);
    let preview = store.module_merge_preview(&source.id, &target.id).unwrap();
    assert_eq!(preview[0]["id"], target_formal);
    assert_eq!(preview[0]["new"], "1.0.1");
    assert_eq!(preview[1]["id"], source_draft);
    assert_eq!(preview[2]["id"], source_formal);

    let source_formal_before = group_shape(&store, &source_formal, "zh");
    let source_draft_zh_before = group_shape(&store, &source_draft, "zh");
    let source_draft_en_before = group_shape(&store, &source_draft, "en");
    let target_before = group_shape(&store, &target_formal, "zh");
    let entity_before = entity_state(&root, &shared.id);
    assert_eq!(reference_rows(&root, &shared.id), 4);

    let outcome = store
        .merge_module(&ModuleMergeRequest {
            source_module_id: source.id.clone(),
            target_module_id: target.id.clone(),
        })
        .unwrap();
    assert_eq!(outcome.dissolved_module_id, source.id);
    assert_eq!(outcome.target_module_id, target.id);
    assert_eq!(
        outcome.transferred_version_ids,
        vec![source_formal.clone(), source_draft.clone()]
    );
    assert_eq!(outcome.reanchored_branch_count, 0, "no index in this file");

    // What updates: the source module is dissolved; its
    // versions now belong to the target with kind and
    // identity unchanged (ruling 2026-12-20: a module
    // merge preserves formal versions). Both modules
    // owned the same formal number, so the more recent
    // target formal advances by one patch step. The
    // draft stays a numberless draft.
    assert_eq!(store.get_module_record(&source.id).unwrap(), None);
    let moved_formal = store.get_module_version(&source_formal).unwrap().unwrap();
    assert_eq!(moved_formal.module_id, target.id);
    assert_eq!(moved_formal.kind, VersionKind::Formal);
    assert_eq!(moved_formal.number.as_deref(), Some(source_number.as_str()));
    let moved_draft = store.get_module_version(&source_draft).unwrap().unwrap();
    assert_eq!(moved_draft.module_id, target.id);
    assert_eq!(moved_draft.kind, VersionKind::Draft);
    assert_eq!(moved_draft.number, None);
    let target_versions: Vec<String> = store
        .list_module_versions(&target.id)
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(
        target_versions,
        vec![target_formal.clone(), source_draft.clone(), source_formal.clone()]
    );

    // What must not change: every group of every version —
    // transferred and native alike — placement for
    // placement, and the shared entity with its content.
    // The target's formal version keeps its kind and pages.
    assert_eq!(group_shape(&store, &source_formal, "zh"), source_formal_before);
    assert_eq!(group_shape(&store, &source_draft, "zh"), source_draft_zh_before);
    assert_eq!(group_shape(&store, &source_draft, "en"), source_draft_en_before);
    assert_eq!(group_shape(&store, &target_formal, "zh"), target_before);
    let target_version = store.get_module_version(&target_formal).unwrap().unwrap();
    assert_eq!(target_version.kind, VersionKind::Formal);
    assert_eq!(target_number, "1.0.0");
    assert_eq!(target_version.number.as_deref(), Some("1.0.1"));
    assert_eq!(entity_rows(&root, &shared.id), 1);
    assert_eq!(content_record_rows(&root, &shared.id), 1);
    assert_eq!(entity_state(&root, &shared.id), entity_before);
    assert_eq!(reference_rows(&root, &shared.id), 4);
    assert_eq!(entity_rows(&root, &target_own.id), 1);
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 0);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn version_wall_promotes_in_place_rejects_stale_preview_and_undoes_the_cascade() {
    use qimu_core::module_model::{plan_number_edit, NumberEdit, NumberOrder};
    let root = temp_root("wall-number-edit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("改号", "").unwrap().id;
    let (a, _) = formal(&mut store, &module);
    let (b, _) = formal(&mut store, &module);
    let (c, _) = formal(&mut store, &module);
    let d = draft(&mut store, &module);
    let order = vec![c.clone(), b.clone(), d.clone(), a.clone()];
    store.reorder_module_versions(&module, &d, &order, None).unwrap();
    let read = |store: &Store| -> NumberOrder {
        store.list_module_versions(&module).unwrap().into_iter()
            .map(|v| (v.id, v.number)).collect()
    };
    let before = read(&store);
    let edit = NumberEdit::Place { slot: 2, increment: Increment::Patch, number: None };
    let expected = plan_number_edit(&before, &d, &edit).unwrap();
    store.edit_module_number(&module, &d, &before, &edit).unwrap();
    assert_eq!(read(&store), expected);
    assert_eq!(expected.iter().map(|r| r.1.as_deref().unwrap()).collect::<Vec<_>>(),
        ["1.0.3", "1.0.2", "1.0.1", "1.0.0"]);
    assert!(store.edit_module_number(&module, &d, &before, &edit).is_err());
    assert_eq!(read(&store), expected);
    drop(store);
    let mut store = Store::open(&root).unwrap();
    store.edit_module_number(&module, &d, &expected, &NumberEdit::Undo).unwrap();
    assert_eq!(read(&store), before);
    assert!(store.edit_module_number(&module, &d, &before, &NumberEdit::Undo).is_err());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
