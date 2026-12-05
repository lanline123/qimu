//! Coverage for the merge's reference migration under
//! the MERGE MODEL of user ruling 2026-12-05
//! 01:25/01:29/01:32 (this file's previous form covered
//! the retired absorb route's re-pins): references
//! follow IDENTITY — the source's version rows MOVE
//! into the survivor, so an entry locked to a source
//! version keeps locking THAT version (only its unit /
//! rendition pointers follow the row's move), a
//! follow-latest entry converts to locking the draft
//! its line's head became, and showroom pins — which
//! name version ids only — are never migrated at all.
//! The migration rides the merge's composite undo: one
//! Ctrl+Z rolls it back with the merge, the redo
//! re-applies it.
//!
//! Fixtures follow merge_into_target.rs: real imports
//! of a minimal synthetic deck, so every page is a
//! genuine entity with a stored package.

use qimu_core::import::ImportBlockSpec;
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::semver::SemVer;
use qimu_core::store::{LangSwitchItem, Store};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-mergerebind-{tag}-{}-{stamp}",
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

/// An English source merged into a Chinese target:
/// every reference pinned to the source version —
/// a Locked index entry, a follow-latest index entry,
/// a saved-assembly entry, a pending showroom pin —
/// follows the MOVED row into the survivor, the index
/// migration lands as a new commit, and the merge's
/// one undo / redo rolls the migration back
/// and forth with the merge itself.
#[test]
fn merge_repoints_entries_by_identity_and_undo_redo_roll_them() {
    // Was: absorb_rebinds_references_and_undo_redo_roll_
    // them — the absorb route BORN a new version in the
    // survivor and re-pinned every reference to the born
    // row (showroom pins included). The merge model
    // MOVES the source row: entries keep locking the
    // same version id, pins are not migrated
    // at all (they name version ids, which survive),
    // and — since the simple case was retired (user
    // ruling 2026-12-05 15:45) — the row lands as a
    // DRAFT and the locked entry's substitution anchor
    // keeps the row's OWN number: no pair shares a
    // number anymore, because no pair is bound.
    let (_root, store) = temp_store("rebind");
    let group = store.create_group("G").unwrap();
    // Source B: English, v1.0.0, two pages.
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Alpha one", "Alpha two"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    assert_eq!(src_ver.semver, "1.0.0");
    // Target A: Chinese, two pages — renumbered so the
    // same-number rule is observable.
    let (tgt_id, tgt_rend_id, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    store
        .renumber_version(&tgt_ver_id, SemVer::new(2, 0, 0))
        .unwrap();
    let tgt_ver = store.get_version(&tgt_ver_id).unwrap();
    assert_eq!(tgt_ver.semver, "2.0.0");

    // References pinned to the source version.
    let e_locked = locked(&src_id, &src_rend_id, "en", &src_ver.id, "1.0.0");
    let e_follow = entry(
        &src_id,
        &src_rend_id,
        "en",
        EntryPolicy::FollowLatest,
        None,
    );
    let e_control = locked(&tgt_id, &tgt_rend_id, "zh", &tgt_ver.id, "1.0.0");
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![e_locked.clone(), e_follow.clone(), e_control.clone()],
        )
        .unwrap();
    let old_head = store.branch_head(&index.id, "main").unwrap().unwrap();
    let asm_id = store
        .save_assembly("tester", "组装", &[e_locked.clone()])
        .unwrap();
    let item = store
        .insert_showroom(
            "演示",
            "",
            Some(&index.id),
            Some(&old_head),
            "tester",
            "pending",
            None,
            "org_public",
        )
        .unwrap();
    store
        .set_showroom_pins(&item.id, &old_head, &[src_ver.id.clone()])
        .unwrap();

    let snap = store.snapshot_unit(&src_id).unwrap();
    let (created, created_rends, rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    let bound = created[0].clone();
    // Identity: the "created" row IS the source version.
    assert_eq!(bound.id, src_ver.id);
    assert_eq!(bound.status, "draft", "the moved row lands as a draft");
    assert!(
        bound.semver.is_empty(),
        "no shared number: the draft carries none (the target keeps its 2.0.0)"
    );
    assert_eq!(bound.lang, "en");
    let bound_rend = store.get_rendition(&bound.rendition_id).unwrap();
    assert_eq!(bound_rend.unit_id, tgt_id);
    assert!(
        store.list_page_bindings(&tgt_id).unwrap().is_empty(),
        "the merge wrote no page bindings"
    );

    // The rebind records: two index entries (positions
    // 0 and 1 — the control entry on the target does not
    // move), one assembly entry, NO showroom pin (pins
    // name version ids and follow by construction).
    let idx_recs: Vec<_> = rebinds
        .index_entries
        .iter()
        .filter(|r| r.index_id == index.id)
        .collect();
    assert_eq!(idx_recs.len(), 2, "both source entries migrate: {rebinds:?}");
    let rec0 = idx_recs.iter().find(|r| r.position == 0).unwrap();
    assert_eq!(rec0.branch, "main");
    assert_eq!(rec0.old_head, old_head);
    assert_ne!(rec0.new_commit, old_head);
    assert_eq!(rec0.old_entry, e_locked);
    assert_eq!(rec0.new_entry.unit_id.0, tgt_id);
    assert_eq!(rec0.new_entry.rendition_id.0, bound.rendition_id);
    assert!(matches!(
        &rec0.new_entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
    ));
    assert_eq!(
        rec0.new_entry.locked_semver.as_deref(),
        Some("1.0.0"),
        "the substitution anchor keeps the row's own number — no pair, no shared number"
    );
    let rec1 = idx_recs.iter().find(|r| r.position == 1).unwrap();
    assert_eq!(rec1.new_commit, rec0.new_commit, "one migration commit per branch head");
    assert_eq!(rec1.new_entry.unit_id.0, tgt_id);
    assert_eq!(rec1.new_entry.rendition_id.0, bound.rendition_id);
    assert!(
        matches!(
            &rec1.new_entry.policy,
            EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
        ),
        "a follow-latest entry converts to locking the draft its line's head became"
    );
    assert_eq!(rec1.new_entry.locked_semver.as_deref(), Some("1.0.0"));
    assert!(
        idx_recs.iter().all(|r| r.position != 2),
        "the control entry on the target never migrates"
    );
    assert_eq!(rebinds.assembly_entries.len(), 1);
    let arec = &rebinds.assembly_entries[0];
    assert_eq!(arec.assembly_id, asm_id);
    assert!(matches!(
        &arec.new_entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
    ));
    assert!(
        rebinds.showroom_pins.is_empty(),
        "pins name version ids only — nothing migrates them"
    );

    // The branch head moved to the migration commit;
    // the old head's commit still holds the old entries
    // (history is never rewritten).
    let head_now = store.branch_head(&index.id, "main").unwrap().unwrap();
    assert_eq!(head_now, rec0.new_commit);
    let new_commit = store.get_commit(&head_now).unwrap();
    assert_eq!(new_commit.entries[0], rec0.new_entry);
    assert_eq!(new_commit.entries[1], rec1.new_entry);
    assert_eq!(new_commit.entries[2], e_control);
    let old_commit = store.get_commit(&old_head).unwrap();
    assert_eq!(old_commit.entries[0], e_locked);
    // The migrated entries resolve to the moved version
    // in the surviving module — the draft it became.
    let resolved = store
        .resolve_entry_version(&new_commit.entries[0])
        .unwrap()
        .unwrap();
    assert_eq!(resolved.id, src_ver.id);
    assert_eq!(resolved.status, "draft");
    let resolved_follow = store
        .resolve_entry_version(&new_commit.entries[1])
        .unwrap()
        .unwrap();
    assert_eq!(resolved_follow.id, src_ver.id);
    assert_eq!(resolved_follow.status, "draft");
    // Assembly still names the same version id; the pin
    // never moved either.
    let asm_entries = store.assembly_entries(&asm_id).unwrap();
    assert!(matches!(
        &asm_entries[0].policy,
        EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
    ));
    assert_eq!(store.showroom_pins(&item.id).unwrap(), vec![src_ver.id.clone()]);

    // Language switching does NOT run through the
    // pair: the merge wrote no bindings, so the moved
    // draft and the target's Chinese version are not
    // counterparts — switching either one to the
    // other's language reports the counterpart
    // missing. (Binding them afterwards is a separate,
    // explicit act.)
    let out = store.lang_switch_resolve(
        &[LangSwitchItem {
            version_id: bound.id.clone(),
            pages: None,
            follow_latest: false,
        }],
        "zh",
    );
    assert_eq!(
        out.entries[0].state, "missing",
        "an unbound draft switches as unbound: {:?}",
        out.entries[0]
    );
    let back = store.lang_switch_resolve(
        &[LangSwitchItem {
            version_id: tgt_ver.id.clone(),
            pages: None,
            follow_latest: false,
        }],
        "en",
    );
    assert_eq!(back.entries[0].state, "missing");

    // One undo rolls the whole gesture back: source
    // resurrected, branch head back on the pre-merge
    // commit, assembly naming the source again — the pin
    // never moved at any point.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_into_target(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        old_head
    );
    let head_entries = store.get_commit(&old_head).unwrap().entries;
    assert_eq!(head_entries[0], e_locked);
    let resolved_back = store
        .resolve_entry_version(&head_entries[0])
        .unwrap()
        .unwrap();
    assert_eq!(resolved_back.id, src_ver.id);
    let asm_back = store.assembly_entries(&asm_id).unwrap();
    assert_eq!(asm_back[0], e_locked);
    assert_eq!(
        store.showroom_pins(&item.id).unwrap(),
        vec![src_ver.id.clone()]
    );

    // Redo re-points everything at the survivor again.
    store
        .redo_merge_into_target(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        rec0.new_commit
    );
    assert_eq!(store.showroom_pins(&item.id).unwrap(), vec![src_ver.id.clone()]);
    let asm_fwd = store.assembly_entries(&asm_id).unwrap();
    assert!(matches!(
        &asm_fwd[0].policy,
        EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
    ));
}

