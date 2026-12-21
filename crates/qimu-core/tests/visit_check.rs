//! 「准备客户拜访」离线检查 (line C-visit, 我方新增):
//! the read-only readiness audit judged on seeded local
//! libraries — all-green only with zero issues, every
//! category located, and the check itself writing
//! nothing.

mod common;

use common::temp_root;

use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::semver::Increment;
use qimu_core::store::Store;
use qimu_core::store_misc::product_material_blob_path;
use qimu_core::visit_check::{VisitCheckRequest, VisitSeverity};

fn entry(version_id: &str, policy: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: policy.to_string(),
        entry_json: "{}".to_string(),
    }
}

/// One module, one formal version with one local zh page.
/// Returns (module_id, version_id).
fn formal_module(store: &mut Store, name: &str, title: &str) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    store
        .append_module_page_content(
            &draft.id,
            "zh",
            format!("page-bytes-{title}").as_bytes(),
            &format!("fp-{title}"),
            title,
            "",
        )
        .unwrap();
    let formal = store.formalize_module_version(&draft.id, Increment::Patch).unwrap();
    (module.id, formal.id)
}

fn index_of(store: &mut Store, name: &str, entries: &[ModuleIndexEntry]) -> String {
    let index_id = store.create_module_index(name).unwrap();
    store
        .commit_module_index_entries(&index_id, "main", "tester", "seed", entries)
        .unwrap();
    index_id
}

fn codes(report: &qimu_core::visit_check::VisitCheckReport) -> Vec<&str> {
    report.issues.iter().map(|i| i.code.as_str()).collect()
}

