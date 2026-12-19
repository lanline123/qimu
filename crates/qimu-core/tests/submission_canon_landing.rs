//! Canonical relay landing coverage (line SR3-a; package
//! shape refactored to the format-2 canonical manifest by
//! the SR3-a manifest line): a full submission chain —
//! stage, insert, department gate, land — must leave ONLY
//! canonical objects in the database (modules / module
//! versions / page entities / a canonical index with a
//! frozen pin board / a canon-anchored showroom item), with
//! no legacy object tables at all (retired in retire
//! batch 5). A
//! repeat landing of the same source reuses the canonical
//! index, the one showroom entry (new commit, re-frozen
//! board) AND the enterprise modules with their version
//! chains (line B3 source mapping — a re-submission no
//! longer mints a duplicate module set), and the state
//! machine's refusals (rejected /
//! expired / gate skip / in-transaction drift) leave the
//! submission pending and the store untouched. The package's
//! numbers use the two-component business form ("1.0");
//! landing normalizes them to canonical SemVer ("1.0.0").
//! The landed shape is asserted field by field against the
//! same expectations the pre-refactor (format-1) chain was
//! held to — modules, versions, entries and pin board
//! identical in form.

mod common;

use common::{deck_bytes_owned as deck_bytes, temp_root};

use qimu_core::module_model::ModuleIndexEntry;
use qimu_core::store::{
    CanonSubmissionCommit, CanonSubmissionEntry, CanonSubmissionGroup,
    CanonSubmissionManifest, CanonSubmissionModule, CanonSubmissionPage,
    CanonSubmissionVersion, Store, SubmissionRec,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::path::Path;


fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn table_count(root: &Path, table: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
        r.get(0)
    })
    .unwrap()
}

fn submission(id: &str, state: &str, scope: &str, source: Option<&str>) -> SubmissionRec {
    submission_by(id, "user-1", state, scope, source)
}

