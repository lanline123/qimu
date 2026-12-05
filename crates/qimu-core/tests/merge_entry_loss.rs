//! Regression coverage for the merge-entry-loss fix
//! (user report 2026-12-05 11:42, diagnoses in
//! qimu-mergeentry-loss/DIAGNOSIS{,2}.md): a
//! follow-latest index entry standing on a source
//! rendition OTHER than the moved live row's own
//! could miss every conversion arm of
//! `merge_unit_into_target`'s entry rewrite — the
//! rewrite left it standing, the source dissolved
//! under it, and the entry resolved to nothing (the
//! card rendered as an empty "no version" placeholder
//! — the entry looked deleted). The first tests below
//! were born as the SIMPLE case's entry matrix (the
//! retired direct bind built no entry coverage at
//! first); since the simple case was retired (user
//! ruling 2026-12-05 15:45) they assert the same
//! survival under the one draft road.
//!
//! The fix under test:
//! * a follow whose anchor language has no line head
//!   on its rendition falls back to the rendition's
//!   own (language-blind) head, pinned like a hit;
//! * a follow whose rendition has no head at all
//!   relocates — still following — with its rendition
//!   when the rendition is re-homed whole, or to the
//!   single destination rendition its rows landed in;
//! * whatever still cannot be placed trips the merge
//!   exit invariant (`assert_entries_clear_of_unit`,
//!   shared with the two dormant merge routes): the
//!   whole merge errors and rolls back, the source is
//!   NOT dissolved.
//!
//! Fixtures follow merge_into_target.rs: real imports
//! of a minimal synthetic deck.

use qimu_core::import::ImportBlockSpec;
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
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
        "qimu-entryloss-{tag}-{}-{stamp}",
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

fn head_entries(store: &Store, index_id: &str) -> Vec<IndexEntry> {
    let head = store.branch_head(index_id, "main").unwrap().unwrap();
    store.get_commit(&head).unwrap().entries
}

/// Insert a published version of `pages_src`'s pages
/// into `rend_id` at `semver` (the other test files'
/// pattern).
fn insert_version(
    store: &Store,
    rend_id: &str,
    semver: SemVer,
    pages_src: &qimu_core::store::VersionRec,
) -> qimu_core::store::VersionRec {
    let pkgs = store.version_page_packages(pages_src).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs)
        .unwrap()
        .to_bytes()
        .unwrap();
    store
        .insert_version_from_pages(
            rend_id,
            semver,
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

/// Insert a CLOSED (recalled) row of one of
/// `pages_src`'s pages into `rend_id`: the row keeps
/// its number and status through a merge, counts as
/// neither live nor a line head, and is the raw
/// material of the second-rendition shapes below.
/// Callers pass a module-unique number (numbering is
/// module-unique since the 2026-12-05 model; the
/// source line already holds 1.0.0 in these fixtures).
fn insert_closed(
    store: &Store,
    rend_id: &str,
    semver: SemVer,
    pages_src: &qimu_core::store::VersionRec,
    page: usize,
) -> qimu_core::store::VersionRec {
    let pkgs = store.version_page_packages(pages_src).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[page..page + 1])
        .unwrap()
        .to_bytes()
        .unwrap();
    store
        .insert_version_from_pages(
            rend_id,
            semver,
            pages_src.basis_revision,
            "tester",
            "",
            "recalled",
            &pages_src.pages[page..page + 1],
            &vec![String::new(); 1],
            &vec![String::new(); 1],
            Some(&frag),
        )
        .unwrap()
}