/// Entries follow the moved draft by identity (user
/// ruling 2026-12-05 01:32). Was:
/// draft_route_reanchors_entries_with_provisional_mark
/// — entries were re-anchored to follow the target and
/// marked with the draft they waited for, resolving in
/// the interim to the target's published version. The
/// provisional mechanism is retired: a same-language
/// source's row becomes a draft of the target, and the
/// entries pin THAT draft (locked entries keep their
/// pin; a follow-latest entry converts to locking the
/// head's draft), presenting the draft itself.
#[test]
fn entries_follow_the_moved_draft_by_identity() {
    let (_root, store) = temp_store("draftscope");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, tgt_rend_id, _tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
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
    let (created, created_rends, rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 1);
    let draft = created[0].clone();
    // Identity: the draft IS the source version's row.
    assert_eq!(draft.id, src_ver.id);
    assert_eq!(draft.status, "draft");
    assert_eq!(draft.semver, "", "a draft carries no number");
    assert_eq!(draft.rendition_id, tgt_rend_id);
    assert!(created_rends.is_empty());
    assert!(store.get_unit(&src_id).is_err());

    // Both entries migrated in ONE commit, by identity:
    // both end up locking the moved draft, in the
    // target, with NO provisional mark anywhere.
    let head_now = store.branch_head(&index.id, "main").unwrap().unwrap();
    assert_ne!(head_now, old_head);
    let idx_recs: Vec<_> = rebinds
        .index_entries
        .iter()
        .filter(|r| r.index_id == index.id)
        .collect();
    assert_eq!(idx_recs.len(), 2, "both entries migrate: {rebinds:?}");
    let rec0 = idx_recs.iter().find(|r| r.position == 0).unwrap();
    let rec1 = idx_recs.iter().find(|r| r.position == 1).unwrap();
    for (rec, old) in [(rec0, &e_locked), (rec1, &e_follow)] {
        assert_eq!(rec.old_head, old_head);
        assert_eq!(rec.new_commit, head_now, "one migration commit per branch head");
        assert_eq!(rec.old_entry, *old);
        assert_eq!(rec.new_entry.unit_id.0, tgt_id);
        assert_eq!(rec.new_entry.rendition_id.0, tgt_rend_id);
        assert!(matches!(
            &rec.new_entry.policy,
            EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id
        ));
        assert_eq!(rec.new_entry.provisional, None, "no provisional marks anymore");
    }
    // The locked entry keeps its substitution anchor;
    // the follow-latest entry's anchor becomes the head
    // version's pre-merge number.
    assert_eq!(rec0.new_entry.locked_semver.as_deref(), Some("1.0.0"));
    assert_eq!(rec1.new_entry.locked_semver.as_deref(), Some("1.0.0"));
    assert!(rebinds.assembly_entries.is_empty());
    assert!(rebinds.showroom_pins.is_empty());

    // The head carries the migrated entries; the old
    // commit still holds the originals (history is
    // never rewritten); resolution presents the DRAFT
    // itself (the old model presented the target's
    // published version in the interim).
    let now = store.get_commit(&head_now).unwrap().entries;
    assert_eq!(now[0], rec0.new_entry);
    assert_eq!(now[1], rec1.new_entry);
    let old_commit = store.get_commit(&old_head).unwrap();
    assert_eq!(old_commit.entries, vec![e_locked.clone(), e_follow.clone()]);
    let resolved = store.resolve_entry_version(&now[0]).unwrap().unwrap();
    assert_eq!(resolved.id, draft.id);
    assert_eq!(resolved.status, "draft");

    // One undo rolls the migration back with the
    // merge: source resurrected, head back on the
    // pre-merge commit, entries verbatim. Redo
    // re-applies both.
    let created_snaps: Vec<_> = created
        .iter()
        .map(|v| store.snapshot_version_row(&v.id).unwrap())
        .collect();
    store
        .undo_merge_into_target(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_ok());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        old_head
    );
    assert_eq!(
        store.get_commit(&old_head).unwrap().entries,
        vec![e_locked.clone(), e_follow.clone()]
    );
    store
        .redo_merge_into_target(&snap, &created_snaps, &created_rends, &rebinds)
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    assert_eq!(
        store.branch_head(&index.id, "main").unwrap().unwrap(),
        head_now
    );
}

