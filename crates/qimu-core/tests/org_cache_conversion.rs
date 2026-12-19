//! Line C: local cache identity conversion + draft +
//! single page-set upload (user model 2026-12-20).
//!
//! - A sent submission records a pending conversion; the
//!   landed verdict converts the carried local versions
//!   into read-only server-version cache, rejected drops
//!   the pending rows, and a version edited between send
//!   and approval does not convert.
//! - The cache gate refuses direct edits (append, reorder,
//!   reference delete, notes, entity content) while the
//!   unsubmitted language group of the same version stays
//!   editable.
//! - The draft born from a cache version stays in the same
//!   module with independent page entities, so its next
//!   submission package names the same source module id —
//!   the identity the server's source mapping lands as
//!   the next enterprise version.
//! - The single page-set package carries exactly one
//!   language group and refuses a group the version does
//!   not carry.

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::module_model::VersionKind;
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use std::collections::HashSet;

fn import_module(store: &mut Store, name: &str, deck: &[u8]) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let opened = store.open_module_import(deck, Some("zh"), "deck").unwrap();
    let (version, _) = store.commit_module_import(&module.id, &opened, deck).unwrap();
    assert_eq!(version.kind, VersionKind::Formal);
    (module.id, version.id)
}

fn land_single_page(store: &mut Store, version_id: &str, language: &str, deck: &[u8], notes: &str) {
    let package = qimu_core::pptx::Package::load(deck).unwrap();
    let slides = qimu_core::pptx::slides(&package).unwrap();
    assert_eq!(slides.len(), 1);
    store
        .land_page_package_into_version(version_id, language, deck, &slides[0].fingerprint, notes)
        .unwrap();
}

/// One module, one formal version: zh two pages + en one.
fn seed(tag: &str) -> (Store, String, String) {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    let deck = deck_bytes_with_notes(&[("甲页", Some(vec!["讲稿甲"])), ("乙页", None)]);
    let (module_id, version_id) = import_module(&mut store, "缓存模块", &deck);
    let en_deck = deck_bytes_with_notes(&[("Alpha", Some(vec!["note alpha"]))]);
    land_single_page(&mut store, &version_id, "en", &en_deck, "note alpha");
    (store, module_id, version_id)
}

#[test]
fn landed_verdict_converts_and_cache_refuses_direct_edits() {
    let (mut store, module_id, version_id) = seed("cache-convert");
    let (manifest, _files) = store
        .build_module_submission_package(&module_id, Some(&version_id))
        .unwrap();
    store.record_org_cache_pending("sub-1", &manifest).unwrap();
    // Still editable while review runs: no mark yet.
    assert!(!store.is_org_cache_version(&version_id).unwrap());

    let outcome = store
        .convert_org_cache_submission("sub-1", "idx-landed", "show-landed")
        .unwrap();
    assert_eq!(outcome.converted, 1);
    assert_eq!(outcome.diverged, 0);
    let mark = store.org_cache_version(&version_id).unwrap().unwrap();
    assert_eq!(mark.module_id, module_id);
    assert_eq!(mark.landed_index_id, "idx-landed");
    assert!(mark.covers_language("zh") && mark.covers_language("en"));
    // Idempotent: the pending rows are gone.
    let again = store
        .convert_org_cache_submission("sub-1", "idx-landed", "show-landed")
        .unwrap();
    assert_eq!(again.converted, 0);

    // Direct edits refuse at the core funnels.
    let zh_pages = store.list_module_pages(&version_id, "zh").unwrap();
    let refs: Vec<String> = zh_pages.iter().map(|p| p.reference_id.clone()).collect();
    let mut reversed = refs.clone();
    reversed.reverse();
    assert!(store.reorder_module_pages(&version_id, "zh", &reversed).is_err());
    assert!(store.delete_module_page_reference(&refs[0]).is_err());
    assert!(store
        .set_module_page_notes_text(&zh_pages[0].id, "改讲稿")
        .is_err());
    assert!(store.delete_module_language(&version_id, "en").is_err());
    assert!(store
        .append_module_page_content(&version_id, "zh", b"not a deck", "", "t", "")
        .is_err());
    // Identity-destroying moves refuse too.
    let other = store.create_module_record("别的模块", "").unwrap();
    assert!(store.transfer_module_version(&version_id, &other.id).is_err());
}

