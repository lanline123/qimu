//! Line A6: through-acceptance for ONE shared page entity.
//!
//! The existing suites prove each surface on its own
//! (module_model unit tests for sharing / merge / trash /
//! slots / languages, canon_presentation for the published
//! face and landing, product_material_canonical for product
//! materials, review_chain for the two-gate chain,
//! takedown_scope for share withdrawal coverage). What none
//! of them asserts is the same page entity referenced by
//! ALL surfaces at once — several modules, several versions
//! (formal + draft), several indexes (latest + fixed slots
//! coexisting), a published presentation, product materials
//! and a share — and then, after an edit / delete / merge /
//! rollback / reject / offline-copy refresh, that exactly
//! the surfaces that should move did move and the rest did
//! not. That is this file. Every assertion judges final
//! read state through the public Store surface (plus raw
//! fingerprint lookup), never intermediate return values
//! alone.
//!
//! A1 dependency (parallel line, fingerprint freshness):
//! assertions marked `A1:` are written to the post-fix
//! semantics. On the A6 baseline
//! (ffe36d9c) `Store::share_source_fingerprint` hashes only
//! resolved version ids, presented languages and page
//! entity ids — an in-place edit of a shared page changes
//! none of those, so a follow-latest share snapshot would
//! never notice the edit. The marked assertions require
//! the fingerprint to move when the presented page content
//! moves. Everything else in this file is expected green
//! on the baseline.

mod common;

use common::{deck_bytes, temp_root};

use qimu_core::module_model::{find_page_id_by_fingerprint, ModuleIndexEntry, VersionKind};
use qimu_core::semver::Increment;
use qimu_core::store::{
    CanonSubmissionCommit, CanonSubmissionManifest, ProductMaterialRec, Store, SubmissionRec,
};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::PathBuf;

const P_OLD: &str = "共享页";
const P_NEW: &str = "共享页改";
const Q_TITLE: &str = "甲独有页";
const R_TITLE: &str = "乙独有页";

struct Seed {
    root: PathBuf,
    store: Store,
    module_a: String,
    module_b: String,
    a1: String,
    a2: String,
    a_draft: String,
    b1: String,
    b2: String,
    /// The shared page entity, referenced by every surface.
    p: String,
    /// P's real content fingerprint (computed from its
    /// seed bytes, see `real_fingerprint`).
    p_fingerprint: String,
    q: String,
    r: String,
    index1: String,
    commit1: String,
    index2: String,
    commit2: String,
    item_id: String,
    product_id: String,
    material_index: ProductMaterialRec,
    material_version: ProductMaterialRec,
    share_id: String,
}

