//! Published-demo product materials (line C-demo,
//! 我方新增): a ppt material may reference a published
//! showroom item directly (ref_kind = "showroom").
//! Judged on the final DB state:
//!
//! - the selector source lists ONLY live, canon-anchored
//!   demos (pending / down / legacy never list) and the
//!   add gate refuses every non-live target;
//! - the material row is a reference, not a copy: it
//!   carries only (ref_kind, ref_id), and its page
//!   sequence is the demo's published sequence;
//! - demo updates are followed: a newly formalized
//!   version moves the follow-latest entry, and a
//!   re-publish (anchor retitle) moves the presented
//!   title — with no material-row rewrite;
//! - an invalid reference (down / trashed / missing)
//!   presents an empty sequence and names its status
//!   for the 引用已失效 hint, never stale pages.

mod common;

use common::temp_root;

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::semver::Increment;
use qimu_core::store::Store;

fn entry(version_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: "{\"mode\":\"latest\"}".to_string(),
        entry_json: "{}".to_string(),
    }
}

fn page_ids(store: &Store, material: &qimu_core::store::ProductMaterialRec) -> Vec<String> {
    store
        .product_material_pages(material, Some("zh"))
        .unwrap()
        .expect("a showroom material resolves canonically")
        .iter()
        .map(|p| p.page_id.clone())
        .collect()
}

#[test]
fn published_demo_material_references_follows_and_invalidates() {
    let root = temp_root("showroom-material");
    let mut store = Store::open(&root).unwrap();

    // One module, two drafts with distinct zh pages.
    let module = store.create_module_record("模块甲", "").unwrap();
    let d1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let a1 = store
        .append_module_page(&d1.id, "zh", "hash-a1", "A1", "")
        .unwrap();
    let a2 = store
        .append_module_page(&d1.id, "zh", "hash-a2", "A2", "")
        .unwrap();
    let d2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let b1 = store
        .append_module_page(&d2.id, "zh", "hash-b1", "B1", "")
        .unwrap();
    store.formalize_module_version(&d1.id, Increment::Patch).unwrap();

    // The index the demo publishes, pin board frozen.
    let index_id = store.create_module_index("产品演示索引").unwrap();
    store
        .commit_module_index_entries(&index_id, "main", "tester", "seed", &[entry(&d1.id)])
        .unwrap();
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    store.set_module_index_pins(&index_id, &head).unwrap();

    let live = store
        .insert_showroom_canonical(
            "已发布演示",
            "",
            &index_id,
            &head,
            "u1",
            "live",
            None,
            "org_public",
        )
        .unwrap();
    let pending = store
        .insert_showroom_canonical(
            "待审演示",
            "",
            &index_id,
            &head,
            "u1",
            "pending_admin",
            None,
            "org_public",
        )
        .unwrap();
    let down = store
        .insert_showroom_canonical(
            "已下架演示",
            "",
            &index_id,
            &head,
            "u1",
            "down",
            None,
            "org_public",
        )
        .unwrap();
    let legacy = store
        .insert_showroom(
            "旧版演示",
            "",
            None,
            None,
            "u1",
            "live",
            None,
            "org_public",
        )
        .unwrap();

    // Selector: only the published canonical demo lists.
    let listed = store.list_published_showroom_for_material().unwrap();
    assert_eq!(
        listed.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
        vec![live.id.clone()],
        "selector lists published demos only"
    );
    // Add gate: every non-live / legacy / missing target refused.
    assert!(store.validate_showroom_material_ref(&live.id).is_ok());
    for bad in [&pending.id, &down.id, &legacy.id] {
        assert!(store.validate_showroom_material_ref(bad).is_err(), "{bad}");
    }
    assert!(store.validate_showroom_material_ref("shr-missing").is_err());

    // Reference, not a copy: the row carries the pointer
    // alone and presents the demo's published sequence.
    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let material = store
        .add_product_material(&product.id, "ppt", "已发布演示", "showroom", &live.id, "", "")
        .unwrap();
    assert_eq!(material.ref_kind, "showroom");
    assert_eq!(material.ref_id, live.id);
    assert!(material.path.is_empty() && material.url.is_empty() && material.body.is_empty());
    assert_eq!(page_ids(&store, &material), vec![a1.id.clone(), a2.id.clone()]);
    let pres = store
        .product_material_presentation(&material, Some("zh"))
        .unwrap()
        .expect("canonical presentation");
    assert_eq!(pres.ref_status, "live");
    assert_eq!(pres.ref_title, "已发布演示");
    assert_eq!(pres.page_count, 2);

    // Updates are followed with no material rewrite: the
    // second formal moves follow-latest, a re-publish
    // retitle moves the presented title.
    store.formalize_module_version(&d2.id, Increment::Patch).unwrap();
    assert_eq!(page_ids(&store, &material), vec![b1.id.clone()]);
    store
        .update_showroom_canon_anchor(&live.id, "已发布演示·新版", &head)
        .unwrap();
    let pres = store
        .product_material_presentation(&material, Some("zh"))
        .unwrap()
        .unwrap();
    assert_eq!(pres.ref_title, "已发布演示·新版");
    assert_eq!(
        store.get_product_material(&material.id).unwrap().title,
        "已发布演示",
        "the material row itself was never rewritten"
    );

    // Invalid reference: down presents nothing and names
    // its status; the row survives for the hint + delete.
    store.set_showroom_state(&live.id, "down").unwrap();
    assert_eq!(page_ids(&store, &material), Vec::<String>::new());
    let pres = store
        .product_material_presentation(&material, Some("zh"))
        .unwrap()
        .unwrap();
    assert_eq!(pres.ref_status, "down");
    assert_eq!(pres.page_count, 0);
    assert!(store.list_published_showroom_for_material().unwrap().is_empty());
    assert!(store.validate_showroom_material_ref(&live.id).is_err());

    // Back live, then trashed: missing, still no pages.
    store.set_showroom_state(&live.id, "live").unwrap();
    assert_eq!(page_ids(&store, &material), vec![b1.id.clone()]);
    store
        .trash_add("showroom", &live.id, "已发布演示·新版", "", "u1")
        .unwrap();
    assert_eq!(store.showroom_material_ref_status(&live.id).unwrap(), "missing");
    assert_eq!(page_ids(&store, &material), Vec::<String>::new());

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