/// The canonical entry matrix for the 1x1 shape (the
/// coverage the retired direct bind never had, kept
/// under the one road): entries standing on the moved
/// row's own rendition — one locked, one following —
/// both land on the moved DRAFT row in the target and
/// resolve to it; the follow converts to a pin on the
/// draft its line's head became, exactly like every
/// other shape.
#[test]
fn entries_on_the_moved_rendition_resolve_to_the_draft() {
    let (_root, store) = temp_store("onbound");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Source one", "Source two"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    let (tgt_id, _tr, tgt_ver_id) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    // The target's own distinct number: under the
    // retired bind the locked entry's anchor took THIS
    // number (the pair's shared number). It must not
    // anymore — there is no pair.
    store
        .renumber_version(&tgt_ver_id, SemVer::new(2, 0, 0))
        .unwrap();
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![
                locked(&src_id, &src_rend_id, "en", &src_ver.id, &src_ver.semver),
                entry(&src_id, &src_rend_id, "en", EntryPolicy::FollowLatest, None),
            ],
        )
        .unwrap();

    let (_created, created_rends, _rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created_rends.len(), 1);
    let entries = head_entries(&store, &index.id);
    assert_eq!(entries.len(), 2);
    // Locked: follows the row by identity; its anchor
    // keeps the row's OWN number (a merge rewrites no
    // anchors now).
    assert_eq!(entries[0].unit_id.0, tgt_id);
    assert_eq!(entries[0].rendition_id.0, created_rends[0].id);
    assert_eq!(
        entries[0].locked_semver.as_deref(),
        Some(src_ver.semver.as_str())
    );
    let r0 = store
        .resolve_entry_version(&entries[0])
        .unwrap()
        .expect("the locked entry must resolve after the merge");
    assert_eq!(r0.id, src_ver.id);
    assert_eq!(
        r0.status, "draft",
        "the entry presents the draft the row became (the face badges 草稿 off this status)"
    );
    // FollowLatest: converts to locking the draft its
    // line's head became and resolves to it.
    assert!(
        matches!(&entries[1].policy, EntryPolicy::Locked { version_id } if version_id.0 == src_ver.id),
        "the follow converts to a pin on the moved draft: {:?}",
        entries[1].policy
    );
    assert_eq!(entries[1].unit_id.0, tgt_id);
    assert_eq!(entries[1].rendition_id.0, created_rends[0].id);
    let r1 = store
        .resolve_entry_version(&entries[1])
        .unwrap()
        .expect("the converted entry must resolve after the merge");
    assert_eq!(r1.id, src_ver.id);
    assert_eq!(r1.status, "draft");
    // And the merge wrote no bindings.
    assert!(store.list_page_bindings(&tgt_id).unwrap().is_empty());
}

/// THE repro shape (DIAGNOSIS2), restated under the
/// one road: the source's only LIVE row stands on its
/// first rendition, but the source carries a second
/// rendition whose only row is already closed — no
/// line head in any language — and the follow-latest
/// entry stands on THAT rendition. Before the fix the
/// entry missed every arm, stayed behind, and
/// resolved to nothing once the source dissolved.
/// Now the second rendition is re-homed whole into
/// the target (its (form, en) pair is the target's
/// lack), the closed row rides along untouched, and
/// the follow relocates WITH its rendition — still
/// following. It resolves to nothing only until the
/// English line publishes again (follow-latest
/// follows published versions only, audit M2):
/// formalizing the moved draft wakes it onto that
/// very row.
#[test]
fn follow_on_second_rendition_without_a_head_lands_and_resolves() {
    let (_root, store) = temp_store("secondrend");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Source one", "Source two"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    // The second rendition: born English, holding one
    // recalled row and nothing live.
    let src_rend = store.get_rendition(&src_rend_id).unwrap();
    let en_rend = store
        .get_or_create_rendition(&src_id, &src_rend.form, "en")
        .unwrap();
    let closed = insert_closed(&store, &en_rend.id, SemVer::new(2, 0, 0), &src_ver, 0);
    assert_eq!(closed.status, "recalled");
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![entry(
                &src_id,
                &en_rend.id,
                "en",
                EntryPolicy::FollowLatest,
                None,
            )],
        )
        .unwrap();

    let (_created, created_rends, _rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    // The live row became a draft in the (form, en)
    // rendition the merge created in the target.
    let moved = store.get_version(&src_ver.id).unwrap();
    assert_eq!(moved.status, "draft");
    assert_eq!(created_rends.len(), 1);
    assert_eq!(moved.rendition_id, created_rends[0].id);
    // The second rendition was re-homed whole: the
    // closed row still stands in it, status and number
    // intact (history is not rewritten by a merge),
    // and the rendition now files under the target.
    let closed_after = store.get_version(&closed.id).unwrap();
    assert_eq!(closed_after.status, "recalled");
    assert_eq!(closed_after.semver, "2.0.0");
    assert_eq!(closed_after.rendition_id, en_rend.id);
    assert_eq!(store.get_rendition(&en_rend.id).unwrap().unit_id, tgt_id);
    // The follow relocated with its rendition and
    // keeps following.
    let entries = head_entries(&store, &index.id);
    assert_eq!(entries[0].unit_id.0, tgt_id);
    assert_eq!(
        entries[0].rendition_id.0, en_rend.id,
        "the follow rides its re-homed rendition into the target"
    );
    assert!(
        matches!(entries[0].policy, EntryPolicy::FollowLatest),
        "the relocation keeps the follow a follow: {:?}",
        entries[0].policy
    );
    // Nothing on the English line stands published yet
    // (the moved row is a draft): the follow resolves
    // to nothing FOR NOW — it is not lost, only
    // waiting, exactly as a follow on a never-published
    // line does.
    assert!(
        store.resolve_entry_version(&entries[0]).unwrap().is_none(),
        "a follow on an unpublished line resolves to nothing until the line publishes"
    );
    // Formalize the moved draft: the follow wakes onto
    // that very row.
    store
        .publish_draft(&src_ver.id, None, "tester", None, None)
        .unwrap();
    let resolved = store
        .resolve_entry_version(&entries[0])
        .unwrap()
        .expect("the relocated follow must resolve once its line publishes");
    assert_eq!(resolved.id, src_ver.id);
}

