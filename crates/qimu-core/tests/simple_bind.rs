//! 「简单绑定」 combo (user ruling 2026-12-05
//! 16:19): the eligibility predicate's three
//! conditions, each missing in turn; the full run
//! (merge + formalize + set-join in one click, the
//! entry following the formalized row by identity);
//! and ONE undo reverting the whole chain, with the
//! redo re-applying it. Fixtures are imported decks
//! (real page packages), because the merge moves real
//! rows.

use qimu_core::import::ImportBlockSpec;
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::semver::SemVer;
use qimu_core::store::{LangSwitchItem, Store, VersionRec};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-simple-bind-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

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

/// Import one deck as ONE unit in the given language,
/// returning (unit_id, rendition_id, version_id).
fn import_unit(
    store: &Store,
    group_id: &str,
    filename: &str,
    texts: &[&str],
    lang: &str,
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
            Some(lang),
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

/// File another version into a unit from an existing
/// version's packages (the translation-build pattern):
/// a new rendition in `lang` when the unit has none,
/// at the given number, status normal.
fn add_version(
    store: &Store,
    unit_id: &str,
    form: &str,
    lang: &str,
    semver: SemVer,
    src_ver: &VersionRec,
) -> VersionRec {
    let rend = store.get_or_create_rendition(unit_id, form, lang).unwrap();
    let pkgs = store.version_page_packages(src_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..])
        .unwrap()
        .to_bytes()
        .unwrap();
    let n = src_ver.pages.len();
    store
        .insert_version_from_pages(
            &rend.id,
            semver,
            src_ver.basis_revision,
            "tester",
            "",
            "normal",
            &src_ver.pages,
            &vec![String::new(); n],
            &vec![String::new(); n],
            Some(&frag),
        )
        .unwrap()
}

fn add_draft_version(
    store: &Store,
    unit_id: &str,
    form: &str,
    lang: &str,
    src_ver: &VersionRec,
) -> VersionRec {
    let rend = store.get_or_create_rendition(unit_id, form, lang).unwrap();
    let pkgs = store.version_page_packages(src_ver).unwrap();
    let frag = qimu_core::assemble::assemble(&pkgs[..])
        .unwrap()
        .to_bytes()
        .unwrap();
    let n = src_ver.pages.len();
    store
        .insert_version_from_pages(
            &rend.id,
            SemVer::new(0, 0, 0),
            src_ver.basis_revision,
            "tester",
            "",
            "draft",
            &src_ver.pages,
            &vec![String::new(); n],
            &vec![String::new(); n],
            Some(&frag),
        )
        .unwrap()
}

fn locked(unit_id: &str, rendition_id: &str, version: &VersionRec) -> IndexEntry {
    IndexEntry {
        unit_id: Id(unit_id.to_string()),
        rendition_id: Id(rendition_id.to_string()),
        lang: String::new(),
        policy: EntryPolicy::Locked {
            version_id: Id(version.id.clone()),
        },
        locked_semver: Some(version.semver.clone()),
        excerpt_slots: None,
        provisional: None,
    }
}

fn index_entries(store: &Store, index_id: &str) -> Vec<IndexEntry> {
    // The branch head: a merge rewrites the entries that
    // pointed at the dissolved source, landing a second
    // commit — always read the head, never a count.
    let head = store
        .branch_head(index_id, "main")
        .unwrap()
        .expect("fixture indexes carry a head commit");
    store.get_commit(&head).unwrap().entries.clone()
}

fn item(version_id: &str) -> LangSwitchItem {
    LangSwitchItem {
        version_id: version_id.to_string(),
        pages: None,
        follow_latest: false,
    }
}

/// The eligible pair: target = a Chinese module whose
/// only published version is 1.0.0; source = an English
/// module with exactly one version.
/// Returns (target, target_rend, target_ver, source,
/// source_rend, source_ver).
fn eligible_pair(store: &Store, group_id: &str) -> (String, String, String, String, String, String) {
    let (t, tr, tv) = import_unit(store, group_id, "t.pptx", &["中文一", "中文二"], "zh");
    let (s, sr, sv) = import_unit(store, group_id, "s.pptx", &["EN only"], "en");
    (t, tr, tv, s, sr, sv)
}