/// The fingerprint the landing validation recomputes from
/// a single-page package's bytes. `append_module_page_content`
/// records the caller-supplied fingerprint verbatim (its
/// contract also covers opaque, unparseable stock), while
/// `land_page_package_into_version` refuses a package whose
/// slide fingerprint differs from the manifest's declared
/// one — and the fetch manifest declares the stored
/// fingerprint. A seed that invents fingerprint strings
/// therefore builds a bundle
/// that can never land: the offline/reconnect case failed
/// with 提交包页面指纹与清单不一致. Seed pages that travel
/// through fetch/landing must carry the real fingerprint
/// of their exact bytes, exactly as the import and
/// translation channels compute it.
fn real_fingerprint(bytes: &[u8]) -> String {
    let package = qimu_core::pptx::Package::load(bytes).unwrap();
    let slides = qimu_core::pptx::slides(&package).unwrap();
    assert_eq!(slides.len(), 1, "seed decks are single-page packages");
    slides[0].fingerprint.clone()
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

/// One shared page P wired into every surface:
///
/// - module A v1 (formal): zh [P, Q], en [P] — the same
///   entity standing in two language groups;
/// - module A v2 (formal, latest): zh [P, P] — duplicate
///   references to P inside one group;
/// - module A draft: zh [P];
/// - module B v1 (formal): zh [P, R]; B v2 (formal,
///   latest): zh [R], so B v1 is trashable;
/// - index1: [A latest, A fixed v1, B fixed v1] — the
///   latest and fixed slots of A coexist;
/// - index2: [A latest, B fixed v1];
/// - a live showroom presentation anchored on index1
///   (pin board set iff `pin`);
/// - one product with a module_index material (index1)
///   and a module_version material (B v1);
/// - one share of the presentation.
fn seed(tag: &str, pin: bool) -> Seed {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();

    let module_a = store.create_module_record("模块甲", "").unwrap();
    let a1d = store
        .create_module_version(&module_a.id, VersionKind::Draft, None)
        .unwrap();
    let p_bytes = deck_bytes(&[P_OLD], None);
    let p_fingerprint = real_fingerprint(&p_bytes);
    let p = store
        .append_module_page_content(&a1d.id, "zh", &p_bytes, &p_fingerprint, P_OLD, "")
        .unwrap();
    let q_bytes = deck_bytes(&[Q_TITLE], None);
    let q = store
        .append_module_page_content(
            &a1d.id,
            "zh",
            &q_bytes,
            &real_fingerprint(&q_bytes),
            Q_TITLE,
            "",
        )
        .unwrap();
    store.reference_module_page(&a1d.id, "en", &p.id).unwrap();
    let a1 = store
        .formalize_module_version(&a1d.id, Increment::Patch)
        .unwrap()
        .id;

    let a2d = store
        .create_module_version(&module_a.id, VersionKind::Draft, None)
        .unwrap();
    store.reference_module_page(&a2d.id, "zh", &p.id).unwrap();
    store.reference_module_page(&a2d.id, "zh", &p.id).unwrap();
    let a2 = store
        .formalize_module_version(&a2d.id, Increment::Patch)
        .unwrap()
        .id;

    let a_draft = store
        .create_module_version(&module_a.id, VersionKind::Draft, None)
        .unwrap()
        .id;
    store
        .reference_module_page(&a_draft, "zh", &p.id)
        .unwrap();

    let module_b = store.create_module_record("模块乙", "").unwrap();
    let b1d = store
        .create_module_version(&module_b.id, VersionKind::Draft, None)
        .unwrap();
    store.reference_module_page(&b1d.id, "zh", &p.id).unwrap();
    let r_bytes = deck_bytes(&[R_TITLE], None);
    let r = store
        .append_module_page_content(
            &b1d.id,
            "zh",
            &r_bytes,
            &real_fingerprint(&r_bytes),
            R_TITLE,
            "",
        )
        .unwrap();
    let b1 = store
        .formalize_module_version(&b1d.id, Increment::Patch)
        .unwrap()
        .id;
    let b2d = store
        .create_module_version(&module_b.id, VersionKind::Draft, None)
        .unwrap();
    store.reference_module_page(&b2d.id, "zh", &r.id).unwrap();
    let b2 = store
        .formalize_module_version(&b2d.id, Increment::Patch)
        .unwrap()
        .id;

    let index1 = store.create_module_index_in_group("索引一", "g1", "").unwrap();
    let commit1 = store
        .commit_module_index_entries(
            &index1.id,
            "main",
            "tester",
            "c1",
            &[
                entry(&a2, &module_a.id, "latest", "e1-a-latest"),
                entry(&a1, &module_a.id, "locked", "e1-a-fixed"),
                entry(&b1, &module_b.id, "locked", "e1-b-fixed"),
            ],
        )
        .unwrap();
    if pin {
        store.set_module_index_pins(&index1.id, &commit1).unwrap();
    }
    let index2 = store.create_module_index_in_group("索引二", "g1", "").unwrap();
    let commit2 = store
        .commit_module_index_entries(
            &index2.id,
            "main",
            "tester",
            "c1",
            &[
                entry(&a2, &module_a.id, "latest", "e2-a-latest"),
                entry(&b1, &module_b.id, "locked", "e2-b-fixed"),
            ],
        )
        .unwrap();

    let item = store
        .insert_showroom_canonical(
            "演示甲",
            "",
            &index1.id,
            &commit1,
            "user-1",
            "live",
            None,
            "dept",
        )
        .unwrap();

    let product = store
        .create_product("产品", "", "personal", "u1", None)
        .unwrap();
    let material_index = store
        .add_product_material(&product.id, "ppt", "索引材料", "module_index", &index1.id, "", "")
        .unwrap();
    let material_version = store
        .add_product_material(&product.id, "ppt", "版本材料", "module_version", &b1, "", "")
        .unwrap();

    let share_id = store
        .create_share("showroom", &item.id, "演示甲", "user-1", "user", "user-2", "")
        .unwrap();

    Seed {
        root,
        store,
        module_a: module_a.id,
        module_b: module_b.id,
        a1,
        a2,
        a_draft,
        b1,
        b2,
        p: p.id,
        p_fingerprint,
        q: q.id,
        r: r.id,
        index1: index1.id,
        commit1,
        index2: index2.id,
        commit2,
        item_id: item.id,
        product_id: product.id,
        material_index,
        material_version,
        share_id,
    }
}

fn titles(store: &Store, version_id: &str, language: &str) -> Vec<String> {
    store
        .list_module_pages(version_id, language)
        .unwrap()
        .into_iter()
        .map(|p| p.title)
        .collect()
}

fn presentation_titles(seed: &Seed, language: &str) -> Vec<String> {
    seed.store
        .read_canon_presentation(&seed.index1, Some(&seed.commit1), Some(language))
        .unwrap()
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.title.clone())
        .collect()
}