#[test]
fn all_green_index_and_product_may_go_offline() {
    let root = temp_root("visit-green");
    let mut store = Store::open(&root).unwrap();
    let (_m, v1) = formal_module(&mut store, "模块甲", "第一页");
    let index_id = index_of(&mut store, "拜访索引", &[entry(&v1, "{\"mode\":\"latest\"}")]);

    let product = store.create_product("产品甲", "", "personal", "u1", None).unwrap();
    store
        .add_product_material(&product.id, "ppt", "演示", "module_index", &index_id, "", "")
        .unwrap();
    // Video / image / PDF / Word / Excel, all local blobs.
    for (kind, file) in [
        ("video", "intro.mp4"),
        ("image", "cover.png"),
        ("pdf", "spec.pdf"),
        ("word", "quote.docx"),
        ("excel", "price.xlsx"),
    ] {
        let hash = store.file_put(format!("bytes-{file}").as_bytes()).unwrap();
        let path = product_material_blob_path(&hash, file);
        store
            .add_product_material(&product.id, kind, file, "", "", &path, "")
            .unwrap();
    }

    let report = store
        .visit_check(&VisitCheckRequest {
            index_ids: vec![index_id],
            product_ids: vec![product.id],
            language: Some("zh".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert!(report.all_green, "issues: {:?}", report.issues);
    assert!(report.offline_ready);
    assert!(report.summary.contains("全绿，可离线"), "{}", report.summary);
    assert_eq!(report.counts.indexes, 1);
    assert_eq!(report.counts.entries, 1);
    assert_eq!(report.counts.products, 1);
    assert_eq!(report.counts.materials, 6);
    assert_eq!(report.counts.versions, 1);
    assert_eq!(report.counts.pages, 1);
    assert_eq!(report.counts.blocking, 0);
    assert_eq!(report.counts.warning, 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pinned_behind_latest_machine_mark_and_missing_language_are_located() {
    let root = temp_root("visit-warn");
    let mut store = Store::open(&root).unwrap();
    let (module_id, v1) = formal_module(&mut store, "模块乙", "旧页");
    // A newer formal version of the same module.
    let draft2 = store
        .create_module_version(&module_id, VersionKind::Draft, None)
        .unwrap();
    store
        .append_module_page_content(&draft2.id, "zh", b"new-page", "fp-new", "新页", "")
        .unwrap();
    store.formalize_module_version(&draft2.id, Increment::Patch).unwrap();
    store.set_review_mark(&v1, "machine").unwrap();

    let index_id = index_of(&mut store, "旧索引", &[entry(&v1, "{\"mode\":\"locked\"}")]);
    let report = store
        .visit_check(&VisitCheckRequest {
            index_ids: vec![index_id],
            language: Some("en".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert!(!report.all_green);
    // Missing requested language blocks; the pin and the
    // machine mark only warn.
    assert!(!report.offline_ready);
    assert_eq!(report.counts.version_latest, 1);
    assert_eq!(report.counts.review_pending, 1);
    assert_eq!(report.counts.language_complete, 1);
    let got = codes(&report);
    assert!(got.contains(&"pinned_behind_latest"), "{got:?}");
    assert!(got.contains(&"machine_translation_pending"), "{got:?}");
    assert!(got.contains(&"language_missing"), "{got:?}");
    let pin = report
        .issues
        .iter()
        .find(|i| i.code == "pinned_behind_latest")
        .unwrap();
    assert_eq!(pin.severity, VisitSeverity::Warning);
    assert_eq!(pin.location_name, "旧索引");
    assert!(pin.detail.contains("模块乙"), "{}", pin.detail);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn missing_files_link_expired_share_and_withdrawn_block_offline() {
    let root = temp_root("visit-block");
    let mut store = Store::open(&root).unwrap();
    let (_m, v1) = formal_module(&mut store, "模块丙", "页");
    let index_id = index_of(&mut store, "索引丙", &[entry(&v1, "{\"mode\":\"latest\"}")]);
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let showroom = store
        .insert_showroom_canonical("演示丙", "", &index_id, &head, "u1", "rejected", None, "private")
        .unwrap();

    let product = store.create_product("产品丙", "", "admin", "", None).unwrap();
    store.set_product_status(&product.id, "off").unwrap();
    store
        .add_product_material(
            &product.id,
            "pdf",
            "缺失手册",
            "",
            "",
            // Blob form whose bytes never landed locally:
            // the missing-file shape under the unified
            // file-material gate.
            &product_material_blob_path(&"0".repeat(64), "manual.pdf"),
            "",
        )
        .unwrap();
    store
        .add_product_material(&product.id, "link", "官网", "", "", "", "https://example.com")
        .unwrap();
    // An already-expired share naming the product.
    store
        .create_share_coded("product", &product.id, "产品丙", "u1", "user", "u2", "", 1_000)
        .unwrap();

    let report = store
        .visit_check(&VisitCheckRequest {
            product_ids: vec![product.id.clone()],
            showroom_ids: vec![showroom.id],
            language: Some("zh".to_string()),
            now_ms: 2_000,
            ..Default::default()
        })
        .unwrap();
    assert!(!report.offline_ready);
    assert!(!report.all_green);
    assert!(report.summary.contains("不可离线"), "{}", report.summary);
    let got = codes(&report);
    for want in [
        "material_not_local",
        "link_material_offline",
        "share_expired",
        "product_withdrawn",
        "showroom_not_live",
    ] {
        assert!(got.contains(&want), "missing {want} in {got:?}");
    }
    assert_eq!(report.counts.expired_withdrawn, 3);
    assert_eq!(report.counts.shares, 1);
    // Every issue is located.
    assert!(report
        .issues
        .iter()
        .all(|i| !i.location_id.is_empty() && !i.location_name.is_empty()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn broken_reference_and_empty_request_and_read_only() {
    let root = temp_root("visit-ref");
    let mut store = Store::open(&root).unwrap();
    let (_m, v1) = formal_module(&mut store, "模块丁", "页");
    let index_id = index_of(&mut store, "索引丁", &[entry(&v1, "{\"mode\":\"latest\"}")]);

    // Empty selection is an error, never all-green.
    assert!(store.visit_check(&VisitCheckRequest::default()).is_err());

    let request = VisitCheckRequest {
        index_ids: vec![index_id.clone(), "idx-missing".to_string()],
        language: Some("zh".to_string()),
        ..Default::default()
    };
    let before = store.list_module_indexes().unwrap().len();
    let first = store.visit_check(&request).unwrap();
    let second = store.visit_check(&request).unwrap();
    assert_eq!(first, second, "read-only check is repeatable");
    assert_eq!(store.list_module_indexes().unwrap().len(), before);
    assert!(!first.offline_ready);
    assert!(codes(&first).contains(&"index_missing"));
    assert_eq!(first.counts.indexes, 2);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn showroom_reference_material_judged_by_demo_state() {
    // Verify 5619ac56 integration: line C-demo materials
    // carry ref_kind = "showroom"; the visit audit must
    // judge them by the demo's published state (live
    // passes, down blocks), never as an unknown reference.
    let root = temp_root("visit-showroom-material");
    let mut store = Store::open(&root).unwrap();
    let (_m, v1) = formal_module(&mut store, "模块戊", "页");
    let index_id = index_of(&mut store, "索引戊", &[entry(&v1, "{\"mode\":\"latest\"}")]);
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    store.set_module_index_pins(&index_id, &head).unwrap();
    let live = store
        .insert_showroom_canonical(
            "已发布演示戊", "", &index_id, &head, "u1", "live", None, "org_public",
        )
        .unwrap();

    let product = store.create_product("产品戊", "", "personal", "u1", None).unwrap();
    store
        .add_product_material(&product.id, "ppt", "已发布演示戊", "showroom", &live.id, "", "")
        .unwrap();

    let request = VisitCheckRequest {
        product_ids: vec![product.id.clone()],
        language: Some("zh".to_string()),
        ..Default::default()
    };
    let report = store.visit_check(&request).unwrap();
    assert!(
        !codes(&report).contains(&"material_ref_unknown"),
        "issues: {:?}",
        report.issues
    );
    assert!(report.offline_ready, "issues: {:?}", report.issues);

    store.set_showroom_state(&live.id, "down").unwrap();
    let report = store.visit_check(&request).unwrap();
    assert!(!report.offline_ready, "issues: {:?}", report.issues);
    assert!(
        codes(&report).contains(&"showroom_not_live"),
        "issues: {:?}",
        report.issues
    );
    let _ = std::fs::remove_dir_all(&root);
}
