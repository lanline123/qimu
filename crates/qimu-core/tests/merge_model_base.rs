//! Coverage for the merge-model rework's supporting
//! rules (user rulings 2026-12-05 01:29/01:32/01:37):
//!
//! * the base-language order: generated from the
//!   content-language priority at first read, stored
//!   separately, appended to (never reordered) when a
//!   language enters the content list;
//! * entry language resolution reads EXPLICIT binding
//!   sets only — a bound pair switches, an unbound
//!   same-block pair does NOT (the positional
//!   derivation is retired), and a set with no member
//!   in the target language falls back to the set's
//!   base version (earliest in the base order) under a
//!   missing mark;
//! * a historical (tag / snapshot) pin on a source
//!   version resolves to the very draft the merge
//!   turned it into — the as-of resolver's global
//!   pinned fallback;
//! * stock provisional marks convert to identity pins
//!   at the open-time migration.
//!
//! Fixtures follow merge_into_target.rs: real imports
//! of a minimal synthetic deck.

use qimu_core::import::ImportBlockSpec;
use qimu_core::semver::SemVer;
use qimu_core::store::Store;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-dualroute-{tag}-{}-{stamp}",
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
use qimu_core::model::{EntryPolicy, Id, IndexEntry, ProvisionalWait};
use qimu_core::store::LangSwitchItem;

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

#[test]
fn base_lang_order_generates_from_priority_and_sync_appends() {
    let (_root, store) = temp_store("basegen");
    // First read: generated from the default content
    // list (中文 / 英语 / 日语), in priority order.
    assert_eq!(store.base_lang_order(), vec!["zh", "en", "ja"]);
    // A language entering the content list is appended
    // to the END by the sync; the stored order itself
    // is never re-sorted by it.
    store
        .set_setting("languages", &serde_json::json!(["英语", "中文", "法语"]).to_string())
        .unwrap();
    let appended = store.sync_base_languages().unwrap();
    assert_eq!(appended, vec!["法语"], "an unlisted language's code is its name");
    assert_eq!(
        store.base_lang_order(),
        vec!["zh", "en", "ja", "法语"],
        "the stored order stands; the new language rides last"
    );
    // A second sync appends nothing.
    assert!(store.sync_base_languages().unwrap().is_empty());
    // An explicit reorder is stored as given; the read
    // then appends configured languages the table does
    // not name (ja left the content list above, so it
    // no longer rides the read-merge at all).
    store.set_base_lang_order(&["法语".into(), "zh".into()]).unwrap();
    assert_eq!(store.base_lang_order(), vec!["法语", "zh", "en"]);
}