fn submission_by(
    id: &str,
    submitter: &str,
    state: &str,
    scope: &str,
    source: Option<&str>,
) -> SubmissionRec {
    SubmissionRec {
        id: id.to_string(),
        title: "投稿演示".to_string(),
        intro: String::new(),
        submitter_id: submitter.to_string(),
        submitter_name: "成员丙".to_string(),
        state: state.to_string(),
        note: String::new(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: 1,
        supersedes: None,
        source_index_id: source.map(|s| s.to_string()),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: 0,
        page_count: 0,
        land_error: String::new(),
        folder_id: None,
        folder_name: String::new(),
        scope: scope.to_string(),
        source_server: String::new(),
        publish_strategy: "latest".to_string(),
    }
}

/// One canonical version of the scenario package: a module,
/// a formal number (legacy two-component form — landing
/// pads it to SemVer), its language groups as
/// (language, slide texts, per-page notes) and its birth
/// stamp.
struct VSpec {
    id: &'static str,
    module: &'static str,
    number: &'static str,
    groups: Vec<(&'static str, Vec<&'static str>, Vec<&'static str>)>,
    created_ms: i64,
}

/// Build the scenario manifest plus the staged files it
/// references: module 甲 with one bilingual version (1.0)
/// and a zh-only successor (1.1), module 乙 with one zh
/// version (2.0). Every page ships as its own single-page
/// package, declared by fingerprint + content hash — the
/// format-2 shape the packaging assembles. Entries are
/// (version id, follow-latest?, presentation language).
fn build_package(
    versions: Vec<VSpec>,
    entries: Vec<(&'static str, bool, &'static str)>,
) -> (CanonSubmissionManifest, Vec<(String, Vec<u8>)>) {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut mversions = Vec::new();
    for v in &versions {
        let mut groups = Vec::new();
        for (lang, slides, scripts) in &v.groups {
            let mut pages = Vec::new();
            for (i, text) in slides.iter().enumerate() {
                let single = deck_bytes(&[text.to_string()], None);
                let content_hash = sha256_hex(&single);
                let package =
                    qimu_core::pptx::Package::load(&single).unwrap();
                let slide_refs = qimu_core::pptx::slides(&package).unwrap();
                assert_eq!(slide_refs.len(), 1);
                if !files.iter().any(|(h, _)| h == &content_hash) {
                    files.push((content_hash.clone(), single));
                }
                pages.push(CanonSubmissionPage {
                    source_page_id: format!("src-page-{text}"),
                    fingerprint: slide_refs[0].fingerprint.clone(),
                    content_hash,
                    notes_text: scripts
                        .get(i)
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                });
            }
            groups.push(CanonSubmissionGroup {
                language: lang.to_string(),
                pages,
            });
        }
        mversions.push(CanonSubmissionVersion {
            id: v.id.to_string(),
            module_id: v.module.to_string(),
            number: v.number.to_string(),
            created_ms: v.created_ms,
            groups,
        });
    }
    let mentries = entries
        .iter()
        .map(|(version_id, follow, lang)| CanonSubmissionEntry {
            entry: ModuleIndexEntry {
                version_id: version_id.to_string(),
                language: lang.to_string(),
                policy_json: if *follow {
                    "{\"mode\":\"latest\"}".to_string()
                } else {
                    "{\"mode\":\"locked\"}".to_string()
                },
                entry_json: "{}".to_string(),
            },
        })
        .collect();
    let manifest = CanonSubmissionManifest {
        format: 2,
        index_name: "落地索引".to_string(),
        commit: CanonSubmissionCommit {
            branch: "main".to_string(),
            message: String::new(),
            entries: mentries,
        },
        modules: vec![
            CanonSubmissionModule {
                id: "m-a".to_string(),
                name: "模块甲".to_string(),
                description: String::new(),
            },
            CanonSubmissionModule {
                id: "m-b".to_string(),
                name: "模块乙".to_string(),
                description: String::new(),
            },
        ],
        versions: mversions,
    };
    (manifest, files)
}

fn stage_and_insert(
    store: &Store,
    rec: &SubmissionRec,
    manifest: &CanonSubmissionManifest,
    files: &[(String, Vec<u8>)],
) {
    for (hash, bytes) in files {
        store.stage_submission_file(&rec.id, hash, bytes).unwrap();
    }
    store
        .insert_submission(rec, &serde_json::to_string(manifest).unwrap())
        .unwrap();
}

fn a10() -> VSpec {
    VSpec {
        id: "v-a10",
        module: "m-a",
        number: "1.0",
        groups: vec![
            (
                "zh",
                vec!["甲一", "甲二"],
                vec!["讲稿一", "讲稿二"],
            ),
            ("en", vec!["Alpha 1", "Alpha 2"], vec![]),
        ],
        created_ms: 90,
    }
}

fn a11() -> VSpec {
    VSpec {
        id: "v-a11",
        module: "m-a",
        number: "1.1",
        groups: vec![("zh", vec!["甲一·改", "甲二"], vec![])],
        created_ms: 110,
    }
}

fn b20() -> VSpec {
    VSpec {
        id: "v-b20",
        module: "m-b",
        number: "2.0",
        groups: vec![("zh", vec!["乙一"], vec![])],
        created_ms: 100,
    }
}

#[test]
fn full_chain_lands_only_canonical_objects_and_repeat_landing_reuses_them() {
    let root = temp_root("chain");
    let store = Store::open(&root).unwrap();
    // Package 1: 甲 1.0 (zh + en groups in one bundle),
    // 甲 1.1 (zh), 乙 2.0 (zh). Entries: follow-latest on 甲
    // (reviewed at 1.1), locked 甲 at 1.0, locked 乙 at 2.0.
    let (manifest, files) = build_package(
        vec![a10(), a11(), b20()],
        vec![
            ("v-a11", true, "zh"),
            ("v-a10", false, "zh"),
            ("v-b20", false, "zh"),
        ],
    );
    let rec = submission("sub1", "pending_dept", "dept", Some("src-idx-1"));
    stage_and_insert(&store, &rec, &manifest, &files);
    let (index_id, item_id) = store
        .land_submission("sub1", &manifest, "admin-1")
        .unwrap();

    // The submission row stamps the canonical targets.
    let landed = store.get_submission("sub1").unwrap().unwrap();
    assert_eq!(landed.state, "landed");
    assert_eq!(landed.landed_index_id.as_deref(), Some(index_id.as_str()));
    assert_eq!(
        landed.landed_showroom_id.as_deref(),
        Some(item_id.as_str())
    );

    // Canonical objects: one index, two modules, three formal
    // versions for 甲's two bundles + 乙's one.
    let indexes = store.list_module_indexes().unwrap();
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0].id, index_id);
    assert_eq!(indexes[0].name, "落地索引");
    let modules = store.list_module_records().unwrap();
    assert_eq!(modules.len(), 2);
    let mod_a = modules.iter().find(|m| m.name == "模块甲").unwrap();
    let mod_b = modules.iter().find(|m| m.name == "模块乙").unwrap();
    let a_versions = store.list_module_versions(&mod_a.id).unwrap();
    let mut a_numbers: Vec<(String, String)> = a_versions
        .iter()
        .map(|v| (v.number.clone().unwrap_or_default(), v.id.clone()))
        .collect();
    a_numbers.sort();
    assert_eq!(a_numbers.len(), 2);
    assert_eq!(a_numbers[0].0, "1.0.0");
    assert_eq!(a_numbers[1].0, "1.1.0");
    let bundle10 = a_numbers[0].1.clone();
    let bundle11 = a_numbers[1].1.clone();
    assert!(a_versions
        .iter()
        .all(|v| v.kind == qimu_core::module_model::VersionKind::Formal));
    let b_versions = store.list_module_versions(&mod_b.id).unwrap();
    assert_eq!(b_versions.len(), 1);
    assert_eq!(b_versions[0].number.as_deref(), Some("2.0.0"));
    let b20_id = b_versions[0].id.clone();

    // The 1.0 bundle carries BOTH language groups; 1.1 zh only.
    let langs10: Vec<String> = store
        .list_module_languages(&bundle10)
        .unwrap()
        .iter()
        .map(|l| l.language.clone())
        .collect();
    assert_eq!(langs10, vec!["en".to_string(), "zh".to_string()]);
    assert_eq!(store.list_module_pages(&bundle10, "zh").unwrap().len(), 2);
    assert_eq!(store.list_module_pages(&bundle10, "en").unwrap().len(), 2);
    assert_eq!(store.list_module_pages(&bundle11, "zh").unwrap().len(), 2);

    // Pages: 7 references over 6 entities — the slide 甲二 is
    // shared by zh 1.0 and zh 1.1 through fingerprint reuse.
    assert_eq!(table_count(&root, "module_page_references"), 7);
    assert_eq!(table_count(&root, "module_pages"), 6);
    // The manifest's scripts became the entities' notes.
    let zh10_pages = store.list_module_pages(&bundle10, "zh").unwrap();
    assert_eq!(
        store
            .get_module_page_notes_text(&zh10_pages[0].id)
            .unwrap()
            .as_deref(),
        Some("讲稿一")
    );

    // The head commit: three entries in manifest order, the
    // follow-latest anchored at the 1.1 bundle, the locked
    // ones pinned at their bundles.
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let entries = store.read_module_index_entries(&head).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[0].policy_json.contains("latest"));
    assert_eq!(entries[0].version_id, bundle11);
    assert_eq!(entries[1].version_id, bundle10);
    assert_eq!(entries[2].version_id, b20_id);

    // The pin board froze the reviewed version set.
    let board = store.list_module_index_pins(&index_id).unwrap().unwrap();
    assert_eq!(board.commit_id, head);
    assert_eq!(board.pins.len(), 3);
    assert_eq!(board.pins[0].version_id, bundle11);
    assert_eq!(board.pins[1].version_id, bundle10);
    assert_eq!(board.pins[2].version_id, b20_id);

    // The showroom item is canon-anchored, exactly one anchor
    // kind, live.
    let item = store.get_showroom_any(&item_id).unwrap().unwrap();
    assert_eq!(item.canon_index_id.as_deref(), Some(index_id.as_str()));
    assert_eq!(item.canon_commit_id.as_deref(), Some(head.as_str()));
    assert_eq!(item.source_index_id, None);
    assert_eq!(item.state, "live");

    // The item's canonical presentation reads the pin board
    // through the publish strategy the submission carried
    // (line B2/B2c): this submission named no tier beyond
    // the default 始终最新 (Latest), so the published face
    // shares the working face's resolution chain — a
    // follow-latest pin resolves per language at read time
    // (保持最新按语言各自找最新: the newest active formal
    // carrying the requested language), while the board row
    // itself keeps recording the frozen reviewed identity
    // (asserted above: pins[0] is still the 1.1 bundle).
    // Asked for English, the follow-latest entry therefore
    // lands on the 1.0 bundle — the newest formal carrying
    // an en group, since 1.1 is zh-only — and reports en;
    // the locked entries present their pins. Asked for zh,
    // the same entry presents the reviewed 1.1 bundle. Only
    // 跟随审核版 / 完全冻结 stand on the frozen board
    // verbatim; this landing is neither.
    let presented = store
        .read_showroom_canon_entries(&index_id, Some(&head), Some("en"))
        .unwrap();
    assert_eq!(presented.len(), 3);
    assert_eq!(presented[0].version_id, bundle10);
    assert_eq!(presented[0].language, "en");
    assert_eq!(presented[1].version_id, bundle10);
    assert_eq!(presented[2].version_id, b20_id);
    let presented_zh = store
        .read_showroom_canon_entries(&index_id, Some(&head), Some("zh"))
        .unwrap();
    assert_eq!(presented_zh.len(), 3);
    assert_eq!(presented_zh[0].version_id, bundle11);
    assert_eq!(presented_zh[0].language, "zh");
    assert_eq!(presented_zh[1].version_id, bundle10);
    assert_eq!(presented_zh[2].version_id, b20_id);
    // Read-time following never rewrites the frozen board.
    let board_after = store.list_module_index_pins(&index_id).unwrap().unwrap();
    assert_eq!(board_after.pins[0].version_id, bundle11);

    // R14: the legacy showroom_pins table itself is retired —
    // a canonical landing runs against a schema without it.
    // (The legacy object tables retired in retire batch 5;
    // the guard test in store.rs pins their absence.)
    assert_eq!(
        table_count(&root, "sqlite_master WHERE type='table' AND name='showroom_pins'"),
        0,
        "the retired showroom_pins table must not exist"
    );

    // ---- repeat landing of the same source ----
    // Package 2 adds 甲 zh 1.2; the follow-latest entry now
    // reviews at 1.2. The landing must reuse the canonical
    // index and the one showroom entry (new commit, re-frozen
    // board). Line B3 changed the module expectation below:
    // this test used to assert the module count grew 2 -> 4
    // (every landing minted fresh modules, as the legacy
    // build minted fresh units). That duplicate landing is
    // the defect the source mapping fixes — the same source
    // modules now reuse the standing enterprise modules and
    // their version chains, so the count stays 2 and 1.2
    // joins 甲's chain beside the standing 1.0/1.1.
    let a12 = VSpec {
        id: "v-a12",
        module: "m-a",
        number: "1.2",
        groups: vec![("zh", vec!["甲一·再改", "甲二"], vec![])],
        created_ms: 120,
    };
    let (manifest2, files2) = build_package(
        vec![a10(), a12, b20()],
        vec![
            ("v-a12", true, "zh"),
            ("v-a10", false, "zh"),
            ("v-b20", false, "zh"),
        ],
    );
    // The repeat submission was approved at a wider scope and
    // aimed at a destination folder (verify 78872dc4):
    // refreshing the existing entry must apply both, not keep
    // the first landing's dept scope and unfiled state.
    let dest = store
        .create_folder("季度汇报", None, "showroom", None)
        .unwrap();
    let mut rec2 = submission("sub2", "pending_admin", "org_public", Some("src-idx-1"));
    rec2.folder_id = Some(dest.id.clone());
    stage_and_insert(&store, &rec2, &manifest2, &files2);
    let (index_id2, item_id2) = store
        .land_submission("sub2", &manifest2, "admin-1")
        .unwrap();
    assert_eq!(index_id2, index_id);
    assert_eq!(item_id2, item_id);
    assert_eq!(store.list_module_indexes().unwrap().len(), 1);
    // B3: same-source re-landing reuses the enterprise
    // modules — the count does NOT grow (was 4 before the
    // source mapping; see the comment above).
    assert_eq!(store.list_module_records().unwrap().len(), 2);
    // 甲's version chain grew in place: 1.0 and 1.1 keep
    // their landed ids, 1.2 joins the same module; 乙 still
    // holds only its standing 2.0 under its original id.
    let a_versions2 = store.list_module_versions(&mod_a.id).unwrap();
    let mut a_numbers2: Vec<String> = a_versions2
        .iter()
        .map(|v| v.number.clone().unwrap_or_default())
        .collect();
    a_numbers2.sort();
    assert_eq!(a_numbers2, vec!["1.0.0", "1.1.0", "1.2.0"]);
    assert!(a_versions2.iter().any(|v| v.id == bundle10));
    assert!(a_versions2.iter().any(|v| v.id == bundle11));
    let b_versions2 = store.list_module_versions(&mod_b.id).unwrap();
    assert_eq!(b_versions2.len(), 1);
    assert_eq!(b_versions2[0].id, b20_id);
    // The source mapping records both adoptions: source
    // module -> landed enterprise module, adopted revision
    // advanced to the newest package revision, synced.
    let mappings = store.list_org_source_mappings("user-1").unwrap();
    assert_eq!(mappings.len(), 2);
    let map_a = mappings
        .iter()
        .find(|m| m.source_module_id == "m-a")
        .unwrap();
    assert_eq!(map_a.landed_module_id, mod_a.id);
    assert_eq!(map_a.source_server, "");
    assert_eq!(map_a.adopted_revision, "1.2.0");
    assert_eq!(map_a.sync_state, "synced");
    let map_b = mappings
        .iter()
        .find(|m| m.source_module_id == "m-b")
        .unwrap();
    assert_eq!(map_b.landed_module_id, mod_b.id);
    assert_eq!(map_b.adopted_revision, "2.0.0");
    // The page half of the mapping: source pages recorded
    // against landed page entities.
    assert!(table_count(&root, "org_module_source_pages") > 0);
    let head2 = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    assert_ne!(head2, head);
    let entries2 = store.read_module_index_entries(&head2).unwrap();
    assert_eq!(entries2.len(), 3);
    let new_latest = store.get_module_version(&entries2[0].version_id).unwrap().unwrap();
    assert_eq!(new_latest.number.as_deref(), Some("1.2.0"));
    let board2 = store.list_module_index_pins(&index_id).unwrap().unwrap();
    assert_eq!(board2.commit_id, head2);
    assert_eq!(board2.pins[0].version_id, entries2[0].version_id);
    let item2 = store.get_showroom_any(&item_id).unwrap().unwrap();
    assert_eq!(item2.canon_commit_id.as_deref(), Some(head2.as_str()));
    assert_eq!(item2.scope, "org_public");
    assert_eq!(item2.folder_id.as_deref(), Some(dest.id.as_str()));

    // Admin-owns-published (user ruling 2026-12-20): the
    // entry now stands at org_public in the admin-filed
    // folder. The original submitter re-submitting at dept
    // scope must not narrow it on a department approval —
    // a dept-gate landing over it is refused and the entry
    // is untouched.
    let rec3 = submission("sub3", "pending_dept", "dept", Some("src-idx-1"));
    stage_and_insert(&store, &rec3, &manifest2, &files2);
    assert!(store
        .submission_refreshes_org_entry("user-1", Some("src-idx-1"))
        .unwrap());
    let err = store
        .land_submission("sub3", &manifest2, "dept-head-1")
        .unwrap_err();
    assert!(err.contains("管理员审批"), "unexpected error: {err}");
    let item3 = store.get_showroom_any(&item_id).unwrap().unwrap();
    assert_eq!(item3.scope, "org_public");
    assert_eq!(item3.folder_id.as_deref(), Some(dest.id.as_str()));

    // The same narrowing package approved at the admin gate
    // lands — and because it names no folder, the admin's
    // filing survives the refresh instead of clearing back
    // to unfiled.
    let rec4 = submission("sub4", "pending_admin", "dept", Some("src-idx-1"));
    stage_and_insert(&store, &rec4, &manifest2, &files2);
    let (_, item_id4) = store
        .land_submission("sub4", &manifest2, "admin-1")
        .unwrap();
    assert_eq!(item_id4, item_id);
    let item4 = store.get_showroom_any(&item_id).unwrap().unwrap();
    assert_eq!(item4.scope, "dept");
    assert_eq!(item4.folder_id.as_deref(), Some(dest.id.as_str()));
    // sub4 re-landed the very package sub2 landed
    // (manifest2/files2 verbatim): every same-number version
    // in it is the same content and reuses — no module or
    // version growth, and 1.2 keeps its landed id. This is
    // the landing-normalized notes判读: 1.2's 甲二 page
    // carries an empty notes_text in the package, but the
    // 甲二 entity was born in 1.0 with 讲稿二 and the notes
    // belong to the entity, so the landed 1.2 presents
    // 讲稿二 — judging the raw empty string against the
    // standing script refused this refresh as a same-number
    // in-place edit (the 2026-12-20 CI failure).
    assert_eq!(store.list_module_records().unwrap().len(), 2);
    assert_eq!(store.list_module_versions(&mod_a.id).unwrap().len(), 3);
    let zh12_pages = store
        .list_module_pages(&entries2[0].version_id, "zh")
        .unwrap();
    assert_eq!(zh12_pages.len(), 2);
    assert_eq!(zh12_pages[1].title, "甲二");
    assert_eq!(zh12_pages[1].notes_text, "讲稿二");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn landing_refusals_and_drift_rollback_leave_no_trace() {
    let root = temp_root("refuse");
    let store = Store::open(&root).unwrap();
    let (manifest, files) = build_package(
        vec![a10(), a11(), b20()],
        vec![
            ("v-a11", true, "zh"),
            ("v-a10", false, "zh"),
            ("v-b20", false, "zh"),
        ],
    );
    // Rejected and expired submissions never land.
    let rec = submission("sub-rej", "rejected", "dept", None);
    stage_and_insert(&store, &rec, &manifest, &files);
    let err = store
        .land_submission("sub-rej", &manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("已处理"), "unexpected error: {err}");
    let rec = submission("sub-exp", "expired", "dept", None);
    stage_and_insert(&store, &rec, &manifest, &files);
    let err = store
        .land_submission("sub-exp", &manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("已过期"), "unexpected error: {err}");

    // The org tier may not skip its department gate.
    let rec = submission("sub-gate", "pending_dept", "org_public", Some("src-gate"));
    stage_and_insert(&store, &rec, &manifest, &files);
    let err = store
        .land_submission("sub-gate", &manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("尚未通过部门审核"), "unexpected error: {err}");
    store.advance_submission_dept_gate("sub-gate").unwrap();
    assert_eq!(
        store.get_submission("sub-gate").unwrap().unwrap().state,
        "pending_admin"
    );

    // Drift: the follow-latest entry reviewed at 1.0 while the
    // package also carries 1.1 of the same line — the landing
    // would present a version review never saw. The whole
    // transaction rolls back: no canonical rows, the
    // submission stays pending.
    let (drift_manifest, drift_files) = build_package(
        vec![a10(), a11()],
        vec![("v-a10", true, "zh")],
    );
    let rec = submission("sub-drift", "pending_admin", "dept", Some("src-drift"));
    stage_and_insert(&store, &rec, &drift_manifest, &drift_files);
    let err = store
        .land_submission("sub-drift", &drift_manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("展示与审核不一致"), "unexpected error: {err}");
    assert_eq!(
        store.get_submission("sub-drift").unwrap().unwrap().state,
        "pending_admin"
    );
    assert_eq!(table_count(&root, "modules"), 0);
    assert_eq!(table_count(&root, "module_versions"), 0);
    assert_eq!(table_count(&root, "module_indexes"), 0);
    assert_eq!(table_count(&root, "showroom"), 0);

    // The gate-passed submission still lands cleanly after
    // all of the above.
    let (index_id, _) = store
        .land_submission("sub-gate", &manifest, "admin-1")
        .unwrap();
    assert_eq!(store.list_module_indexes().unwrap().len(), 1);
    assert_eq!(store.list_module_indexes().unwrap()[0].id, index_id);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn version_with_malformed_number_is_refused_and_rolls_back() {
    // Format 2 carries no per-version status: a package
    // version is formal by construction (an entry's
    // resolution result is never a draft — packaging refuses
    // those), and the landing's fail-closed counterpart is
    // the formalization itself: a number that is not a valid
    // formal number refuses the whole landing inside the
    // transaction, which rolls back to zero rows.
    let root = temp_root("badnum");
    let store = Store::open(&root).unwrap();
    let mut bad = a10();
    bad.number = "not-a-version";
    let (manifest, files) =
        build_package(vec![bad], vec![("v-a10", false, "zh")]);
    let rec = submission("sub-badnum", "pending_admin", "dept", None);
    stage_and_insert(&store, &rec, &manifest, &files);
    let err = store
        .land_submission("sub-badnum", &manifest, "admin-1")
        .unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(
        store.get_submission("sub-badnum").unwrap().unwrap().state,
        "pending_admin"
    );
    assert_eq!(table_count(&root, "modules"), 0);
    assert_eq!(table_count(&root, "module_versions"), 0);
    assert_eq!(table_count(&root, "module_indexes"), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn format_one_package_is_refused_by_name() {
    // Staged-stock disposition (line SR3-a manifest
    // refactor): a format-1 package is NOT migrated and NOT
    // read compatibly — the landing refuses it by name and
    // the submission stays pending for a re-submission from
    // a current client. Never a silent drop.
    let root = temp_root("fmt1");
    let store = Store::open(&root).unwrap();
    let (mut manifest, files) =
        build_package(vec![a10()], vec![("v-a10", false, "zh")]);
    manifest.format = 1;
    let rec = submission("sub-fmt1", "pending_admin", "dept", None);
    stage_and_insert(&store, &rec, &manifest, &files);
    let err = store
        .land_submission("sub-fmt1", &manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("旧格式"), "unexpected error: {err}");
    assert_eq!(
        store.get_submission("sub-fmt1").unwrap().unwrap().state,
        "pending_admin"
    );
    assert_eq!(table_count(&root, "modules"), 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn same_source_same_number_changed_version_is_refused_and_other_submitter_is_isolated() {
    // 2026-12-20 upload model: a local modification upload
    // adds a NEW version to the server module — editing
    // means drafting locally and submitting under a new
    // number. A package whose standing formal version
    // changed content at the source under the SAME number
    // is therefore refused by name (never edited in place:
    // fixed entries pinning that version must not silently
    // change content), the landing rolls back, the
    // submission stays pending, and the standing version —
    // including the en group this single-group package does
    // not carry — is untouched. (Line B3's source mapping
    // still decides the module: the count never grows.)
    // The same source module ids from a DIFFERENT submitter
    // are a different source identity and adopt as their
    // own modules.
    let root = temp_root("b3-same-number");
    let store = Store::open(&root).unwrap();
    let (manifest, files) = build_package(
        vec![a10(), b20()],
        vec![("v-a10", false, "zh"), ("v-b20", false, "zh")],
    );
    let rec = submission("sub-b3-1", "pending_dept", "dept", Some("src-b3"));
    stage_and_insert(&store, &rec, &manifest, &files);
    store
        .land_submission("sub-b3-1", &manifest, "admin-1")
        .unwrap();
    assert_eq!(store.list_module_records().unwrap().len(), 2);
    let mod_a = store
        .list_module_records()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "模块甲")
        .unwrap();
    let a10_id = store.list_module_versions(&mod_a.id).unwrap()[0].id.clone();

    // Same source, 甲 1.0 content changed at the source,
    // resubmitted under the same number as a single zh
    // page set.
    let a10_changed = VSpec {
        id: "v-a10",
        module: "m-a",
        number: "1.0",
        groups: vec![("zh", vec!["甲一·原位改", "甲二"], vec![])],
        created_ms: 90,
    };
    let (manifest2, files2) = build_package(
        vec![a10_changed, b20()],
        vec![("v-a10", false, "zh"), ("v-b20", false, "zh")],
    );
    let rec2 = submission("sub-b3-2", "pending_dept", "dept", Some("src-b3"));
    stage_and_insert(&store, &rec2, &manifest2, &files2);
    let err = store
        .land_submission("sub-b3-2", &manifest2, "admin-1")
        .unwrap_err();
    assert!(err.contains("新版本号"), "unexpected error: {err}");
    assert!(err.contains("改号"), "unexpected error: {err}");
    assert_eq!(
        store.get_submission("sub-b3-2").unwrap().unwrap().state,
        "pending_dept"
    );
    assert_eq!(store.list_module_records().unwrap().len(), 2);
    let a_versions = store.list_module_versions(&mod_a.id).unwrap();
    assert_eq!(a_versions.len(), 1);
    assert_eq!(a_versions[0].id, a10_id);
    let zh_pages = store.list_module_pages(&a10_id, "zh").unwrap();
    assert_eq!(zh_pages.len(), 2);
    assert_eq!(zh_pages[0].title, "甲一");
    // The en group the package did not carry survives.
    assert_eq!(store.list_module_pages(&a10_id, "en").unwrap().len(), 2);

    // A notes-only change under the same number refuses
    // too: the slides (fingerprints) are unchanged, but the
    // package's first occurrence of 甲一 now carries a
    // different script, so the landing-normalized sequence
    // differs from the standing version — the normalized
    //判读 is not a notes blind spot. Zero side effects:
    // pending, same single version, standing script intact.
    let a10_notes_changed = VSpec {
        id: "v-a10",
        module: "m-a",
        number: "1.0",
        groups: vec![
            (
                "zh",
                vec!["甲一", "甲二"],
                vec!["讲稿一·改", "讲稿二"],
            ),
            ("en", vec!["Alpha 1", "Alpha 2"], vec![]),
        ],
        created_ms: 90,
    };
    let (manifest2b, files2b) = build_package(
        vec![a10_notes_changed, b20()],
        vec![("v-a10", false, "zh"), ("v-b20", false, "zh")],
    );
    let rec2b = submission("sub-b3-2b", "pending_dept", "dept", Some("src-b3"));
    stage_and_insert(&store, &rec2b, &manifest2b, &files2b);
    let err = store
        .land_submission("sub-b3-2b", &manifest2b, "admin-1")
        .unwrap_err();
    assert!(err.contains("改号"), "unexpected error: {err}");
    assert_eq!(
        store.get_submission("sub-b3-2b").unwrap().unwrap().state,
        "pending_dept"
    );
    assert_eq!(store.list_module_versions(&mod_a.id).unwrap().len(), 1);
    let zh_pages = store.list_module_pages(&a10_id, "zh").unwrap();
    assert_eq!(zh_pages[0].notes_text, "讲稿一");
    assert_eq!(store.list_module_pages(&a10_id, "en").unwrap().len(), 2);

    // A different submitter with the same local module ids
    // is a different source: fresh enterprise modules, its
    // own mapping rows, the first submitter's untouched.
    let rec3 = submission_by(
        "sub-b3-3",
        "user-2",
        "pending_dept",
        "dept",
        Some("src-b3"),
    );
    stage_and_insert(&store, &rec3, &manifest, &files);
    store
        .land_submission("sub-b3-3", &manifest, "admin-1")
        .unwrap();
    assert_eq!(store.list_module_records().unwrap().len(), 4);
    assert_eq!(store.list_org_source_mappings("user-1").unwrap().len(), 2);
    assert_eq!(store.list_org_source_mappings("user-2").unwrap().len(), 2);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn single_language_group_upload_composes_new_version_with_current_groups_carried_over() {
    // 2026-12-20 upload model, single page set: after 甲
    // 1.0 (zh + en) has landed, a package carrying only a
    // new zh group as 甲 1.1 lands a NEW version composed
    // of the uploaded zh group plus the server current
    // version's en group carried over — the en language
    // does not drop out of the chain, and the carried
    // pages are the standing entities themselves.
    let root = temp_root("single-group");
    let store = Store::open(&root).unwrap();
    let (manifest, files) = build_package(
        vec![a10(), b20()],
        vec![("v-a10", false, "zh"), ("v-b20", false, "zh")],
    );
    let rec = submission("sub-sg-1", "pending_dept", "dept", Some("src-sg"));
    stage_and_insert(&store, &rec, &manifest, &files);
    store
        .land_submission("sub-sg-1", &manifest, "admin-1")
        .unwrap();
    let mod_a = store
        .list_module_records()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "模块甲")
        .unwrap();
    let a10_id = store.list_module_versions(&mod_a.id).unwrap()[0].id.clone();
    let en_before: Vec<String> = store
        .list_module_pages(&a10_id, "en")
        .unwrap()
        .iter()
        .map(|pg| pg.id.clone())
        .collect();
    assert_eq!(en_before.len(), 2);

    // Only the zh page set travels, as the new number 1.1.
    let a11_zh_only = VSpec {
        id: "v-a11",
        module: "m-a",
        number: "1.1",
        groups: vec![("zh", vec!["甲一·改", "甲二"], vec![])],
        created_ms: 110,
    };
    let (manifest2, files2) = build_package(
        vec![a11_zh_only, b20()],
        vec![("v-a11", true, "zh"), ("v-b20", false, "zh")],
    );
    let rec2 = submission("sub-sg-2", "pending_dept", "dept", Some("src-sg"));
    stage_and_insert(&store, &rec2, &manifest2, &files2);
    store
        .land_submission("sub-sg-2", &manifest2, "admin-1")
        .unwrap();
    // Same enterprise module, chain grew by the new version.
    assert_eq!(store.list_module_records().unwrap().len(), 2);
    let a_versions = store.list_module_versions(&mod_a.id).unwrap();
    assert_eq!(a_versions.len(), 2);
    let a11 = a_versions
        .iter()
        .find(|v| v.number.as_deref() == Some("1.1.0"))
        .unwrap();
    let mut langs: Vec<String> = store
        .list_module_languages(&a11.id)
        .unwrap()
        .iter()
        .map(|l| l.language.clone())
        .collect();
    langs.sort();
    assert_eq!(langs, vec!["en".to_string(), "zh".to_string()]);
    let zh_pages = store.list_module_pages(&a11.id, "zh").unwrap();
    assert_eq!(zh_pages[0].title, "甲一·改");
    // Carried en: same page entities, same order.
    let en_after: Vec<String> = store
        .list_module_pages(&a11.id, "en")
        .unwrap()
        .iter()
        .map(|pg| pg.id.clone())
        .collect();
    assert_eq!(en_after, en_before);
    // The standing 1.0 is untouched.
    assert_eq!(store.list_module_pages(&a10_id, "zh").unwrap()[0].title, "甲一");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
