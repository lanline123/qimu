//! Published-face language switch resolution coverage
//! (user model 2026-12-04 01:01, extended to published
//! showroom decks 01:04, marking corrected 01:09): a
//! published deck's entries were pinned as a SET of
//! language versions at publish time, so viewing the
//! publication in another language re-presents it
//! through that language's line of each entry's own
//! block — the anchor's own number first, else the
//! CLOSEST number (ties to the higher), else the
//! priority-first language's line as a substitute the
//! face marks 缺译. The resolution is version-level:
//! page bindings and missing marks are working-face
//! tools and never veto here, and nothing is written.
//!
//! Seeding follows the stock-rows pattern of
//! `lang_switch_resolve.rs`: the first open builds the
//! schema, rows go in through raw SQL, and the
//! resolution runs on a reopened store.

use qimu_core::store::{LangSwitchItem, Store};
use qimu_core::EntryPolicy;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-langpub-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn seed(root: &Path, sql: &str) {
    let store = Store::open(root).unwrap();
    drop(store);
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(sql).unwrap();
    drop(conn);
}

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
        .map(|p| format!("{{\"id\":\"{p}\",\"fp\":\"fp-{p}\",\"title\":\"{p}\"}}"))
        .collect();
    format!(
        "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) \
         VALUES('{id}', '{rendition}', '{semver}', {maj}, {min}, {pat}, 1, 'tester', '', {created_ms}, '', {}, '[{}]', 'normal', '{lang}');",
        pages.len(),
        pages_json.join(",")
    )
}

fn item(version_id: &str) -> LangSwitchItem {
    LangSwitchItem {
        version_id: version_id.to_string(),
        pages: None,
        follow_latest: false,
    }
}

