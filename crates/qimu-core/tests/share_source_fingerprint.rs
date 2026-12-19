//! Share follow-latest fingerprint (line A1): the
//! detector behind share / link-share snapshot refresh
//! (`Store::share_source_fingerprint`, consumed by the
//! server's refresh seats) must move when a presented
//! page's content moves — even when nothing's identity
//! does. A page entity keeps its id across an in-place
//! content edit, and its version and language group keep
//! theirs, so a fingerprint over version / language /
//! page ids alone never sees 100kW becoming 120kW and
//! the update is never pushed.
//!
//! Acceptance:
//! - all three share object kinds (showroom /
//!   module_index / product, the product through both a
//!   module_index and a module_version PPT material)
//!   carry a stable, non-empty fingerprint while nothing
//!   moves;
//! - an in-place page content edit (same page id, same
//!   version id, same presented language) moves every
//!   one of them;
//! - a speaker-notes-only edit moves every one of them;
//! - reordering the presented pages moves every one of
//!   them.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::semver::Increment;
use qimu_core::store::Store;

/// The four share sources seeded over one formal
/// version: (showroom, index, product-by-index,
/// product-by-version), plus the version and its two
/// page ids in presentation order.
struct Seeded {
    showroom_id: String,
    index_id: String,
    product_by_index_id: String,
    product_by_version_id: String,
    version_id: String,
    page_ids: Vec<String>,
}

fn seed(store: &mut Store) -> Seeded {
    let module = store.create_module_record("储能模块", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    for (marker, fingerprint, notes) in
        [("100kW", "fp-100kw", "讲稿一"), ("第二页", "fp-page-2", "讲稿二")]
    {
        let bytes = deck_bytes_multi(&[marker]);
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &bytes,
                fingerprint,
                marker,
                "",
                notes,
            )
            .unwrap();
    }
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    let page_ids: Vec<String> = store
        .list_module_pages(&formal.id, "zh")
        .unwrap()
        .iter()
        .map(|p| p.id.clone())
        .collect();
    assert_eq!(page_ids.len(), 2);

    let index = store
        .create_module_index_in_group("分享索引", "g1", "")
        .unwrap();
    let entry = ModuleIndexEntry {
        version_id: formal.id.clone(),
        language: "zh".to_string(),
        policy_json: "{\"mode\":\"fixed\"}".to_string(),
        entry_json: serde_json::json!({
            "entry_id": "e-0",
            "module_id": module.id,
            "version_id": formal.id,
        })
        .to_string(),
    };
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let showroom = store
        .insert_showroom_canonical(
            "演示",
            "",
            &index.id,
            &commit,
            "tester",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    let product_by_index = store
        .create_product("产品甲", "", "personal", "tester", None)
        .unwrap();
    store
        .add_product_material(
            &product_by_index.id,
            "ppt",
            "演示",
            "module_index",
            &index.id,
            "",
            "",
        )
        .unwrap();
    let product_by_version = store
        .create_product("产品乙", "", "personal", "tester", None)
        .unwrap();
    store
        .add_product_material(
            &product_by_version.id,
            "ppt",
            "演示",
            "module_version",
            &formal.id,
            "",
            "",
        )
        .unwrap();

    Seeded {
        showroom_id: showroom.id,
        index_id: index.id,
        product_by_index_id: product_by_index.id,
        product_by_version_id: product_by_version.id,
        version_id: formal.id,
        page_ids,
    }
}

/// Every seeded source's fingerprint, in seed order.
fn fingerprints(store: &Store, seeded: &Seeded) -> Vec<String> {
    vec![
        store.share_source_fingerprint("showroom", &seeded.showroom_id),
        store.share_source_fingerprint("module_index", &seeded.index_id),
        store.share_source_fingerprint("product", &seeded.product_by_index_id),
        store.share_source_fingerprint("product", &seeded.product_by_version_id),
    ]
}

fn assert_all_moved(before: &[String], after: &[String], what: &str) {
    let kinds = ["showroom", "module_index", "product-by-index", "product-by-version"];
    for (i, kind) in kinds.iter().enumerate() {
        assert!(!before[i].is_empty(), "{kind} fingerprint must be non-empty");
        assert_ne!(
            before[i], after[i],
            "{kind} fingerprint must move on {what}"
        );
    }
}

#[test]
fn in_place_page_content_edit_moves_every_share_fingerprint() {
    let root = temp_root("share-fingerprint");
    let mut store = Store::open(&root).unwrap();
    let seeded = seed(&mut store);

    // Stable while nothing moves.
    let before = fingerprints(&store, &seeded);
    assert_eq!(before, fingerprints(&store, &seeded));
    assert!(before.iter().all(|fp| !fp.is_empty()));

    // 100kW -> 120kW, in place: same page entity, same
    // version, same language group — only the content
    // (and its hashes) move.
    let edited = deck_bytes_multi(&["120kW"]);
    store
        .update_module_page_content(&seeded.page_ids[0], &edited, "", "120kW", "")
        .unwrap();
    let pages_after = store.list_module_pages(&seeded.version_id, "zh").unwrap();
    assert_eq!(
        pages_after.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        seeded.page_ids,
        "the edit must not move any page identity"
    );
    let after_content = fingerprints(&store, &seeded);
    assert_all_moved(&before, &after_content, "an in-place content edit");

    // Speaker-notes-only edit on the second page.
    store
        .set_module_page_notes_text(&seeded.page_ids[1], "改过的讲稿二")
        .unwrap();
    let after_notes = fingerprints(&store, &seeded);
    assert_all_moved(&after_content, &after_notes, "a notes-only edit");

    // Reorder the presented pages: identities and
    // content stand, the presentation order moves.
    let reference_ids: Vec<String> = store
        .list_module_pages(&seeded.version_id, "zh")
        .unwrap()
        .iter()
        .map(|p| p.reference_id.clone())
        .collect();
    store
        .reorder_module_pages(
            &seeded.version_id,
            "zh",
            &[reference_ids[1].clone(), reference_ids[0].clone()],
        )
        .unwrap();
    let after_reorder = fingerprints(&store, &seeded);
    assert_all_moved(&after_notes, &after_reorder, "a page reorder");

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
