//! Whole-language switch resolution coverage
//! (version-set model, user ruling 2026-12-05 15:56):
//! the batch counterpart resolution an index / showroom
//! switches by. An entry presents through its version
//! SET — the versions of its module carrying its number:
//! the set's member in the target language lends the
//! entry its ENTIRE page list in its own order (page
//! counts need not agree), and the switched form is one
//! Locked entry on the member. Page-binding rows define
//! no part of this: they are never read for membership,
//! the version-history backtrack that once borrowed
//! counterparts through them is retired with the pairing
//! model, and a cross-unit row never joins two modules'
//! versions into a set. With no published member in the
//! target language, the entry falls back to the set's
//! base version under the missing mark, or stands in its
//! own language naming every page missing. The
//! available-language union names the entries' own
//! languages and their sets' languages — never a
//! language the module merely holds unbound.
//!
//! Seeding follows the stock-rows pattern: the first
//! open builds the schema, rows go in through raw SQL,
//! and the resolution runs on a reopened store.
//!
//! The kept-veto section at the end covers the set veto
//! on the kept shortcut (user ruling 2026-12-03, restated
//! for the set model): a version whose stamp disagrees
//! with its pages (born in a target-language rendition,
//! holding source-language pages) no longer keeps
//! unheard when its set holds another member in the
//! target language; with no such member it keeps exactly
//! as a genuine target-language entry does.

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
        "qimu-langswitch-{tag}-{}-{stamp}",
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

