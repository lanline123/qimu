//! Canonical import fingerprint reuse, acceptance (line
//! P5-1, design V2 §7 P5-1 checklist): cross-import partial
//! reuse, multi-hit earliest-entity choice, fingerprint
//! freshness on the content-edit and notes-edit chains,
//! snapshot fingerprint carriage, and file-GC consistency
//! for canonical content. All judged on the final DB state.
//!
//! The deck scaffold is shared from
//! tests/common (generated minimal decks
//! with optional per-slide notes parts).

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::module_model::VersionKind;
use qimu_core::pptx::{slides, Package};
use qimu_core::store::{page_loose_fp, page_text_fp, Store};
use rusqlite::{params, Connection};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};


fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// (content_hash, fingerprint, text_fp, loose_fp) of one
/// entity's canonical content record, read straight from the
/// DB file.
fn db_record(root: &Path, page_id: &str) -> (String, String, String, String) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT content_hash, fingerprint, text_fp, loose_fp FROM module_page_contents WHERE page_id=?1",
        params![page_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

fn db_content_record_count(root: &Path) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row("SELECT COUNT(*) FROM module_page_contents", [], |r| r.get(0))
        .unwrap()
}

fn page_ids_of(store: &Store, version_id: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, "zh")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect()
}

#[test]
fn mixed_deck_partially_reuses_entities_across_imports() {
    let root = temp_root("mixed");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck1 = deck_bytes_with_notes(&[("甲页", None), ("乙页", None)]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "d1.pptx", &deck1, Some("zh"))
        .unwrap();
    let deck2 = deck_bytes_with_notes(&[("甲页", None), ("丙页", None)]);
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "d2.pptx", &deck2, Some("zh"))
        .unwrap();

    let ids1 = page_ids_of(&store, &v1.id);
    let ids2 = page_ids_of(&store, &v2.id);
    assert_eq!(ids1.len(), 2);
    assert_eq!(ids2.len(), 2);
    assert_eq!(ids1[0], ids2[0], "the shared slide reuses the first import's entity");
    assert_ne!(ids1[1], ids2[1], "the differing slides stay distinct entities");
    assert_eq!(
        db_content_record_count(&root),
        3,
        "three distinct pages exist across the two imports, not four"
    );
    let pages2 = store.list_module_pages(&v2.id, "zh").unwrap();
    assert_eq!(pages2[0].reference_count, 2, "the shared entity is referenced by both imported versions");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fingerprint_hit_with_multiple_stock_entities_takes_the_earliest() {
    let root = temp_root("earliest");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("存量模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("独一页", None)]);
    let package = Package::load(&deck).unwrap();
    let fp = slides(&package).unwrap()[0].fingerprint.clone();

    // Two stock entities carrying the deck slide's fingerprint
    // (the line-B era residue): the import must pick the
    // earliest-created one and create no third.
    let mut stock_ids = Vec::new();
    for _ in 0..2 {
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        let page = store
            .append_module_page_content_with_notes(&draft.id, "zh", &deck, &fp, "独一页", "", "")
            .unwrap();
        stock_ids.push(page.id);
    }
    let expected = {
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.query_row(
            "SELECT id FROM module_pages WHERE id IN (?1, ?2) ORDER BY created_ms ASC, id ASC LIMIT 1",
            params![stock_ids[0], stock_ids[1]],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };

    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    assert_eq!(imported, 1);
    let ids = page_ids_of(&store, &version.id);
    assert_eq!(ids, vec![expected], "the earliest stock entity is the reuse target");
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let same_fp: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM module_page_contents WHERE fingerprint=?1",
            params![fp],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(same_fp, 2, "no third entity was created for the known fingerprint");
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn content_edit_recomputes_all_three_fingerprints() {
    let root = temp_root("edit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("编辑模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("原页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);
    assert!(!fp_before.is_empty());

    // The client sends NO fingerprint: the stored fingerprints
    // must still be recomputed from the new bytes (design V2
    // §1.3 -- an empty client fingerprint must not leave the
    // old values standing).
    let new_bytes = deck_bytes_with_notes(&[("改后页", None)]);
    store
        .update_module_page_content(&page_id, &new_bytes, "", "改后页", "")
        .unwrap();
    let (_, fp, tfp, lfp) = db_record(&root, &page_id);
    let expected_fp = slides(&Package::load(&new_bytes).unwrap()).unwrap()[0]
        .fingerprint
        .clone();
    assert_eq!(fp, expected_fp);
    assert_ne!(fp, fp_before);
    assert_eq!(tfp, page_text_fp(&new_bytes));
    assert_eq!(lfp, page_loose_fp(&new_bytes));
    assert!(!tfp.is_empty() && !lfp.is_empty());

    // A WRONG non-empty client fingerprint is likewise not
    // trusted: editing back to the original bytes restores the
    // original fingerprint, not the caller's claim.
    store
        .update_module_page_content(&page_id, &deck, "bogus-client-fingerprint", "原页", "")
        .unwrap();
    let (_, fp_back, _, _) = db_record(&root, &page_id);
    assert_eq!(fp_back, fp_before);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_edit_rebuilds_package_and_recomputes_fingerprints() {
    let root = temp_root("notes");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("讲稿模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("讲稿页", Some(vec!["旧讲稿"]))]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);

    assert!(store.set_module_page_notes_text(&page_id, "新讲稿").unwrap());
    assert_eq!(
        store.get_module_page_notes_text(&page_id).unwrap().as_deref(),
        Some("新讲稿")
    );
    // The stored package itself carries the new notes, and the
    // recorded fingerprints describe the rebuilt package
    // (design V2 §1.4: notes are part of the content identity).
    let stored = store.get_module_page_content(&page_id).unwrap().unwrap();
    let package = Package::load(&stored).unwrap();
    let slide = slides(&package).unwrap()[0].clone();
    assert_eq!(qimu_core::text::notes_text(&package, &slide.part), "新讲稿");
    let (_, fp, tfp, lfp) = db_record(&root, &page_id);
    assert_eq!(fp, slide.fingerprint, "the record fingerprint matches the rebuilt package");
    assert_ne!(fp, fp_before, "changing the notes changes the fingerprint");
    assert_eq!(tfp, page_text_fp(&stored));
    assert_eq!(lfp, page_loose_fp(&stored));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_created_on_a_noteless_slide_rebuild_and_recompute() {
    let root = temp_root("notesnew");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("新建讲稿模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("无讲稿页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (_, fp_before, _, _) = db_record(&root, &page_id);

    assert!(store.set_module_page_notes_text(&page_id, "后加讲稿").unwrap());
    let stored = store.get_module_page_content(&page_id).unwrap().unwrap();
    let package = Package::load(&stored).unwrap();
    let slide = slides(&package).unwrap()[0].clone();
    assert_eq!(
        qimu_core::text::notes_text(&package, &slide.part),
        "后加讲稿",
        "the created notes page is readable through the normal notes path"
    );
    let (_, fp, _, _) = db_record(&root, &page_id);
    assert_eq!(fp, slide.fingerprint);
    assert_ne!(fp, fp_before);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn snapshot_restore_writes_back_fingerprints() {
    let root = temp_root("snap");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("快照模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("快照页", Some(vec!["快照讲稿"]))]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    let page = &pages[0];
    let (_, fp, tfp, lfp) = db_record(&root, &page.id);
    assert!(!fp.is_empty() && !tfp.is_empty() && !lfp.is_empty());

    let snap = store
        .snapshot_module_page_reference(&page.reference_id)
        .unwrap()
        .unwrap();
    assert_eq!(snap.fingerprint, fp);
    assert_eq!(snap.text_fp, tfp);
    assert_eq!(snap.loose_fp, lfp);

    store.delete_module_page_reference(&page.reference_id).unwrap();
    assert_eq!(store.collect_orphaned_module_pages().unwrap(), 1);
    store.restore_module_page_references(&[snap]).unwrap();
    let (_, fp2, tfp2, lfp2) = db_record(&root, &page.id);
    assert_eq!(
        (fp2, tfp2, lfp2),
        (fp, tfp, lfp),
        "the resurrected entity re-enters exact fingerprint reuse with its recorded fingerprints"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn file_gc_mark_set_covers_canonical_content_and_sweeps_true_orphans() {
    let root = temp_root("gc");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("回收模块", "").unwrap();
    let deck = deck_bytes_with_notes(&[("回收页", None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "deck.pptx", &deck, Some("zh"))
        .unwrap();
    let page_id = page_ids_of(&store, &version.id)[0].clone();
    let (content_hash, _, _, _) = db_record(&root, &page_id);

    // The GC mark set (line GC1) covers the canonical tables.
    // Since the PPTX resource dedup (5d723a39) the mark set
    // is physical: a live recipe's logical content hash is
    // replaced by its skeleton and shared parts, so entity
    // hashes are not mark-set members themselves -- every
    // live canonical content must still read back whole
    // from the marked parts, and the sweep below must not
    // take it.
    let refs = store.referenced_file_hashes().unwrap();
    assert!(!refs.is_empty(), "canonical parts must be in the GC mark set");
    assert!(store.file_get(&content_hash).is_ok());
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn.prepare("SELECT content_hash FROM module_pages").unwrap();
    let entity_hashes = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(!entity_hashes.is_empty());
    for h in &entity_hashes {
        assert!(
            store.file_get(h).is_ok(),
            "entity row hash {h} must read back from the GC-marked parts"
        );
    }
    drop(stmt);
    drop(conn);

    // A blob no row references (what a rolled-back commit or
    // an abandoned open leaves behind) is swept after the
    // grace window, while the canonical content survives.
    let stray = store.file_put(b"p51-orphan-blob").unwrap();
    let t0 = now_ms();
    store.sweep_orphan_files_at(t0).unwrap();
    assert!(store.file_get(&stray).is_ok(), "grace window protects a fresh orphan");
    let report = store
        .sweep_orphan_files_at(t0 + qimu_core::store_gc::FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert!(report.deleted >= 1, "the stray blob is collected after the grace window");
    assert!(store.file_get(&stray).is_err());
    assert!(
        store.file_get(&content_hash).is_ok(),
        "referenced canonical content is never swept"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
