//! Coverage for the DRAFT-route merge's provisional
//! reference handling (user ruling 2026-12-03, option A
//! + the visible-mark refinement): when a merge's
//! product is a draft in the surviving module, entries
//! pinned to the dissolved source's versions cannot be
//! re-pinned to a number that does not exist yet, so
//! at merge time they switch to FOLLOWING the target
//! module's newest published version of the same
//! language line and carry a persistent provisional
//! mark naming the draft they wait for. When that
//! draft formalizes, the waiting entries are re-pinned
//! to the formalized version (Locked, its number) and
//! the mark comes off; when the draft is deleted, the
//! mark comes off and the entries keep following. The
//! migration rides the merge's composite undo.
//!
//! Fixtures follow merge_rebind.rs: real imports of a
//! minimal synthetic deck, so every page is a genuine
//! entity with a stored package. NOTE: CI has no test
//! job — these assertions compile under check-rust but
//! only run locally.

use qimu_core::import::ImportBlockSpec;
use qimu_core::model::{EntryPolicy, Id, IndexEntry, ProvisionalWait};
use qimu_core::semver::SemVer;
use qimu_core::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-draftrebind-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

// ---------------------------------------------------------------------
// Minimal synthetic deck builder (stored-zip, the file-layer
// tests' pattern), parameterized by slide texts.
// ---------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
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

fn slide_xml(text: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
         <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sld>"
    )
}

