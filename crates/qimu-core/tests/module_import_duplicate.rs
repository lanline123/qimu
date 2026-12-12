//! Whole-deck duplicate prompt, acceptance (line P5-2,
//! design V2 §3): the canonical import's open phase checks
//! the deck's page sequence against the resolved page
//! sequences of the library's canonical indexes. Judged on
//! the final DB state and on the check's own report.
//!
//! The deck scaffold is shared from tests/common
//! (generated minimal decks, one text run per slide).

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::Store;


/// Import `deck` into a fresh module and build an index
/// holding one follow-latest entry on the module — the
/// shape the auto-index port (line P5-5) produces from an
/// import. The import is born formal (line UJ), so the
/// imported version anchors the entry directly. Returns
/// (module_id, index_id).
fn import_and_index(
    store: &mut Store,
    deck: &[u8],
    index_name: &str,
) -> (String, String) {
    import_and_index_language(store, deck, index_name, "zh")
}

fn import_and_index_language(
    store: &mut Store,
    deck: &[u8],
    index_name: &str,
    language: &str,
) -> (String, String) {
    let module = store.create_module_record("源模块", "").unwrap();
    let (formal, _) = store
        .import_module_pptx(&module.id, "deck.pptx", deck, Some(language))
        .unwrap();
    assert_eq!(formal.kind, VersionKind::Formal);
    let index_id = store.create_module_index(index_name).unwrap();
    store
        .commit_module_index_entries(
            &index_id,
            "main",
            "tester",
            "entries",
            &[ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: language.to_string(),
                policy_json: "{\"mode\":\"latest\"}".to_string(),
                entry_json: "{}".to_string(),
            }],
        )
        .unwrap();
    (module.id, index_id)
}

#[test]
fn reimporting_the_same_deck_hits_the_index_it_built() {
    let root = temp_root("same");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let (_module_id, index_id) = import_and_index(&mut store, &deck, "季度索引");

    // The very deck that produced the index hits it — the
    // deck side and the index side flatten through the one
    // global sort (design V2 §3.2).
    let opened = store.open_module_import(&deck, Some("zh"), "deck").unwrap();
    let report = store.check_module_import_duplicate(&opened).unwrap();
    let matched = report.matched.expect("the same deck must hit its own index");
    assert_eq!(matched.index_id, index_id);
    assert_eq!(matched.index_name, "季度索引");
    assert_eq!(matched.page_count, 3);
    assert!(!matched.published);
    assert_eq!(report.incomparable_indexes, 0);

    // "仍导入新的": after the hit, the commit lands anyway —
    // the prompt is not a veto at any layer (design V2 §3.3).
    let other = store.create_module_record("目标模块", "").unwrap();
    let (version, page_count) = store
        .commit_module_import(&other.id, &opened, &deck)
        .unwrap();
    assert_eq!(page_count, 3);
    assert_eq!(version.module_id, other.id);
    let versions = store.list_module_versions(&other.id).unwrap();
    assert_eq!(versions.len(), 1, "exactly one new version landed");
    assert_eq!(
        versions[0].kind,
        VersionKind::Formal,
        "the still-imported version is born formal (line UJ)"
    );

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reimport_check_uses_the_recheck_landing_language_for_known_pages() {
    let root = temp_root("recheck");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    // The standing library fact: these pages live in an en
    // group (the first import named the language explicitly).
    let (_module_id, index_id) =
        import_and_index_language(&mut store, &deck, "英文索引", "en");

    // Re-importing without an explicit language detects the
    // Chinese text as zh at open time, but the commit's
    // recheck landing rule would place the known pages back
    // in their standing en group — so the duplicate check,
    // which mirrors that landing, still hits the en index.
    let opened = store.open_module_import(&deck, None, "deck").unwrap();
    assert!(opened.pages.iter().all(|p| p.language == "zh"));
    let report = store.check_module_import_duplicate(&opened).unwrap();
    let matched = report.matched.expect("the recheck landing must hit the en index");
    assert_eq!(matched.index_id, index_id);
    assert_eq!(matched.page_count, 2);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn changing_one_page_breaks_the_whole_deck_match() {
    let root = temp_root("changed");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let (_module_id, _index_id) = import_and_index(&mut store, &deck, "季度索引");

    // One page differs: no whole-deck hit (page-level reuse
    // still applies inside the commit — a separate mechanism,
    // covered by the fingerprint-reuse acceptance tests).
    let changed = deck_bytes_multi(&["第一页", "改动页"]);
    let opened = store.open_module_import(&changed, Some("zh"), "deck").unwrap();
    let report = store.check_module_import_duplicate(&opened).unwrap();
    assert!(report.matched.is_none());

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
