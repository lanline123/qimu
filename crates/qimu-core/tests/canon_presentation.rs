//! Line VP: the canonical presentation object, its fetch
//! bundle and its landing — the member-side distribution
//! channel's core half (plan VG, prerequisite P0).
//!
//! Acceptance:
//! - a published item's anchor reads through the unified
//!   resolution chain into the entry/page sequence the
//!   #20.1.3 published face presents (pin board first);
//! - the fetch bundle speaks format 2: the presentation's
//!   modules, the resolved formal versions carrying exactly
//!   the language groups the presentation presents, page
//!   bytes keyed by their SHA-256;
//! - landing the bundle into a fresh store mints local
//!   canonical stock presenting the SAME sequence (same
//!   fingerprints, same formal numbers, policies carried),
//!   reusing page entities by fingerprint on a repeat
//!   landing, and a tampered bundle lands nothing.

use qimu_core::canon_presentation::CanonPresentation;
use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::Store;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-vp-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Import one deck into a fresh module of `store`; returns
/// (module_id, formal version id) — imports are born formal.
fn import_module(store: &mut Store, name: &str, deck: &[u8]) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let opened = store.open_module_import(deck, Some("zh"), "deck").unwrap();
    let (version, _) = store.commit_module_import(&module.id, &opened, deck).unwrap();
    assert_eq!(version.kind, VersionKind::Formal);
    (module.id, version.id)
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

struct Source {
    store: Store,
    index_id: String,
    commit_id: String,
    item_id: String,
    version_a: String,
    version_b: String,
}

/// Two modules (A: two zh pages, the first carrying speaker
/// notes; B: one zh page), one index presenting
/// [A latest, A fixed, B fixed], published live.
fn seed_source(tag: &str) -> Source {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    let deck_a = deck_bytes_with_notes(&[
        ("甲页", Some(vec!["讲稿甲"])),
        ("乙页", None),
    ]);
    let (module_a, version_a) = import_module(&mut store, "模块甲", &deck_a);
    let deck_b = deck_bytes_with_notes(&[("丙页", None)]);
    let (module_b, version_b) = import_module(&mut store, "模块乙", &deck_b);
    let index = store
        .create_module_index_in_group("源索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(&version_a, &module_a, "latest", "e-a-latest"),
        entry(&version_a, &module_a, "locked", "e-a-fixed"),
        entry(&version_b, &module_b, "locked", "e-b-fixed"),
    ];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit_id).unwrap();
    let item = store
        .insert_showroom_canonical(
            "演示甲",
            "",
            &index.id,
            &commit_id,
            "user-1",
            "live",
            None,
            "dept",
        )
        .unwrap();
    Source {
        store,
        index_id: index.id,
        commit_id,
        item_id: item.id,
        version_a,
        version_b,
    }
}

fn fingerprint_sequence(p: &CanonPresentation) -> Vec<String> {
    p.page_sequence()
        .into_iter()
        .map(|(_, page)| page.fingerprint.clone())
        .collect()
}

#[test]
fn presentation_reads_the_published_sequence_through_the_chain() {
    let src = seed_source("read");
    let p = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(p.index_name, "源索引");
    assert_eq!(p.entries.len(), 3);
    assert!(p.entries[0].follow_latest);
    assert!(!p.entries[1].follow_latest);
    assert_eq!(p.entries[0].module_name, "模块甲");
    assert_eq!(p.entries[0].version_id, src.version_a);
    assert_eq!(p.entries[2].version_id, src.version_b);
    assert!(p.entries[0].version_number.is_some());
    // A presents twice (latest + fixed on the same version),
    // B once: 2 + 2 + 1 pages.
    assert_eq!(p.page_count(), 5);
    assert_eq!(p.languages(), vec!["zh".to_string()]);
    let titles: Vec<&str> = p
        .page_sequence()
        .into_iter()
        .map(|(_, page)| page.title.as_str())
        .collect();
    assert_eq!(titles, vec!["甲页", "乙页", "甲页", "乙页", "丙页"]);
    assert!(p.entries[0].pages[0].notes_text.contains("讲稿甲"));
    assert!(!p.entries[0].pages[0].fingerprint.is_empty());
    let _ = src.item_id;
}

#[test]
fn fetch_bundle_speaks_format2_with_presented_groups_only() {
    let src = seed_source("fetch");
    let (manifest, files) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(manifest.format, 2);
    assert_eq!(manifest.index_name, "源索引");
    assert_eq!(manifest.modules.len(), 2);
    // Two distinct resolved versions; A's version is built
    // once although two entries present it.
    assert_eq!(manifest.versions.len(), 2);
    let va = manifest
        .versions
        .iter()
        .find(|v| v.id == src.version_a)
        .unwrap();
    assert_eq!(va.groups.len(), 1);
    assert_eq!(va.groups[0].language, "zh");
    assert_eq!(va.groups[0].pages.len(), 2);
    assert_eq!(manifest.commit.entries.len(), 3);
    // Three distinct pages travel, each keyed by the SHA-256
    // of its bytes.
    assert_eq!(files.len(), 3);
    for (hash, bytes) in &files {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(bytes);
        assert_eq!(&format!("{:x}", h.finalize()), hash);
    }
}