fn material_page_ids(store: &Store, material: &ProductMaterialRec, language: &str) -> Vec<String> {
    store
        .product_material_pages(material, Some(language))
        .unwrap()
        .expect("a canonical material resolves")
        .into_iter()
        .map(|p| p.page_id)
        .collect()
}

/// Edit the shared page in place through the canonical
/// content-edit entry (identity kept, fingerprints
/// recomputed from the stored bytes).
fn edit_shared_page(seed: &mut Seed) -> String {
    seed.store
        .update_module_page_content(
            &seed.p.clone(),
            &deck_bytes(&[P_NEW], None),
            "caller-fingerprint-must-be-ignored",
            P_NEW,
            "",
        )
        .unwrap()
}

fn version_numbers(seed: &Seed) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for module in [&seed.module_a, &seed.module_b] {
        for v in seed.store.list_module_versions(module).unwrap() {
            out.push((v.id, v.number));
        }
    }
    out.sort();
    out
}

#[test]
fn shared_page_edit_propagates_to_every_referencing_surface() {
    let mut s = seed("through-edit", true);
    // Baseline: P stands on every surface; Q/R are the
    // controls that must not move.
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![P_OLD, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.a1, "en"), vec![P_OLD]);
    assert_eq!(titles(&s.store, &s.a2, "zh"), vec![P_OLD, P_OLD]);
    assert_eq!(titles(&s.store, &s.a_draft, "zh"), vec![P_OLD]);
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![P_OLD, R_TITLE]);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE],
        "latest A v2 [P,P] + fixed A v1 [P,Q] + fixed B v1 [P,R]"
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_index, "zh"),
        vec![
            s.p.clone(),
            s.p.clone(),
            s.p.clone(),
            s.q.clone(),
            s.p.clone(),
            s.r.clone()
        ]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_version, "zh"),
        vec![s.p.clone(), s.r.clone()]
    );
    let numbers_before = version_numbers(&s);
    let share_fp_before = s.store.share_source_fingerprint("showroom", &s.item_id);
    let index_fp_before = s.store.share_source_fingerprint("module_index", &s.index1);
    let product_fp_before = s.store.share_source_fingerprint("product", &s.product_id);
    assert!(!share_fp_before.is_empty());
    let _ = &s.share_id;

    let new_hash = edit_shared_page(&mut s);

    // Every referencing version/language group observes the
    // new title AND the new content hash; Q and R do not move.
    for (version, language, expected) in [
        (&s.a1, "zh", vec![P_NEW, Q_TITLE]),
        (&s.a1, "en", vec![P_NEW]),
        (&s.a2, "zh", vec![P_NEW, P_NEW]),
        (&s.a_draft, "zh", vec![P_NEW]),
        (&s.b1, "zh", vec![P_NEW, R_TITLE]),
        (&s.b2, "zh", vec![R_TITLE]),
    ] {
        assert_eq!(
            titles(&s.store, version, language),
            expected,
            "surface {version}/{language}"
        );
        for page in s.store.list_module_pages(version, language).unwrap() {
            if page.id == s.p {
                assert_eq!(page.content_hash, new_hash);
                assert_ne!(page.fingerprint, s.p_fingerprint);
                assert!(!page.fingerprint.is_empty());
            }
        }
    }
    // The published presentation (pin board) and both
    // product materials present the edited page; the
    // sequence shape is unchanged.
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_index, "zh"),
        vec![
            s.p.clone(),
            s.p.clone(),
            s.p.clone(),
            s.q.clone(),
            s.p.clone(),
            s.r.clone()
        ],
        "materials keep referencing the same entity — identity, not a copy"
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_version, "zh"),
        vec![s.p.clone(), s.r.clone()]
    );
    // Index2's head resolves the same edited entity.
    let head2 = s
        .store
        .get_module_index_branch_head(&s.index2, "main")
        .unwrap()
        .unwrap();
    assert_eq!(head2, s.commit2);
    let resolved2 = s
        .store
        .read_module_index_entries_resolved_for_language(&head2, Some("zh"))
        .unwrap();
    let mut index2_titles = Vec::new();
    for e in &resolved2 {
        index2_titles.extend(titles(&s.store, &e.version_id, &e.language));
    }
    assert_eq!(index2_titles, vec![P_NEW, P_NEW, P_NEW, R_TITLE]);

    // Nothing else moved: version numbers, entry policies.
    assert_eq!(version_numbers(&s), numbers_before);
    let presentation = s
        .store
        .read_canon_presentation(&s.index1, Some(&s.commit1), Some("zh"))
        .unwrap();
    assert!(presentation.entries[0].follow_latest);
    assert!(!presentation.entries[1].follow_latest);
    assert!(!presentation.entries[2].follow_latest);

    // Fingerprint lookup follows the edit: the old exact
    // fingerprint no longer resolves to P, the new one does.
    let conn = Connection::open(s.root.join("qimu.db")).unwrap();
    assert_eq!(
        find_page_id_by_fingerprint(&conn, &s.p_fingerprint).unwrap(),
        None,
        "a stale fingerprint must not keep resolving to the edited page"
    );
    let new_fp = s.store.list_module_pages(&s.a1, "zh").unwrap()[0]
        .fingerprint
        .clone();
    assert_eq!(
        find_page_id_by_fingerprint(&conn, &new_fp).unwrap(),
        Some(s.p.clone())
    );

    // A1: the follow-latest share detector must notice an
    // in-place content edit of a presented page, on every
    // shareable kind that presents P.
    assert_ne!(
        s.store.share_source_fingerprint("showroom", &s.item_id),
        share_fp_before,
        "A1: showroom share fingerprint must move when a presented page is edited"
    );
    assert_ne!(
        s.store.share_source_fingerprint("module_index", &s.index1),
        index_fp_before,
        "A1: module_index share fingerprint must move when a presented page is edited"
    );
    assert_ne!(
        s.store.share_source_fingerprint("product", &s.product_id),
        product_fp_before,
        "A1: product share fingerprint must move when a presented page is edited"
    );
}

