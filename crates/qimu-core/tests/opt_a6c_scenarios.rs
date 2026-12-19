//! Line A6c scenario assertions (test-only): offline page
//! edits meeting the reconnect seats, review rejection
//! landing nothing, multilingual presentation, and the
//! duplicate-reference semantics (same page entity referenced
//! repeatedly; latest + fixed entries on one module).
//!
//! The reconnect refresh itself lives in the server crate
//! (`refresh_share_snapshot_changed`, pub(crate)); these
//! tests compose the exact core seats it drives —
//! `share_source_fingerprint` (change detector),
//! `share_snapshot_bytes` (re-assembly), `file_put`,
//! `set_share_snapshot` (library advance) and
//! `notify_share_update` — in the same order, so the core
//! contract the server sweep relies on is pinned here.

mod common;

use common::{deck_bytes_multi, deck_bytes_with_notes, temp_root};

use qimu_core::canon_presentation::CanonPresentation;
use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::store::{Store, SubmissionRec};
use rusqlite::Connection;
use std::path::Path;

fn table_count(root: &Path, table: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Import one deck into a fresh module; returns
/// (module_id, formal version id) — imports are born formal.
fn import_module(store: &mut Store, name: &str, deck: &[u8]) -> (String, String) {
    let module = store.create_module_record(name, "").unwrap();
    let version = import_into(store, &module.id, deck);
    (module.id, version)
}

/// Import one deck into an existing module as its next
/// formal version (the offline-edit landing shape: a page
/// edit that ships as a new formal number).
fn import_into(store: &mut Store, module_id: &str, deck: &[u8]) -> String {
    let opened = store.open_module_import(deck, Some("zh"), "deck").unwrap();
    let (version, _) = store.commit_module_import(module_id, &opened, deck).unwrap();
    assert_eq!(version.kind, VersionKind::Formal);
    version.id
}

fn entry(version_id: &str, module_id: &str, mode: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: format!("{{\"mode\":\"{mode}\"}}"),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

fn titles(p: &CanonPresentation) -> Vec<String> {
    p.page_sequence()
        .into_iter()
        .map(|(_, page)| page.title.clone())
        .collect()
}

/// One module, one zh page, one index with a single
/// follow-latest entry, published (pin board + live
/// showroom item). Returns (store, root, module, v1, index,
/// commit, item).
fn seed_published(
    tag: &str,
    page_text: &str,
) -> (Store, std::path::PathBuf, String, String, String, String, String) {
    let root = temp_root(tag);
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    let deck = deck_bytes_with_notes(&[(page_text, None)]);
    let (module_id, version_id) = import_module(&mut store, "场景模块", &deck);
    let index = store.create_module_index_in_group("场景索引", "g1", "").unwrap();
    let entries = vec![entry(&version_id, &module_id, "latest", "e-latest")];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit_id).unwrap();
    let item = store
        .insert_showroom_canonical(
            "场景演示",
            "",
            &index.id,
            &commit_id,
            "user-sender",
            "live",
            None,
            "dept",
        )
        .unwrap();
    (
        store,
        root,
        module_id,
        version_id,
        index.id,
        commit_id,
        item.id,
    )
}

/// Assemble + land a share snapshot exactly as the server
/// refresh seat does; returns (file_hash, changed).
fn land_snapshot(store: &Store, share_id: &str, kind: &str, item_id: &str) -> (String, bool) {
    let fingerprint = store.share_source_fingerprint(kind, item_id);
    assert!(!fingerprint.is_empty(), "source must present something");
    let bytes = store
        .share_snapshot_bytes(kind, item_id)
        .unwrap()
        .expect("snapshot bytes");
    let file_hash = store.file_put(&bytes).unwrap();
    let changed = store
        .set_share_snapshot(share_id, &file_hash, "场景.pptx", &fingerprint)
        .unwrap();
    (file_hash, changed)
}

#[test]
fn opt_a6c_offline_new_formal_version_reconnect_updates_share_and_demo() {
    let (mut store, _root, module_id, v1, index_id, commit_id, _item_id) =
        seed_published("a6c-offline", "离线前页");

    // Share the working index to a recipient who saves it
    // into their library (follow-latest tie).
    let share_id = store
        .create_share(
            "module_index",
            &index_id,
            "场景索引",
            "user-sender",
            "user",
            "user-recipient",
            "",
        )
        .unwrap();
    let (hash1, first_changed) = land_snapshot(&store, &share_id, "module_index", &index_id);
    assert!(!first_changed, "first landing is not an update");
    let library_id = store
        .add_library_entry("user-recipient", "module_index", &index_id, "场景索引", "")
        .unwrap();
    store
        .link_library_entry_to_share(&library_id, &share_id, &hash1)
        .unwrap();
    let fingerprint_before = store.share_source_fingerprint("module_index", &index_id);

    // Offline edit: the page change ships as the module's
    // next formal version. Until the reconnect refresh
    // runs, the standing snapshot, the recipient's library
    // pointer and their inbox are all untouched — the
    // share side only moves on refresh. The published
    // demo, though, already presents the new version: the
    // index carries no publish-strategy policy, so it sits
    // in the default 始终最新 (Latest) tier, whose pin face
    // resolves a follow-latest pin to the module's latest
    // formal version at read time (the published face and
    // the working face share one resolution chain; only
    // 跟随审核版 / 完全冻结 stand on the frozen board).
    let deck2 = deck_bytes_with_notes(&[("离线改后页", None)]);
    let v2 = import_into(&mut store, &module_id, &deck2);
    assert_ne!(v2, v1);
    let (standing_hash, _, _) = store.share_snapshot(&share_id).unwrap().unwrap();
    assert_eq!(standing_hash, hash1, "no refresh yet: snapshot stands");
    let library = store.list_library("user-recipient").unwrap();
    assert_eq!(library[0]["snapshot_hash"], hash1.as_str());
    assert!(store.list_notifications("user-recipient", 0).unwrap().is_empty());
    let demo = store
        .read_canon_presentation(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(titles(&demo), vec!["离线改后页".to_string()]);
    assert_eq!(demo.entries[0].version_id, v2);
    // The working face follows latest the same way.
    let working = store.read_module_index_entries_resolved(&commit_id).unwrap();
    assert_eq!(working[0].version_id, v2);

    // Reconnect: the fingerprint moved, so the refresh
    // re-assembles, reports a real change, advances the
    // recipient's library pointer and notifies them.
    let fingerprint_after = store.share_source_fingerprint("module_index", &index_id);
    assert_ne!(fingerprint_after, fingerprint_before);
    let (hash2, changed) = land_snapshot(&store, &share_id, "module_index", &index_id);
    assert!(changed, "reconnect refresh must report the update");
    assert_ne!(hash2, hash1);
    let library = store.list_library("user-recipient").unwrap();
    assert_eq!(library[0]["snapshot_hash"], hash2.as_str());
    let share_row = store
        .list_shares()
        .unwrap()
        .into_iter()
        .find(|s| s["id"] == share_id.as_str())
        .unwrap();
    store.notify_share_update(&share_row);
    let notes = store.list_notifications("user-recipient", 0).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, "share_update");
    assert_eq!(notes[0].ref_id, share_id);

    // Re-taking the publish freeze after reconnect
    // (re-publish) moves the board itself onto the new
    // formal version; the presentation — already following
    // it under 始终最新 — stands unchanged on v2.
    store.set_module_index_pins(&index_id, &commit_id).unwrap();
    let demo = store
        .read_canon_presentation(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(titles(&demo), vec!["离线改后页".to_string()]);
    assert_eq!(demo.entries[0].version_id, v2);
}

#[test]
fn opt_a6c_offline_in_place_page_edit_shows_in_demo_and_snapshot() {
    let (mut store, _root, _module_id, v1, index_id, commit_id, item_id) =
        seed_published("a6c-inplace", "原位改前页");
    let share_id = store
        .create_share(
            "showroom",
            &item_id,
            "场景演示",
            "user-sender",
            "user",
            "user-recipient",
            "",
        )
        .unwrap();
    let (hash1, _) = land_snapshot(&store, &share_id, "showroom", &item_id);
    let library_id = store
        .add_library_entry("user-recipient", "showroom", &item_id, "场景演示", "")
        .unwrap();
    store
        .link_library_entry_to_share(&library_id, &share_id, &hash1)
        .unwrap();

    // Offline in-place edit of the formal version's page
    // (formal versions are editable in place; the page
    // entity identity does not move).
    let page = store.list_module_pages(&v1, "zh").unwrap().remove(0);
    let edited = deck_bytes_multi(&["原位改后页"]);
    store
        .update_module_page_content(&page.id, &edited, "", "原位改后页", "")
        .unwrap();

    // The pin board freezes version identity, not content:
    // the published demo presents the edited page under the
    // same version id.
    let demo = store
        .read_canon_presentation(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(demo.entries[0].version_id, v1);
    assert_eq!(titles(&demo), vec!["原位改后页".to_string()]);

    // A reconnect re-assembly carries the new content: the
    // snapshot hash moves, the landing reports a change
    // and the recipient's library pointer advances.
    let (hash2, changed) = land_snapshot(&store, &share_id, "showroom", &item_id);
    assert_ne!(hash2, hash1);
    assert!(changed);
    let library = store.list_library("user-recipient").unwrap();
    assert_eq!(library[0]["snapshot_hash"], hash2.as_str());
}

#[test]
fn opt_a6c_review_rejection_lands_nothing_and_cannot_land_after() {
    // A real submission package built from a source index.
    let (src, _src_root, _m, _v, src_index, _c, _i) = seed_published("a6c-rej-src", "待审页");
    let (manifest, files) = src
        .build_module_index_submission_package(&src_index, None)
        .unwrap();

    // Target (server) store: stage + insert at the admin
    // gate, then reject. Nothing may land — before the
    // decision, at the decision, or by a later landing
    // attempt on the rejected row.
    let root = temp_root("a6c-rej-target");
    let target = Store::open(&root).unwrap();
    let rec = SubmissionRec {
        id: "sub-a6c-rej".to_string(),
        title: "待审演示".to_string(),
        intro: String::new(),
        submitter_id: "user-1".to_string(),
        submitter_name: "成员丙".to_string(),
        state: "pending_admin".to_string(),
        note: String::new(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: 1,
        supersedes: None,
        source_index_id: Some(src_index.clone()),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: 0,
        page_count: 0,
        land_error: String::new(),
        folder_id: None,
        folder_name: String::new(),
        scope: "org_public".to_string(),
        source_server: String::new(),
        publish_strategy: "latest".to_string(),
    };
    for (hash, bytes) in &files {
        target.stage_submission_file(&rec.id, hash, bytes).unwrap();
    }
    target
        .insert_submission(&rec, &serde_json::to_string(&manifest).unwrap())
        .unwrap();
    for table in ["modules", "module_versions", "module_indexes", "showroom", "module_pages"] {
        assert_eq!(table_count(&root, table), 0, "pending lands nothing: {table}");
    }

    target
        .set_submission_rejected("sub-a6c-rej", "内容不合规", "admin-1")
        .unwrap();
    let rejected = target.get_submission("sub-a6c-rej").unwrap().unwrap();
    assert_eq!(rejected.state, "rejected");
    assert_eq!(rejected.review_note, "内容不合规");
    assert_eq!(rejected.reviewed_by, "admin-1");
    assert_eq!(rejected.landed_index_id, None);
    assert_eq!(rejected.landed_showroom_id, None);
    for table in ["modules", "module_versions", "module_indexes", "showroom", "module_pages"] {
        assert_eq!(table_count(&root, table), 0, "rejection lands nothing: {table}");
    }
    assert!(target.list_showroom(None).unwrap().is_empty());
    assert!(target.list_module_indexes().unwrap().is_empty());

    // The rejected row is terminal: landing it afterwards
    // is refused, re-rejecting is refused, and it cannot
    // be pushed back through the department gate — and
    // none of those attempts land anything either.
    let err = target
        .land_submission("sub-a6c-rej", &manifest, "admin-1")
        .unwrap_err();
    assert!(err.contains("已处理"), "unexpected error: {err}");
    assert!(target.set_submission_rejected("sub-a6c-rej", "再次", "admin-1").is_err());
    assert!(target.advance_submission_dept_gate("sub-a6c-rej").is_err());
    for table in ["modules", "module_versions", "module_indexes", "showroom", "module_pages"] {
        assert_eq!(table_count(&root, table), 0, "terminal row stays unlanded: {table}");
    }

    // Rejection at the department gate is equally terminal
    // and equally unlanded.
    let mut dept_rec = rec.clone();
    dept_rec.id = "sub-a6c-rej-dept".to_string();
    dept_rec.state = "pending_dept".to_string();
    dept_rec.scope = "dept_sub".to_string();
    for (hash, bytes) in &files {
        target.stage_submission_file(&dept_rec.id, hash, bytes).unwrap();
    }
    target
        .insert_submission(&dept_rec, &serde_json::to_string(&manifest).unwrap())
        .unwrap();
    target
        .set_submission_rejected("sub-a6c-rej-dept", "部门驳回", "head-1")
        .unwrap();
    assert_eq!(
        target.get_submission("sub-a6c-rej-dept").unwrap().unwrap().state,
        "rejected"
    );
    assert!(target.advance_submission_dept_gate("sub-a6c-rej-dept").is_err());
    assert!(target.land_submission("sub-a6c-rej-dept", &manifest, "admin-1").is_err());
    assert_eq!(table_count(&root, "modules"), 0);
    assert_eq!(table_count(&root, "showroom"), 0);
}

#[test]
fn opt_a6c_multilingual_presentation_each_language_and_fallback() {
    let root = temp_root("a6c-lang");
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    // Module A: one formal version carrying zh + en groups.
    let deck_a = deck_bytes_with_notes(&[("中文页", None)]);
    let (module_a, version_a) = import_module(&mut store, "双语模块", &deck_a);
    let en_deck = deck_bytes_with_notes(&[("English page", None)]);
    let en_package = qimu_core::pptx::Package::load(&en_deck).unwrap();
    let en_slides = qimu_core::pptx::slides(&en_package).unwrap();
    store
        .land_page_package_into_version(
            &version_a,
            "en",
            &en_deck,
            &en_slides[0].fingerprint,
            "",
        )
        .unwrap();
    // Module B: zh only — the translation-gap entry.
    let deck_b = deck_bytes_with_notes(&[("仅中文页", None)]);
    let (module_b, version_b) = import_module(&mut store, "单语模块", &deck_b);
    let index = store.create_module_index_in_group("多语言索引", "g1", "").unwrap();
    let entries = vec![
        entry(&version_a, &module_a, "latest", "e-a"),
        entry(&version_b, &module_b, "latest", "e-b"),
    ];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit_id).unwrap();

    // zh read: both entries present their zh groups.
    let zh = store
        .read_canon_presentation(&index.id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(zh.languages(), vec!["zh".to_string()]);
    assert_eq!(titles(&zh), vec!["中文页".to_string(), "仅中文页".to_string()]);

    // en read: A presents its en group; B has none and
    // falls back per-entry to zh — one presentation, mixed
    // actual languages, neither entry dropped.
    let en = store
        .read_canon_presentation(&index.id, Some(&commit_id), Some("en"))
        .unwrap();
    assert_eq!(en.entries.len(), 2);
    assert_eq!(en.entries[0].language, "en");
    assert_eq!(en.entries[1].language, "zh");
    assert_eq!(en.languages(), vec!["en".to_string(), "zh".to_string()]);
    assert_eq!(
        titles(&en),
        vec!["English page".to_string(), "仅中文页".to_string()]
    );

    // A language nobody carries falls back through the
    // base order (zh first) for every entry.
    let ja = store
        .read_canon_presentation(&index.id, Some(&commit_id), Some("ja"))
        .unwrap();
    assert_eq!(ja.languages(), vec!["zh".to_string()]);
    assert_eq!(titles(&ja), titles(&zh));

    // The fetch bundle for the en read carries exactly the
    // presented groups: A's en group and B's zh fallback —
    // A's zh group does not travel.
    let (manifest, _files) = store
        .build_canon_presentation_fetch(&index.id, Some(&commit_id), Some("en"))
        .unwrap();
    let mut presented: Vec<(String, String)> = manifest
        .versions
        .iter()
        .flat_map(|v| {
            v.groups
                .iter()
                .map(|g| (v.id.clone(), g.language.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    presented.sort();
    let mut expected = vec![
        (version_a.clone(), "en".to_string()),
        (version_b.clone(), "zh".to_string()),
    ];
    expected.sort();
    assert_eq!(presented, expected);
}

#[test]
fn opt_a6c_duplicate_page_reference_edit_one_place_all_see_it() {
    let (mut store, _root, _module_id, v1, index_id, commit_id, _item_id) =
        seed_published("a6c-dup-page", "重复引用页");
    // Reference the same page entity twice more inside the
    // same version + language group: three placements, one
    // entity, distinct reference identities/positions.
    let page = store.list_module_pages(&v1, "zh").unwrap().remove(0);
    let second = store.reference_module_page(&v1, "zh", &page.id).unwrap();
    let third = store.reference_module_page(&v1, "zh", &page.id).unwrap();
    let listed = store.list_module_pages(&v1, "zh").unwrap();
    assert_eq!(listed.len(), 3);
    assert!(listed.iter().all(|p| p.id == page.id));
    let mut ref_ids: Vec<&str> = listed.iter().map(|p| p.reference_id.as_str()).collect();
    ref_ids.sort();
    ref_ids.dedup();
    assert_eq!(ref_ids.len(), 3, "each placement owns its reference id");
    assert_ne!(second.reference_id, third.reference_id);

    // Edit the entity once: every placement — and the
    // published presentation sequence — shows the new
    // content/title/hash. There is no per-reference copy
    // to drift.
    let edited = deck_bytes_multi(&["重复引用改后页"]);
    let new_hash = store
        .update_module_page_content(&page.id, &edited, "", "重复引用改后页", "")
        .unwrap();
    let listed = store.list_module_pages(&v1, "zh").unwrap();
    assert_eq!(listed.len(), 3);
    for placement in &listed {
        assert_eq!(placement.title, "重复引用改后页");
        assert_eq!(placement.content_hash, new_hash);
    }
    let demo = store
        .read_canon_presentation(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(demo.page_count(), 3);
    assert_eq!(
        titles(&demo),
        vec![
            "重复引用改后页".to_string(),
            "重复引用改后页".to_string(),
            "重复引用改后页".to_string()
        ]
    );
    assert!(demo
        .page_sequence()
        .iter()
        .all(|(_, p)| p.page_id == page.id));

    // Deleting one placement deletes only that reference:
    // the entity and the other placements stand, content
    // still readable, presentation shrinks by exactly one.
    store.delete_module_page_reference(&second.reference_id).unwrap();
    let listed = store.list_module_pages(&v1, "zh").unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|p| p.id == page.id));
    assert_eq!(
        store.get_module_page_content(&page.id).unwrap().unwrap(),
        edited
    );
    let demo = store
        .read_canon_presentation(&index_id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(demo.page_count(), 2);
}

#[test]
fn opt_a6c_duplicate_index_entries_latest_moves_fixed_stays() {
    let root = temp_root("a6c-dup-entry");
    let mut store = Store::open(&root).unwrap();
    store
        .set_base_lang_order(&["zh".to_string(), "en".to_string()])
        .unwrap();
    let deck1 = deck_bytes_with_notes(&[("旧版页", None)]);
    let (module_id, v1) = import_module(&mut store, "双条目模块", &deck1);
    let index = store.create_module_index_in_group("双条目索引", "g1", "").unwrap();
    // The same module twice in one index: a follow-latest
    // slot and a fixed slot on v1 — two slots, no collision.
    let entries = vec![
        entry(&v1, &module_id, "latest", "e-latest"),
        entry(&v1, &module_id, "locked", "e-fixed"),
    ];
    let commit_id = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();

    // A new formal version moves only the latest slot; the
    // fixed slot keeps presenting v1. Editing "one place"
    // (the module's latest) never rewrites the other.
    let deck2 = deck_bytes_with_notes(&[("新版页", None)]);
    let v2 = import_into(&mut store, &module_id, &deck2);
    let working = store
        .read_canon_presentation(&index.id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(working.entries.len(), 2);
    assert!(working.entries[0].follow_latest);
    assert!(!working.entries[1].follow_latest);
    assert_eq!(working.entries[0].version_id, v2);
    assert_eq!(working.entries[1].version_id, v1);
    assert_eq!(titles(&working), vec!["新版页".to_string(), "旧版页".to_string()]);

    // The same split survives the publish freeze: re-pinning
    // resolves latest to v2 and fixed to v1, side by side.
    store.set_module_index_pins(&index.id, &commit_id).unwrap();
    let published = store
        .read_canon_presentation(&index.id, Some(&commit_id), Some("zh"))
        .unwrap();
    assert_eq!(published.entries[0].version_id, v2);
    assert_eq!(published.entries[1].version_id, v1);
    assert_eq!(
        titles(&published),
        vec!["新版页".to_string(), "旧版页".to_string()]
    );
}