#[test]
fn landing_mints_local_stock_presenting_the_same_sequence() {
    let src = seed_source("land");
    let source_p = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let (manifest, files_vec) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let files: HashMap<String, Vec<u8>> = files_vec.into_iter().collect();

    let target_root = temp_root("land-target");
    let mut target = Store::open(&target_root).unwrap();
    let group = target.create_group("落地组").unwrap();
    let landing = target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .unwrap();
    assert_ne!(landing.index_id, src.index_id);
    assert_eq!(landing.module_ids.len(), 2);
    assert_eq!(landing.version_ids.len(), 2);

    // The landed index presents the same sequence: same
    // fingerprints in the same order, same formal numbers,
    // policies carried (latest stays latest, fixed stays
    // fixed).
    let landed_p = target
        .read_canon_presentation(&landing.index_id, Some(&landing.commit_id), Some("zh"))
        .unwrap();
    assert_eq!(landed_p.index_name, "源索引");
    assert_eq!(landed_p.entries.len(), 3);
    assert_eq!(
        fingerprint_sequence(&landed_p),
        fingerprint_sequence(&source_p)
    );
    for (landed, source) in landed_p.entries.iter().zip(source_p.entries.iter()) {
        assert_eq!(landed.version_number, source.version_number);
        assert_eq!(landed.follow_latest, source.follow_latest);
        assert_eq!(landed.module_name, source.module_name);
        // Landed identities are the target's own.
        assert_ne!(landed.version_id, source.version_id);
    }

    // A repeat landing mints fresh modules/index again (a
    // landing is a copy, not a sync), but the page ENTITIES
    // are reused by fingerprint — no new module_pages rows.
    let conn = Connection::open(target_root.join("qimu.db")).unwrap();
    let pages_before = count(&conn, "module_pages");
    let modules_before = count(&conn, "modules");
    let landing2 = target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .unwrap();
    assert_ne!(landing2.index_id, landing.index_id);
    assert_eq!(count(&conn, "module_pages"), pages_before);
    assert_eq!(count(&conn, "modules"), modules_before + 2);
}

#[test]
fn copy_presentation_clones_the_entry_sequence_by_reference() {
    let mut src = seed_source("copy");
    let before = src
        .store
        .read_canon_presentation(&src.index_id, Some(&src.commit_id), None)
        .unwrap();
    let (new_index, new_commit) = src
        .store
        .copy_canon_presentation(
            &src.index_id,
            Some(&src.commit_id),
            "演示甲 副本",
            "g1",
            "tester",
        )
        .unwrap();
    assert_ne!(new_index, src.index_id);
    assert_ne!(new_commit, src.commit_id);
    let copied = src
        .store
        .read_canon_presentation(&new_index, Some(&new_commit), None)
        .unwrap();
    assert_eq!(copied.index_name, "演示甲 副本");
    // The copy presents the identical page sequence and keeps
    // every entry's policy and follow-latest posture.
    assert_eq!(
        fingerprint_sequence(&copied),
        fingerprint_sequence(&before)
    );
    assert_eq!(copied.entries.len(), before.entries.len());
    for (source, copy) in before.entries.iter().zip(copied.entries.iter()) {
        // References only: the same module and version
        // identities — no module, version or page was minted.
        assert_eq!(copy.module_id, source.module_id);
        assert_eq!(copy.version_id, source.version_id);
        assert_eq!(copy.policy_json, source.policy_json);
        assert_eq!(copy.follow_latest, source.follow_latest);
        // But the entries themselves are new: fresh stable IDs.
        assert_ne!(copy.entry_id, source.entry_id);
        assert!(!copy.entry_id.is_empty());
    }
    // An anchor with no entries has nothing to copy.
    let empty = src
        .store
        .create_module_index_in_group("空索引", "g1", "")
        .unwrap();
    assert!(src
        .store
        .copy_canon_presentation(&empty.id, None, "空副本", "g1", "tester")
        .is_err());
}

#[test]
fn tampered_bundle_lands_nothing() {
    let src = seed_source("tamper");
    let (manifest, files_vec) = src
        .store
        .build_canon_presentation_fetch(&src.index_id, Some(&src.commit_id), Some("zh"))
        .unwrap();
    let mut files: HashMap<String, Vec<u8>> = files_vec.into_iter().collect();
    // Corrupt one file's bytes: its hash no longer matches
    // the manifest's declaration.
    let key = files.keys().next().unwrap().clone();
    files.get_mut(&key).unwrap().push(0xFF);

    let target_root = temp_root("tamper-target");
    let target = Store::open(&target_root).unwrap();
    let group = target.create_group("落地组").unwrap();
    let conn = Connection::open(target_root.join("qimu.db")).unwrap();
    let indexes_before = count(&conn, "module_indexes");
    assert!(target
        .land_canon_presentation(&manifest, &files, &group.id, "tester")
        .is_err());
    assert_eq!(count(&conn, "module_indexes"), indexes_before);
    assert_eq!(count(&conn, "modules"), 0);
}
// ---------------------------------------------------------------------
// Deck scaffold (copied from tests/showroom_paste_canonical.rs, itself
// copied from tests/import_module_notes.rs).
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