#[test]
fn deleting_duplicate_and_foreign_references_leaves_other_surfaces_intact() {
    let mut s = seed("through-delete-ref", true);
    let p_refs_before = s.store.list_module_pages(&s.a2, "zh").unwrap()[0].reference_count;

    // Delete ONE of the two duplicate references in A v2.
    let dup_ref = s.store.list_module_pages(&s.a2, "zh").unwrap()[1]
        .reference_id
        .clone();
    s.store.delete_module_page_reference(&dup_ref).unwrap();
    let a2_pages = s.store.list_module_pages(&s.a2, "zh").unwrap();
    assert_eq!(a2_pages.len(), 1);
    assert_eq!(a2_pages[0].id, s.p);
    assert_eq!(a2_pages[0].position, 0);
    assert_eq!(a2_pages[0].reference_count, p_refs_before - 1);
    // Presentation and product lose exactly that one
    // occurrence; every other occurrence stands.
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_index, "zh").len(),
        5
    );

    // Delete P's reference from module B: B keeps only R,
    // module A's surfaces and the entity itself are intact.
    let b_p_ref = s.store.list_module_pages(&s.b1, "zh").unwrap()[0]
        .reference_id
        .clone();
    s.store.delete_module_page_reference(&b_p_ref).unwrap();
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![R_TITLE]);
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![P_OLD, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.a1, "en"), vec![P_OLD]);
    assert_eq!(titles(&s.store, &s.a_draft, "zh"), vec![P_OLD]);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, Q_TITLE, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_version, "zh"),
        vec![s.r.clone()],
        "the module_version material follows B v1's remaining references"
    );
    let versions = s.store.get_module_versions_for_page(&s.p).unwrap();
    assert!(
        versions.iter().all(|v| v.id != s.b1),
        "B v1 no longer references P"
    );
    assert!(
        versions.iter().any(|v| v.id == s.a1)
            && versions.iter().any(|v| v.id == s.a2)
            && versions.iter().any(|v| v.id == s.a_draft),
        "A's versions still reference the surviving entity"
    );
}