/// An entry locked to an OLDER version of the source
/// line migrates by identity too. Was:
/// locked_to_older_version_of_absorbed_line_is_not_
/// migrated — the old absorb route carried only the
/// line's head, so an older pin had no born counterpart
/// and was fenced out. The new model moves EVERY
/// version, so the fence is gone: this test now pins
/// the opposite outcome on purpose.
#[test]
fn locked_to_older_version_migrates_by_identity_too() {
    let (_root, store) = temp_store("olderpin");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, v1_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Alpha one", "Alpha two"]);
    let v1 = store.get_version(&v1_id).unwrap();
    let v1 = store.set_version_language(&v1.id, "en").unwrap();
    assert_eq!(v1.semver, "1.0.0");
    // A second published version heads the line now.
    let pkgs = store.version_page_packages(&v1).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs).unwrap().to_bytes().unwrap();
    let v2 = store
        .insert_version_from_pages(
            &src_rend_id,
            SemVer::new(2, 0, 0),
            v1.basis_revision,
            "tester",
            "",
            "normal",
            &v1.pages,
            &vec![String::new(); 2],
            &vec![String::new(); 2],
            Some(&frag),
        )
        .unwrap();
    let v2 = store.set_version_language(&v2.id, "en").unwrap();
    assert_eq!(v2.semver, "2.0.0");
    assert_eq!(v2.lang, "en");
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![
                locked(&src_id, &src_rend_id, "en", &v1.id, "1.0.0"),
                locked(&src_id, &src_rend_id, "en", &v2.id, "2.0.0"),
            ],
        )
        .unwrap();

    let (created, _created_rends, rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    // Two versions on the source: both
    // rows became drafts of the target, by identity.
    assert_eq!(created.len(), 2);
    assert!(created.iter().all(|v| v.status == "draft"));
    let idx_recs: Vec<_> = rebinds
        .index_entries
        .iter()
        .filter(|r| r.index_id == index.id)
        .collect();
    assert_eq!(idx_recs.len(), 2, "both pins migrate by identity: {rebinds:?}");
    let rec_old = idx_recs.iter().find(|r| r.position == 0).unwrap();
    assert!(matches!(
        &rec_old.new_entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == v1.id
    ));
    assert_eq!(rec_old.new_entry.locked_semver.as_deref(), Some("1.0.0"));
    let rec_head = idx_recs.iter().find(|r| r.position == 1).unwrap();
    assert!(matches!(
        &rec_head.new_entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == v2.id
    ));
    assert_eq!(rec_head.new_entry.locked_semver.as_deref(), Some("2.0.0"));
    // Both entries resolve to the drafts they pin.
    let head = store
        .branch_head(&index.id, "main")
        .unwrap()
        .unwrap();
    let entries = store.get_commit(&head).unwrap().entries;
    for (pos, want) in [(0usize, &v1.id), (1usize, &v2.id)] {
        let resolved = store
            .resolve_entry_version(&entries[pos])
            .unwrap()
            .unwrap();
        assert_eq!(resolved.id, *want);
        assert_eq!(resolved.status, "draft");
    }
}