#[test]
fn same_unit_counterpart_binds_and_lands_home() {
    let root = temp_root("same");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_a_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // No binding row is written anywhere: the two
    // versions share the number 1.0.0, and that shared
    // number IS the binding (the set).
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    assert_eq!(out.lang, "en");
    assert_eq!(out.available_langs, vec!["zh".to_string(), "en".to_string()]);
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(entry.unit_id.0, "u1");
    assert_eq!(entry.rendition_id.0, "r-en");
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-en"
    ));
    assert_eq!(
        entry.excerpt_slots.as_deref(),
        Some(&["pg_a_en".to_string()][..])
    );
    assert_eq!(r.pairs.len(), 1);
    assert_eq!(r.pairs[0].from_page_id, "pg_a");
    assert_eq!(r.pairs[0].to_page_id, "pg_a_en");
    assert_eq!(r.pairs[0].to_slot, 0);
    assert!(!r.pairs[0].marked_missing);
    assert!(r.missing_pages.is_empty());
    assert!(!r.scattered);

    // The reverse direction reads the same set from its
    // other end: the English version switches back to the
    // Chinese home.
    let back = store.lang_switch_resolve(&[item("v-en")], "zh");
    assert_eq!(back.entries[0].state, "bound");
    assert_eq!(back.entries[0].home.as_ref().unwrap().version_id, "v-zh");
    assert_eq!(back.entries[0].pairs[0].to_page_id, "pg_a");

    // Switching to the language the entry already stands
    // in is a keep, not a switch.
    let kept = store.lang_switch_resolve(&[item("v-zh")], "zh");
    assert_eq!(kept.entries[0].state, "kept");
    assert_eq!(kept.entries[0].home.as_ref().unwrap().version_id, "v-zh");
    assert!(kept.entries[0].entry.is_none());
    assert_eq!(kept.entries[0].pairs[0].to_page_id, "pg_a");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn follow_latest_resolves_the_target_language_across_rendition_forms() {
    let root = temp_root("follow-cross-form");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'alt', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_zh"], "zh"),
            version_sql("v-en", "r-en", "1.1.0", 2, &["pg_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    let mut follow = item("v-zh");
    follow.follow_latest = true;

    let out = store.lang_switch_resolve(&[follow], "en");
    assert_eq!(out.available_langs, vec!["zh".to_string(), "en".to_string()]);
    let result = &out.entries[0];
    assert_eq!(result.state, "bound");
    assert_eq!(result.home.as_ref().unwrap().version_id, "v-en");
    let entry = result.entry.as_ref().unwrap();
    assert_eq!(entry.rendition_id.0, "r-en");
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-en"
    ));

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cross_unit_counterpart_never_joins_a_set() {
    let root = temp_root("cross");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u2', 'U2', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh1', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en2', 'u2', 'std', 'en');
             {}
             {}",
            version_sql("v-zh2", "r-zh1", "1.0.0", 1, &["pg_c"], "zh"),
            version_sql("v-en2", "r-en2", "1.0.0", 2, &["pg_c_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store
        .add_cross_page_binding("u1", "v-zh2", 0, "v-en2", 0, "pg_c_en", "tester")
        .unwrap();

    // A set is per-module (version-set model): the
    // English version carries the same number but lives
    // in ANOTHER module, so it is no member of this
    // entry's set, and the cross-unit borrowing row —
    // which still exists for the borrowing layer —
    // creates no membership. The entry stays missing.
    let out = store.lang_switch_resolve(&[item("v-zh2")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.entry.is_none());
    assert!(r.home.is_none());
    assert_eq!(r.missing_pages, vec!["pg_c".to_string()]);
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn member_with_fewer_pages_binds_its_whole_list() {
    let root = temp_root("missing");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh3", "r-zh", "1.0.0", 1, &["pg_d", "pg_e"], "zh"),
            version_sql("v-en3", "r-en", "1.0.0", 2, &["pg_d_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // The English member holds ONE page against the
    // Chinese version's two — under the set model that
    // is a complete binding, not a partial one: the
    // entry switches whole onto the member, the excerpt
    // is the member's full (single-page) list, and no
    // page reports missing. The second display pair
    // simply has no positional partner.
    let out = store.lang_switch_resolve(&[item("v-zh3")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en3");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(
        entry.excerpt_slots.as_deref(),
        Some(&["pg_d_en".to_string()][..])
    );
    assert!(r.missing_pages.is_empty());
    assert_eq!(r.pairs.len(), 2);
    assert_eq!(r.pairs[0].to_page_id, "pg_d_en");
    assert_eq!(r.pairs[0].to_slot, 0);
    assert!(!r.pairs[0].marked_missing);
    assert_eq!(r.pairs[1].to_page_id, "");
    assert_eq!(r.pairs[1].to_slot, -1);
    assert_eq!(
        out.available_langs,
        vec!["zh".to_string(), "en".to_string()]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cross_unit_home_resolves_but_never_switches() {
    let root = temp_root("history");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u3', 'U3', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en3', 'u3', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh4", "r-zh", "1.0.0", 1, &["pg_f"], "zh"),
            version_sql("v-e-old", "r-en3", "1.0.0", 10, &["pg_f_en", "pg_g_en"], "en"),
            version_sql("v-e-new", "r-en3", "1.1.0", 20, &["pg_g_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store
        .add_cross_page_binding("u1", "v-zh4", 0, "v-e-old", 0, "pg_f_en", "tester")
        .unwrap();

    // The generalized public resolver itself is
    // unchanged by the set model: pg_f_en lives only in
    // the historical 1.0.0 of ITS module — that version
    // is its home, never the block's latest.
    let home = store.resolve_page_home("pg_f_en", &[]).unwrap();
    assert_eq!(home.version_id, "v-e-old");
    assert_eq!(home.unit_id, "u3");

    // But a switch never crosses modules: the English
    // versions belong to u3, not to this entry's module,
    // so they are no set members and the entry stays
    // missing — the cross row lends the borrowing layer
    // a reference, never a presentation.
    let out = store.lang_switch_resolve(&[item("v-zh4")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.entry.is_none());
    assert!(r.home.is_none());
    assert_eq!(r.missing_pages, vec!["pg_f".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- A2 retired: no backtrack, no borrowing ----------

#[test]
fn bound_history_alone_never_lands_a_switch() {
    let root = temp_root("bt-nearest");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}
             {}
             {}",
            version_sql("v-a1", "r-zh", "1.0.0", 1, &["pg_a1"], "zh"),
            version_sql("v-a2", "r-zh", "1.1.0", 2, &["pg_a2"], "zh"),
            version_sql("v-a3", "r-zh", "1.2.0", 3, &["pg_a3"], "zh"),
            version_sql("v-e1", "r-en", "1.0.0", 4, &["pg_a1_en"], "en"),
            version_sql("v-e2", "r-en", "1.1.0", 5, &["pg_a2_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // Both earlier states of the Chinese line were bound
    // by rows to English versions — under the pairing
    // model the current version (1.2.0) borrowed the
    // nearest one's counterpart through the backtrack.
    // The set model retires the backtrack: v-a3's set is
    // itself alone (no English version carries 1.2.0),
    // so the entry stays missing and names its page.
    store
        .add_page_binding("u1", "v-a1", 0, "v-e1", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-a2", 0, "v-e2", 0, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-a3")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.entry.is_none());
    assert!(r.home.is_none());
    assert_eq!(r.missing_pages, vec!["pg_a3".to_string()]);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert!(!r.pairs[0].backtracked);
    assert!(r.pairs[0].via_page_id.is_empty());
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn never_bound_stays_missing() {
    let root = temp_root("bt-never");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             {}
             {}",
            version_sql("v-b1", "r-zh", "1.0.0", 1, &["pg_b1"], "zh"),
            version_sql("v-b2", "r-zh", "1.1.0", 2, &["pg_b2"], "zh"),
        ),
    );
    let store = Store::open(&root).unwrap();

    let out = store.lang_switch_resolve(&[item("v-b2")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_b2".to_string()]);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert!(!r.pairs[0].backtracked);
    assert!(r.pairs[0].via_page_id.is_empty());
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn page_stays_missing_without_a_set_member() {
    let root = temp_root("bt-marked");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-c1", "r-zh", "1.0.0", 1, &["pg_c1"], "zh"),
            version_sql("v-c2", "r-zh", "1.1.0", 2, &["pg_c2"], "zh"),
            version_sql("v-ec", "r-en", "1.0.0", 3, &["pg_c1_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // Rows and a missing mark stand against the older
    // state; the current version (1.1.0) has no English
    // set member, so it stays missing on its own —
    // nothing is borrowed and no mark needs to block
    // anything.
    store
        .add_page_binding("u1", "v-c1", 0, "v-ec", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-c2", 0, "v-ec", -1, "missing", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-c2")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_c2".to_string()]);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert!(!r.pairs[0].backtracked);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn rows_to_a_draft_counterpart_land_nowhere() {
    let root = temp_root("bt-stop");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}
             {}
             {}",
            version_sql("v-d1", "r-zh", "1.0.0", 1, &["pg_d1"], "zh"),
            version_sql("v-d2", "r-zh", "1.1.0", 2, &["pg_d2"], "zh"),
            version_sql("v-d3", "r-zh", "1.2.0", 3, &["pg_d3"], "zh"),
            version_sql("v-ed1", "r-en", "1.0.0", 4, &["pg_d1_en"], "en"),
            version_sql("v-ed2", "r-en", "1.1.0", 5, &["pg_d2_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    store
        .add_page_binding("u1", "v-d1", 0, "v-ed1", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-d2", 0, "v-ed2", 0, "manual", "tester")
        .unwrap();

    // v-d3 (1.2.0) has no English set member; the rows
    // against its line's earlier states name nothing for
    // it — the pair is empty, unborrowed, and the entry
    // names its page missing.
    let out = store.lang_switch_resolve(&[item("v-d3")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_d3".to_string()]);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert_eq!(r.pairs[0].to_slot, -1);
    assert!(!r.pairs[0].backtracked);
    assert!(r.pairs[0].via_page_id.is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn merge_lineage_alone_never_switches() {
    let root = temp_root("bt-merge");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             INSERT INTO page_aliases(loser_id, winner_id, author, created_ms, note) VALUES('pg_mold', 'pg_m', 'tester', 5, '');
             {}
             {}
             {}",
            version_sql("v-old", "r-zh", "1.0.0", 1, &["pg_x", "pg_mold"], "zh"),
            version_sql("v-new", "r-zh", "1.1.0", 2, &["pg_m"], "zh"),
            version_sql("v-em", "r-en", "1.0.0", 3, &["pg_m_en"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // pg_mold was bound and later merged into pg_m; the
    // pairing model let pg_m borrow that binding through
    // the merge lineage. The set model reads membership
    // only: v-new (1.1.0) has no English member, so the
    // entry stays missing.
    store
        .add_page_binding("u1", "v-old", 1, "v-em", 0, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-new")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_m".to_string()]);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert!(!r.pairs[0].backtracked);
    assert!(r.pairs[0].via_page_id.is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- block-pair: no positional fallback (set model) ----------

#[test]
fn unbound_same_block_pair_stays_missing() {
    let root = temp_root("bp-basic");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1", "pg_2"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_1e", "pg_2e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // The English version stands in the same module at
    // the same slots — but at ANOTHER number (2.0.0), so
    // it is no member of this version's set: the entry
    // stays in its own language and names both pages.
    // The set is itself alone, so the base fallback has
    // nothing to offer and no home is named; the union
    // names only the entry's own language.
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.entry.is_none());
    assert!(r.home.is_none());
    assert_eq!(r.pairs.len(), 2);
    assert!(r.pairs.iter().all(|p| p.to_page_id.is_empty()));
    assert!(r.pairs.iter().all(|p| !p.backtracked));
    assert!(r.pairs.iter().all(|p| p.via_page_id.is_empty()));
    assert_eq!(
        r.missing_pages,
        vec!["pg_1".to_string(), "pg_2".to_string()]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn set_member_is_the_same_number_version() {
    let root = temp_root("bp-number");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}
             {}",
            version_sql("v-zh2", "r-zh", "2.0.0", 1, &["pg_a", "pg_b"], "zh"),
            version_sql("v-e1", "r-en", "1.0.0", 2, &["pg_a1e", "pg_b1e"], "en"),
            version_sql("v-e2", "r-en", "2.0.0", 3, &["pg_a2e", "pg_b2e"], "en"),
            version_sql("v-e3", "r-en", "3.0.0", 4, &["pg_a3e", "pg_b3e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // Three English versions stand in the module; the
    // one carrying the source's number (2.0.0) IS the
    // set member and lends its whole list — neither the
    // line's newest nor its oldest is consulted.
    let out = store.lang_switch_resolve(&[item("v-zh2")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-e2");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(
        entry.excerpt_slots.as_deref(),
        Some(&["pg_a2e".to_string(), "pg_b2e".to_string()][..])
    );
    assert_eq!(
        out.available_langs,
        vec!["zh".to_string(), "en".to_string()]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn latest_published_line_does_not_pair_without_bindings() {
    let root = temp_root("bp-latest");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_a"], "zh"),
            version_sql("v-e2", "r-en", "2.0.0", 2, &["pg_a2e"], "en"),
            version_sql("v-e3", "r-en", "3.0.0", 3, &["pg_a3e"], "en"),
        ),
    );
    // The line's newest version is an unpublished
    // draft: it never represents the line.
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "UPDATE versions SET status='draft' WHERE id='v-e3'",
        rusqlite::params![],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&root).unwrap();

    // No 1.0.0 on the English line and nothing bound:
    // the latest PUBLISHED version (2.0.0) does not
    // represent the line for an unbound entry — the
    // retired layer's fallback landed there; the set
    // model has no such landing, and the entry stays
    // missing.
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
    assert_eq!(r.missing_pages, vec!["pg_a".to_string()]);
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn unbound_pages_all_report_missing_no_overflow_clamp() {
    let root = temp_root("bp-overflow");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1", "pg_2", "pg_3"], "zh"),
            version_sql("v-en", "r-en", "2.0.0", 2, &["pg_1e", "pg_2e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // The English version carries another number, so
    // nothing is bound: EVERY page reports missing — the
    // in-range pages pair with nothing either. There is
    // no overflow question left to clamp: unbound is
    // unbound, at every slot.
    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(
        r.missing_pages,
        vec!["pg_1".to_string(), "pg_2".to_string(), "pg_3".to_string()]
    );
    assert!(r.pairs.iter().all(|p| p.to_page_id.is_empty()));
    assert!(!r.pairs[2].marked_missing);
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn set_presentation_ignores_pairing_rows() {
    let root = temp_root("bp-explicit");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1", "pg_2"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_1e", "pg_2e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // A stock pairing row claims page 1 belongs with the
    // English page at slot 1. Under the set model the
    // row defines nothing: the two versions share the
    // number, the entry switches whole onto the member,
    // and the display pairs run positionally — page 1
    // with pg_1e, NOT with the row's pg_2e.
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", 1, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(
        entry.excerpt_slots.as_deref(),
        Some(&["pg_1e".to_string(), "pg_2e".to_string()][..])
    );
    assert_eq!(r.pairs[0].to_page_id, "pg_1e");
    assert_eq!(r.pairs[1].to_page_id, "pg_2e");
    assert!(r.missing_pages.is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn missing_mark_row_no_longer_blocks_a_set_member() {
    let root = temp_root("bp-marked");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_1e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // A stock missing-mark row stands against the page.
    // Under the set model the mark defines nothing: the
    // shared number binds, and the entry switches whole
    // onto the member.
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", -1, "missing", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en");
    assert!(r.missing_pages.is_empty());
    assert_eq!(r.pairs[0].to_page_id, "pg_1e");
    assert!(!r.pairs[0].marked_missing);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn kept_probe_names_own_and_set_languages() {
    let root = temp_root("bp-probe");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_1"], "zh"),
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_1e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // The harvest-only probe (no target) learns the
    // entry's own language and its set's: the English
    // version shares the number, so it IS a member and
    // its language is offered. (An English version at
    // another number would name nothing.)
    let out = store.lang_switch_resolve(&[item("v-zh")], "");
    assert_eq!(out.entries[0].state, "kept");
    assert_eq!(
        out.available_langs,
        vec!["zh".to_string(), "en".to_string()]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ----------------------------------------------------------------
// Kept-shortcut veto (user ruling 2026-12-03, restated
// for the version-set model 2026-12-05): the fed
// version's effective language is read off its stamp
// alone, and a version born in a target-language
// rendition can hold source-language pages under that
// stamp. The plain shortcut kept such an entry without
// ever looking further — the user's "明明都绑定了"
// case. Under the set model the veto is membership:
// another version of the same module carrying the SAME
// number and speaking the target language vetoes the
// shortcut and the entry resolves onto that member; a
// genuine target-language entry whose set holds no
// other target-language member keeps exactly as before.
// ----------------------------------------------------------------

#[test]
fn kept_vetoed_by_set_member_when_stamp_disagrees_with_content() {
    let root = temp_root("kept-veto-binding");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en-b', 'u1', 'alt', 'en');
             {}
             {}
             {}",
            version_sql("v-zh", "r-zh", "2.0.0", 1, &["pg_z1"], "zh"),
            version_sql("v-fake", "r-en", "1.0.0", 2, &["pg_z1"], "en"),
            version_sql("v-en", "r-en-b", "1.0.0", 3, &["pg_e1"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // v-fake was born in the English rendition and
    // wears the en stamp, but the page it holds is the
    // Chinese page — the same entity the Chinese
    // version holds. Its set is {v-fake, v-en}: the
    // genuine English version carries the same number.
    // (The Chinese version holds the same page entity
    // too, but at its own number 2.0.0 — no member.)

    // The fed version's own language reads en, so the
    // plain shortcut would keep the entry unheard; the
    // set member vetoes it and the entry switches onto
    // the genuine English version.
    let out = store.lang_switch_resolve(&[item("v-fake")], "en");
    // The union names the version's own language and
    // its set's: v-fake's set is {v-fake, v-en}, both
    // English. Chinese stands in the module (v-zh holds
    // the same page entity) but at another number, so
    // it is not switchable surface.
    assert_eq!(out.available_langs, vec!["en".to_string()]);
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en");
    let entry = r.entry.as_ref().unwrap();
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-en"
    ));
    assert_eq!(r.pairs[0].from_page_id, "pg_z1");
    assert_eq!(r.pairs[0].to_page_id, "pg_e1");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn kept_stands_when_the_only_counterpart_is_positional() {
    let root = temp_root("kept-veto-block");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en-a', 'u1', 'std', 'en');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en-b', 'u1', 'alt', 'en');
             {}
             {}",
            version_sql("v-fake", "r-en-a", "1.0.0", 1, &["pg_z1"], "en"),
            version_sql("v-en", "r-en-b", "2.0.0", 2, &["pg_e1"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // The module holds a second, distinct English line
    // whose page at the same slot is a different entity
    // — but it carries ANOTHER number, so it is no set
    // member and NOT evidence: nothing vetoes the kept
    // shortcut, and the entry stands in its own
    // (stamped) language with identity pairs. (Under
    // the retired pairing/positional layers this
    // fixture landed on v-en.)
    let out = store.lang_switch_resolve(&[item("v-fake")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "kept");
    assert_eq!(r.pairs[0].to_page_id, "pg_z1");
    assert!(!r.pairs[0].backtracked);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn genuine_target_language_entry_still_keeps() {
    let root = temp_root("kept-genuine");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u1', 'std', 'en');
             {}
             {}
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_z1", "pg_z2"], "zh"),
            version_sql("v-e-old", "r-en", "1.0.0", 2, &["pg_e0a", "pg_e0b"], "en"),
            version_sql("v-real", "r-en", "2.0.0", 3, &["pg_e1", "pg_e2"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // The genuine English pages ARE bound — to their
    // Chinese counterparts. A binding toward another
    // language is not evidence for this target, and
    // the older version of the SAME English line is
    // the same line, never a counterpart: the entry
    // keeps exactly as before the veto existed.
    store
        .add_page_binding("u1", "v-zh", 0, "v-real", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-zh", 1, "v-real", 1, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-real")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "kept");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-real");
    assert!(r.entry.is_none());
    assert_eq!(r.pairs[0].to_page_id, "pg_e1");
    assert_eq!(r.pairs[1].to_page_id, "pg_e2");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn zh_stamped_entry_behavior_unchanged() {
    let root = temp_root("kept-zh-regression");
    seed(
        &root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u1', 'std', 'zh');
             {}",
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_z1"], "zh"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // Own language: kept, exactly as before.
    let kept = store.lang_switch_resolve(&[item("v-zh")], "zh");
    assert_eq!(kept.entries[0].state, "kept");
    assert_eq!(kept.entries[0].home.as_ref().unwrap().version_id, "v-zh");

    // A language the block does not hold at all: the
    // entry reports missing, exactly as before — the
    // veto only ever guards the kept shortcut, it
    // never widens or narrows the foreign resolution.
    let missing = store.lang_switch_resolve(&[item("v-zh")], "en");
    assert_eq!(missing.entries[0].state, "missing");
    assert_eq!(
        missing.entries[0].missing_pages,
        vec!["pg_z1".to_string()]
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