#[test]
fn trashing_and_restoring_the_latest_version_moves_only_latest_surfaces() {
    let mut s = seed("through-trash", false);
    // Trash A v2 (the latest): latest surfaces fall back to
    // A v1, fixed surfaces never move.
    s.store.delete_module_version(&s.a2).unwrap();
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, Q_TITLE, P_OLD, Q_TITLE, P_OLD, R_TITLE],
        "latest entry now presents A v1; fixed entries unchanged"
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_version, "zh"),
        vec![s.p.clone(), s.r.clone()],
        "the B-version material is untouched by A's trash"
    );

    // Edit P while A v2 sits in the recycle bin, then
    // restore: the restored version presents the edited
    // page (the entity was edited, not the reference), and
    // latest surfaces move back to A v2.
    edit_shared_page(&mut s);
    s.store.restore_module_version(&s.a2).unwrap();
    assert_eq!(titles(&s.store, &s.a2, "zh"), vec![P_NEW, P_NEW]);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
}

#[test]
fn page_merge_repoints_every_surface_and_unmerge_restores_them() {
    // No pin board: a pinned page refuses merge (asserted
    // separately below), so the successful merge runs on
    // the unpinned wiring.
    let mut s = seed("through-merge", false);
    let outcome = s
        .store
        .merge_module_pages(&s.q.clone(), &s.p.clone(), "tester")
        .unwrap();
    assert!(
        outcome.affected_module_ids.contains(&s.module_a)
            && outcome.affected_module_ids.contains(&s.module_b),
        "the merge touches both modules that referenced P"
    );
    // Every former P occurrence now presents Q, in place:
    // same positions, same sequence shapes.
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![Q_TITLE, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.a1, "en"), vec![Q_TITLE]);
    assert_eq!(titles(&s.store, &s.a2, "zh"), vec![Q_TITLE, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![Q_TITLE, R_TITLE]);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![Q_TITLE, Q_TITLE, Q_TITLE, Q_TITLE, Q_TITLE, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_version, "zh"),
        vec![s.q.clone(), s.r.clone()]
    );
    // The loser's fingerprint does not resolve to the winner
    // (9133ee54 dedup design): the winner qualifies for reuse
    // only through its own current content, never through the
    // former loser's bytes, so an exact re-import of the
    // loser's content recreates that page instead of silently
    // substituting the winner's different slide.
    let conn = Connection::open(s.root.join("qimu.db")).unwrap();
    assert_eq!(
        find_page_id_by_fingerprint(&conn, &s.p_fingerprint).unwrap(),
        None
    );

    // Editing the winner after the merge, then unmerging:
    // restored references present P again, the winner keeps
    // its post-merge edit (undo does not roll content back).
    s.store
        .update_module_page_content(
            &s.q.clone(),
            &deck_bytes(&["甲独有页改"], None),
            "",
            "甲独有页改",
            "",
        )
        .unwrap();
    let unmerged = s
        .store
        .unmerge_module_pages(&outcome.record.id)
        .unwrap();
    assert_eq!(
        unmerged.restored_reference_ids.len(),
        outcome.record.reference_ids.len()
    );
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![P_OLD, "甲独有页改"]);
    assert_eq!(titles(&s.store, &s.a2, "zh"), vec![P_OLD, P_OLD]);
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![P_OLD, R_TITLE]);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, P_OLD, "甲独有页改", P_OLD, R_TITLE]
    );
}