#[test]
fn diverged_version_does_not_convert_and_rejected_drops_pending() {
    let (mut store, module_id, version_id) = seed("cache-diverged");
    let (manifest, _) = store
        .build_module_submission_package(&module_id, Some(&version_id))
        .unwrap();
    store.record_org_cache_pending("sub-2", &manifest).unwrap();
    // The local copy moves after the package was sent.
    let zh_pages = store.list_module_pages(&version_id, "zh").unwrap();
    store
        .set_module_page_notes_text(&zh_pages[0].id, "投稿后改的讲稿")
        .unwrap();
    let outcome = store
        .convert_org_cache_submission("sub-2", "idx", "show")
        .unwrap();
    assert_eq!(outcome.converted, 0);
    assert_eq!(outcome.diverged, 1);
    assert!(!store.is_org_cache_version(&version_id).unwrap());

    // Rejected: pending dropped, nothing frozen.
    let (manifest, _) = store
        .build_module_submission_package(&module_id, Some(&version_id))
        .unwrap();
    store.record_org_cache_pending("sub-3", &manifest).unwrap();
    store.drop_org_cache_pending("sub-3").unwrap();
    let outcome = store
        .convert_org_cache_submission("sub-3", "idx", "show")
        .unwrap();
    assert_eq!(outcome.converted, 0);
    assert!(!store.is_org_cache_version(&version_id).unwrap());
}

#[test]
fn single_page_set_package_and_group_scoped_freeze() {
    let (mut store, module_id, version_id) = seed("cache-single-group");
    // Only the en page set travels.
    let (manifest, files) = store
        .build_module_submission_package_language(&module_id, Some(&version_id), Some("en"))
        .unwrap();
    assert_eq!(manifest.versions.len(), 1);
    let groups = &manifest.versions[0].groups;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].language, "en");
    assert_eq!(groups[0].pages.len(), 1);
    assert_eq!(manifest.commit.entries[0].entry.language, "en");
    let named: HashSet<&str> = groups[0]
        .pages
        .iter()
        .map(|p| p.content_hash.as_str())
        .collect();
    let carried: HashSet<&str> = files.iter().map(|(h, _)| h.as_str()).collect();
    assert_eq!(named, carried);
    // A group the version does not carry refuses by name.
    let err = store
        .build_module_submission_package_language(&module_id, Some(&version_id), Some("ja"))
        .unwrap_err();
    assert!(err.contains("ja"), "{err}");

    // Approval freezes only the submitted group: en is
    // cache, zh of the same version stays editable.
    store.record_org_cache_pending("sub-4", &manifest).unwrap();
    let outcome = store
        .convert_org_cache_submission("sub-4", "idx", "show")
        .unwrap();
    assert_eq!(outcome.converted, 1);
    let mark = store.org_cache_version(&version_id).unwrap().unwrap();
    assert!(mark.covers_language("en"));
    assert!(!mark.covers_language("zh"));
    assert!(store.delete_module_language(&version_id, "en").is_err());
    let zh_pages = store.list_module_pages(&version_id, "zh").unwrap();
    store
        .set_module_page_notes_text(&zh_pages[0].id, "中文组仍可改")
        .unwrap();
}

#[test]
fn draft_from_cache_keeps_module_identity_and_independent_pages() {
    let (mut store, module_id, version_id) = seed("cache-draft");
    let (manifest, _) = store
        .build_module_submission_package(&module_id, Some(&version_id))
        .unwrap();
    store.record_org_cache_pending("sub-5", &manifest).unwrap();
    store
        .convert_org_cache_submission("sub-5", "idx", "show")
        .unwrap();

    let draft = store.create_draft_from_org_cache(&version_id).unwrap();
    assert_eq!(draft.kind, VersionKind::Draft);
    // Same module: the source identity the next submission
    // lands under is unchanged.
    assert_eq!(draft.module_id, module_id);
    assert_eq!(
        store.org_cache_draft_source(&draft.id).unwrap().as_deref(),
        Some(version_id.as_str())
    );
    // Independent page entities: editing the draft's notes
    // neither refuses nor touches the cache.
    let cache_zh = store.list_module_pages(&version_id, "zh").unwrap();
    let draft_zh = store.list_module_pages(&draft.id, "zh").unwrap();
    assert_eq!(draft_zh.len(), cache_zh.len());
    assert_ne!(draft_zh[0].id, cache_zh[0].id);
    store
        .set_module_page_notes_text(&draft_zh[0].id, "草稿讲稿")
        .unwrap();
    assert_eq!(
        store.get_module_page_notes_text(&cache_zh[0].id).unwrap().as_deref(),
        Some("讲稿甲")
    );

    // Formalize + package: the source module id is the
    // same one the first submission carried, so the
    // server source mapping lands it as the next version
    // of the same enterprise module.
    let formal = store
        .formalize_module_version(&draft.id, Increment::Minor)
        .unwrap();
    let (manifest, _) = store
        .build_module_submission_package(&module_id, Some(&formal.id))
        .unwrap();
    assert_eq!(manifest.modules[0].id, module_id);
    assert_eq!(manifest.versions[0].module_id, module_id);

    // A non-cache version cannot take the cache-draft road.
    assert!(store.create_draft_from_org_cache(&formal.id).is_err());
}
