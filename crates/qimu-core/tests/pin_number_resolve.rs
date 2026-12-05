//! Pin-by-number resolution (user ruling 2026-12-05
//! 13:51), the working face's two calibers:
//!
//! - Follow-latest presents, in any language, THAT
//!   language's own newest numbered version of the
//!   module — the user's worked example: a module whose
//!   Chinese head is 2.3, English head 2.1 and Korean
//!   head 5.6, the three standing unbound, presents
//!   2.3 / 2.1 / 5.6 as the presentation language
//!   moves. Bindings neither grant nor gate it. When
//!   the module holds nothing in the presented
//!   language, the highest-ranked head it does hold
//!   stands in under the missing mark.
//! - A pin locks a NUMBER: the anchor row's version
//!   set speaks — under the version-set model (user
//!   ruling 2026-12-05 15:56) the set is the versions of
//!   the module carrying that number, and carrying the
//!   number IS the binding. The set holding a member in
//!   the presented language presents that member;
//!   holding none, the entry stands missing — never the
//!   presented language's own line head. Binding a
//!   member in (renumbering it onto the number) and
//!   unbinding it again (renumbering it out) move the
//!   presentation with the set, computed live.

use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::store::{LangSwitchItem, Store};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-pin-number-{tag}-{}-{stamp}",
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

/// One module, three language lines: Chinese head 2.3
/// (with 2.0 and 1.0 below it), English head 2.1 (with
/// a 2.0 below it — the same number as the Chinese 2.0,
/// so under the set model those two form the 2.0 set),
/// Korean head 5.6. No binding rows anywhere: numbers
/// alone carry the membership.
fn seed_three_lines(root: &Path) {
    seed(
        root,
        &format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u', 'U', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-zh', 'u', 'std', 'zh');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-en', 'u', 'std', 'en');
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r-ko', 'u', 'std', 'ko');
             {}
             {}
             {}
             {}
             {}
             {}",
            version_sql("v-zh10", "r-zh", "1.0.0", 10, &["p-zh10a"], "zh"),
            version_sql("v-zh20", "r-zh", "2.0.0", 20, &["p-zh20a"], "zh"),
            version_sql("v-zh23", "r-zh", "2.3.0", 30, &["p-zh23a"], "zh"),
            version_sql("v-en20", "r-en", "2.0.0", 15, &["p-en20a"], "en"),
            version_sql("v-en21", "r-en", "2.1.0", 25, &["p-en21a"], "en"),
            version_sql("v-ko56", "r-ko", "5.6.0", 35, &["p-ko56a"], "ko"),
        ),
    );
}

fn item(version_id: &str, follow_latest: bool) -> LangSwitchItem {
    LangSwitchItem {
        version_id: version_id.to_string(),
        pages: None,
        follow_latest,
    }
}

fn entry(rendition: &str, lang: &str, policy: EntryPolicy) -> IndexEntry {
    IndexEntry {
        unit_id: Id("u".to_string()),
        rendition_id: Id(rendition.to_string()),
        lang: lang.to_string(),
        policy,
        locked_semver: None,
        excerpt_slots: None,
        provisional: None,
    }
}

/// The user's worked example, end to end: the three
/// heads present under their own languages, from any
/// of the three sources, and the home resolver reads
/// each entry's own-language head the same way.
#[test]
fn follow_latest_presents_each_languages_own_head() {
    let root = temp_root("follow-heads");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-zh23", true)], "en");
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(
        out.entries[0].home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-en21"),
        "English presentation is the English line's own head"
    );
    assert!(out.entries[0].pairs.iter().all(|p| !p.marked_missing));

    let out = store
        .lang_switch_resolve(&[item("v-zh23", true)], "ko");
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(
        out.entries[0].home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-ko56"),
        "Korean presentation is the Korean line's own head"
    );

    let out = store
        .lang_switch_resolve(&[item("v-zh23", true)], "zh");
    assert_eq!(out.entries[0].state, "kept");

    // Symmetry: feeding any line's head resolves the
    // same per-language heads.
    let out = store
        .lang_switch_resolve(&[item("v-en21", true)], "zh");
    assert_eq!(out.entries[0].state, "bound");
    assert_eq!(
        out.entries[0].home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-zh23")
    );

    // The home resolver is one caliber with the
    // presentation: each entry's own-language head.
    let zh = store
        .resolve_entry_version(&entry("r-zh", "zh", EntryPolicy::FollowLatest))
        .unwrap()
        .expect("zh head exists");
    assert_eq!(zh.id, "v-zh23");
    let en = store
        .resolve_entry_version(&entry("r-en", "en", EntryPolicy::FollowLatest))
        .unwrap()
        .expect("en head exists");
    assert_eq!(en.id, "v-en21");
    let ko = store
        .resolve_entry_version(&entry("r-ko", "ko", EntryPolicy::FollowLatest))
        .unwrap()
        .expect("ko head exists");
    assert_eq!(ko.id, "v-ko56");
}

