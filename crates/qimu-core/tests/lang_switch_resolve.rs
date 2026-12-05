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
//!
//! The block-pair section at the end ORIGINALLY covered
//! the block-level positional fallback (user ruling
//! 2026-12-03 16:45). That layer is RETIRED by the
//! binding-set model (user ruling 2026-12-05 01:37):
//! entry resolution reads explicit binding sets only —
//! a page no binding row speaks for has no counterpart,
//! however the block around it is populated, and the
//! available-language union names the entry's own
//! language, its binding set's languages, and the
//! languages of the homes its pages actually land on —
//! never a language the block merely holds. The section
//! below now pins THAT caliber against the same
//! fixtures the positional layer was proven on.
//!
//! The kept-veto section at the end covers the
//! counterpart-evidence veto on the kept shortcut
//! (user ruling 2026-12-03): a version whose stamp
//! disagrees with its pages (born in a target-language
//! rendition, holding source-language pages) no longer
//! keeps unheard when a binding stands against it; a
//! merely positional counterpart is no longer evidence
//! (2026-12-05 set model), so a version whose only
//! would-be counterpart is positional keeps exactly as
//! a genuine target-language entry does.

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
    // The marked page itself contributes nothing and
    // stays missing — and the union names NO English
    // (binding-set model, user ruling 2026-12-05
    // 01:37): the block HOLDS an English version
    // (v-en3), but no binding row reaches it — the
    // only row naming it is the missing mark, which is
    // a declaration of absence, not set membership —
    // and no page lands there, so English is not
    // switchable surface for this entry. (Under the
    // retired block harvest this assert read
    // [zh, en].)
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
    // The union names English because the entry's page
    // actually LANDS there: a home a page reaches —
    // by a direct row or, as here, by the backtrack's
    // borrowing — names its language (binding-set
    // model, user ruling 2026-12-05 01:37). It is the
    // landing that speaks, not the block: the standing
    // English versions v-e1 / v-e2 merely existing in
    // the block would name nothing by themselves (the
    // retired block harvest did exactly that).
    assert_eq!(
        out.available_langs,
        vec!["zh".to_string(), "en".to_string()]
    );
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
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_1e", "pg_2e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // Zero binding rows: under the binding-set model
    // (user ruling 2026-12-05 01:37) the same-slot
    // English pages are NOT counterparts — no row
    // speaks for them — so the entry stays in its own
    // language and names both pages. (The retired
    // positional layer switched this fixture whole
    // onto v-en.) The version's set is itself alone,
    // so the base fallback has nothing to offer and no
    // home is named; the union names only the entry's
    // own language.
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
fn no_number_preference_without_bindings() {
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

    let out = store.lang_switch_resolve(&[item("v-zh2")], "en");
    let r = &out.entries[0];
    // Three English versions stand in the block — the
    // source's own number (2.0.0) among them — but no
    // binding row names any of them: under the set
    // model there is no positional same-number
    // preference to land by, and the entry stays
    // missing. (The retired layer landed on v-e2 by
    // the shared number.)
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
    assert_eq!(
        r.missing_pages,
        vec!["pg_a".to_string(), "pg_b".to_string()]
    );
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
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
            version_sql("v-en", "r-en", "1.0.0", 2, &["pg_1e", "pg_2e"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // No bindings at all: EVERY page reports missing —
    // the in-range pages pair with nothing either (the
    // retired layer paired pages 1–2 positionally and
    // named only the overflowing page 3). There is no
    // overflow question left to clamp: unbound is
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
fn explicit_binding_pairs_only_its_own_page() {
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
    // Page 1 is explicitly bound to the English page at
    // slot 1 — not its positional partner.
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", 1, "manual", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    // The explicit row pairs its own page — to the
    // English page at slot 1, exactly as written. The
    // second page has no row: under the set model it
    // pairs with NOTHING (the retired layer paired it
    // positionally with the same pg_2e), so the entry
    // as a whole stays missing, naming that page. The
    // set {v-zh, v-en} holds a published English
    // member, so the base fallback does not fire and
    // no home is named.
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
    assert_eq!(
        r.pairs[0].to_page_id, "pg_2e",
        "the row pairs its page as written"
    );
    assert!(r.pairs[1].to_page_id.is_empty());
    assert_eq!(r.missing_pages, vec!["pg_2".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn block_positional_marked_missing_stays_missing() {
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
    // An explicit missing mark is the standing
    // declaration about this page: the positional
    // fallback may not override it either.
    store
        .add_page_binding("u1", "v-zh", 0, "v-en", -1, "missing", "tester")
        .unwrap();

    let out = store.lang_switch_resolve(&[item("v-zh")], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(r.missing_pages, vec!["pg_1".to_string()]);
    assert!(r.pairs[0].marked_missing);
    assert!(r.pairs[0].to_page_id.is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn kept_probe_names_only_own_and_bound_languages() {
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
    // entry's own language and its binding set's —
    // nothing else. English stands in this block but
    // no binding row names it, so it is NOT offered
    // (the retired block harvest offered it).
    let out = store.lang_switch_resolve(&[item("v-zh")], "");
    assert_eq!(out.entries[0].state, "kept");
    assert_eq!(out.available_langs, vec!["zh".to_string()]);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

// ----------------------------------------------------------------
// Kept-shortcut veto (user ruling 2026-12-03): the fed
// version's effective language is read off its stamp
// alone, and a version born in a target-language
// rendition can hold source-language pages under that
// stamp. The plain shortcut kept such an entry without
// ever consulting its bindings — the user's "明明都绑
// 定了" case. Standing counterpart evidence (a direct
// binding or a bound earlier state) vetoes the
// shortcut and the entry resolves in full; a genuine
// target-language entry with no such evidence keeps
// exactly as before. A block-level positional
// counterpart was evidence too until the binding-set
// model retired the positional layer (user ruling
// 2026-12-05 01:37) — it vetoes nothing now.
// ----------------------------------------------------------------

#[test]
fn kept_vetoed_by_binding_when_stamp_disagrees_with_content() {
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
            version_sql("v-zh", "r-zh", "1.0.0", 1, &["pg_z1"], "zh"),
            version_sql("v-fake", "r-en", "1.0.0", 2, &["pg_z1"], "en"),
            version_sql("v-en", "r-en-b", "1.0.0", 3, &["pg_e1"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();
    // v-fake was born in the English rendition and
    // wears the en stamp, but the page it holds is the
    // Chinese page — the same entity the Chinese
    // version holds. That page, as it stands inside
    // v-fake, is bound to the genuine English page.
    store
        .add_page_binding("u1", "v-fake", 0, "v-en", 0, "manual", "tester")
        .unwrap();

    // The fed version's own language reads en, so the
    // plain shortcut would keep the entry unheard; the
    // standing binding vetoes it and the entry switches
    // onto the genuine English version.
    let out = store.lang_switch_resolve(&[item("v-fake")], "en");
    // The union names the version's own language and
    // its binding set's: v-fake's set is {v-fake, v-en},
    // both English. Chinese stands in the block (v-zh
    // holds the same page entity) but no binding path
    // reaches it from this version, so it is not
    // switchable surface (the retired block harvest
    // named it).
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
            version_sql("v-en", "r-en-b", "1.0.0", 2, &["pg_e1"], "en"),
        ),
    );
    let store = Store::open(&root).unwrap();

    // No binding rows at all. The block holds a second,
    // distinct English line whose page at the same slot
    // is a different entity — but under the binding-set
    // model (user ruling 2026-12-05 01:37) a positional
    // counterpart is NOT evidence: nothing vetoes the
    // kept shortcut, and the entry stands in its own
    // (stamped) language with identity pairs. (The
    // retired positional layer vetoed the shortcut and
    // landed this fixture on v-en.)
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