fn deck_bytes(texts: &[&str]) -> Vec<u8> {
    let n = texts.len();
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
    for (i, text) in texts.iter().enumerate() {
        parts.push((
            format!("ppt/slides/slide{}.xml", i + 1),
            slide_xml(text).into_bytes(),
        ));
        parts.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
            rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")])
                .into_bytes(),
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

/// Import one deck as ONE unit holding all its slides
/// (one caller-supplied block), returning the created
/// unit's (unit_id, rendition_id, version_id).
fn import_one_unit(
    store: &Store,
    group_id: &str,
    filename: &str,
    texts: &[&str],
) -> (String, String, String) {
    let bytes = deck_bytes(texts);
    let outcome = store
        .import_blocks(
            filename,
            &bytes,
            None,
            group_id,
            "tester",
            Some(vec![ImportBlockSpec {
                name: "全稿".into(),
                pages: (0..texts.len()).collect(),
                form: None,
                lang: None,
            }]),
            Some("zh"),
            None,
            false,
        )
        .unwrap();
    assert_eq!(outcome.units.len(), 1, "one block must birth one unit");
    let u = &outcome.units[0];
    (
        u.unit_id.clone(),
        u.rendition_id.clone(),
        u.version_id.clone(),
    )
}

fn page_ids(ver: &qimu_core::store::VersionRec) -> Vec<String> {
    ver.pages.iter().map(|p| p.id.clone()).collect()
}


fn entry(
    unit_id: &str,
    rend_id: &str,
    lang: &str,
    policy: EntryPolicy,
    locked_semver: Option<&str>,
) -> IndexEntry {
    IndexEntry {
        unit_id: Id(unit_id.to_string()),
        rendition_id: Id(rend_id.to_string()),
        lang: lang.to_string(),
        policy,
        locked_semver: locked_semver.map(str::to_string),
        excerpt_slots: None,
        provisional: None,
    }
}

fn locked(unit_id: &str, rend_id: &str, lang: &str, version_id: &str, semver: &str) -> IndexEntry {
    entry(
        unit_id,
        rend_id,
        lang,
        EntryPolicy::Locked {
            version_id: Id(version_id.to_string()),
        },
        Some(semver),
    )
}

/// Insert a second PUBLISHED version (1.1.0) into the
/// target's rendition, holding another unit's pages —
/// so "follows the target's newest" is distinguishable
/// from "follows the target's first version".
fn add_second_version(
    store: &Store,
    tgt_rend_id: &str,
    pages_src: &qimu_core::store::VersionRec,
) -> qimu_core::store::VersionRec {
    let pkgs = store.version_page_packages(pages_src).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs)
        .unwrap()
        .to_bytes()
        .unwrap();
    store
        .insert_version_from_pages(
            tgt_rend_id,
            SemVer::new(1, 1, 0),
            pages_src.basis_revision,
            "tester",
            "",
            "normal",
            &pages_src.pages,
            &vec![String::new(); pages_src.pages.len()],
            &vec![String::new(); pages_src.pages.len()],
            Some(&frag),
        )
        .unwrap()
}

fn head_entries(store: &Store, index_id: &str) -> Vec<IndexEntry> {
    let head = store.branch_head(index_id, "main").unwrap().unwrap();
    store.get_commit(&head).unwrap().entries
}

/// Same-language merge into a draft: entries pinned to
/// the source (Locked and FollowLatest alike, across
/// two indexes and a saved assembly) switch to
/// following the TARGET's newest published version of
/// the line, marked with the born draft; formalizing
/// the draft re-pins every waiter to the formalized
/// version and takes the mark off.
#[test]
fn draft_merge_marks_provisional_and_formalize_repins() {
    let (_root, store) = temp_store("settle");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();
    // A second published version on the target, holding
    // a third unit's pages: the provisional follow must
    // land HERE (the newest), not on 1.0.0.
    let (_c_id, _cr, c_ver_id) =
        import_one_unit(&store, &group.id, "c.pptx", &["补页一", "补页二"]);
    let c_ver = store.get_version(&c_ver_id).unwrap();
    let tgt_v11 = add_second_version(&store, &tgt_rend_id, &c_ver);
    assert_eq!(tgt_v11.semver, "1.1.0");

    let e_locked = locked(&src_id, &src_rend_id, "zh", &src_ver.id, "1.0.0");
    let e_follow = entry(&src_id, &src_rend_id, "zh", EntryPolicy::FollowLatest, None);
    let e_control = locked(&tgt_id, &tgt_rend_id, "zh", &tgt_ver.id, "1.0.0");
    let index1 = store
        .create_index(
            "目录一",
            None,
            &group.id,
            "tester",
            "company",
            vec![e_locked.clone(), e_follow.clone(), e_control.clone()],
        )
        .unwrap();
    let index2 = store
        .create_index(
            "目录二",
            None,
            &group.id,
            "tester",
            "company",
            vec![e_locked.clone()],
        )
        .unwrap();
    let old_head1 = store.branch_head(&index1.id, "main").unwrap().unwrap();
    let asm_id = store
        .save_assembly("tester", "组装", &[e_locked.clone()])
        .unwrap();

    let (created, rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    let draft = created[0].clone();
    assert_eq!(draft.status, "draft");
    assert_eq!(page_ids(&draft), page_ids(&src_ver));
    assert!(store.get_unit(&src_id).is_err());

    // Four index records (two on index1, one on
    // index2, and one on the index the src import built
    // for its own deck — every import leaves an index
    // whose entries pin the imported versions, and that
    // entry stands on the dissolved source too, so the
    // no-dangling sweep takes it with the rest) and one
    // assembly record, all provisional on the born
    // draft, all following the target.
    assert_eq!(rebinds.index_entries.len(), 4, "{rebinds:?}");
    assert_eq!(rebinds.assembly_entries.len(), 1);
    let wait = ProvisionalWait {
        unit_id: Id(tgt_id.clone()),
        draft_id: Id(draft.id.clone()),
    };
    for rec in &rebinds.index_entries {
        assert_eq!(rec.new_entry.provisional.as_ref(), Some(&wait));
        assert!(matches!(rec.new_entry.policy, EntryPolicy::FollowLatest));
        assert_eq!(rec.new_entry.unit_id.0, tgt_id);
        assert_eq!(rec.new_entry.rendition_id.0, tgt_rend_id);
        assert_eq!(rec.new_entry.locked_semver, None);
    }
    assert_eq!(
        rebinds.assembly_entries[0].new_entry.provisional.as_ref(),
        Some(&wait)
    );
    // The fourth record belongs to the index the src
    // import built for its own deck: its entry pins the
    // dissolved source's version exactly like the
    // hand-made ones, so it is swept too — no pinned
    // entry may be left dangling on the dead module.
    let auto_idx = store
        .list_indexes(None)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "src")
        .expect("the src import built its own index");
    assert!(
        rebinds
            .index_entries
            .iter()
            .any(|r| r.index_id == auto_idx.id),
        "the import-built index's pinned entry is swept too"
    );

    // The head now follows the target's NEWEST (1.1.0);
    // the control entry never moved; the old commit
    // still holds the originals.
    let now1 = head_entries(&store, &index1.id);
    assert_eq!(now1[2], e_control);
    let resolved = store.resolve_entry_version(&now1[0]).unwrap().unwrap();
    assert_eq!(resolved.id, tgt_v11.id, "provisional follows the newest");
    let old_commit = store.get_commit(&old_head1).unwrap();
    assert_eq!(old_commit.entries[0], e_locked);

    // Formalize the draft: every waiter re-pins to the
    // formalized version, Locked with its number, mark
    // off — and resolves to the merged pages again.
    let published = store
        .publish_draft(&draft.id, None, "tester", Some("minor"), None)
        .unwrap();
    assert_eq!(published.status, "normal");
    for (index_id, positions) in [
        (&index1.id, 2usize),
        (&index2.id, 1usize),
        (&auto_idx.id, 1usize),
    ] {
        let entries = head_entries(&store, index_id);
        for e in &entries[..positions] {
            assert_eq!(e.provisional, None, "mark off after settle: {e:?}");
            assert!(
                matches!(&e.policy, EntryPolicy::Locked { version_id } if version_id.0 == published.id),
                "re-pinned to the formalized version: {e:?}"
            );
            assert_eq!(e.locked_semver.as_deref(), Some(published.semver.as_str()));
            let r = store.resolve_entry_version(e).unwrap().unwrap();
            assert_eq!(r.id, published.id);
            assert_eq!(page_ids(&r), page_ids(&src_ver));
        }
    }
    let asm_entries = store.assembly_entries(&asm_id).unwrap();
    assert_eq!(asm_entries[0].provisional, None);
    assert!(
        matches!(&asm_entries[0].policy, EntryPolicy::Locked { version_id } if version_id.0 == published.id)
    );
}

/// The merge's composite undo restores the entries
/// VERBATIM (original policy, original pin, no mark)
/// together with the source module; the redo
/// re-applies the provisional migration.
#[test]
fn draft_merge_undo_restores_entries_verbatim() {
    let (_root, store) = temp_store("undo");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页"]);
    let e_locked = locked(&src_id, &src_rend_id, "zh", &src_ver.id, "1.0.0");
    let e_follow = entry(&src_id, &src_rend_id, "zh", EntryPolicy::FollowLatest, None);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![e_locked.clone(), e_follow.clone()],
        )
        .unwrap();
    let old_head = store.branch_head(&index.id, "main").unwrap().unwrap();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    let new_head = store.branch_head(&index.id, "main").unwrap().unwrap();
    assert_ne!(new_head, old_head);
    assert!(
        head_entries(&store, &index.id)
            .iter()
            .all(|e| e.provisional.is_some())
    );

    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_new_draft(&snap, &created_snaps, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        old_head,
        "undo restores the pre-merge head"
    );
    assert_eq!(
        head_entries(&store, &index.id),
        vec![e_locked.clone(), e_follow.clone()],
        "entries restored verbatim, mark gone"
    );

    store
        .redo_merge_new_draft(&snap, &created_snaps, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        new_head,
        "redo re-applies the migration commit"
    );
    assert!(
        head_entries(&store, &index.id)
            .iter()
            .all(|e| e.provisional.is_some())
    );
}