#[test]
fn pinned_shared_page_refuses_merge_and_nothing_moves() {
    let mut s = seed("through-merge-pinned", true);
    let before = presentation_titles(&s, "zh");
    assert!(
        s.store
            .merge_module_pages(&s.q.clone(), &s.p.clone(), "tester")
            .is_err(),
        "a page on a published pin board must refuse merge"
    );
    assert_eq!(presentation_titles(&s, "zh"), before);
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![P_OLD, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![P_OLD, R_TITLE]);
}

#[test]
fn failed_operations_roll_back_and_leave_every_surface_unchanged() {
    let mut s = seed("through-rollback", true);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE]
    );
    let before_material = material_page_ids(&s.store, &s.material_index, "zh");

    // 1) A commit with two latest entries for module A is
    // refused whole: index2's head does not move.
    let bad_entries = vec![
        entry(&s.a1, &s.module_a, "latest", "bad-1"),
        entry(&s.a2, &s.module_a, "latest", "bad-2"),
    ];
    assert!(s
        .store
        .commit_module_index_entries(&s.index2, "main", "tester", "bad", &bad_entries)
        .is_err());
    assert_eq!(
        s.store
            .get_module_index_branch_head(&s.index2, "main")
            .unwrap()
            .unwrap(),
        s.commit2
    );

    // 2) A self-merge is refused.
    assert!(s
        .store
        .merge_module_pages(&s.p.clone(), &s.p.clone(), "tester")
        .is_err());

    // 3) A stale-stamp editor deck save is refused: capture
    // the draft group's stamp, edit P through the canonical
    // entry, then try to land an editor deck over the old
    // stamp. The refusal must not overwrite the edit on
    // any surface.
    let draft_pages = s.store.list_module_pages(&s.a_draft, "zh").unwrap();
    let stale_base: Vec<(String, String, String)> = draft_pages
        .iter()
        .map(|p| (p.reference_id.clone(), p.id.clone(), p.content_hash.clone()))
        .collect();
    edit_shared_page(&mut s);
    assert!(s
        .store
        .save_module_version_editor_deck(
            &s.a_draft.clone(),
            "zh",
            &deck_bytes(&["编辑器覆盖"], None),
            &stale_base,
        )
        .is_err());
    assert_eq!(titles(&s.store, &s.a_draft, "zh"), vec![P_NEW]);
    assert_eq!(titles(&s.store, &s.a1, "zh"), vec![P_NEW, Q_TITLE]);
    assert_eq!(titles(&s.store, &s.b1, "zh"), vec![P_NEW, R_TITLE]);

    // The two refused operations before the edit changed
    // nothing; after the edit the shapes are the baseline
    // shapes with P's new title.
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_index, "zh"),
        before_material
    );
}

