//! Canonical relay landing coverage (line SR3-a; package
//! shape refactored to the format-2 canonical manifest by
//! the SR3-a manifest line): a full submission chain —
//! stage, insert, department gate, land — must leave ONLY
//! canonical objects in the database (modules / module
//! versions / page entities / a canonical index with a
//! frozen pin board / a canon-anchored showroom item), with
//! zero new rows in the legacy object tables (units /
//! renditions / versions / indexes_tbl / showroom_pins). A
//! repeat landing of the same source reuses the canonical
//! index and the one showroom entry (new commit, re-frozen
//! board), and the state machine's refusals (rejected /
//! expired / gate skip / in-transaction drift) leave the
//! submission pending and the store untouched. The package's
//! numbers use the two-component business form ("1.0");
//! landing normalizes them to canonical SemVer ("1.0.0").
//! The landed shape is asserted field by field against the
//! same expectations the pre-refactor (format-1) chain was
//! held to — modules, versions, entries and pin board
//! identical in form.

use qimu_core::module_model::ModuleIndexEntry;
use qimu_core::store::{
    CanonSubmissionCommit, CanonSubmissionEntry, CanonSubmissionGroup,
    CanonSubmissionManifest, CanonSubmissionModule, CanonSubmissionPage,
    CanonSubmissionVersion, Store, SubmissionRec,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-sr3a-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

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
    SubmissionRec {
        id: id.to_string(),
        title: "投稿演示".to_string(),
        intro: String::new(),
        submitter_id: "user-1".to_string(),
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
    // (SR1-a): the frozen reviewed set, never a live
    // re-resolution. Asked for English, the follow-latest
    // entry still presents its frozen 1.1 bundle -- with the
    // language fallen back to zh, the only group that bundle
    // carries -- and the locked entries present their pins.
    let presented = store
        .read_showroom_canon_entries(&index_id, Some(&head), Some("en"))
        .unwrap();
    assert_eq!(presented.len(), 3);
    assert_eq!(presented[0].version_id, bundle11);
    assert_eq!(presented[0].language, "zh");
    assert_eq!(presented[1].version_id, bundle10);
    assert_eq!(presented[2].version_id, b20_id);

    // Zero new rows in every legacy object table.
    // R14: the legacy showroom_pins table itself is retired —
    // a canonical landing runs against a schema without it.
    assert_eq!(
        table_count(&root, "sqlite_master WHERE type='table' AND name='showroom_pins'"),
        0,
        "the retired showroom_pins table must not exist"
    );
    for table in ["units", "renditions", "versions", "indexes_tbl"] {
        assert_eq!(table_count(&root, table), 0, "legacy table {table} gained rows");
    }

    // ---- repeat landing of the same source ----
    // Package 2 adds 甲 zh 1.2; the follow-latest entry now
    // reviews at 1.2. The landing must reuse the canonical
    // index and the one showroom entry (new commit, re-frozen
    // board) while minting fresh modules, as the legacy build
    // minted fresh units.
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
    let rec2 = submission("sub2", "pending_dept", "dept", Some("src-idx-1"));
    stage_and_insert(&store, &rec2, &manifest2, &files2);
    let (index_id2, item_id2) = store
        .land_submission("sub2", &manifest2, "admin-1")
        .unwrap();
    assert_eq!(index_id2, index_id);
    assert_eq!(item_id2, item_id);
    assert_eq!(store.list_module_indexes().unwrap().len(), 1);
    assert_eq!(store.list_module_records().unwrap().len(), 4);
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
    for table in ["units", "renditions", "versions", "indexes_tbl"] {
        assert_eq!(table_count(&root, table), 0, "legacy table {table} gained rows");
    }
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

// Minimal-deck scaffold (the stored-zip builder copied from
// tests/import_module_plan.rs, itself copied from
// tests/import_module_notes.rs): one slide per text, optional
// real sections wired into presentation.xml.
// ---------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let crc = crc32(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;
        let name = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x21u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
    );
    for (id, ty, target) in rels {
        s.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// One slide per text; `sections`, when given, names the
/// deck's real sections as (name, 0-based slide indices) --
/// they are written as a p14:sectionLst over the same slide
/// ids the presentation lists (256 + index).
fn deck_bytes(slides: &[String], sections: Option<&[(&str, Vec<usize>)]>) -> Vec<u8> {
    let n = slides.len();
    let mut ct = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
    );
    for i in 1..=n {
        ct.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    ct.push_str(
        "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
         <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
         <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
         </Types>",
    );
    let mut sld_ids = String::new();
    let mut pres_rels: Vec<(String, String, String)> = vec![(
        "rId1".into(),
        "slideMaster".into(),
        "slideMasters/slideMaster1.xml".into(),
    )];
    for i in 1..=n {
        sld_ids.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            255 + i,
            i + 1
        ));
        pres_rels.push((
            format!("rId{}", i + 1),
            "slide".into(),
            format!("slides/slide{i}.xml"),
        ));
    }
    let mut ext = String::new();
    if let Some(sections) = sections {
        let mut secs = String::new();
        for (k, (name, pages)) in sections.iter().enumerate() {
            let mut ids = String::new();
            for &p in pages {
                ids.push_str(&format!("<p14:sldId id=\"{}\"/>", 256 + p));
            }
            secs.push_str(&format!(
                "<p14:section name=\"{name}\" id=\"{{00000000-0000-0000-0000-{:012}}}\"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>",
                k + 1
            ));
        }
        ext = format!(
            "<p:extLst><p:ext uri=\"{{E76CE94A-603C-4142-B9EB-6D13700156E4}}\"><p14:sectionLst>{secs}</p14:sectionLst></p:ext></p:extLst>"
        );
    }
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">\
         <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{sld_ids}</p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"5143500\"/>{ext}</p:presentation>"
    );
    let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), ct.into_bytes()),
        (
            "_rels/.rels".into(),
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
        ),
        ("ppt/presentation.xml".into(), pres.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            rels_xml(&pres_rels_refs).into_bytes(),
        ),
    ];
    for (i, text) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into_bytes(),
        ));
    }
    parts.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    parts.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    parts.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
    ));
    parts.push((
        "ppt/theme/theme1.xml".into(),
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    build_zip(&parts)
}
