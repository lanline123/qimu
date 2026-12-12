//! Canonical counterpart of the legacy `review_marks.rs`
//! coverage (line R12): the review mark lives in the ONE
//! `version_review_marks` table keyed by version id alone,
//! and a canonical module version carries its mark through
//! the same set / get / toggle / clear store API the
//! legacy versions use (line SR2-b: the existence check
//! accepts either version model). These tests pin the
//! scenarios of the legacy suite that survive the model
//! switch, seeded through the canonical content channel:
//!
//! - the toolbar seat's toggle discipline on a module
//!   version (unmarked -> manual mark -> cleared), on a
//!   formal version and on a draft alike;
//! - the `machine` birth mark reading back, a manual set
//!   overwriting it, and an idempotent clear;
//! - rejection of an unknown source wording and of a
//!   version id that exists in neither model.
//!
//! The legacy suite's fourth scenario — the mark dying
//! with `delete_version` — has NO canonical equivalent:
//! the cascade is a step of the legacy lifecycle
//! (`store_units/lifecycle.rs`), and module-version
//! deletion / trash does not touch the mark table. That
//! asymmetry is recorded here rather than papered over;
//! the mark table's own fate belongs to the phase-6
//! table disposition (batch 7).

mod common;

use common::deck_bytes_multi as deck_bytes;

use qimu_core::module_model::VersionKind;
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-rmcanon-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

// ---------------------------------------------------------------------
// Minimal synthetic deck builder (stored-zip, the file-layer
// tests' pattern), parameterized by slide texts.
// ---------------------------------------------------------------------


/// One module with a one-page draft, formalized.
/// Returns (draft_version_id, formal_version_id).
fn seed_canonical_versions(store: &mut Store) -> (String, String) {
    let module = store.create_module_record("模块甲", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let bytes = deck_bytes(&["第一页"]);
    store
        .append_module_page_content_with_notes(
            &draft.id, "zh", &bytes, "fp-rmcanon-1", "第一页", "", "",
        )
        .unwrap();
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    (draft.id, formal.id)
}

#[test]
fn toggle_flips_on_canonical_module_versions() {
    let (_root, mut store) = temp_store("toggle");
    let (draft_id, formal_id) = seed_canonical_versions(&mut store);

    // Born unmarked, formal and draft alike.
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&draft_id).unwrap().is_none());

    // First flip: gains the manual mark.
    let mark = store
        .toggle_review_mark(&formal_id)
        .unwrap()
        .expect("an unmarked version gains a mark");
    assert_eq!(mark.source, "manual");
    assert!(mark.marked_ms > 0);
    assert_eq!(
        store.get_review_mark(&formal_id).unwrap().unwrap().source,
        "manual"
    );

    // Second flip: clears.
    assert!(store.toggle_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());

    // The flip works on a draft version too (the mark's
    // existence check spans both version kinds).
    let mark = store
        .toggle_review_mark(&draft_id)
        .unwrap()
        .expect("a draft version gains a mark");
    assert_eq!(mark.source, "manual");
    assert!(store.toggle_review_mark(&draft_id).unwrap().is_none());
}

#[test]
fn machine_mark_and_rejections_on_canonical_versions() {
    let (_root, mut store) = temp_store("machine");
    let (_draft_id, formal_id) = seed_canonical_versions(&mut store);

    // The translation landing's birth mark reads back.
    let mark = store.set_review_mark(&formal_id, "machine").unwrap();
    assert_eq!(mark.source, "machine");
    assert_eq!(
        store.get_review_mark(&formal_id).unwrap().unwrap().source,
        "machine"
    );

    // A human review clears even a machine mark (the
    // seat's flip does not distinguish wordings).
    assert!(store.toggle_review_mark(&formal_id).unwrap().is_none());
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());

    // Unknown wordings and ids that exist in neither
    // version model are refused; clearing an unmarked
    // version is NOT an error.
    assert!(store.set_review_mark(&formal_id, "bogus").is_err());
    assert!(store.set_review_mark("no-such-version", "manual").is_err());
    assert!(store.toggle_review_mark("no-such-version").is_err());
    store.clear_review_mark(&formal_id).unwrap();
}

#[test]
fn container_marks_flip_the_container_alone() {
    // Bottom-to-top ladder (user ruling 2026-12-12): an
    // index / product mark lives on the container row and
    // flips without touching any version mark under it.
    let (_root, mut store) = temp_store("container");
    let (_draft_id, formal_id) = seed_canonical_versions(&mut store);
    let index_id = store.create_module_index("标记索引").unwrap();

    assert!(store
        .get_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());
    let mark = store
        .toggle_object_review_mark("index", &index_id)
        .unwrap()
        .unwrap();
    assert_eq!(mark.source, "manual");
    // The versions inside the index gained nothing.
    assert!(store.get_review_mark(&formal_id).unwrap().is_none());
    assert!(store
        .toggle_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());
    assert!(store
        .get_object_review_mark("index", &index_id)
        .unwrap()
        .is_none());

    // Unknown kinds and objects this library does not hold
    // are refused; clearing an unmarked container is fine.
    assert!(store.toggle_object_review_mark("bogus", &index_id).is_err());
    assert!(store.toggle_object_review_mark("deck", "no-such-deck").is_err());
    assert!(store
        .toggle_object_review_mark("product", "no-such-product")
        .is_err());
    store.clear_object_review_mark("index", &index_id).unwrap();
}