#[test]
fn rejected_submission_lands_nothing_and_live_surfaces_keep_working() {
    let mut s = seed("through-reject", true);
    let manifest = CanonSubmissionManifest {
        format: 2,
        index_name: "索引一".to_string(),
        commit: CanonSubmissionCommit {
            branch: "main".to_string(),
            message: String::new(),
            entries: Vec::new(),
        },
        modules: Vec::new(),
        versions: Vec::new(),
    };
    let submission = SubmissionRec {
        id: "sub-through".to_string(),
        title: "投稿".to_string(),
        intro: String::new(),
        submitter_id: "user-1".to_string(),
        submitter_name: "甲".to_string(),
        state: "pending_admin".to_string(),
        note: String::new(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: 1,
        supersedes: None,
        source_index_id: Some(s.index1.clone()),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: 0,
        page_count: 0,
        land_error: String::new(),
        folder_id: None,
        scope: "org_public".to_string(),
        folder_name: String::new(),
        source_server: String::new(),
        publish_strategy: "latest".to_string(),
    };
    s.store
        .insert_submission(
            &submission,
            &serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
    s.store
        .set_submission_rejected("sub-through", "理由", "admin")
        .unwrap();

    // A rejected submission cannot land afterwards, and
    // records no landed objects.
    assert!(s
        .store
        .land_submission("sub-through", &manifest, "管理员")
        .is_err());
    let after = s.store.get_submission("sub-through").unwrap().unwrap();
    assert_eq!(after.state, "rejected");
    assert_eq!(after.landed_index_id, None);
    assert_eq!(after.landed_showroom_id, None);

    // The rejection does not freeze or damage the source:
    // the live presentation still presents, and a later
    // edit of the shared page still propagates to it.
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE]
    );
    edit_shared_page(&mut s);
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
    assert_eq!(
        s.store.get_submission("sub-through").unwrap().unwrap().state,
        "rejected",
        "editing the source does not resurrect a rejected submission"
    );
}

#[test]
fn offline_landed_copy_stands_until_refetched_after_reconnect() {
    // Core-level offline/reconnect: a landed copy is a
    // snapshot, not a sync. While "offline" the source edit
    // must not leak into the landed copy; after reconnect
    // (store reopen + re-fetch + re-land) the new landing
    // presents the edited page and the old landing still
    // stands as it was. The client-side offline queue /
    // reconnect transport has no core seat to test here.
    let mut s = seed("through-offline", true);
    let (manifest, files_vec) = s
        .store
        .build_canon_presentation_fetch(&s.index1, Some(&s.commit1), Some("zh"))
        .unwrap();
    let files: HashMap<String, Vec<u8>> = files_vec.into_iter().collect();

    let target_root = temp_root("through-offline-target");
    let mut target = Store::open(&target_root).unwrap();
    let group = target.create_group("落地组").unwrap();
    let landing1 = target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .unwrap();
    let landed_titles = |store: &Store, index_id: &str, commit_id: &str| -> Vec<String> {
        store
            .read_canon_presentation(index_id, Some(commit_id), Some("zh"))
            .unwrap()
            .page_sequence()
            .into_iter()
            .map(|(_, page)| page.title.clone())
            .collect()
    };
    assert_eq!(
        landed_titles(&target, &landing1.index_id, &landing1.commit_id),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE]
    );

    // Source edits while the copy is offline; the landed
    // copy does not move.
    edit_shared_page(&mut s);
    assert_eq!(
        landed_titles(&target, &landing1.index_id, &landing1.commit_id),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE],
        "a landed copy is a snapshot — source edits do not leak into it"
    );

    // Reconnect: reopen the source store from disk (the
    // edit survived), re-fetch, re-land. The new landing
    // presents the edited page; Q/R entities are reused by
    // fingerprint and exactly one new page entity (the
    // edited P) is minted in the target.
    let root = s.root.clone();
    let index1 = s.index1.clone();
    let commit1 = s.commit1.clone();
    drop(s);
    let source = Store::open(&root).unwrap();
    let (manifest2, files2_vec) = source
        .build_canon_presentation_fetch(&index1, Some(&commit1), Some("zh"))
        .unwrap();
    let files2: HashMap<String, Vec<u8>> = files2_vec.into_iter().collect();
    let conn = Connection::open(target_root.join("qimu.db")).unwrap();
    let pages_before: i64 = conn
        .query_row("SELECT COUNT(*) FROM module_pages", [], |r| r.get(0))
        .unwrap();
    let landing2 = target
        .land_canon_presentation(&manifest2, &files2, &group.id, "tester")
        .unwrap();
    assert_eq!(
        landed_titles(&target, &landing2.index_id, &landing2.commit_id),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
    assert_eq!(
        landed_titles(&target, &landing1.index_id, &landing1.commit_id),
        vec![P_OLD, P_OLD, P_OLD, Q_TITLE, P_OLD, R_TITLE],
        "the first landing still stands after the refresh landing"
    );
    let pages_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM module_pages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        pages_after,
        pages_before + 1,
        "only the edited page is a new entity; Q/R are reused by fingerprint"
    );
}

