//! Canonical import auto-index, acceptance (line P5-5,
//! fingerprint port design §5.2 + V2 §4.3/amendment note 5):
//! a finished new-modules import leaves an index behind — one
//! follow-latest entry per plan block, in plan order, anchored
//! on the block's formal version (imports are born formal,
//! line UJ) — while the into-existing-module
//! carrier builds none. The build is a best-effort completion
//! step outside the commit transaction: its failure never
//! rolls the import back, leaves no empty index shell, and is
//! kept as a durable index_failed record that a retry can
//! build from or a dismissal can clear. All judged on the
//! final DB state.
//!
//! The deck scaffold is copied from
//! tests/import_module_plan.rs (generated minimal decks with
//! real sections).

use qimu_core::import::ImportAutoIndexOutcome;
use qimu_core::module_model::VersionKind;
use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Five slides in two sections: 第一章 = slides 0-1,
/// 第二章 = slides 2-4.
fn sectioned_deck() -> Vec<u8> {
    deck_bytes(
        &["甲一", "甲二", "乙一", "乙二", "乙三"],
        Some(&[("第一章", vec![0, 1]), ("第二章", vec![2, 3, 4])]),
    )
}

fn head_entries(
    store: &Store,
    index_id: &str,
) -> Vec<qimu_core::module_model::ModuleIndexEntry> {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .expect("the auto-index carries a head commit");
    store.read_module_index_entries(&head).unwrap()
}

fn head_entries_resolved(
    store: &Store,
    index_id: &str,
) -> Vec<qimu_core::module_model::ModuleIndexEntry> {
    let head = store
        .get_module_index_branch_head(index_id, "main")
        .unwrap()
        .expect("the auto-index carries a head commit");
    store.read_module_index_entries_resolved(&head).unwrap()
}