#[test]
fn bound_pair_switches_unbound_pair_does_not_and_base_fallback_names_the_base() {
    // Seeded rows (the lang_switch test files' pattern):
    // counterpart versions hold DISTINCT page entities,
    // as real translated versions do — a page home is
    // found by entity, so shared ids would land wrongly.
    let root = {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-mergemodel-setbase-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    };
    fn version_sql(
        id: &str,
        rendition: &str,
        semver: &str,
        created_ms: i64,
        pages: &[&str],
        lang: &str,
    ) -> String {
        let (maj, rest) = semver.split_once('.').unwrap();
        let (min, pat) = rest.split_once('.').unwrap();
        let pages_json: Vec<String> = pages
            .iter()
            .map(|p| {
                format!("{{\"id\":\"{p}\",\"fp\":\"fp-{p}\",\"title\":\"{p}\"}}")
            })
            .collect();
        format!(
            "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES('{id}', '{rendition}', '{semver}', {maj}, {min}, {pat}, 1, 'tester', '', {created_ms}, '', {}, '[{}]', 'normal', '{lang}');",
            pages.len(),
            pages_json.join(",")
        )
    }
    {
        let store = Store::open(&root).unwrap();
        drop(store);
        let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-ja', 'u1', 'std', 'ja');
             {}
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1", "pg_2"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_1e", "pg_2e"], "en"),
            version_sql("v-ja", "r-ja", "3.0.0", 3, &["pg_1j"], "ja"),
        ))
        .unwrap();
        drop(conn);
    }
    let store = Store::open(&root).unwrap();
    let item = |v: &str| LangSwitchItem {
        version_id: v.to_string(),
        pages: None,
        follow_latest: false,
    };

    // No shared numbers anywhere (1.0.0 / 2.0.0 /
    // 3.0.0 stand apart): switching zh -> en is MISSING
    // with no home. (The version's set is itself alone,
    // so the base fallback has nothing to offer either.)
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    assert_eq!(out.entries[0].state, "missing");
    assert!(
        out.entries[0].home.as_ref().map(|h| h.version_id.is_empty()).unwrap_or(true),
        "an unbound pair names no home: {:?}",
        out.entries[0].home
    );
    assert_eq!(out.available_langs, vec!["zh".to_string()]);

    // Bind en into zh's set (the version takes the
    // set's number): both directions switch as bound.
    store.bind_version_into_set("u1", "v-en", "v-zh").unwrap();
    assert_eq!(store.get_version("v-en").unwrap().semver, "1.0.0");
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(out.entries[0].home.as_ref().unwrap().version_id, "v-en");
    let back = store.lang_switch_resolve(&[item("v-en")], "zh");
    assert_eq!(back.entries[0].state, "bound");
    assert_eq!(back.entries[0].home.as_ref().unwrap().version_id, "v-zh");

    // Bind ja into the set the same way: the set is
    // now {v-zh, v-en, v-ja}. A language with no member
    // (fr) falls back to the set's BASE version — v-zh,
    // the earliest in the default base order —
    // presented as a missing result carrying the base
    // home, its entry locked to the base, its pairs
    // marked missing.
    store.bind_version_into_set("u1", "v-ja", "v-zh").unwrap();
    let out = store.lang_switch_resolve(&[item("v-en")], "fr");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    let home = r.home.as_ref().expect("the fallback names a home");
    assert_eq!(home.version_id, "v-zh", "the base is the set's earliest base-order member");
    let fb_entry = r.entry.as_ref().expect("the fallback carries an entry");
    assert!(matches!(
        &fb_entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-zh"
    ));
    assert!(
        r.pairs.iter().all(|p| p.marked_missing),
        "fallback pairs are marked missing: {:?}",
        r.pairs
    );
    // The union names the whole set: own language first,
    // then the set's members in standing order.
    assert_eq!(
        out.available_langs,
        vec!["en".to_string(), "zh".to_string(), "ja".to_string()]
    );

    // Reorder the base table (ja first): the base of
    // the same set becomes ja.
    store
        .set_base_lang_order(&["ja".into(), "zh".into(), "en".into()])
        .unwrap();
    let out = store.lang_switch_resolve(&[item("v-en")], "fr");
    assert_eq!(
        out.entries[0].home.as_ref().unwrap().version_id,
        "v-ja",
        "the base follows the base order, not the content priority"
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn historical_pin_resolves_to_the_moved_draft() {
    let (_root, store) = temp_store("histpin");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, v1_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["Alpha one", "Alpha two"]);
    let v1 = store.get_version(&v1_id).unwrap();
    let v1 = store.set_version_language(&v1.id, "en").unwrap();
    let v2 = insert_version(&store, &src_rend_id, SemVer::new(2, 0, 0), &v1);
    let v2 = store.set_version_language(&v2.id, "en").unwrap();
    assert_eq!(v2.semver, "2.0.0");
    let (tgt_id, _tr, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);

    // The pre-merge pin, exactly as a tag / snapshot
    // holds it: the source unit, the source rendition,
    // the v1 lock.
    let pin = locked(&src_id, &src_rend_id, "en", &v1.id, "1.0.0");
    let before = store
        .resolve_entry_version_at(&pin, i64::MAX / 2)
        .unwrap()
        .unwrap();
    assert_eq!(before.id, v1.id);
    assert_eq!(before.status, "normal");

    // Two source versions: both rows
    // become drafts in the target, and the source
    // rendition dies in the dissolve.
    let (created, _rends, _rebinds) = store
        .merge_unit_into_target(&tgt_id, &src_id, "tester")
        .unwrap();
    assert_eq!(created.len(), 2);
    assert!(store.get_rendition(&src_rend_id).is_err());

    // The historical pin still resolves — to the very
    // draft v1 became (the as-of resolver's global
    // pinned fallback reaches it by id; rendition-scoped
    // candidates alone would return nothing).
    let after = store
        .resolve_entry_version_at(&pin, i64::MAX / 2)
        .unwrap()
        .expect("a pinned source version must stay resolvable after the merge");
    assert_eq!(after.id, v1.id);
    assert_eq!(after.status, "draft");
}