/// Deleting the waited draft takes the mark off; the
/// entries stay following the target's newest version.
#[test]
fn draft_deleted_unmarks_and_keeps_following() {
    let (_root, store) = temp_store("del");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (_c_id, _cr, c_ver_id) =
        import_one_unit(&store, &group.id, "c.pptx", &["补页一", "补页二"]);
    let c_ver = store.get_version(&c_ver_id).unwrap();
    let tgt_v11 = add_second_version(&store, &tgt_rend_id, &c_ver);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![locked(&src_id, &src_rend_id, "zh", &src_ver.id, "1.0.0")],
        )
        .unwrap();

    let (created, _rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    let draft = created[0].clone();
    assert!(head_entries(&store, &index.id)[0].provisional.is_some());

    store.delete_version(&draft.id).unwrap();
    let entries = head_entries(&store, &index.id);
    assert_eq!(entries[0].provisional, None, "mark off when the draft dies");
    assert!(matches!(entries[0].policy, EntryPolicy::FollowLatest));
    assert_eq!(entries[0].unit_id.0, tgt_id);
    let resolved = store.resolve_entry_version(&entries[0]).unwrap().unwrap();
    assert_eq!(resolved.id, tgt_v11.id, "still following the target's newest");
}

/// The single-page merge lands in the target's working
/// draft: its entries wait on THAT row, and publishing
/// the working draft settles them the same way.
#[test]
fn page_merge_waits_on_working_draft_and_settles_on_publish() {
    let (_root, store) = temp_store("page");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["独页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![locked(&src_id, &src_rend_id, "zh", &src_ver.id, "1.0.0")],
        )
        .unwrap();

    let (landing, rebinds) = store
        .merge_unit_page_into(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(landing.status, "working");
    assert_eq!(landing.pages.len(), 3);
    // Two records: the hand-made index's entry and the
    // entry of the index the src import built for its
    // own deck — both pin the dissolved source's only
    // version, so the sweep takes both.
    assert_eq!(rebinds.index_entries.len(), 2);
    let entries = head_entries(&store, &index.id);
    let mark = entries[0].provisional.as_ref().expect("provisional mark");
    assert_eq!(mark.draft_id.0, landing.id);
    assert_eq!(mark.unit_id.0, tgt_id);
    // The import-built index's entry waits on the same
    // working draft.
    let auto_idx = store
        .list_indexes(None)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "src")
        .expect("the src import built its own index");
    let auto_entries = head_entries(&store, &auto_idx.id);
    let auto_mark = auto_entries[0]
        .provisional
        .as_ref()
        .expect("the import-built index waits too");
    assert_eq!(auto_mark.draft_id.0, landing.id);
    assert_eq!(auto_mark.unit_id.0, tgt_id);
    // Interim: resolves to the target's published head.
    let interim = store.resolve_entry_version(&entries[0]).unwrap().unwrap();
    assert_eq!(interim.semver, "1.0.0");
    assert_eq!(interim.rendition_id, landing.rendition_id);

    let published = store
        .publish_working_draft(&landing.id, "", "tester", Some("minor"), None)
        .unwrap();
    assert_eq!(published.status, "normal");
    let entries = head_entries(&store, &index.id);
    assert_eq!(entries[0].provisional, None);
    assert!(
        matches!(&entries[0].policy, EntryPolicy::Locked { version_id } if version_id.0 == published.id)
    );
    let resolved = store.resolve_entry_version(&entries[0]).unwrap().unwrap();
    assert_eq!(resolved.id, published.id);
    assert_eq!(resolved.pages.len(), 3);
    assert!(resolved.pages.iter().any(|p| p.id == src_ver.pages[0].id));
    // The import-built index's waiter settled with it:
    // mark off, re-pinned to the published version.
    let auto_entries = head_entries(&store, &auto_idx.id);
    assert_eq!(auto_entries[0].provisional, None);
    assert!(
        matches!(&auto_entries[0].policy, EntryPolicy::Locked { version_id } if version_id.0 == published.id)
    );
}