/// A pinned Chinese 2.3: no other version of the
/// module carries 2.3.0, so the set holds no English
/// member and the English presentation stands missing
/// — NOT the English line head (2.1), even though the
/// module holds English versions.
#[test]
fn pinned_number_without_target_member_falls_back_marked() {
    let root = temp_root("pin-fallback");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-zh23", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(
        r.home.is_none(),
        "no English member stands in the set, so no English home may be named"
    );
    assert!(r.entry.is_none());
}

/// presentation falls back to the pinned version
/// itself under the missing mark — NOT to the English
/// line head (2.1), and NOT to the same-number English
/// 2.0 the bindings do not reach (stock same-number
/// unbound versions exist; the bare number never
/// unions them in).
#[test]
fn pinned_number_without_target_member_falls_back_marked() {
    let root = temp_root("pin-fallback");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-zh20", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(
        r.home.is_none(),
        "no English member stands in the set, so no English home may be named"
    );
    assert!(r.entry.is_none());
}

/// The English 2.0 carries the pinned Chinese 2.0's
/// number, so it IS the set's English member: the
/// English presentation takes it, unmarked — no
/// binding rows anywhere, the number is the binding.
#[test]
fn pinned_number_takes_the_same_number_member() {
    let root = temp_root("pin-bound");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-zh20", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(
        r.home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-en20"),
        "the set's English member presents, at the pinned number"
    );
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
    assert!(r.missing_pages.is_empty());
}

/// makes the English presentation take the member,
/// unmarked — the set changed, the resolution follows
/// it live.
#[test]
fn pinned_number_takes_the_bound_member_after_binding() {
    let root = temp_root("pin-bound");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();
    store
        .add_page_binding("u", "v-zh20", 0, "v-en20", 0, "manual", "tester")
        .unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-zh20", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "bound");
    assert_eq!(
        r.home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-en20"),
        "the set's English member presents, at the pinned number"
    );
    assert!(r.pairs.iter().all(|p| !p.marked_missing));
    assert!(r.missing_pages.is_empty());
}

/// Unbinding the English member (renumbering it out
/// of the set) returns the English presentation to
/// missing. This asserts on resolution state and
/// homes, never on the departed version's new number.
#[test]
fn unbinding_the_member_returns_the_pinned_presentation_to_fallback() {
    let root = temp_root("pin-unbound");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();
    store.unbind_version_from_set("u", "v-en20").unwrap();
    assert_ne!(
        store.get_version("v-en20").unwrap().semver,
        "2.0.0",
        "the departed member left the set's number"
    );

    let out = store
        .lang_switch_resolve(&[item("v-zh20", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
}

/// set: the English presentation returns to the
/// fallback under the missing mark. (Deleting the
/// last binding may renumber the departed version —
/// the forward-only numbering rule — so this asserts
/// on resolution state and homes, never on the
/// departed version's number.)
#[test]
fn unbinding_the_member_returns_the_pinned_presentation_to_fallback() {
    let root = temp_root("pin-unbound");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();
    store
        .add_page_binding("u", "v-zh20", 0, "v-en20", 0, "manual", "tester")
        .unwrap();
    let rows = store.list_page_bindings("u").unwrap();
    assert_eq!(rows.len(), 1);
    for row in &rows {
        store.delete_page_binding("u", &row.id).unwrap();
    }

    let out = store
        .lang_switch_resolve(&[item("v-zh20", false)], "en");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
}

/// The presented language does not exist in the
/// module at all (Japanese, and the module holds
/// none): follow-latest falls back to the
/// highest-ranked head the module holds — Chinese by
/// the standing base order — under the missing mark.
/// Fed from the Chinese head itself, the fallback IS
/// the source: a plain missing result, pairs marked.
#[test]
fn follow_latest_falls_back_to_the_highest_ranked_head_marked() {
    let root = temp_root("follow-fallback");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let out = store
        .lang_switch_resolve(&[item("v-en21", true)], "ja");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert_eq!(
        r.home.as_ref().map(|h| h.version_id.as_str()),
        Some("v-zh23"),
        "the highest-ranked head the module holds stands in"
    );
    assert!(r.pairs.iter().all(|p| p.marked_missing));
    assert_eq!(
        r.entry.as_ref().map(|e| e.lang.as_str()),
        Some("zh"),
        "the stand-in wears its own language, so the face marks it"
    );

    let out = store
        .lang_switch_resolve(&[item("v-zh23", true)], "ja");
    let r = &out.entries[0];
    assert_eq!(r.state, "missing");
    assert!(r.home.is_none());
    assert!(r.pairs.iter().all(|p| p.marked_missing));
}

/// A pin names a version by identity, and the row may
/// stand in another rendition of the module (moved by
/// a merge, or named across renditions by a switched
/// view's quick-strip pick): the home resolver lands
/// on the row itself, not on a substitute inside the
/// entry's own rendition.
#[test]
fn cross_rendition_pin_resolves_by_identity() {
    let root = temp_root("pin-identity");
    seed_three_lines(&root);
    let store = Store::open(&root).unwrap();

    let pinned = store
        .resolve_entry_version(&entry(
            "r-zh",
            "zh",
            EntryPolicy::Locked {
                version_id: Id("v-en20".to_string()),
            },
        ))
        .unwrap()
        .expect("the named row resolves");
    assert_eq!(pinned.id, "v-en20");
}
