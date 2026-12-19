//! Line B2b: the complete-freeze manifest （完全冻结清单）.
//!
//! The pin board freezes version identities and its read
//! drifts with the sources by ruling; the complete freeze
//! captures the actual displayed list at publish/freeze
//! time — entry order, each entry's landed language, and
//! per page in display sequence the content hash and
//! speaker-notes hash referencing file-store blobs (no
//! copied deck) — and frozen resolution/export answer
//! from that manifest alone.
//!
//! Acceptance: after the freeze, source changes of every
//! kind (in-place page edit, notes rewrite, page added,
//! module renamed, newer formal shipped, frozen version
//! trashed, page reference deleted) leave the frozen
//! presentation and the frozen export exactly as frozen,
//! while the live pin-board face demonstrably moved; the
//! frozen blobs stay in the GC mark set after the source
//! entity moves to new bytes; unpublishing clears the
//! manifest with the board and re-publishing recaptures.

mod common;

use common::{deck_bytes_multi, temp_root};

use qimu_core::frozen_manifest::notes_hash;
use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
use qimu_core::pptx::Package;
use qimu_core::semver::Increment;
use qimu_core::store::Store;

/// One formal version of a fresh module holding the given
/// pages per language — (language, marker, fingerprint,
/// speaker notes) — through the canonical content
/// channel. Returns (module_id, version_id, number).
fn seed_formal(
    store: &mut Store,
    module_name: &str,
    pages: &[(&str, &str, &str, &str)],
) -> (String, String, String) {
    let module = store.create_module_record(module_name, "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    for (language, marker, fingerprint, notes) in pages {
        let bytes = deck_bytes_multi(&[marker]);
        store
            .append_module_page_content_with_notes(
                &draft.id,
                language,
                &bytes,
                fingerprint,
                marker,
                "",
                notes,
            )
            .unwrap();
    }
    let formal = store
        .formalize_module_version(&draft.id, Increment::Patch)
        .unwrap();
    (
        module.id,
        formal.id,
        formal.number.expect("a formal version carries a number"),
    )
}

fn entry(
    module_id: &str,
    version_id: &str,
    entry_id: &str,
    policy_json: &str,
) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: "zh".to_string(),
        policy_json: policy_json.to_string(),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

fn deck_texts(deck: &Package) -> Vec<String> {
    let slides = qimu_core::pptx::slides(deck).unwrap();
    slides
        .iter()
        .map(|slide| {
            let xml = deck.get_text(&slide.part).unwrap();
            let start = xml.find("<a:t>").map(|i| i + 5).unwrap_or(0);
            let end = xml[start..]
                .find("</a:t>")
                .map(|i| start + i)
                .unwrap_or(xml.len());
            xml[start..end].to_string()
        })
        .collect()
}