#[test]
fn multilingual_surfaces_follow_the_shared_entity_per_language() {
    let mut s = seed("through-lang", false);
    edit_shared_page(&mut s);
    // The en group of A v1 references the same entity: the
    // edit is visible there without any translation step.
    assert_eq!(titles(&s.store, &s.a1, "en"), vec![P_NEW]);
    // Requested en: A's latest resolves per language to
    // A v1 (the only formal carrying en; A v2 is zh-only),
    // the fixed A entry presents its en group, and B falls
    // back to zh. P is the edited entity in all three.
    let presentation = s
        .store
        .read_canon_presentation(&s.index1, Some(&s.commit1), Some("en"))
        .unwrap();
    assert_eq!(presentation.entries[0].version_id, s.a1);
    assert_eq!(presentation.entries[0].language, "en");
    assert_eq!(presentation.entries[1].version_id, s.a1);
    assert_eq!(presentation.entries[2].version_id, s.b1);
    assert_eq!(
        presentation
            .page_sequence()
            .into_iter()
            .map(|(_, page)| page.title.clone())
            .collect::<Vec<_>>(),
        vec![P_NEW, P_NEW, P_NEW, R_TITLE]
    );
    assert_eq!(
        material_page_ids(&s.store, &s.material_index, "en"),
        vec![s.p.clone(), s.p.clone(), s.p.clone(), s.r.clone()]
    );
    // And the zh reading is the full zh sequence, unchanged
    // in shape by the en reading (resolution does not
    // mutate stored language state).
    assert_eq!(
        presentation_titles(&s, "zh"),
        vec![P_NEW, P_NEW, P_NEW, Q_TITLE, P_NEW, R_TITLE]
    );
}

#[test]
fn notes_edit_propagates_and_moves_the_fingerprint() {
    let mut s = seed("through-notes", true);
    let fp_before = s.store.list_module_pages(&s.a1, "zh").unwrap()[0]
        .fingerprint
        .clone();
    assert!(s
        .store
        .set_module_page_notes_text(&s.p.clone(), "新讲稿")
        .unwrap());
    // Notes belong to the entity: every surface reads the
    // new notes, titles do not move.
    for (version, language) in [
        (&s.a1, "zh"),
        (&s.a1, "en"),
        (&s.a2, "zh"),
        (&s.a_draft, "zh"),
        (&s.b1, "zh"),
    ] {
        for page in s.store.list_module_pages(version, language).unwrap() {
            if page.id == s.p {
                assert_eq!(page.notes_text, "新讲稿", "surface {version}/{language}");
                assert_eq!(page.title, P_OLD);
            }
        }
    }
    let presentation = s
        .store
        .read_canon_presentation(&s.index1, Some(&s.commit1), Some("zh"))
        .unwrap();
    for (_, page) in presentation.page_sequence() {
        if page.page_id == s.p {
            assert_eq!(page.notes_text, "新讲稿");
        }
    }
    // A1-adjacent: notes are part of page identity, so the
    // recorded fingerprint must not keep describing the
    // pre-notes content (recomputed, or blanked pending —
    // never the stale value).
    let fp_after = s.store.list_module_pages(&s.a1, "zh").unwrap()[0]
        .fingerprint
        .clone();
    assert_ne!(fp_after, fp_before);
    let conn = Connection::open(s.root.join("qimu.db")).unwrap();
    assert_eq!(
        find_page_id_by_fingerprint(&conn, &fp_before).unwrap(),
        None,
        "the pre-notes fingerprint must not resolve to the edited page"
    );
}