/// One block, Chinese anchor 2.0.0, English line holding
/// the same number plus a newer one: the publication's
/// set member is the same number, never the latest.
#[test]
fn same_number_wins_over_newer() {
    let root = temp_root("samenum");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh2", "r-zh", "2.0.0", 1, &["pg_a", "pg_b"], "zh"),
            version_sql("v-en2", "r-en", "2.0.0", 2, &["pg_a_en", "pg_b_en"], "en"),
            version_sql("v-en3", "r-en", "3.0.0", 3, &["pg_a_en3", "pg_b_en3"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh2")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    let home = r.home.as_ref().unwrap();
    assert_eq!(home.version_id, "v-en2");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(entry.lang, "en");
    assert!(matches!(
        entry.policy,
        EntryPolicy::Locked { ref version_id } if version_id.0 == "v-en2"
    ));
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
    assert_eq!(r.pairs[1].to_page_id, "pg_b_en");
}

/// No same number in the target line: the CLOSEST number
/// wins, not the latest — for a 2.5.0 anchor, English
/// 2.4.0 (Δ minor 1) beats English 3.0.0 (Δ major 1,
/// minor 5), the higher and later number. This is the
/// "language added after publish" case: the line grew
/// around the set, and the set member is the near one.
/// The distance caliber is the standing lexicographic
/// component order — the same one the snapshot face's
/// `semver_distance` weights — so the published faces
/// never disagree about "closest".
#[test]
fn closest_number_wins_over_latest() {
    let root = temp_root("closest");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh25", "r-zh", "2.5.0", 1, &["pg_a"], "zh"),
            version_sql("v-en30", "r-en", "3.0.0", 2, &["pg_a_en30"], "en"),
            version_sql("v-en24", "r-en", "2.4.0", 3, &["pg_a_en24"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh25")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en24");
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
}

/// Equal distance on both sides of the anchor takes the
/// HIGHER number (user model: 并列取较高).
#[test]
fn closest_tie_takes_higher_number() {
    let root = temp_root("tie");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh2", "r-zh", "2.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en1", "r-en", "1.0.0", 2, &["pg_a_en1"], "en"),
            version_sql("v-en3", "r-en", "3.0.0", 3, &["pg_a_en3"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh2")], "en", "zh");
    assert_eq!(out.entries[0].home.as_ref().unwrap().version_id, "v-en3");
}

/// The block holds NO English at all: the priority-first
/// language's line stands in — here the anchor is
/// Japanese 2.0.0 and priority Chinese lands its closest
/// (1.0.0). The landing is a substitute: the entry wears
/// the priority language and every pair is marked, so
/// the face shows the 缺译 mark (user ruling 01:09).
#[test]
fn no_target_line_falls_back_to_priority_marked() {
    let root = temp_root("fallback");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-ja', 'u1', 'std', 'ja');
             {}
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a_zh"], "zh"),
            version_sql("v-ja2", "r-ja", "2.0.0", 2, &["pg_a_ja"], "ja"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-ja2")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-zh1");
    assert_eq!(r.entry.as_ref().unwrap().lang, "zh");
    assert!(r.pairs.iter().all(|p| p.marked_missing));
    assert_eq!(r.pairs[0].to_page_id, "pg_a_zh");
}

/// The fallback's own end: the priority language IS the
/// anchor's language — the anchor itself stands in,
/// still bound, still marked as a substitute.
#[test]
fn fallback_to_anchor_itself_stays_marked() {
    let root = temp_root("selfstand");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-ja', 'u1', 'std', 'ja');
             {}
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-ja1", "r-ja", "1.0.0", 2, &["pg_a_ja"], "ja"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh1")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-zh1");
    assert_eq!(r.entry.as_ref().unwrap().lang, "zh");
    assert!(r.pairs.iter().all(|p| p.marked_missing));
}

/// A same-number target version too short to cover the
/// entry's slots is no landing: the chain falls through
/// to the priority line instead of presenting a partial
/// counterpart.
#[test]
fn short_target_version_falls_through_to_priority() {
    let root = temp_root("short");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a", "pg_b", "pg_c"], "zh"),
            version_sql("v-en1", "r-en", "1.0.0", 2, &["pg_a_en", "pg_b_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh1")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-zh1");
    assert!(r.pairs.iter().all(|p| p.marked_missing));
}

/// Page bindings and missing marks are working-face
/// tools: a binding pointing at a Japanese version and
/// an explicit missing mark on the anchor's page must
/// not deflect or veto the published English pick.
#[test]
fn bindings_and_missing_marks_never_veto_the_pick() {
    let root = temp_root("noveto");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-ja', 'u1', 'std', 'ja');
             {}
             {}
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a", "pg_b"], "zh"),
            version_sql("v-en1", "r-en", "1.0.0", 2, &["pg_a_en", "pg_b_en"], "en"),
            version_sql("v-ja1", "r-ja", "1.0.0", 3, &["pg_a_ja", "pg_b_ja"], "ja"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store
        .add_page_binding("u1", "v-zh1", 0, "v-ja1", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-zh1", 1, "v-en1", -1, "missing", "tester")
        .unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh1")], "en", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en1");
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
    assert_eq!(r.pairs[1].to_page_id, "pg_b_en");
}

/// Switching to the entry's own language keeps it,
/// unmarked, on the pinned version itself.
#[test]
fn own_language_keeps_unmarked() {
    let root = temp_root("own");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-zh1")], "zh", "zh");
    let r = &out.entries[0];
    assert_eq!(r.state, "kept");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-zh1");
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
}

/// An entry whose pinned version is not in this library
/// is unavailable — the same verdict the working
/// resolution gives, grey mark and all.
#[test]
fn unknown_version_is_unavailable() {
    let root = temp_root("unknown");
    seed(&root, "");
    let store = Store::open(&root).unwrap();
    let out = store.lang_switch_resolve_published(&[item("v-nope")], "en", "zh");
    assert_eq!(out.entries[0].state, "unavailable");
}

/// The empty-target harvest probe delegates wholesale to
/// the working resolution: same kept verdicts, same
/// available-language union, so the switch menus never
/// learn a second dialect. The union itself follows the
/// working resolution's binding-set caliber (user ruling
/// 2026-12-05 01:37): this fixture's English version is
/// merely HELD by the block, bound by no row, so the
/// union names Chinese only — the retired block harvest
/// named English here.
#[test]
fn empty_target_delegates_to_working_resolution() {
    let root = temp_root("probe");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh1", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en1", "r-en", "1.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let published = store.lang_switch_resolve_published(&[item("v-zh1")], "", "zh");
    let working = store.lang_switch_resolve(&[item("v-zh1")], "");
    assert_eq!(published.entries[0].state, working.entries[0].state);
    assert_eq!(published.available_langs, working.available_langs);
    assert_eq!(published.available_langs, vec!["zh".to_string()]);
}