#[test]
fn single_block_import_builds_auto_index_with_a_latest_entry() {
    let root = temp_root("single");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "单块稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "单块稿", "grp-a", "")
        .unwrap();
    assert_eq!(landed.len(), 1);
    let version_id = landed[0].1.id.clone();
    // Line UJ: the landed version is born formal, first
    // number, in the commit transaction itself.
    assert_eq!(landed[0].1.kind, VersionKind::Formal);
    assert_eq!(landed[0].1.number.as_deref(), Some("1.0.0"));

    let outcome = store.build_import_auto_index(
        &landed,
        "单块稿.pptx",
        "单块稿",
        "tester",
        "grp-a",
        "",
    );
    let index_id = outcome
        .index_id
        .clone()
        .expect("a single-block import builds its index");
    assert_eq!(outcome.index_name.as_deref(), Some("单块稿"));
    assert!(outcome.warning.is_none());
    assert!(outcome.failure_id.is_none());

    let index = store.get_module_index(&index_id).unwrap().unwrap();
    assert_eq!(index.name, "单块稿");
    assert_eq!(index.group_id, "grp-a");
    assert_eq!(index.folder_id, "");

    // One entry: follow-latest, anchored on the imported
    // formal version, in the block's landing language,
    // carrying its origin.
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, version_id);
    assert_eq!(entries[0].language, "zh");
    assert_eq!(entries[0].policy_json, "{\"mode\":\"latest\"}");
    let payload: serde_json::Value = serde_json::from_str(&entries[0].entry_json).unwrap();
    assert_eq!(payload["origin"], "import");
    assert_eq!(payload["filename"], "单块稿.pptx");
    assert_eq!(payload["module_id"], landed[0].0.id);

    // The head commit says where the index came from.
    let head = store
        .get_module_index_branch_head(&index_id, "main")
        .unwrap()
        .unwrap();
    let commit = store.get_module_index_commit(&head).unwrap().unwrap();
    assert_eq!(commit.message, "导入自 单块稿.pptx");

    // The entry presents the imported formal version
    // itself; a later import into the module lands the
    // next formal version directly, and the follow-latest
    // entry follows it automatically.
    let resolved = head_entries_resolved(&store, &index_id);
    assert_eq!(resolved[0].version_id, version_id);

    let deck2 = deck_bytes(&["四页", "五页"], None);
    let opened2 = store
        .open_module_import(&deck2, Some("zh"), "续稿")
        .unwrap();
    let (second, _) = store
        .commit_module_import(&landed[0].0.id, &opened2, &deck2)
        .unwrap();
    assert_eq!(second.kind, VersionKind::Formal);
    assert_eq!(second.number.as_deref(), Some("1.1.0"));
    let resolved = head_entries_resolved(&store, &index_id);
    assert_eq!(
        resolved[0].version_id, second.id,
        "the follow-latest entry follows the module's newest formal version"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn multi_block_plan_builds_one_index_in_plan_order() {
    let root = temp_root("multi");
    let mut store = Store::open(&root).unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    // No group: the internal-constructor path, with an index
    // folder named by the import context.
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "分章稿", "", "")
        .unwrap();
    assert_eq!(landed.len(), 2);

    let outcome = store.build_import_auto_index(
        &landed,
        "分章稿.pptx",
        "分章稿",
        "tester",
        "",
        "fld-idx",
    );
    let index_id = outcome.index_id.clone().expect("index built");
    let index = store.get_module_index(&index_id).unwrap().unwrap();
    assert_eq!(index.name, "分章稿");
    assert_eq!(index.folder_id, "fld-idx");

    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 2, "one entry per block");
    assert_eq!(entries[0].version_id, landed[0].1.id, "plan order kept");
    assert_eq!(entries[1].version_id, landed[1].1.id);
    assert!(entries
        .iter()
        .all(|e| e.policy_json == "{\"mode\":\"latest\"}" && e.language == "zh"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn into_existing_module_import_builds_no_auto_index() {
    let root = temp_root("existing");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("目标模块", "").unwrap();
    let deck = sectioned_deck();
    let opened = store
        .open_module_import(&deck, Some("zh"), "分章稿")
        .unwrap();
    let landed = store
        .commit_module_import_planned(&module.id, &opened, &opened.plan.clone(), &deck)
        .unwrap();
    assert_eq!(landed.len(), 2, "one formal version per block landed");
    assert!(landed.iter().all(|(v, _)| v.kind == VersionKind::Formal));
    assert_eq!(landed[0].0.number.as_deref(), Some("1.0.0"));
    assert_eq!(landed[1].0.number.as_deref(), Some("1.1.0"));

    // The into-module carrier has no completion step: nothing
    // was indexed and nothing failed.
    assert!(store.list_module_indexes().unwrap().is_empty());
    assert!(store.list_import_index_failures().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn auto_index_failure_keeps_the_import_and_leaves_a_dismissable_record() {
    let root = temp_root("failure");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "失手稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "失手稿", "grp-a", "")
        .unwrap();
    let module_id = landed[0].0.id.clone();
    let version_id = landed[0].1.id.clone();

    // The anchor is purged between the commit and the
    // completion step (a concurrent cleanup won the race):
    // the entry commit can no longer validate. Line UJ:
    // the anchor is the module's formal version and a
    // module's last formal version cannot be deleted, so
    // a second import lands in the module first to make
    // the purge possible at all.
    let keep = deck_bytes(&["留一页"], None);
    store
        .import_module_pptx(&module_id, "留稿.pptx", &keep, Some("zh"))
        .unwrap();
    store.delete_module_version(&version_id).unwrap();
    store.purge_module_version(&version_id).unwrap();

    let outcome = store.build_import_auto_index(
        &landed,
        "失手稿.pptx",
        "失手稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    let warning = outcome.warning.clone().expect("the failure is reported");
    assert!(warning.contains("自动索引创建失败"), "warning: {warning}");
    let failure_id = outcome.failure_id.clone().expect("the failure is recorded");

    // The failed completion step itself removed nothing:
    // the module the import created survives (the purged
    // version's own content went with the purge — that was
    // the test's sabotage, not the build's doing).
    let modules = store.list_module_records().unwrap();
    assert_eq!(modules.len(), 1);
    assert_eq!(modules[0].id, module_id);

    // No empty index shell was left behind.
    assert!(store.list_module_indexes().unwrap().is_empty());

    // The record carries everything a retry needs.
    let failures = store.list_import_index_failures().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].id, failure_id);
    assert_eq!(failures[0].stem, "失手稿");
    assert_eq!(failures[0].filename, "失手稿.pptx");
    assert_eq!(failures[0].blocks.len(), 1);
    assert_eq!(failures[0].blocks[0].version_id, version_id);
    assert!(!failures[0].error.is_empty());

    // Dismissal clears the record; the content stays.
    store.dismiss_import_index_failure(&failure_id).unwrap();
    assert!(store.list_import_index_failures().unwrap().is_empty());
    assert_eq!(store.list_module_records().unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recorded_failure_retries_into_an_index_once_the_cause_is_gone() {
    let root = temp_root("retry");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "重试稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "重试稿", "grp-a", "")
        .unwrap();
    let version_id = landed[0].1.id.clone();

    // A build whose entry language the anchor version does
    // not carry fails the commit validation — the record is
    // written by the real failure path.
    let mut wrong_language = landed.clone();
    wrong_language[0].3 = "en".to_string();
    let outcome = store.build_import_auto_index(
        &wrong_language,
        "重试稿.pptx",
        "重试稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    let failure_id = outcome.failure_id.clone().expect("recorded");
    assert!(store.list_module_indexes().unwrap().is_empty());

    // A retry while the cause stands fails again and updates
    // the record's reason instead of dropping it.
    let err = store
        .retry_import_index_failure(&failure_id, "tester")
        .unwrap_err();
    assert!(err.contains("自动索引创建失败"), "err: {err}");
    assert_eq!(store.list_import_index_failures().unwrap().len(), 1);

    // Remove the cause — the version gains the language —
    // and the same record now builds its index.
    store.ensure_module_language(&version_id, "en").unwrap();
    let index_id = store
        .retry_import_index_failure(&failure_id, "tester")
        .unwrap();
    assert!(
        store.list_import_index_failures().unwrap().is_empty(),
        "a successful retry clears the record"
    );
    let entries = head_entries(&store, &index_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version_id, version_id);
    assert_eq!(entries[0].language, "en");
    assert_eq!(entries[0].policy_json, "{\"mode\":\"latest\"}");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn duplicate_hit_imported_anyway_builds_a_deferred_name_index() {
    let root = temp_root("dup");
    let mut store = Store::open(&root).unwrap();
    let deck = deck_bytes(&["一页", "二页", "三页"], None);
    let opened = store
        .open_module_import(&deck, Some("zh"), "重导稿")
        .unwrap();
    let landed = store
        .commit_module_import_new_modules(&opened, &opened.plan.clone(), &deck, "重导稿", "grp-a", "")
        .unwrap();
    let first = store.build_import_auto_index(
        &landed,
        "重导稿.pptx",
        "重导稿",
        "tester",
        "grp-a",
        "",
    );
    let first_index = first.index_id.clone().expect("first index built");

    // The same deck opens again and the duplicate check hits
    // the index the first import built — the closed loop of
    // design §5.2.
    let reopened = store
        .open_module_import(&deck, Some("zh"), "重导稿")
        .unwrap();
    let report = store.check_module_import_duplicate(&reopened).unwrap();
    let matched = report.matched.expect("the auto-index is the duplicate hit");
    assert_eq!(matched.index_id, first_index);

    // The user chooses "仍导入新的": a second import lands
    // and its auto-index defers the taken name instead of
    // adopting the existing index.
    let landed2 = store
        .commit_module_import_new_modules(&reopened, &reopened.plan.clone(), &deck, "重导稿", "grp-a", "")
        .unwrap();
    let second = store.build_import_auto_index(
        &landed2,
        "重导稿.pptx",
        "重导稿",
        "tester",
        "grp-a",
        "",
    );
    let second_index = second.index_id.clone().expect("second index built");
    assert_ne!(second_index, first_index);
    assert_eq!(second.index_name.as_deref(), Some("重导稿（2）"));
    let entries = head_entries(&store, &second_index);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].version_id, landed2[0].1.id,
        "the new index anchors on the new import's formal versions, never the old ones"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_landing_builds_nothing_and_records_nothing() {
    let root = temp_root("empty");
    let mut store = Store::open(&root).unwrap();
    let outcome: ImportAutoIndexOutcome = store.build_import_auto_index(
        &[],
        "空稿.pptx",
        "空稿",
        "tester",
        "grp-a",
        "",
    );
    assert!(outcome.index_id.is_none());
    assert!(outcome.warning.is_none());
    assert!(outcome.failure_id.is_none());
    assert!(store.list_module_indexes().unwrap().is_empty());
    assert!(store.list_import_index_failures().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-autoindex-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn db_count(root: &Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn db_content_record_count(root: &Path) -> i64 {
    db_count(root, "SELECT COUNT(*) FROM module_page_contents")
}


// ---------------------------------------------------------------------
// Minimal deck with optional real sections, generated (the
// stored-zip scaffold copied from tests/import_module_notes.rs,
// with a p14:sectionLst wired into presentation.xml).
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
fn deck_bytes(slides: &[&str], sections: Option<&[(&str, Vec<usize>)]>) -> Vec<u8> {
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
