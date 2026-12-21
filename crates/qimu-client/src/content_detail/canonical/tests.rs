//! Tests for `super`, extracted verbatim (converge batch 5).
//! Indentation is the original `mod tests` body indentation,
//! kept so the move stays byte-pure.

    use super::*;

    fn ver(id: &str, kind: &str, number: Option<&str>, position: i64) -> Value {
        json!({
            "id": id,
            "module_id": "m1",
            "kind": kind,
            "number": number,
            "created_ms": 1,
            "position": position,
            "trashed_ms": null,
        })
    }

    #[test]
    fn versions_parse_and_default_picks_greatest_formal_number() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("f2", "formal", Some("2.0.0"), 1),
            ver("f10", "formal", Some("10.0.0"), 2),
            ver("f15", "formal", Some("1.5.0"), 3),
        ]});
        let versions = canonical_versions_from(&resp);
        assert_eq!(versions.len(), 4);
        assert_eq!(versions[0].kind, "draft");
        assert_eq!(versions[0].number, None);
        assert_eq!(versions[1].label(), "v2.0.0");
        assert_eq!(versions[0].label(), tr("草稿"));
        // SemVer comparison, not lexicographic: 10.0.0 > 2.0.0,
        // and the draft never outranks a formal version.
        assert_eq!(
            canonical_default_version(&versions).as_deref(),
            Some("f10")
        );
    }

    #[test]
    fn in_use_version_prefers_a_formal_pin_and_falls_back_to_the_derivation() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("f2", "formal", Some("2.0.0"), 1),
            ver("f10", "formal", Some("10.0.0"), 2),
        ]});
        let versions = canonical_versions_from(&resp);
        // A pin on a listed formal version wins over the
        // greatest number (line YC).
        assert_eq!(
            canonical_in_use_version(&versions, Some("f2")).as_deref(),
            Some("f2")
        );
        // No pin: the derived greatest formal answers.
        assert_eq!(
            canonical_in_use_version(&versions, None).as_deref(),
            Some("f10")
        );
        // A pin naming a draft or an unlisted version is
        // not honored on the face either — core's read
        // falls back the same way.
        assert_eq!(
            canonical_in_use_version(&versions, Some("d1")).as_deref(),
            Some("f10")
        );
        assert_eq!(
            canonical_in_use_version(&versions, Some("gone")).as_deref(),
            Some("f10")
        );
        // The pin reads off the module payload; a payload
        // without the field is the automatic mode.
        let module = json!({ "id": "m", "pinned_in_use_version_id": "f2" });
        assert_eq!(canonical_pinned_in_use(&module), Some("f2"));
        let module = json!({ "id": "m", "pinned_in_use_version_id": null });
        assert_eq!(canonical_pinned_in_use(&module), None);
        let module = json!({ "id": "m" });
        assert_eq!(canonical_pinned_in_use(&module), None);
    }

    #[test]
    fn default_version_falls_back_to_first_when_only_drafts() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("d2", "draft", None, 1),
        ]});
        let versions = canonical_versions_from(&resp);
        assert_eq!(
            canonical_default_version(&versions).as_deref(),
            Some("d1")
        );
        assert_eq!(canonical_default_version(&[]), None);
    }

    #[test]
    fn pages_carry_reference_identity_apart_from_entity() {
        let resp = json!({
            "version_id": "f1",
            "requested_language": "en",
            "language": "zh",
            "fallback": true,
            "pages": [{
                "id": "page-entity-1",
                "reference_id": "ref-9",
                "group_id": "g1",
                "position": 0,
                "content_hash": "abc",
                "title": "封面",
                "description": "",
                "reference_count": 3,
            }],
        });
        let (language, fallback, pages) = canonical_pages_from(&resp);
        assert_eq!(language, "zh");
        assert!(fallback);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].id, "page-entity-1");
        assert_eq!(pages[0].reference_id, "ref-9");
        assert_eq!(pages[0].reference_count, 3);
    }

    #[test]
    fn version_detail_facts_parse_counts_and_review_mark() {
        // Line UD: the version detail read carries the
        // card facts — per-language page counts and the
        // review mark — beside the language groups.
        let resp = json!({
            "version_id": "f1",
            "languages": [
                { "id": "lc1", "version_id": "f1", "language": "zh", "page_group_id": "g-zh" },
                { "id": "lc2", "version_id": "f1", "language": "en", "page_group_id": "g-en" },
            ],
            "page_counts": [
                { "language": "zh", "page_count": 12 },
                { "language": "en", "page_count": 8 },
            ],
            "review_mark": { "source": "machine" },
        });
        let counts = canonical_page_counts_from(&resp);
        assert_eq!(
            counts,
            [("zh".to_string(), 12), ("en".to_string(), 8)]
        );
        assert_eq!(
            canonical_review_mark_from(&resp).as_deref(),
            Some("machine")
        );
        // A read without the facts (an older payload shape)
        // parses to no counts and no mark, never a panic.
        let bare = json!({ "version_id": "f1", "languages": [] });
        assert!(canonical_page_counts_from(&bare).is_empty());
        assert_eq!(canonical_review_mark_from(&bare), None);
        let unmarked = json!({ "review_mark": null });
        assert_eq!(canonical_review_mark_from(&unmarked), None);
    }

    #[test]
    fn languages_attach_per_version_from_detail_payload() {
        let resp = json!({
            "version_id": "f1",
            "languages": [
                { "id": "lc1", "version_id": "f1", "language": "zh", "page_group_id": "g-zh" },
                { "id": "lc2", "version_id": "f1", "language": "en", "page_group_id": "g-en" },
            ],
        });
        let langs = canonical_languages_from(&resp);
        assert_eq!(langs.len(), 2);
        assert_eq!(langs[0].language, "zh");
        assert_eq!(langs[1].page_group_id, "g-en");
    }

    #[test]
    fn session_preservation_keeps_valid_selection_and_drops_dead_dialog() {
        let mut fresh = CanonicalUnit::not_found(String::new());
        fresh.found = true;
        fresh.versions = vec![
            canonical_version_from(&ver("f1", "formal", Some("1.0.0"), 0)),
            canonical_version_from(&ver("d1", "draft", None, 1)),
        ];
        let mut old = CanonicalUnit::not_found(String::new());
        old.selected_version = Some("d1".to_string());
        old.dialog = Some(CanonicalDialog::EditPage {
            page_id: "gone".to_string(),
        });
        old.new_page_title = "草稿标题".to_string();
        fresh.preserve_session_from(&old);
        assert_eq!(fresh.selected_version.as_deref(), Some("d1"));
        assert!(fresh.dialog.is_none());
        assert_eq!(fresh.new_page_title, "草稿标题");
    }

    #[test]
    fn language_rebuild_clears_session_and_keeps_snapshot() {
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.versions = vec![canonical_version_from(&ver(
            "f1",
            "formal",
            Some("1.0.0"),
            0,
        ))];
        cu.selected_version = Some("f1".to_string());
        cu.pages_language = "zh".to_string();
        cu.dialog = Some(CanonicalDialog::EditPage {
            page_id: "p1".to_string(),
        });
        cu.edit_title = "未保存标题".to_string();
        cu.edit_desc = "未保存简介".to_string();
        cu.edit_notes = "未保存讲稿".to_string();
        cu.edit_content_size = Some(42);
        cu.selected_refs = vec!["ref-1".to_string(), "ref-2".to_string()];
        cu.selection_group = "g-zh".to_string();
        cu.clip_version_selection = vec!["f1".to_string()];
        cu.purge_armed = Some("t1".to_string());
        cu.new_page_title = "新页".to_string();
        cu.ref_page_id = "p9".to_string();
        cu.new_language = "en".to_string();
        cu.clear_session_for_language_rebuild();
        // Session half: everything is gone — the unsaved
        // edit buffers are discarded with the dialog that
        // held them (spec §五: no commit, no draft kept).
        assert!(cu.dialog.is_none());
        assert!(cu.edit_title.is_empty());
        assert!(cu.edit_desc.is_empty());
        assert!(cu.edit_notes.is_empty());
        assert!(cu.edit_content_size.is_none());
        assert!(cu.selected_refs.is_empty());
        assert!(cu.selection_group.is_empty());
        assert!(cu.clip_version_selection.is_empty());
        assert!(cu.purge_armed.is_none());
        assert!(cu.new_page_title.is_empty());
        assert!(cu.ref_page_id.is_empty());
        assert!(cu.new_language.is_empty());
        // Snapshot half: untouched — the reload that
        // follows the clear owns the re-resolution.
        assert_eq!(cu.selected_version.as_deref(), Some("f1"));
        assert_eq!(cu.versions.len(), 1);
        assert_eq!(cu.pages_language, "zh");
    }

    #[test]
    fn detail_payload_feeds_header_and_keeps_old_body_out() {
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.module = json!({
            "id": "m1", "name": "模块甲", "description": "简介",
            "group_id": "g", "folder_id": "", "created_ms": 1,
        });
        let payload = canonical_detail_payload(&cu);
        assert_eq!(s(&payload["unit"], "name"), "模块甲");
        // No renditions: the old-model body renders nothing
        // for a canonical frame by construction.
        assert!(payload.get("renditions").is_none());
    }

    // ---- Line W: page-reference wiring -------------------

    fn page_row(id: &str, reference_id: &str) -> CanonicalPage {
        CanonicalPage {
            id: id.to_string(),
            reference_id: reference_id.to_string(),
            group_id: "g1".to_string(),
            position: 0,
            content_hash: String::new(),
            title: String::new(),
            description: String::new(),
            notes_text: String::new(),
            fingerprint: String::new(),
            text_fp: String::new(),
            loose_fp: String::new(),
            provenance: "auto".to_string(),
            reference_count: 1,
            translation_link_count: 0,
            translation_stale: false,
        }
    }

    #[test]
    fn selection_toggles_are_membership_only() {
        // Line YA (user ruling 2026-12-07 09:57): the
        // selection records no click order — a re-click
        // removes the reference, and nothing about the
        // set remembers when a member arrived.
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.toggle_ref_selection("r2");
        cu.toggle_ref_selection("r1");
        cu.toggle_ref_selection("r3");
        assert_eq!(cu.selected_refs.len(), 3);
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs.len(), 2);
        assert!(!cu.selected_refs.iter().any(|r| r == "r1"));
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs.len(), 3);
    }

    #[test]
    fn selection_reads_back_in_shown_order() {
        // Whatever order the clicks landed in, the
        // selection's consumers (clipboard, delete,
        // export, the full editor's entry page) see the
        // shown group's presentation order (line YA).
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.pages = vec![
            page_row("p1", "r1"),
            page_row("p2", "r2"),
            page_row("p3", "r3"),
        ];
        cu.toggle_ref_selection("r3");
        cu.toggle_ref_selection("r1");
        let shown: Vec<&str> = cu
            .selected_in_shown_order()
            .iter()
            .map(|p| p.reference_id.as_str())
            .collect();
        assert_eq!(shown, ["r1", "r3"]);
    }

    #[test]
    fn card_actions_keep_selected_references_in_page_order() {
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.pages = vec![
            page_row("p1", "r1"),
            page_row("p2", "r2"),
            page_row("p1", "r3"),
        ];
        cu.toggle_ref_selection("r3");
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.card_reference_ids("r3"), ["r1", "r3"]);
        assert_eq!(cu.card_reference_ids("r2"), ["r2"]);
    }

    #[test]
    fn session_preservation_keeps_editor_for_a_standing_page() {
        // Line YA's regression pin: the snapshot reload
        // validates the page editor against the FILLED
        // pages (the loader now preserves only after its
        // fill — preserved against the still-empty page
        // list, the dialog died on every act reload and
        // the page cards' double click never landed).
        // This test pins the contract that ordering
        // relies on: with the fresh snapshot's pages
        // populated, a standing page's editor — fields
        // and scroll debt included — survives.
        let mut old = CanonicalUnit::not_found(String::new());
        old.dialog = Some(CanonicalDialog::EditPage {
            page_id: "p1".to_string(),
        });
        old.edit_title = "标题".to_string();
        old.edit_desc = "说明".to_string();
        old.edit_notes = "讲稿".to_string();
        old.edit_content_size = Some(42);
        old.edit_panel_scroll_pending = true;
        let mut fresh = CanonicalUnit::not_found(String::new());
        fresh.pages = vec![page_row("p1", "r1"), page_row("p2", "r2")];
        fresh.preserve_session_from(&old);
        assert!(matches!(
            fresh.dialog,
            Some(CanonicalDialog::EditPage { ref page_id }) if page_id.as_str() == "p1"
        ));
        assert_eq!(fresh.edit_title, "标题");
        assert_eq!(fresh.edit_desc, "说明");
        assert_eq!(fresh.edit_notes, "讲稿");
        assert_eq!(fresh.edit_content_size, Some(42));
        assert!(fresh.edit_panel_scroll_pending);
    }

    #[test]
    fn group_identity_comes_from_the_shown_language() {
        // §6.2: the face's list identity is (UnitDetail,
        // group:<shown group>) — the group of the language
        // the pages actually resolved to.
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.versions = vec![CanonicalVersion {
            id: "v1".to_string(),
            kind: "draft".to_string(),
            number: None,
            name: String::new(),
            position: 0,
            page_counts: Vec::new(),
            review_mark: None,
            languages: vec![
                CanonicalLanguage {
                    language: "zh".to_string(),
                    page_group_id: "g-zh".to_string(),
                },
                CanonicalLanguage {
                    language: "en".to_string(),
                    page_group_id: "g-en".to_string(),
                },
            ],
        }];
        cu.selected_version = Some("v1".to_string());
        cu.pages_language = "en".to_string();
        assert_eq!(cu.current_group_id().as_deref(), Some("g-en"));
        let list = cu.page_list_id().expect("list id");
        assert_eq!(list.kind, WorkspaceKind::UnitDetail);
        assert_eq!(list.key, "group:g-en");
        assert_eq!(group_of_list(&list), Some("g-en"));
        // Another workspace's list never names a group here.
        let other = ListId::new(WorkspaceKind::Index, "group:g-en");
        assert_eq!(group_of_list(&other), None);
    }

    #[test]
    fn records_assemble_from_outcome_shapes() {
        // The bookkeeping rule: records come from the
        // service's own outcome shapes; enrichment only
        // fills the entity fields of §9.2 snapshots.
        let mut enrich = RefEnrichment::new();
        enrich.insert(
            "r-new".to_string(),
            (
                "h-a".to_string(),
                "甲".to_string(),
                "d".to_string(),
                "讲稿甲".to_string(),
                "fp-a".to_string(),
                "tfp-a".to_string(),
                "lfp-a".to_string(),
                "manual".to_string(),
            ),
        );
        let copy = copy_record_from_outcome(
            &json!({
                "target_group_id": "g2",
                "inserted": [
                    {"reference_id": "r-new", "page_id": "p-a", "group_id": "g2", "position": 0},
                    {"reference_id": "r-new2", "page_id": "p-b", "group_id": "g2", "position": 1},
                ],
            }),
            &enrich,
        );
        let RefOpRecord::Copy { created } = copy else {
            panic!("copy record");
        };
        assert_eq!(created.len(), 2);
        assert_eq!(created[0].reference_id, "r-new");
        assert_eq!(created[0].page_id, "p-a");
        assert_eq!(created[0].group_id, "g2");
        assert_eq!(created[0].position, 0);
        assert_eq!(created[0].content_hash, "h-a");
        assert_eq!(created[0].title, "甲");
        assert_eq!(created[0].notes_text, "讲稿甲");
        assert_eq!(created[0].provenance, "manual");
        // No enrichment available: identity fields still
        // land verbatim, entity fields stay empty.
        assert_eq!(created[1].reference_id, "r-new2");
        assert_eq!(created[1].content_hash, "");
        assert_eq!(created[1].provenance, "auto");

        let delete = delete_record_from_outcome(
            &json!({
                "removed": [
                    {"reference_id": "r-old", "page_id": "p-a", "group_id": "g1", "position": 3},
                ],
                "group_orders": [{"group_id": "g1", "reference_ids": []}],
            }),
            &enrich,
        );
        let RefOpRecord::Delete { removed } = delete else {
            panic!("delete record");
        };
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].position, 3);

        let reorder = reorder_record_from_outcome(
            &json!({
                "group_id": "g1",
                "previous_order": ["a", "b"],
                "new_order": ["b", "a"],
            }),
            "v1",
            "zh",
        );
        assert_eq!(
            reorder,
            RefOpRecord::Reorder {
                version_id: "v1".to_string(),
                language: "zh".to_string(),
                before: vec!["a".to_string(), "b".to_string()],
                after: vec!["b".to_string(), "a".to_string()],
            }
        );
    }

    // -- End-to-end chains: gesture-shaped route calls ->
    // record assembly -> history replay (acceptance C/D/G
    // at the deepest UI-reachable seam: the local dispatch
    // the face's runners call). --

    fn ref_chain_call(
        local: &crate::local_store::LocalStore,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Value {
        local
            .dispatch(method, path, body.as_ref())
            .expect("route claimed")
            .expect("route ok")
    }

    /// (local, root, v1, v2, g1, g2, v1 rows as
    /// (reference_id, page_id) in order A/B/C)
    fn ref_chain_fixture() -> (
        crate::local_store::LocalStore,
        std::path::PathBuf,
        String,
        String,
        String,
        String,
        Vec<(String, String)>,
    ) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-line-w-{}-{stamp}",
            std::process::id()
        ));
        let local = crate::local_store::LocalStore::open(&root).unwrap();
        let module = ref_chain_call(
            &local,
            "POST",
            "/v1/modules",
            Some(json!({
                "name": "线W链路模块",
                "description": "",
                "group_id": local.default_group_id.clone(),
                "folder_id": "",
            })),
        );
        let module_id = s(&module["module"], "id");
        let mk_version = |local: &crate::local_store::LocalStore| -> String {
            let v = ref_chain_call(
                local,
                "POST",
                &format!("/v1/modules/{module_id}/versions"),
                Some(json!({ "kind": "draft" })),
            );
            s(&v["version"], "id")
        };
        let v1 = mk_version(&local);
        let v2 = mk_version(&local);
        let mut rows = Vec::new();
        for (hash, title) in [("h-a", "甲"), ("h-b", "乙"), ("h-c", "丙")] {
            let page = ref_chain_call(
                &local,
                "POST",
                &format!("/v1/module-versions/{v1}/pages"),
                Some(json!({
                    "language": "zh",
                    "content_hash": hash,
                    "title": title,
                    "description": "",
                })),
            );
            rows.push((
                s(&page["page"], "reference_id"),
                s(&page["page"], "id"),
            ));
        }
        ref_chain_call(
            &local,
            "POST",
            &format!("/v1/module-versions/{v2}/languages"),
            Some(json!({ "language": "zh" })),
        );
        let group_of = |local: &crate::local_store::LocalStore,
                        vid: &str|
         -> String {
            let langs = ref_chain_call(
                local,
                "GET",
                &format!("/v1/module-versions/{vid}/languages"),
                None,
            );
            s(&langs["languages"][0], "page_group_id")
        };
        let g1 = group_of(&local, &v1);
        let g2 = group_of(&local, &v2);
        (local, root, v1, v2, g1, g2, rows)
    }

    fn ref_chain_pages(
        local: &crate::local_store::LocalStore,
        vid: &str,
    ) -> Vec<CanonicalPage> {
        let resp = ref_chain_call(
            local,
            "GET",
            &format!("/v1/module-versions/{vid}/pages?language=zh"),
            None,
        );
        canonical_pages_from(&resp).2
    }

    fn ref_ids(pages: &[CanonicalPage]) -> Vec<String> {
        pages.iter().map(|p| p.reference_id.clone()).collect()
    }

    #[test]
    fn copy_chain_records_then_undo_redo_replays() {
        // Acceptance C/D: copy A into v2 through the
        // service, assemble the record the way the face's
        // paste runner does, replay it back and forth.
        let (local, root, v1, v2, _g1, g2, rows) = ref_chain_fixture();
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/copy",
            Some(json!({
                "source_reference_ids": [rows[0].0.clone()],
                "anchor": { "group_id": g2 },
            })),
        );
        let created_id = s(&outcome["inserted"][0], "reference_id");
        // Enrichment from the fresh destination read, as in
        // page_ref_paste.
        let enrich = enrichment_from_pages(&ref_chain_pages(&local, &v2));
        let record = copy_record_from_outcome(&outcome, &enrich);
        let RefOpRecord::Copy { created } = &record else {
            panic!("copy record");
        };
        assert_eq!(created[0].reference_id, created_id);
        assert_eq!(created[0].page_id, rows[0].1);
        assert_eq!(created[0].content_hash, "h-a");

        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert!(ref_chain_pages(&local, &v2).is_empty());
        assert_eq!(ref_chain_pages(&local, &v1).len(), 3);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v2)), [created_id]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn move_chain_undo_restores_the_source_order() {
        // Acceptance C (cut): B leaves v1 for v2; undo puts
        // the source group's order back exactly (§9.3).
        let (local, root, v1, v2, _g1, g2, rows) = ref_chain_fixture();
        let before = ref_chain_pages(&local, &v1);
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/move",
            Some(json!({
                "source_reference_ids": [rows[1].0.clone()],
                "anchor": { "group_id": g2 },
            })),
        );
        let mut enrich = enrichment_from_pages(&before);
        enrich.extend(enrichment_from_pages(&ref_chain_pages(&local, &v2)));
        let record = move_record_from_outcome(&outcome, &enrich);
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        assert!(ref_chain_pages(&local, &v2).is_empty());
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_chain_undo_restores_the_position() {
        // Acceptance G: deleting a reference removes no
        // entity; undo restores the reference at its slot.
        let (local, root, v1, _v2, _g1, _g2, rows) = ref_chain_fixture();
        let before = ref_chain_pages(&local, &v1);
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/delete",
            Some(json!({ "reference_ids": [rows[1].0.clone()] })),
        );
        let record = delete_record_from_outcome(
            &outcome,
            &enrichment_from_pages(&before),
        );
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn reorder_chain_undo_redo_swaps_the_orders() {
        // Acceptance D: a drag reorder records both orders;
        // undo/redo swap them mechanically (§9.3).
        let (local, root, v1, _v2, _g1, _g2, rows) = ref_chain_fixture();
        let new_order = vec![
            rows[2].0.clone(),
            rows[0].0.clone(),
            rows[1].0.clone(),
        ];
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/reorder",
            Some(json!({
                "version_id": v1.clone(),
                "language": "zh",
                "ordered_reference_ids": new_order,
            })),
        );
        let record = reorder_record_from_outcome(&outcome, &v1, "zh");
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v1)), new_order);
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v1)), new_order);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn republish_default_is_latest_minor_bump_and_check_refuses_taken() {
        let resp = json!({ "versions": [
            ver("f1", "formal", Some("1.0.0"), 0),
            ver("f2", "formal", Some("1.2.0"), 1),
            ver("d1", "draft", None, 2),
        ]});
        let versions = canonical_versions_from(&resp);
        assert_eq!(
            canonical_latest_formal_number(&versions).map(|n| n.to_string()),
            Some("1.2.0".to_string())
        );
        assert_eq!(canonical_republish_default_number(&versions), "1.3.0");
        assert_eq!(
            canonical_republish_number_check(&versions, "1.3.0"),
            Ok("1.3.0".to_string())
        );
        // A leading v normalizes away; a taken active
        // number and a malformed one refuse by name.
        assert_eq!(
            canonical_republish_number_check(&versions, "v2.0.0"),
            Ok("2.0.0".to_string())
        );
        assert_eq!(
            canonical_republish_number_check(&versions, "1.2.0"),
            Err("taken")
        );
        assert_eq!(
            canonical_republish_number_check(&versions, "1.2"),
            Err("format")
        );
        assert_eq!(
            canonical_republish_number_check(&versions, ""),
            Err("format")
        );
    }

    #[test]
    fn import_stats_parse_defaults_missing_counts_to_zero() {
        let stats = canonical_import_stats_from(&json!({
            "batches": 3, "occurrences": 5, "reused": 2,
            "last_created_ms": 123,
            "latest_index_refs": 1, "fixed_index_refs": 4,
            "latest_demo_refs": 0, "fixed_demo_refs": 2,
        }));
        assert_eq!(stats.batches, 3);
        assert_eq!(stats.reused, 2);
        assert_eq!(stats.fixed_index_refs, 4);
        let empty = canonical_import_stats_from(&json!({}));
        assert_eq!(empty.batches, 0);
        assert_eq!(empty.last_created_ms, 0);
    }
