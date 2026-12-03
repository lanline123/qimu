//! Whole-language switch resolution coverage
//! (langswitch line A, user ruling 2026-12-03): the batch
//! counterpart resolution an index / showroom switches
//! by. Counterparts come from the page bindings ONLY —
//! never from guessing a rendition's language — and land
//! on the counterpart page's standing home (the public
//! `resolve_page_home`: published versions, single-page
//! wrapper first, then earliest created), so a
//! counterpart that lives only in a historical version
//! pins THAT version. An entry whose pages cannot all
//! land stays in its own language and names the pages.
//!
//! Seeding follows the stock-rows pattern: the first
//! open builds the schema, rows go in through raw SQL,
//! bindings are then written through the real binding
//! APIs, and the resolution runs on a reopened store.
//!
//! The A2 section below covers the version-history
//! backtrack (user ruling 2026-12-03 14:41): a page with
//! no binding of its own borrows the counterpart of the
//! nearest earlier state of its slot / page lineage that
//! was bound; never-bound stays missing, an explicit
//! missing mark blocks the walk, and the walk stops at
//! the nearest bound state without punching through.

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
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", 0, "manual", "tester")
        .unwrap();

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

    // The reverse direction reads the same row from its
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
fn cross_unit_counterpart_binds() {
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

    let out = store.lang_switch_resolve(&[item("v-zh2")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-en2");
    let entry = r.entry.as_ref().unwrap();
    assert_eq!(entry.unit_id.0, "u2");
    assert_eq!(entry.rendition_id.0, "r-en2");
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-en2"
    ));
    assert_eq!(r.pairs[0].to_page_id, "pg_c_en");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn unbound_and_marked_pages_report_missing() {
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
    // pg_d is explicitly marked as having no English
    // counterpart; pg_e was simply never bound.
    store
        .add_page_binding("u1", "v-zh3", 0, "v-en3", -1, "missing", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-zh3")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.entry.is_none());
    assert!(r.home.is_none());
    assert_eq!(
        r.missing_pages,
        vec!["pg_d".to_string(), "pg_e".to_string()]
    );
    assert_eq!(r.pairs.len(), 2);
    assert!(r.pairs[0].marked_missing, "the marked page says so");
    assert!(!r.pairs[1].marked_missing, "the unbound page does not");
    assert!(r.pairs.iter().all(|p| p.to_page_id.is_empty()));
    // A language a page is merely MARKED missing in has
    // no counterpart to show: it never enters the union.
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn counterpart_living_only_in_a_historical_version_pins_it() {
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

    // The generalized public resolver itself: pg_f_en
    // lives only in the historical 1.0.0 — that version
    // is its home, never the block's latest.
    let home = store.resolve_page_home("pg_f_en", &[]).unwrap();
    assert_eq!(home.version_id, "v-e-old");
    assert_eq!(home.unit_id, "u3");

    let out = store.lang_switch_resolve(&[item("v-zh4")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-e-old");
    let entry = r.entry.as_ref().unwrap();
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-e-old"
    ));
    assert_eq!(entry.locked_semver.as_deref(), Some("1.0.0"));
    assert_eq!(r.pairs[0].to_page_id, "pg_f_en");
    assert_eq!(r.pairs[0].to_slot, 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ---------- A2: version-history backtrack ----------

#[test]
fn backtrack_borrows_nearest_bound_state() {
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
    // Both earlier states of the slot were bound; the
    // current page (pg_a3) never was.
    store
        .add_page_binding("u1", "v-a1", 0, "v-e1", 0, "manual", "tester")
        .unwrap();
    store
        .add_page_binding("u1", "v-a2", 0, "v-e2", 0, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-a3")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    // The NEAREST bound state (pg_a2 in 1.1.0) lends its
    // counterpart — not the older pg_a1 binding.
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-e2");
    let entry = r.entry.as_ref().unwrap();
    assert!(matches!(
        &entry.policy,
        EntryPolicy::Locked { version_id } if version_id.0 == "v-e2"
    ));
    assert_eq!(
        entry.excerpt_slots.as_deref(),
        Some(&["pg_a2_en".to_string()][..])
    );
    assert_eq!(r.pairs[0].from_page_id, "pg_a3");
    assert_eq!(r.pairs[0].to_page_id, "pg_a2_en");
    assert!(r.pairs[0].backtracked, "the hit came from history");
    assert_eq!(r.pairs[0].via_page_id, "pg_a2");
    assert!(!r.pairs[0].marked_missing);
    // The backtrack does NOT widen the language union:
    // options still come from the current pages' own
    // bindings, and pg_a3 is bound into nothing.
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn backtrack_never_bound_stays_missing() {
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
fn backtrack_marked_missing_blocks_the_walk() {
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
    // The older state WAS bound — but the current page
    // carries an explicit missing mark for English, and
    // the mark is the standing declaration about it: no
    // backtrack may override it.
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
    assert!(r.pairs[0].marked_missing);
    assert!(r.pairs[0].to_page_id.is_empty());
    assert!(!r.pairs[0].backtracked);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn backtrack_stops_at_nearest_bound_state_without_home() {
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
    drop(store);
    // The nearest bound state's counterpart loses its
    // only published home: it now lives in a draft only.
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute(
        "UPDATE versions SET status='draft' WHERE id='v-ed2'",
        rusqlite::params![],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&root).unwrap();

    let out = store.lang_switch_resolve(&[item("v-d3")], "en");
    let r = &out.entries[0];
    // The walk stopped at pg_d2's binding: its counterpart
    // is named (with no home), and the older pg_d1
    // binding — which HAS a home — is never reached.
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_d3".to_string()]);
    assert_eq!(r.pairs[0].to_page_id, "pg_d2_en");
    assert_eq!(r.pairs[0].to_slot, -1);
    assert!(r.pairs[0].backtracked);
    assert_eq!(r.pairs[0].via_page_id, "pg_d2");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn backtrack_uses_merge_predecessor_binding() {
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
    // pg_mold was bound at slot 1 of the old version and
    // later merged into pg_m. pg_m itself was never
    // bound, and its own slot history (slot 0: pg_x)
    // holds no binding either — only the merge lineage
    // reaches the old binding.
    store
        .add_page_binding("u1", "v-old", 1, "v-em", 0, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-new")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(r.home.as_ref().unwrap().version_id, "v-em");
    assert_eq!(r.pairs[0].from_page_id, "pg_m");
    assert_eq!(r.pairs[0].to_page_id, "pg_m_en");
    assert!(r.pairs[0].backtracked);
    assert_eq!(r.pairs[0].via_page_id, "pg_mold");
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