#[test]
fn check_names_the_eligible_pair() {
    let root = temp_root("check-ok");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, _tr, tv, _s, _sr, sv) = eligible_pair(&store, &group.id);
    let info = store
        .simple_bind_check(&t, &_s)
        .expect("the pair is eligible");
    assert_eq!(info.source_version_id, sv);
    assert_eq!(info.source_lang, "en");
    assert_eq!(info.anchor_version_id, tv);
    assert_eq!(info.number, "1.0.0");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn draft_versions_do_not_block_the_unique_formal_source_version() {
    let root = temp_root("check-src-draft");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, _tr, tv, s, sr, sv) = eligible_pair(&store, &group.id);
    let formal = store.get_version(&sv).unwrap();
    let form = store.get_rendition(&sr).unwrap().form;
    let draft = add_draft_version(&store, &s, &form, "en", &formal);
    assert_eq!(draft.status, "draft");

    let info = store
        .simple_bind_check(&t, &s)
        .expect("one formal source version remains eligible despite its draft");
    assert_eq!(info.source_version_id, sv);
    assert_eq!(info.anchor_version_id, tv);

    let (_, _, _, _, published) = store.merge_simple_bind(&t, &s, "tester").unwrap();
    assert_eq!(published.id, sv);
    assert_eq!(published.status, "normal");
    assert_eq!(published.semver, "1.0.0");
    assert!(store.get_unit(&s).is_err());
    assert_eq!(store.bound_version_set(&tv).len(), 2);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn check_fails_when_source_has_two_versions() {
    let root = temp_root("check-src2");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, _tr, _tv, s, sr, sv) = eligible_pair(&store, &group.id);
    let sv_rec = store.get_version(&sv).unwrap();
    let form = store.get_rendition(&sr).unwrap().form;
    add_version(&store, &s, &form, "en", SemVer::new(2, 0, 0), &sv_rec);
    assert!(
        store.simple_bind_check(&t, &s).is_none(),
        "condition 1: a two-version source is not eligible"
    );
    assert!(
        store.merge_simple_bind(&t, &s, "tester").is_err(),
        "the combo itself refuses a stale offer"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn check_fails_when_target_has_two_numbers() {
    let root = temp_root("check-tgt2");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, tr, tv, s, _sr, _sv) = eligible_pair(&store, &group.id);
    let tv_rec = store.get_version(&tv).unwrap();
    let form = store.get_rendition(&tr).unwrap().form;
    add_version(&store, &t, &form, "zh", SemVer::new(2, 0, 0), &tv_rec);
    assert!(
        store.simple_bind_check(&t, &s).is_none(),
        "condition 2: two published numbers in the target is not one set"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn check_fails_when_set_already_speaks_source_language() {
    let root = temp_root("check-lang");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, tr, tv, s, _sr, _sv) = eligible_pair(&store, &group.id);
    let tv_rec = store.get_version(&tv).unwrap();
    let form = store.get_rendition(&tr).unwrap().form;
    // An English member joins the target's 1.0.0 set:
    // inserted at its own number (the module-unique gate
    // refuses a direct second 1.0.0), then renumbered
    // into the set — the production join path.
    let en = add_version(&store, &t, &form, "en", SemVer::new(2, 0, 0), &tv_rec);
    store.bind_version_into_set(&t, &en.id, &tv).unwrap();
    assert_eq!(store.get_version(&en.id).unwrap().semver, "1.0.0");
    assert!(
        store.simple_bind_check(&t, &s).is_none(),
        "condition 3: the set already holds an English member"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn combo_runs_all_three_steps_and_entries_follow() {
    let root = temp_root("combo");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, _tr, tv, s, sr, sv) = eligible_pair(&store, &group.id);
    let sv_rec = store.get_version(&sv).unwrap();
    let idx = store
        .create_index(
            "索引",
            None,
            &group.id,
            "tester",
            "private",
            vec![locked(&s, &sr, &sv_rec)],
        )
        .unwrap();

    let (info, _moved, _rends, _rebinds, published) =
        store.merge_simple_bind(&t, &s, "tester").unwrap();
    // Step 1+2: the source dissolved; its version row —
    // the SAME row id — now stands in the target,
    // formalized.
    assert!(store.get_unit(&s).is_err(), "the source module dissolved");
    assert_eq!(published.id, sv);
    assert_eq!(published.status, "normal");
    // Step 3: it took the set's number — that IS the join.
    assert_eq!(published.semver, "1.0.0");
    assert_eq!(info.number, "1.0.0");
    let row = store.get_version(&sv).unwrap();
    let rend = store.get_rendition(&row.rendition_id).unwrap();
    assert_eq!(rend.unit_id, t, "the row lives in the target now");
    let set = store.bound_version_set(&tv);
    assert_eq!(set.len(), 2, "the set holds both members");
    assert!(set.iter().any(|v| v.id == sv));
    // The entry followed the row by identity.
    let entries = index_entries(&store, &idx.id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].unit_id.0, t);
    assert!(matches!(
        &entries[0].policy,
        EntryPolicy::Locked { version_id } if version_id.0 == sv
    ));
    // And the presentation resolves through the set.
    let out = store.lang_switch_resolve(&[item(&tv)], "en");
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(out.entries[0].home.as_ref().unwrap().version_id, sv);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn one_undo_reverts_the_whole_combo_and_redo_reapplies_it() {
    let root = temp_root("undo");
    let store = Store::open(&root).unwrap();
    let group = store.create_group("G").unwrap();
    let (t, _tr, tv, s, sr, sv) = eligible_pair(&store, &group.id);
    let sv_rec = store.get_version(&sv).unwrap();
    let idx = store
        .create_index(
            "索引",
            None,
            &group.id,
            "tester",
            "private",
            vec![locked(&s, &sr, &sv_rec)],
        )
        .unwrap();
    let src_snap = store.snapshot_unit(&s).unwrap();

    let (info, _moved, rends, rebinds, _published) =
        store.merge_simple_bind(&t, &s, "tester").unwrap();
    // The client's capture discipline: post-state snaps,
    // with the published row's snap adjusted back to
    // the merge's draft after-image (the number and the
    // status are all the formalize changed on it).
    let mut created = vec![store.snapshot_version_row(&sv).unwrap()];
    created[0].semver.clear();
    created[0].major = 0;
    created[0].minor = 0;
    created[0].patch = 0;
    created[0].status = "draft".to_string();

    store
        .undo_simple_bind(&src_snap, &created, &rends, &rebinds, &sv)
        .unwrap();
    // Everything is back: the source stands again with
    // its version at its own number, the target is back
    // to its single member, the entry points home.
    let back = store.get_version(&sv).unwrap();
    assert_eq!(back.semver, "1.0.0");
    assert_eq!(back.status, "normal");
    assert_eq!(back.rendition_id, sr);
    assert!(store.get_unit(&s).is_ok(), "the source module is back");
    assert_eq!(store.bound_version_set(&tv).len(), 1);
    let entries = index_entries(&store, &idx.id);
    assert_eq!(entries[0].unit_id.0, s);

    // The redo re-applies the whole chain.
    let src_snap2 = store.snapshot_unit(&s).unwrap();
    store
        .redo_simple_bind(
            &src_snap2,
            &created,
            &rends,
            &rebinds,
            &sv,
            &info.anchor_version_id,
            "tester",
        )
        .unwrap();
    assert!(store.get_unit(&s).is_err(), "the source dissolved again");
    let row = store.get_version(&sv).unwrap();
    assert_eq!(row.status, "normal");
    assert_eq!(row.semver, "1.0.0");
    assert_eq!(store.bound_version_set(&tv).len(), 2);
    let entries = index_entries(&store, &idx.id);
    assert_eq!(entries[0].unit_id.0, t);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