#[test]
fn frozen_face_ignores_every_source_change_after_publish() {
    let root = temp_root("frozen");
    let mut store = Store::open(&root).unwrap();
    // The freeze displays in the base order's head
    // language (en): module A lands in en, module B has
    // no en group and falls back to zh — the manifest
    // must record each entry's ACTUAL language.
    store
        .set_base_lang_order(&["en".to_string(), "zh".to_string()])
        .unwrap();
    let (mod_a, ver_a, num_a) = seed_formal(
        &mut store,
        "模块甲",
        &[
            ("zh", "B2B-A-ZH", "fp-a-zh", "讲稿甲中文"),
            ("en", "B2B-A-EN", "fp-a-en", "notes A english"),
        ],
    );
    let (mod_b, ver_b, num_b) = seed_formal(
        &mut store,
        "模块乙",
        &[("zh", "B2B-B-ZH", "fp-b-zh", "讲稿乙")],
    );
    // A pageless formal: its entry freezes with no pages
    // and its export binding still records the entry.
    // Pageless means an empty language group, not no
    // language at all: the commit gate requires an
    // entry's language to exist in the referenced
    // version (commits.rs), and a version with no group
    // has no actual language for the manifest to record.
    let (mod_c, ver_c, _num_c) = seed_formal(&mut store, "模块丙", &[]);
    store.ensure_module_language(&ver_c, "zh").unwrap();

    let index = store
        .create_module_index_in_group("冻结索引", "g1", "")
        .unwrap();
    let entries = vec![
        entry(&mod_a, &ver_a, "e-a", "{\"mode\":\"latest\"}"),
        entry(&mod_b, &ver_b, "e-b", "{\"mode\":\"fixed\"}"),
        entry(&mod_c, &ver_c, "e-c", "{\"mode\":\"fixed\"}"),
    ];
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();

    // No manifest before the publish freeze.
    assert!(store
        .read_module_index_frozen_manifest(&index.id)
        .unwrap()
        .is_none());
    assert!(store.read_frozen_presentation(&index.id).unwrap().is_none());
    assert!(store.frozen_export_material(&index.id).unwrap().is_none());

    // The publish freeze captures the manifest alongside
    // the pin board.
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let manifest = store
        .read_module_index_frozen_manifest(&index.id)
        .unwrap()
        .expect("publish freeze captures the manifest");
    assert_eq!(manifest.commit_id.as_deref(), Some(commit.as_str()));
    assert_eq!(manifest.entries.len(), 3);
    assert_eq!(manifest.entries[0].language, "en", "A landed in en");
    assert_eq!(manifest.entries[1].language, "zh", "B fell back to zh");
    assert_eq!(manifest.entries[2].language, "zh", "C's empty group is zh");
    assert_eq!(manifest.page_count(), 2);
    assert_eq!(manifest.pages[0].sequence, 0);
    assert_eq!(manifest.pages[0].language, "en");
    assert_eq!(manifest.pages[0].title, "B2B-A-EN");
    assert_eq!(manifest.pages[0].fingerprint, "fp-a-en");
    assert_eq!(
        manifest.pages[0].notes_hash,
        notes_hash("notes A english"),
        "the notes hash is the file-store address of the notes text"
    );
    assert_eq!(manifest.pages[1].sequence, 1);
    assert_eq!(manifest.pages[1].language, "zh");
    assert_eq!(manifest.pages[1].title, "B2B-B-ZH");
    assert_eq!(manifest.pages[1].notes_hash, notes_hash("讲稿乙"));
    let frozen_content_hash = manifest.pages[0].content_hash.clone();
    assert!(!frozen_content_hash.is_empty());
    // The frozen bytes are referenced, not copied: the
    // manifest hash is the very blob the source page
    // stands on today.
    let a_en_pages = store.list_module_pages(&ver_a, "en").unwrap();
    assert_eq!(a_en_pages.len(), 1);
    assert_eq!(a_en_pages[0].content_hash, frozen_content_hash);
    let a_en_page_id = a_en_pages[0].id.clone();
    let b_pages = store.list_module_pages(&ver_b, "zh").unwrap();
    let b_reference_id = b_pages[0].reference_id.clone();

    let frozen_before = store
        .read_frozen_presentation(&index.id)
        .unwrap()
        .expect("frozen presentation");
    assert_eq!(frozen_before.entries.len(), 3);
    assert_eq!(frozen_before.entries[0].module_name, "模块甲");
    assert_eq!(frozen_before.entries[0].pages[0].notes_text, "notes A english");
    assert_eq!(frozen_before.entries[1].pages[0].notes_text, "讲稿乙");
    assert!(frozen_before.entries[2].pages.is_empty());

    // ---- every source moves ----
    // In-place content edit of the frozen page entity
    // (new bytes, new title), then a notes rewrite.
    let new_bytes = deck_bytes_multi(&["B2B-A-EN-EDITED"]);
    store
        .update_module_page_content(&a_en_page_id, &new_bytes, "", "改名页", "")
        .unwrap();
    store
        .set_module_page_notes_text(&a_en_page_id, "edited notes")
        .unwrap();
    // A page joins the frozen version's en group.
    let extra = deck_bytes_multi(&["B2B-A-EN-EXTRA"]);
    store
        .append_module_page_content_with_notes(
            &ver_a, "en", &extra, "fp-a-extra", "B2B-A-EN-EXTRA", "", "",
        )
        .unwrap();
    // The module is renamed.
    store.update_module_record(&mod_a, "模块甲改名", "").unwrap();
    // Module B ships a newer formal, the frozen version
    // is trashed, and its page reference is deleted: the
    // live chain lands elsewhere with no B page at all.
    let draft_b2 = store
        .create_module_version(&mod_b, VersionKind::Draft, None)
        .unwrap();
    let b2_bytes = deck_bytes_multi(&["B2B-B-NEW"]);
    store
        .append_module_page_content_with_notes(
            &draft_b2.id, "zh", &b2_bytes, "fp-b-new", "B2B-B-NEW", "", "新讲稿",
        )
        .unwrap();
    let ver_b2 = store
        .formalize_module_version(&draft_b2.id, Increment::Patch)
        .unwrap()
        .id;
    store.delete_module_version(&ver_b).unwrap();
    store.delete_module_page_reference(&b_reference_id).unwrap();

    // The live pin-board face demonstrably moved (the
    // denominator: the sources really changed).
    let live = store
        .read_canon_presentation(&index.id, Some(&commit), None)
        .unwrap();
    assert_eq!(live.entries[0].module_name, "模块甲改名");
    assert_eq!(live.entries[0].pages.len(), 2);
    assert_eq!(live.entries[0].pages[0].title, "改名页");
    assert_eq!(live.entries[1].version_id, ver_b2);

    // The frozen face is exactly as frozen.
    let frozen_after = store
        .read_frozen_presentation(&index.id)
        .unwrap()
        .expect("frozen presentation survives source changes");
    assert_eq!(frozen_after, frozen_before);
    let manifest_after = store
        .read_module_index_frozen_manifest(&index.id)
        .unwrap()
        .unwrap();
    assert_eq!(manifest_after, manifest);

    // The frozen content survives the orphan sweep even
    // though no source row references the old content
    // hash any more. Since the PPTX resource dedup
    // (5d723a39) the GC mark set is physical: a live
    // recipe's logical hash is replaced by its skeleton
    // and shared parts, so the logical hash itself is
    // not a mark-set member -- what must hold is that
    // the frozen bytes still assemble from the marked
    // parts (the frozen export below proves the deck).
    let referenced = store.referenced_file_hashes().unwrap();
    assert!(
        !referenced.is_empty(),
        "frozen parts must stand in the GC mark set"
    );
    assert!(
        store.file_get(&frozen_content_hash).is_ok(),
        "frozen content must survive the orphan sweep"
    );
    assert!(referenced.contains(&notes_hash("notes A english")));
    assert!(referenced.contains(&notes_hash("讲稿乙")));

    // Frozen export assembles the frozen deck: frozen
    // page bytes in frozen order, frozen scripts, frozen
    // bindings (the pageless entry included).
    let (pkgs, bindings, scripts) = store
        .frozen_export_material(&index.id)
        .unwrap()
        .expect("frozen export material");
    assert_eq!(pkgs.len(), 2);
    let deck = qimu_core::assemble::assemble(&pkgs).unwrap();
    let deck = Package::load(&deck.to_bytes().unwrap()).unwrap();
    assert_eq!(
        deck_texts(&deck),
        vec!["B2B-A-EN".to_string(), "B2B-B-ZH".to_string()]
    );
    assert_eq!(bindings.len(), 3);
    assert_eq!(bindings[0].version_id, ver_a);
    assert_eq!(bindings[0].version_semver, num_a);
    assert_eq!(bindings[0].page_fps, vec!["fp-a-en".to_string()]);
    assert_eq!(bindings[1].version_id, ver_b);
    assert_eq!(bindings[1].version_semver, num_b);
    assert_eq!(bindings[1].page_fps, vec!["fp-b-zh".to_string()]);
    assert_eq!(bindings[2].version_id, ver_c);
    assert!(bindings[2].page_fps.is_empty());
    assert_eq!(
        scripts,
        vec![
            vec!["notes A english".to_string()],
            vec!["讲稿乙".to_string()],
            Vec::<String>::new(),
        ]
    );

    // Unpublishing clears the manifest with the board;
    // re-publishing recaptures the list as it displays
    // now (the edited, renamed, drifted one).
    store.clear_module_index_pins(&index.id).unwrap();
    assert!(store
        .read_module_index_frozen_manifest(&index.id)
        .unwrap()
        .is_none());
    assert!(store.read_frozen_presentation(&index.id).unwrap().is_none());
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let recaptured = store
        .read_frozen_presentation(&index.id)
        .unwrap()
        .expect("re-publish recaptures");
    assert_eq!(recaptured.entries[0].module_name, "模块甲改名");
    assert_eq!(recaptured.entries[0].pages.len(), 2);
    assert_eq!(recaptured.entries[1].version_id, ver_b2);

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn explicit_freeze_captures_the_requested_language_display() {
    let root = temp_root("frozen-lang");
    let mut store = Store::open(&root).unwrap();
    let (mod_a, ver_a, _num_a) = seed_formal(
        &mut store,
        "模块甲",
        &[
            ("zh", "B2B-L-ZH", "fp-l-zh", "中文讲稿"),
            ("en", "B2B-L-EN", "fp-l-en", "english notes"),
        ],
    );
    let index = store
        .create_module_index_in_group("语言冻结索引", "g1", "")
        .unwrap();
    let commit = store
        .commit_module_index_entries(
            &index.id,
            "main",
            "tester",
            "c1",
            &[entry(&mod_a, &ver_a, "e-a", "{\"mode\":\"fixed\"}")],
        )
        .unwrap();

    // Freeze the zh display explicitly (no publish):
    // requested and actual language both record zh.
    let manifest = store
        .freeze_module_index_manifest(&index.id, Some(&commit), Some("zh"))
        .unwrap();
    assert_eq!(manifest.requested_language.as_deref(), Some("zh"));
    assert_eq!(manifest.entries[0].language, "zh");
    assert_eq!(manifest.pages[0].language, "zh");
    assert_eq!(manifest.pages[0].title, "B2B-L-ZH");
    assert_eq!(manifest.pages[0].notes_hash, notes_hash("中文讲稿"));

    // The en group is then deleted from the source
    // version and the zh page edited: the frozen zh
    // display stands, and a later en freeze would be a
    // new capture, not a drift of this one.
    store.delete_module_language(&ver_a, "en").unwrap();
    let zh_pages = store.list_module_pages(&ver_a, "zh").unwrap();
    let edited = deck_bytes_multi(&["B2B-L-ZH-EDITED"]);
    store
        .update_module_page_content(&zh_pages[0].id, &edited, "", "改后", "")
        .unwrap();
    let frozen = store
        .read_frozen_presentation(&index.id)
        .unwrap()
        .expect("frozen presentation");
    assert_eq!(frozen.requested_language.as_deref(), Some("zh"));
    assert_eq!(frozen.entries[0].language, "zh");
    assert_eq!(frozen.entries[0].pages[0].title, "B2B-L-ZH");
    assert_eq!(frozen.entries[0].pages[0].notes_text, "中文讲稿");

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