/// The nowhere-to-land shape: the second rendition's
/// (form, en) pair is TAKEN (the target already holds
/// an English rendition), so the rendition cannot be
/// re-homed whole and its closed rows scatter into
/// TWO destination renditions (one per effective
/// language); it has no head anywhere, and the follow
/// standing on it cannot be placed. The merge must
/// REFUSE as a whole — the exit invariant trips — and
/// the transaction rolls every move back: the source
/// stands whole, the target untouched, the entry
/// verbatim.
#[test]
fn follow_scattered_without_a_head_refuses_and_rolls_back() {
    let (_root, store) = temp_store("nowhere");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Source one", "Source two"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let src_ver = store.set_version_language(&src_ver.id, "en").unwrap();
    let src_rend = store.get_rendition(&src_rend_id).unwrap();
    let en_rend = store
        .get_or_create_rendition(&src_id, &src_rend.form, "en")
        .unwrap();
    let closed_en = insert_closed(&store, &en_rend.id, SemVer::new(2, 0, 0), &src_ver, 0);
    assert_eq!(closed_en.lang, "en");
    let closed_ja = insert_closed(&store, &en_rend.id, SemVer::new(1, 1, 0), &src_ver, 1);
    let closed_ja = store.set_version_language(&closed_ja.id, "ja").unwrap();
    assert_eq!(closed_ja.lang, "ja");
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    // The target already holds an English rendition:
    // the source's English rendition's pair is taken,
    // so its rows scatter by effective language instead
    // of the rendition re-homing whole.
    let tgt_rend = store.get_rendition(&tgt_rend_id).unwrap();
    store
        .get_or_create_rendition(&tgt_id, &tgt_rend.form, "en")
        .unwrap();
    let e_follow = entry(&src_id, &en_rend.id, "en", EntryPolicy::FollowLatest, None);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![e_follow.clone()],
        )
        .unwrap();

    let res = store.merge_unit_into_target(&tgt_id, &src_id, "tester");
    assert!(
        res.is_err(),
        "a follow with nowhere to land must refuse the merge: {res:?}"
    );
    // Rolled back whole: the source stands untouched,
    // the target gained no rendition (the Japanese
    // twin born of the scatter goes with the rollback;
    // its two pre-existing renditions stand), and the
    // entry is verbatim.
    assert!(store.get_unit(&src_id).is_ok(), "the source is NOT dissolved");
    let s_after = store.get_version(&src_ver.id).unwrap();
    assert_eq!(s_after.rendition_id, src_rend_id);
    assert_eq!(s_after.status, "normal");
    assert_eq!(s_after.semver, src_ver.semver);
    assert_eq!(
        store.list_renditions(&tgt_id).unwrap().len(),
        2,
        "the scattered move's created rendition goes with the rollback"
    );
    assert_eq!(head_entries(&store, &index.id), vec![e_follow]);
}

/// The draft road's fallback-head shape (DIAGNOSIS
/// P1): a follow-latest entry whose anchor language
/// has NO line on its rendition — here an
/// English-stamped follow standing on a Chinese
/// rendition with two published versions. Before the
/// fix the (rendition, anchor) lookup missed and the
/// entry was left behind; now it falls back to the
/// rendition's own head and pins the draft that head
/// became.
#[test]
fn follow_with_foreign_anchor_lands_on_the_rendition_head() {
    let (_root, store) = temp_store("foreignanchor");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, v1_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let v1 = store.get_version(&v1_id).unwrap();
    let v2 = insert_version(&store, &src_rend_id, SemVer::new(2, 0, 0), &v1);
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let index = store
        .create_index(
            "目录",
            None,
            &group.id,
            "tester",
            "company",
            vec![entry(
                &src_id,
                &src_rend_id,
                "en",
                EntryPolicy::FollowLatest,
                None,
            )],
        )
        .unwrap();

    let (_created, _rends, _rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert!(store.get_unit(&src_id).is_err());
    let entries = head_entries(&store, &index.id);
    assert_eq!(entries[0].unit_id.0, tgt_id);
    assert_eq!(entries[0].rendition_id.0, tgt_rend_id);
    assert!(
        matches!(&entries[0].policy, EntryPolicy::Locked { version_id } if version_id.0 == v2.id),
        "the follow pins the rendition's surviving head: {:?}",
        entries[0].policy
    );
    let resolved = store
        .resolve_entry_version(&entries[0])
        .unwrap()
        .expect("the pinned head must resolve after the merge");
    assert_eq!(resolved.id, v2.id);
    assert_eq!(resolved.status, "draft");
}
