//! Canonical import language provenance + recheck,
//! acceptance (line P5-6, design V2 §5 + fingerprint port
//! design §6.2): every reference records how its landing in
//! its language group was decided (explicit / auto / manual),
//! and a fingerprint-known page's landing on re-import is
//! re-decided against the library's standing facts -- the
//! upgrade heals a page first misjudged as zh, while explicit
//! and manual standings are never overridden by detection.
//! All judged on the final DB state.
//!
//! The deck scaffold is copied from
//! tests/import_module_fingerprint_reuse.rs.

use qimu_core::module_model::VersionKind;
use qimu_core::page_ref_ops::PageRefAnchor;
use qimu_core::store::Store;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const EN_TEXT: &str =
    "This is an English slide describing the whole plan and the results in detail";
const ZH_TEXT: &str = "这一页是中文内容，介绍整体计划与结果说明，供填充页面使用";

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-p56-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn set_languages(store: &Store, names: &[&str]) {
    store
        .set_setting("languages", &serde_json::to_string(&names).unwrap())
        .unwrap();
}

/// (language, provenance) of every reference standing in one
/// version, read straight from the DB file.
fn landings(root: &Path, version_id: &str) -> Vec<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT l.language, r.provenance FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1
             ORDER BY l.language, r.position",
        )
        .unwrap();
    let rows = stmt
        .query_map(params![version_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

fn ref_provenance(root: &Path, reference_id: &str) -> String {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(
        "SELECT provenance FROM module_page_references WHERE id=?1",
        params![reference_id],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn schema_v11_carries_the_provenance_column() {
    let root = temp_root("schema");
    let store = Store::open(&root).unwrap();
    // v10 added the provenance column this test guards; v11
    // (line P5-5) only added the import index-failure table,
    // v12 (line P5-4) only the lazy pending-import tables,
    // v13 (line DF4) only the index note column, v14 (line
    // WJ) only the module_indexes seat column, v15 (line
    // WK) only the modules seat column, and v16 (line
    // XT-1) only the module trash table and the version
    // trash batch column, and v17 (line YC) only the
    // modules pinned in-use column, v18 (line YQ)
    // only the index export and lineage ledgers, and
    // v19 (line ZC) only the assembly ledgers, and
    // v20 only the version card name column, so the
    // version pin
    // follows the bumps and the provenance assertions below
    // stand as written.
    assert_eq!(qimu_core::module_model::SCHEMA_VERSION, 20);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let version: String = conn
        .query_row(
            "SELECT value FROM module_model_meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, "20");
    let failure_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='module_import_index_failures'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(failure_table, 1, "v11 carries the index-failure table");
    let mut stmt = conn.prepare("PRAGMA table_info(module_page_references)").unwrap();
    let cols = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let provenance = cols
        .iter()
        .find(|(name, _, _)| name == "provenance")
        .expect("module_page_references carries a provenance column");
    assert_eq!(provenance.1, 1, "provenance is NOT NULL");
    assert_eq!(
        provenance.2.as_deref(),
        Some("'auto'"),
        "rows written without a decision default to 'auto'"
    );
    drop(stmt);
    drop(conn);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_detection_landing_stamps_auto() {
    let root = temp_root("auto");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("检测模块", "").unwrap();
    // Default configured languages are zh/en/ja: the English
    // deck is detected and lands in the en group, stamped
    // 'auto' -- the import decided the landing.
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &version.id), vec![("en".to_string(), "auto".to_string())]);
    assert_eq!(store.list_module_pages(&version.id, "en").unwrap().len(), 1);

    // A Chinese deck earns no detection verdict and lands at
    // the default -- still an 'auto' (system) landing.
    let deck = deck_bytes_with_notes(&[(ZH_TEXT, None)]);
    let (version2, _) = store
        .import_module_pptx(&module.id, "zh.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &version2.id), vec![("zh".to_string(), "auto".to_string())]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_explicit_language_stamps_explicit() {
    let root = temp_root("explicit");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("显式模块", "").unwrap();
    // The caller names ja for an English-text deck: the
    // landing follows the caller, never the detector, and is
    // stamped 'explicit'.
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    let (version, _) = store
        .import_module_pptx(&module.id, "en.pptx", &deck, Some("ja"))
        .unwrap();
    assert_eq!(landings(&root, &version.id), vec![("ja".to_string(), "explicit".to_string())]);
    assert_eq!(store.list_module_pages(&version.id, "ja").unwrap().len(), 1);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_upgrades_a_stock_default_page_on_reimport() {
    let root = temp_root("upgrade");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // English is not configured yet: detection earns nothing
    // and the page lands at the default, stamped 'auto' --
    // the stock state the recheck heals.
    set_languages(&store, &["中文"]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v1.id), vec![("zh".to_string(), "auto".to_string())]);
    let page_id = store.list_module_pages(&v1.id, "zh").unwrap()[0].id.clone();

    // English joins the list; the same deck re-imports into
    // another module. The entity is fingerprint-known, every
    // standing reference is an 'auto' one in the default
    // group, and detection now names en: the NEW reference
    // lands in en. The first import's reference is not moved.
    set_languages(&store, &["中文", "英语", "日语"]);
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("en".to_string(), "auto".to_string())]);
    let landed = store.list_module_pages(&v2.id, "en").unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].id, page_id, "the upgrade reuses the same entity");
    assert_eq!(
        landings(&root, &v1.id),
        vec![("zh".to_string(), "auto".to_string())],
        "the recheck never rewrites an existing reference"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_never_overrides_an_explicit_standing() {
    let root = temp_root("explicit-stand");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // The page first stands at zh because a caller explicitly
    // imported it as zh.
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, Some("zh"))
        .unwrap();
    assert_eq!(landings(&root, &v1.id), vec![("zh".to_string(), "explicit".to_string())]);

    // Re-import without an explicit language: detection would
    // name en, but an explicit standing is a human decision --
    // the new reference follows the standing fact (zh), it is
    // not upgraded away from it. The new reference itself is
    // stamped 'auto': THIS import decided nothing by hand.
    let (v2, _) = store
        .import_module_pptx(&module_b.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("zh".to_string(), "auto".to_string())]);
    assert_eq!(store.list_module_pages(&v2.id, "zh").unwrap().len(), 1);
    assert!(store.list_module_pages(&v2.id, "en").unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recheck_follows_manual_facts_over_detection() {
    let root = temp_root("manual-facts");
    let mut store = Store::open(&root).unwrap();
    let module_a = store.create_module_record("模块甲", "").unwrap();
    let module_b = store.create_module_record("模块乙", "").unwrap();
    let module_c = store.create_module_record("模块丙", "").unwrap();
    let deck = deck_bytes_with_notes(&[(EN_TEXT, None)]);
    // Stock state: the English page stands at zh, auto.
    set_languages(&store, &["中文"]);
    let (v1, _) = store
        .import_module_pptx(&module_a.id, "en.pptx", &deck, None)
        .unwrap();
    let page_id = store.list_module_pages(&v1.id, "zh").unwrap()[0].id.clone();

    // A user then places the page into ja groups of two other
    // versions by hand: those references are 'manual'.
    for module in [&module_b, &module_c] {
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        let placed = store.reference_module_page(&draft.id, "ja", &page_id).unwrap();
        assert_eq!(placed.provenance, "manual");
    }

    // Re-import with en now configured and detectable: the
    // standing facts (two manual ja placements against one
    // auto zh) outrank detection -- the new reference lands
    // in ja, not in the detected en.
    set_languages(&store, &["中文", "英语", "日语"]);
    let module_d = store.create_module_record("模块丁", "").unwrap();
    let (v2, _) = store
        .import_module_pptx(&module_d.id, "en.pptx", &deck, None)
        .unwrap();
    assert_eq!(landings(&root, &v2.id), vec![("ja".to_string(), "auto".to_string())]);
    let landed = store.list_module_pages(&v2.id, "ja").unwrap();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].id, page_id);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn copy_and_move_stamp_manual_reorder_keeps_provenance() {
    let root = temp_root("ops");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("操作模块", "").unwrap();
    let v1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v3 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let a = store.append_module_page(&v1.id, "zh", "hash-a", "甲页", "").unwrap();
    let b = store.append_module_page(&v1.id, "zh", "hash-b", "乙页", "").unwrap();
    // Seed pages so the target versions have zh groups (and
    // the anchors below name real neighbours).
    let seed2 = store.append_module_page(&v2.id, "zh", "hash-d", "丁页", "").unwrap();
    let seed3 = store.append_module_page(&v3.id, "zh", "hash-c", "丙页", "").unwrap();

    // Copy A's reference into v2's zh group: the created
    // reference is a user gesture's product -- 'manual'.
    let g2 = store.page_ref_group_id(&v2.id, "zh").unwrap().unwrap();
    let copied = store
        .copy_page_refs(
            &[a.reference_id.clone()],
            &PageRefAnchor {
                group_id: g2,
                before_ref_id: Some(seed2.reference_id.clone()),
                after_ref_id: None,
            },
        )
        .unwrap();
    let copied_id = copied.inserted[0].reference_id.clone();
    assert_eq!(ref_provenance(&root, &copied_id), "manual");

    // Move that copy on into v3's zh group: the target
    // reference is likewise born 'manual'.
    let g3 = store.page_ref_group_id(&v3.id, "zh").unwrap().unwrap();
    let moved = store
        .move_page_refs(
            &[copied_id.clone()],
            &PageRefAnchor {
                group_id: g3,
                before_ref_id: Some(seed3.reference_id.clone()),
                after_ref_id: None,
            },
        )
        .unwrap();
    let moved_id = moved.inserted[0].reference_id.clone();
    assert_eq!(ref_provenance(&root, &moved_id), "manual");

    // Reorder changes positions only: provenance is not a
    // landing decision and stays exactly as it was.
    let before = ref_provenance(&root, &b.reference_id);
    store
        .reorder_page_refs(
            &a.group_id,
            &[b.reference_id.clone(), a.reference_id.clone()],
        )
        .unwrap();
    assert_eq!(ref_provenance(&root, &b.reference_id), before);
    assert_eq!(ref_provenance(&root, &a.reference_id), "explicit");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn snapshot_restore_preserves_a_manual_provenance() {
    let root = temp_root("snap");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("快照模块", "").unwrap();
    let v1 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let v2 = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let page = store.append_module_page(&v1.id, "zh", "hash-a", "甲页", "").unwrap();
    // A hand placement into v2's ja group: 'manual'.
    let placed = store.reference_module_page(&v2.id, "ja", &page.id).unwrap();
    assert_eq!(placed.provenance, "manual");

    let snap = store
        .snapshot_module_page_reference(&placed.reference_id)
        .unwrap()
        .unwrap();
    assert_eq!(snap.provenance, "manual");
    store.delete_module_page_reference(&placed.reference_id).unwrap();
    store.restore_module_page_references(&[snap]).unwrap();
    assert_eq!(
        ref_provenance(&root, &placed.reference_id),
        "manual",
        "an undo restore must not downgrade a manual reference to auto"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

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

/// One slide per entry: the slide's text plus, when present, its
/// speaker-notes paragraphs (each becomes one notes paragraph).
fn deck_bytes_with_notes(slides: &[(&str, Option<Vec<&str>>)]) -> Vec<u8> {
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
        if slides[i - 1].1.is_some() {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/notesSlides/notesSlide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
            ));
        }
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
    let pres = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst>{sld_ids}</p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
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
    for (i, (text, notes)) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        let mut slide_rels_owned: Vec<(String, String, String)> = vec![(
            "rId1".to_string(),
            "slideLayout".to_string(),
            "../slideLayouts/slideLayout1.xml".to_string(),
        )];
        if notes.is_some() {
            slide_rels_owned.push((
                "rId2".to_string(),
                "notesSlide".to_string(),
                format!("../notesSlides/notesSlide{idx}.xml"),
            ));
        }
        let slide_rels_refs: Vec<(&str, &str, &str)> = slide_rels_owned
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&slide_rels_refs).into_bytes(),
        ));
        if let Some(paras) = notes {
            let mut body = String::new();
            for para in paras {
                body.push_str(&format!("<a:p><a:r><a:t>{para}</a:t></a:r></a:p>"));
            }
            let notes_xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:notes xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder\"/><p:cNvSpPr/>\
                 <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
                 <p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:notes>"
            );
            parts.push((
                format!("ppt/notesSlides/notesSlide{idx}.xml"),
                notes_xml.into_bytes(),
            ));
        }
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