#[test]
fn legacy_provisional_marks_convert_to_identity_pins() {
    let (_root, store) = temp_store("legacymark");
    let group = store.create_group("G").unwrap();
    let (src_id, src_rend_id, src_ver_id) =
        import_one_unit(&store, &group.id, "src.pptx", &["源稿第一页", "源稿第二页"]);
    let src_ver = store.get_version(&src_ver_id).unwrap();
    let (tgt_id, tgt_rend_id, _tv) =
        import_one_unit(&store, &group.id, "tgt.pptx", &["目标第一页", "目标第二页"]);
    let (created, _rebinds) = store
        .merge_unit_into_new_draft(&tgt_id, &src_id, "tester")
        .unwrap();
    let draft = created[0].clone();

    // A stock entry carrying the retired mark, waiting
    // on the born draft while following the target.
    let mut marked = entry(
        &tgt_id,
        &tgt_rend_id,
        "zh",
        EntryPolicy::FollowLatest,
        None,
    );
    marked.provisional = Some(ProvisionalWait {
        unit_id: Id(tgt_id.clone()),
        draft_id: Id(draft.id.clone()),
    });
    let index = store
        .create_index("目录", None, &group.id, "tester", "company", vec![marked])
        .unwrap();
    // A second stock entry whose waited draft is gone
    // entirely: the mark comes off, the follow stands.
    let mut dead = entry(
        &tgt_id,
        &tgt_rend_id,
        "zh",
        EntryPolicy::FollowLatest,
        None,
    );
    dead.provisional = Some(ProvisionalWait {
        unit_id: Id(tgt_id.clone()),
        draft_id: Id("ver_gone".to_string()),
    });
    let index2 = store
        .create_index("目录二", None, &group.id, "tester", "company", vec![dead])
        .unwrap();

    store.migrate_legacy_provisional_marks("tester").unwrap();

    let head = store.branch_head(&index.id, "main").unwrap().unwrap();
    let entries = store.get_commit(&head).unwrap().entries;
    assert_eq!(entries[0].provisional, None);
    assert!(
        matches!(&entries[0].policy, EntryPolicy::Locked { version_id } if version_id.0 == draft.id),
        "the waiter now pins the draft itself: {:?}",
        entries[0].policy
    );
    assert_eq!(entries[0].unit_id.0, tgt_id);
    assert_eq!(entries[0].rendition_id.0, draft.rendition_id);
    let resolved = store.resolve_entry_version(&entries[0]).unwrap().unwrap();
    assert_eq!(resolved.id, draft.id);

    let head2 = store.branch_head(&index2.id, "main").unwrap().unwrap();
    let entries2 = store.get_commit(&head2).unwrap().entries;
    assert_eq!(entries2[0].provisional, None, "a dead wait just loses its mark");
    assert!(matches!(entries2[0].policy, EntryPolicy::FollowLatest));
    let _ = src_ver;
    let _ = src_rend_id;
}

#[test]
fn one_module_version_cannot_have_two_members_in_the_same_language_across_renditions() {
    let (root, store) = temp_store("one-language-per-set");
    let (unit_id, _rendition_id, first_version_id) =
        import_one_unit(&store, "g1", "first.pptx", &["中文页面"]);
    let first = store.get_version(&first_version_id).unwrap();
    assert!(!first.semver.is_empty());

    // A second rendition is a different storage lane, but it
    // must not create a second Chinese page group in the same
    // module version.
    let second_rendition = store
        .get_or_create_rendition(&unit_id, "alternate-form", "zh")
        .unwrap();
    let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
    let result = conn.execute(
        "INSERT INTO versions(
            id, rendition_id, semver, major, minor, patch,
            basis_revision, author, note, created_ms,
            fragment_hash, page_count, pages_json, status, lang
         ) VALUES(
            'duplicate-language-member', ?1, ?2, 1, 0, 0,
            1, 'tester', '', 2, '', 0, '[]', 'normal', 'zh'
         )",
        rusqlite::params![second_rendition.id, first.semver],
    );
    assert!(
        result.is_err(),
        "same module + version number + language must be rejected even across renditions"
    );
}
