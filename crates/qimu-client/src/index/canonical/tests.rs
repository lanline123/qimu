//! Tests for `super`, extracted verbatim (converge batch 5).
//! Indentation is the original `mod tests` body indentation,
//! kept so the move stays byte-pure.

    use super::*;

    #[test]
    fn branch_create_body_names_the_fork_source() {
        // Line YT: the create body carries the new branch's
        // name and the branch it forks from — the dispatch
        // arm reads exactly these two fields, and the core
        // copies the named branch's current head.
        let body = canonical_branch_create_body("dev", "main");
        assert_eq!(body["name"], json!("dev"));
        assert_eq!(body["from_branch"], json!("main"));
    }

    fn entry(id: &str, version: &str, policy: &str) -> Value {
        json!({
            "version_id": version,
            "language": "zh",
            "policy_json": policy,
            "entry_json": format!("{{\"entry_id\":\"{id}\",\"module_id\":\"m1\",\"version_id\":\"{version}\"}}"),
        })
    }

    #[test]
    fn reselect_seed_picks_wear_each_entry_slot() {
        // 重选页面 opens with every entry module active
        // in its own slot: latest stays latest, a fixed
        // entry seeds its pinned version, order kept.
        let entries = vec![
            entry("e1", "v2", "{\"mode\":\"latest\"}"),
            entry("e2", "v1", "{\"mode\":\"locked\"}"),
        ];
        let picks = canonical_reselect_seed_picks(&entries);
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].module_id, "m1");
        assert_eq!(picks[0].version_id, None);
        assert_eq!(picks[1].version_id.as_deref(), Some("v1"));
    }

    fn versions_fixture() -> Vec<Value> {
        vec![
            json!({ "id": "v1", "kind": "formal", "number": "1.0.0" }),
            json!({ "id": "v2", "kind": "formal", "number": "1.1.0" }),
            json!({ "id": "v3", "kind": "draft", "number": null }),
        ]
    }

    #[test]
    fn wall_reseat_order_seats_the_batch_at_the_seam() {
        // Line WJ: the wall drag submits the home group's
        // FULL new order — the dragged card seats in front
        // of the seam's card, or appends at None.
        let group: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let drag = |id: &str| vec![id.to_string()];
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("a"), Some("c")),
            Some(vec!["b".to_string(), "a".to_string(), "c".to_string(), "d".to_string()])
        );
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), None),
            Some(vec!["a".to_string(), "c".to_string(), "d".to_string(), "b".to_string()])
        );
        // Drops that change nothing make no call: seating a
        // card in front of its successor, appending the
        // last card, and a seam naming the dragged card
        // itself are all no-ops.
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), Some("c")),
            None
        );
        assert_eq!(canonical_wall_reseat_order(&group, &drag("d"), None), None);
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), Some("b")),
            None
        );
    }

    #[test]
    fn wall_drop_order_seats_the_batch_in_the_target_group() {
        // User ruling 2026-12-21: the wall drag crosses
        // folder groups — the batch seats as one block in
        // the target group at the drop seam, keeping its
        // relative order wherever its members were homed.
        let group: Vec<String> = ["x", "y", "z"].iter().map(|s| s.to_string()).collect();
        let batch: Vec<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            canonical_wall_drop_order(&group, &batch, Some("y")),
            vec![
                "x".to_string(),
                "a".to_string(),
                "b".to_string(),
                "y".to_string(),
                "z".to_string()
            ]
        );
        // Append seats: the group tail, and an empty group
        // (the empty folder / empty 未分类 landing).
        assert_eq!(
            canonical_wall_drop_order(&group, &batch, None),
            vec![
                "x".to_string(),
                "y".to_string(),
                "z".to_string(),
                "a".to_string(),
                "b".to_string()
            ]
        );
        assert_eq!(
            canonical_wall_drop_order(&[], &batch, None),
            vec!["a".to_string(), "b".to_string()]
        );
        // A batch partly homed in the target group: the
        // homed member leaves its old seat and travels
        // with the block; a seam naming that member seats
        // the block where it stood.
        let group: Vec<String> = ["x", "a", "y"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            canonical_wall_drop_order(&group, &batch, Some("a")),
            vec![
                "x".to_string(),
                "a".to_string(),
                "b".to_string(),
                "y".to_string()
            ]
        );
        assert_eq!(
            canonical_wall_drop_order(&group, &batch, Some("y")),
            vec![
                "x".to_string(),
                "a".to_string(),
                "b".to_string(),
                "y".to_string()
            ]
        );
        // A seam card that left the group mid-drag
        // appends rather than failing the drop.
        assert_eq!(
            canonical_wall_drop_order(&group, &batch, Some("gone")),
            vec![
                "x".to_string(),
                "y".to_string(),
                "a".to_string(),
                "b".to_string()
            ]
        );
    }

    #[test]
    fn wall_splice_order_restores_the_full_group() {
        // Line XW: under the toolbar search the drag's
        // reseat speaks for the presented subset only;
        // splicing lays the subset's new order over the
        // slots it held in the full group order, and the
        // unpresented ids keep their slots.
        let full: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let presented: Vec<String> = ["d", "b"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            canonical_wall_splice_order(&full, &presented),
            vec![
                "a".to_string(),
                "d".to_string(),
                "c".to_string(),
                "b".to_string(),
                "e".to_string()
            ]
        );
        // The whole group presented: the splice is the
        // identity on the submitted order.
        assert_eq!(canonical_wall_splice_order(&full, &full), full);
    }

    #[test]
    fn entry_drag_target_reads_vertical_centers() {
        // Line WJ: the target seam is the first card whose
        // center the pointer has not passed; past the last
        // card it is the trailing seam (the list's length).
        let rects: Vec<(usize, egui::Rect)> = (0..3)
            .map(|i| {
                (
                    i,
                    egui::Rect::from_min_size(
                        egui::pos2(0.0, i as f32 * 100.0),
                        egui::vec2(200.0, 90.0),
                    ),
                )
            })
            .collect();
        let at = |y: f32| canonical_entry_drag_target(&rects, egui::pos2(10.0, y));
        assert_eq!(at(10.0), 0);
        assert_eq!(at(44.0), 0);
        assert_eq!(at(46.0), 1);
        assert_eq!(at(240.0), 2);
        assert_eq!(at(999.0), 3);
        assert_eq!(canonical_entry_drag_target(&[], egui::pos2(0.0, 0.0)), 0);
    }

    #[test]
    fn index_update_body_always_carries_the_full_triple() {
        // Line DF4 (gap G4): a rename confirm sends the
        // untouched folder and note along, a note confirm the
        // untouched name and folder — both route faces treat
        // an absent field as empty, so a partial body would
        // blank the fields the user did not mean to touch.
        let rename = canonical_index_update_body("新名", "folder-1", "原备注");
        assert_eq!(rename["name"], "新名");
        assert_eq!(rename["folder_id"], "folder-1");
        assert_eq!(rename["note"], "原备注");
        let note = canonical_index_update_body("原名", "", "改后的备注");
        assert_eq!(note["name"], "原名");
        assert_eq!(note["folder_id"], "");
        assert_eq!(note["note"], "改后的备注");
    }

    fn submission_fixture() -> CanonicalSubmission {
        CanonicalSubmission {
            target: CanonicalSubmissionTarget::Index {
                index_id: "midx-1".to_string(),
                commit_id: None,
            },
            title: "演示索引".to_string(),
            folder_id: String::new(),
            scope: "org_public".to_string(),
            publish_strategy: "latest".to_string(),
            intro: String::new(),
            note: String::new(),
            supersedes: String::new(),
            supersedes_options: Vec::new(),
            page_set_language: String::new(),
            page_set_options: Vec::new(),
        }
    }

    #[test]
    fn submission_body_carries_the_dialogs_choices() {
        // Line XM1 (publish retired, ruling 2026-12-07
        // 03:29): the scope is chosen at submission time and
        // rides the package — the dialog's tier passes
        // through verbatim, the folder, intro and note ride
        // when set, the manifest and files ride untouched,
        // and absent optionals stay absent (the landing's
        // own defaults: unfiled, no intro, no note).
        let manifest = json!({ "format": 2 });
        let files = json!({ "h-1": "AQID" });
        let mut submission = submission_fixture();
        submission.scope = "dept".to_string();
        submission.folder_id = "sf-1".to_string();
        submission.intro = "  落地条目简介  ".to_string();
        submission.note = "  请审核  ".to_string();
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert_eq!(body["title"], "演示索引");
        assert_eq!(body["source_index_id"], "midx-1");
        assert_eq!(body["folder_id"], "sf-1");
        assert_eq!(body["scope"], "dept");
        assert_eq!(body["intro"], "落地条目简介");
        assert_eq!(body["note"], "请审核");
        assert_eq!(body["manifest"], manifest);
        assert_eq!(body["files"], files);

        // The publish strategy (line B2) rides explicitly:
        // the dialog's default tier as-is, and a chosen tier
        // verbatim — never rewritten on the way out.
        assert_eq!(body["publish_strategy"], "latest");
        submission.publish_strategy = "frozen".to_string();
        assert_eq!(
            canonical_submission_body(&submission, &manifest, &files)["publish_strategy"],
            "frozen"
        );

        let bare = canonical_submission_body(&submission_fixture(), &manifest, &files);
        assert_eq!(bare["scope"], "org_public");
        assert_eq!(bare["publish_strategy"], "latest");
        assert!(bare.get("folder_id").is_none());
        assert!(bare.get("intro").is_none());
        assert!(bare.get("note").is_none());
    }

    #[test]
    fn submission_body_never_rewrites_the_scope() {
        // The retired publish mapping froze the tier to
        // `private` while its switch stood off; the
        // submission dialog has no switch and no private
        // tier — every tier the dialog can name, group tiers
        // included, reaches the server exactly as picked.
        let manifest = json!({ "format": 2 });
        let files = json!({});
        let mut submission = submission_fixture();
        submission.scope = "dept_sub".to_string();
        assert_eq!(
            canonical_submission_body(&submission, &manifest, &files)["scope"],
            "dept_sub"
        );
        submission.scope = "group:g-7".to_string();
        assert_eq!(
            canonical_submission_body(&submission, &manifest, &files)["scope"],
            "group:g-7"
        );
    }

    #[test]
    fn submission_body_module_and_version_targets_carry_no_source_index() {
        // Line YH: provenance is the index kinds' alone. A
        // module or version submission has no source index,
        // so the field stays absent (the server reads it as
        // no resubmission lineage) while the rest of the
        // body — title, scope, manifest, files — rides
        // exactly as the index form carries it.
        let manifest = json!({ "format": 2 });
        let files = json!({});
        let mut submission = submission_fixture();
        submission.target = CanonicalSubmissionTarget::Module {
            module_id: "mod-1".to_string(),
        };
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert!(body.get("source_index_id").is_none());
        assert_eq!(body["title"], "演示索引");
        assert_eq!(body["manifest"], manifest);
        submission.target = CanonicalSubmissionTarget::Version {
            module_id: "mod-1".to_string(),
            version_id: "ver-1".to_string(),
        };
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert!(body.get("source_index_id").is_none());
    }

    #[test]
    fn submission_body_carries_no_landing_choice_params() {
        // User ruling 2026-12-20: the four upload intents
        // are retired — a module/version submission means
        // one thing, a new version of that module entering
        // review, and no landing choice stands in the
        // dialog. The body therefore carries neither
        // adapter key for any target kind, while the
        // standing choices (title, scope, manifest, files)
        // ride exactly as before.
        let manifest = json!({ "format": 2 });
        let files = json!({});
        for target in [
            CanonicalSubmissionTarget::Index {
                index_id: "midx-1".to_string(),
                commit_id: None,
            },
            CanonicalSubmissionTarget::Module {
                module_id: "mod-1".to_string(),
            },
            CanonicalSubmissionTarget::Version {
                module_id: "mod-1".to_string(),
                version_id: "ver-1".to_string(),
            },
        ] {
            let mut submission = submission_fixture();
            submission.target = target;
            let body = canonical_submission_body(&submission, &manifest, &files);
            assert!(body.get("upload_intent").is_none());
            assert!(body.get("target_module_id").is_none());
            assert_eq!(body["title"], "演示索引");
            assert_eq!(body["scope"], "org_public");
            assert_eq!(body["manifest"], manifest);
            assert_eq!(body["files"], files);
        }
    }

    #[test]
    fn submission_body_carries_title_trim_and_supersedes() {
        // Line T7: the dialog's editable title rides
        // trimmed, a picked resubmission target rides as
        // supersedes, and a fresh submission sends no
        // supersedes field at all (the CLI's absent flag).
        let manifest = json!({ "format": 2 });
        let files = json!({});
        let mut submission = submission_fixture();
        submission.title = "  新标题  ".to_string();
        submission.supersedes = "sub-old".to_string();
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert_eq!(body["title"], "新标题");
        assert_eq!(body["supersedes"], "sub-old");
        let bare = canonical_submission_body(&submission_fixture(), &manifest, &files);
        assert!(bare.get("supersedes").is_none());
    }

    #[test]
    fn submission_title_must_be_non_blank() {
        // Line T7: confirm refuses a blank title before
        // packaging; any real word passes.
        assert!(!canonical_submission_title_ok(""));
        assert!(!canonical_submission_title_ok("   "));
        assert!(canonical_submission_title_ok(" 演示 "));
    }

    #[test]
    fn supersedes_options_offer_only_replaceable_rows() {
        // Line T7: only my rejected/expired rows are
        // offerable (the server's own rule), narrowed to
        // the same source index when the target names one.
        let items = vec![
            json!({ "id": "sub-1", "title": "甲", "state": "rejected", "source_index_id": "midx-1" }),
            json!({ "id": "sub-2", "title": "乙", "state": "expired", "source_index_id": "midx-1" }),
            json!({ "id": "sub-3", "title": "丙", "state": "pending_dept", "source_index_id": "midx-1" }),
            json!({ "id": "sub-4", "title": "丁", "state": "rejected", "source_index_id": "midx-2" }),
            json!({ "id": "", "title": "戊", "state": "rejected", "source_index_id": "midx-1" }),
        ];
        let scoped = canonical_supersedes_options(&items, Some("midx-1"));
        assert_eq!(
            scoped,
            vec![
                ("sub-1".to_string(), "甲（已驳回）".to_string()),
                ("sub-2".to_string(), "乙（已过期）".to_string()),
            ]
        );
        let unscoped = canonical_supersedes_options(&items, None);
        assert_eq!(unscoped.len(), 3);
        assert_eq!(unscoped[2].0, "sub-4");
    }

    #[test]
    fn submission_pick_rows_list_indexes_and_held_presentations() {
        // Line T7: the create picker offers every local
        // index (freeze left to core) and every local
        // presentation whose anchored index this library
        // holds (frozen at its anchored commit); an
        // unheld or unanchored presentation never stands.
        let indexes = vec![
            json!({ "id": "midx-1", "name": "索引甲" }),
            json!({ "id": "", "name": "无名" }),
        ];
        let showroom = vec![
            json!({ "title": "演示甲", "canon_index_id": "midx-1", "canon_commit_id": "c-9" }),
            json!({ "title": "演示乙", "canon_index_id": "midx-9", "canon_commit_id": "c-1" }),
            json!({ "title": "演示丙", "canon_index_id": "", "canon_commit_id": "" }),
            json!({ "name": "演示丁", "canon_index_id": "midx-1", "canon_commit_id": "" }),
        ];
        let rows = canonical_submission_pick_rows(&indexes, &showroom, &|id| id == "midx-1");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].label, "索引甲");
        assert!(!rows[0].presentation);
        assert_eq!(rows[0].commit_id, None);
        assert_eq!(rows[1].label, "演示甲");
        assert!(rows[1].presentation);
        assert_eq!(rows[1].commit_id.as_deref(), Some("c-9"));
        assert_eq!(rows[2].label, "演示丁");
        assert_eq!(rows[2].commit_id, None);
    }

    #[test]
    fn submission_files_are_hash_to_base64() {
        // create_submission's exact-coverage check reads the
        // file set as a hash → base64 map: the keys are the
        // package's content hashes and the values the page
        // bytes, base64-encoded ([1,2,3] → "AQID").
        let files = canonical_submission_files(&[
            ("h-1".to_string(), vec![1, 2, 3]),
            ("h-2".to_string(), Vec::new()),
        ]);
        assert_eq!(files["h-1"], "AQID");
        assert_eq!(files["h-2"], "");
        assert_eq!(files.as_object().map(|m| m.len()), Some(2));
    }

    #[test]
    fn toggle_lock_pins_the_presented_version() {
        // Ruling 2026-12-06 00:18: locking pins the version the
        // resolved read presents in the presentation language —
        // here the stored entry points at v1 (its stored
        // language's latest) while the English presentation
        // resolved to v9; the lock must land on v9.
        let stored = entry("e1", "v1", "{\"mode\":\"latest\"}");
        let resolved = entry("e1", "v9", "{\"mode\":\"latest\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "version_id"), "v9");
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"locked\"}");
        // Identity survives: the payload still carries e1.
        assert_eq!(canonical_entry_id(&row), "e1");
        assert!(s(&row, "entry_json").contains("\"version_id\":\"v9\""));
    }

    #[test]
    fn toggle_unlock_releases_to_latest_keeping_the_anchor() {
        let mut stored = entry("e1", "v1", "{\"mode\":\"locked\"}");
        // A custom page order authored on the old version
        // must not ride onto the version follow-latest
        // lands on (length mismatch refuses the commit).
        stored["entry_json"] = json!(
            "{\"entry_id\":\"e1\",\"module_id\":\"m1\",\"version_id\":\"v1\",\"page_order\":[1,0]}"
        );
        let resolved = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"latest\"}");
        assert_eq!(s(&row, "version_id"), "v1", "unlock never moves the stored anchor");
        assert_eq!(canonical_entry_id(&row), "e1");
        assert!(
            !s(&row, "entry_json").contains("page_order"),
            "unlock drops the old version's page order"
        );
    }

    #[test]
    fn toggle_blocked_when_a_sibling_holds_the_target_slot() {
        // The toggle pre-check (line FIX1, on line O2's
        // report): the click must not be offered when the
        // core would refuse it for a slot collision — the
        // button greys out with a reason instead.
        // A locked entry releasing would take the module's
        // latest slot, which a sibling already holds.
        let latest = entry("e1", "v2", "{\"mode\":\"latest\"}");
        let locked = entry("e2", "v1", "{\"mode\":\"locked\"}");
        let entries = vec![latest.clone(), locked.clone()];
        assert_eq!(
            canonical_toggle_block_reason(&entries, &locked, &locked),
            Some("该模块已有一条保持最新条目")
        );
        // A latest entry locking onto the version it presents
        // (v2) is free while no sibling pins v2...
        assert_eq!(canonical_toggle_block_reason(&entries, &latest, &latest), None);
        // ...and blocked once a sibling pins that very version.
        let pinned_v2 = entry("e3", "v2", "{\"mode\":\"locked\"}");
        let entries = vec![latest.clone(), pinned_v2];
        assert_eq!(
            canonical_toggle_block_reason(&entries, &latest, &latest),
            Some("该版本已在本索引中")
        );
    }

    #[test]
    fn toggle_free_when_the_target_slot_is_unheld() {
        // No sibling on the target slot: the toggle stays
        // available in both directions, an entry never blocks
        // itself, and another module's entries never block —
        // slots are per (module, slot kind).
        let latest = entry("e1", "v2", "{\"mode\":\"latest\"}");
        let entries = vec![latest.clone()];
        assert_eq!(canonical_toggle_block_reason(&entries, &latest, &latest), None);
        let locked = entry("e2", "v1", "{\"mode\":\"locked\"}");
        let entries = vec![locked.clone()];
        assert_eq!(canonical_toggle_block_reason(&entries, &locked, &locked), None);
        let foreign_latest = json!({
            "version_id": "v1",
            "language": "zh",
            "policy_json": "{\"mode\":\"latest\"}",
            "entry_json": "{\"entry_id\":\"e9\",\"module_id\":\"m2\",\"version_id\":\"v1\"}",
        });
        let entries = vec![locked.clone(), foreign_latest];
        assert_eq!(canonical_toggle_block_reason(&entries, &locked, &locked), None);
    }

    #[test]
    fn missing_translation_mark_is_shared_by_both_fallback_kinds() {
        // Ruling 2026-12-06 00:19: a fixed version lacking the
        // language and a latest entry with no version in the
        // language both surface through the same predicate.
        let fixed_landed_elsewhere = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let mut fixed_landed_elsewhere = fixed_landed_elsewhere;
        fixed_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&fixed_landed_elsewhere, "en"));
        let latest_landed_elsewhere = entry("e2", "v2", "{\"mode\":\"latest\"}");
        let mut latest_landed_elsewhere = latest_landed_elsewhere;
        latest_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&latest_landed_elsewhere, "en"));
        let landed = entry("e3", "v3", "{\"mode\":\"latest\"}");
        let mut landed = landed;
        landed["language"] = json!("en");
        assert!(!canonical_missing_translation(&landed, "en"));
        assert!(!canonical_missing_translation(&landed, ""));
    }

    #[test]
    fn commit_row_carries_the_entry_id_verbatim() {
        let stored = entry("e-stable", "v1", "{\"mode\":\"latest\"}");
        let row = canonical_commit_row(&stored);
        assert_eq!(canonical_entry_id(&row), "e-stable");
        assert_eq!(s(&row, "entry_json"), s(&stored, "entry_json"));
    }

    #[test]
    fn seam_anchor_resolution_follows_spec_3_4() {
        // Spec SS3.4 (copy side) + SS14 F, through the shared
        // state layer's SeamAnchor exactly as ConfirmPick uses it.
        use crate::page_ref_state::{AnchorResolution, SeamAnchor};
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let anchor = |before: Option<&str>, after: Option<&str>| SeamAnchor {
            list: canonical_list_id_for("ix", "main"),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        assert_eq!(anchor(Some("a"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Exact(1));
        assert!(matches!(anchor(Some("gone"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "before gone: land before the after-anchor");
        assert!(matches!(anchor(Some("a"), Some("gone")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "after gone: land after the before-anchor");
        assert_eq!(anchor(Some("gone"), Some("also-gone")).resolve_for_copy(&ids), AnchorResolution::Invalid);
        assert_eq!(anchor(None, Some("a")).resolve_for_copy(&ids), AnchorResolution::Exact(0), "head seam");
        assert_eq!(anchor(Some("c"), None).resolve_for_copy(&ids), AnchorResolution::Exact(3), "tail seam");
        assert_eq!(anchor(None, None).resolve_for_copy(&[]), AnchorResolution::Exact(0), "empty list seam");
        // Cut side is strict (SS3.4): any anchor loss is invalid.
        assert_eq!(anchor(Some("gone"), Some("b")).resolve_for_cut(&ids), AnchorResolution::Invalid);
    }

    #[test]
    fn paste_position_composes_plan_and_anchor() {
        // Spec SS5 + SS14 B: seam -> its position, card -> right
        // after it, no target -> failure (never append).
        use crate::page_ref_state::{ActivationTarget, CardTarget, SeamAnchor};
        let entries = vec![entry("a", "v1", "{}"), entry("b", "v1", "{}")];
        let list = canonical_list_id_for("ix", "main");
        assert_eq!(canonical_paste_position(&entries, &ActivationTarget::None, &list), None);
        let card = ActivationTarget::Card(CardTarget { list: list.clone(), reference_id: "a".to_string() });
        assert_eq!(canonical_paste_position(&entries, &card, &list), Some(1));
        let seam = ActivationTarget::Seam(SeamAnchor {
            list: list.clone(),
            before: Some("a".to_string()),
            after: Some("b".to_string()),
        });
        assert_eq!(canonical_paste_position(&entries, &seam, &list), Some(1));
        let foreign = ActivationTarget::Card(CardTarget {
            list: canonical_list_id_for("other", "main"),
            reference_id: "a".to_string(),
        });
        assert_eq!(canonical_paste_position(&entries, &foreign, &list), None, "another list's target is no target here");
    }

    #[test]
    fn target_manager_lifecycle_as_used_by_this_face() {
        // Spec SS3.2/SS3.5 + SS14 A, through the manager this
        // face holds: one mutex target; card replaces seam;
        // deleting the targeted entry clears it; leaving the
        // workspace clears it; picker hooks keep it.
        use crate::page_ref_state::{ActivationTarget, SeamAnchor, TargetManager};
        let list = canonical_list_id_for("ix", "main");
        let mut target = TargetManager::new();
        target.activate_seam(SeamAnchor { list: list.clone(), before: None, after: Some("a".to_string()) });
        assert!(matches!(target.current(), ActivationTarget::Seam(_)));
        target.picker_opened();
        target.picker_cancelled();
        assert!(matches!(target.current(), ActivationTarget::Seam(_)), "the pick flow never clears the position");
        target.activate_card(list.clone(), "a");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "card click replaces the seam");
        target.reference_deleted(&list, "other");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "unrelated removal keeps the target");
        target.reference_deleted(&list, "a");
        assert_eq!(target.current(), &ActivationTarget::None, "deleting the targeted entry clears it");
        target.activate_card(list.clone(), "a");
        target.leave_workspace();
        assert_eq!(target.current(), &ActivationTarget::None);
    }

    #[test]
    fn landing_rule_latest_follows_and_older_pins() {
        let versions = versions_fixture();
        let at_latest = canonical_landing_entry(&versions, "v2", "zh").unwrap();
        assert_eq!(s(&at_latest, "policy_json"), "{\"mode\":\"latest\"}");
        let at_older = canonical_landing_entry(&versions, "v1", "zh").unwrap();
        assert_eq!(s(&at_older, "policy_json"), "{\"mode\":\"locked\"}");
        assert!(canonical_landing_entry(&versions, "v3", "zh").is_none(), "drafts are never a landing (fixed-purity)");
    }

    #[test]
    fn landing_language_is_the_resolved_actual_language() {
        // Line L2 / audit G-11 + spec SS6: a new entry lands in
        // the language the pages read RESOLVED to (the global
        // preference walked through the base chain — here
        // English was requested and the read fell back to
        // Chinese), never a storage-order first group the caller
        // might have at hand.
        let fell_back = json!({ "requested_language": "en", "language": "zh", "fallback": true, "pages": [] });
        assert_eq!(canonical_landing_language(Some(&fell_back)), "zh");
        let direct = json!({ "requested_language": "en", "language": "en", "fallback": false, "pages": [] });
        assert_eq!(canonical_landing_language(Some(&direct)), "en");
        assert_eq!(canonical_landing_language(None), "");
    }

    #[test]
    fn version_paste_row_pins_the_cut_version() {
        // Ruling 2026-12-06 01:21: the entry a version paste
        // mints references the module and pins the very
        // version that was cut — locked policy even when the
        // version happens to be the module's latest (the pick
        // flow's landing rule does not apply here).
        let row = canonical_version_paste_row("v-old", "zh");
        assert_eq!(s(&row, "version_id"), "v-old");
        assert_eq!(s(&row, "language"), "zh");
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"locked\"}");
        // No identity claimed: the core stamps a fresh
        // entry_id into the empty payload at commit.
        assert_eq!(canonical_entry_id(&row), "");
    }

    #[test]
    fn entry_slots_follow_the_version_slot_ruling() {
        // Rulings 2026-12-06 02:15/02:19: the slot is keyed
        // by strategy — one latest slot per module, one fixed
        // slot per pinned version ID. A latest entry never
        // shares a slot with a fixed entry, not even one
        // pinning the version the latest entry resolves to.
        let fixed_v1 = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let fixed_v2 = entry("e2", "v2", "{\"mode\":\"locked\"}");
        let latest = entry("e3", "v1", "{\"mode\":\"latest\"}");
        assert_eq!(
            canonical_stored_entry_slot(&fixed_v1),
            ("m1".to_string(), "fixed:v1".to_string())
        );
        assert_eq!(
            canonical_stored_entry_slot(&latest),
            ("m1".to_string(), "latest".to_string())
        );
        assert_ne!(
            canonical_stored_entry_slot(&fixed_v1),
            canonical_stored_entry_slot(&latest),
            "latest and fixed:v1 are different slots even when both name v1"
        );
        assert_ne!(
            canonical_stored_entry_slot(&fixed_v1),
            canonical_stored_entry_slot(&fixed_v2),
            "different pinned versions are different slots"
        );
    }

    #[test]
    fn clip_entry_slots_key_single_pages_by_reference() {
        // A clipboard candidate keys the same slot its
        // stored row keys (canonical_clip_entry_slot builds
        // the stored row and reads it back): two different
        // single pages of one version are two slots and
        // paste side by side, while the same single page
        // pasted back onto itself collides in the pre-check
        // instead of slipping through to the core commit.
        let single = |id: &str, reference: &str| {
            json!({
                "version_id": "v1",
                "language": "zh",
                "policy_json": "{\"mode\":\"locked\"}",
                "entry_json": json!({
                    "entry_id": id,
                    "module_id": "m1",
                    "version_id": "v1",
                    "single_page": {
                        "group_id": "g1",
                        "reference_id": reference,
                        "page_id": format!("p-{reference}"),
                        "slot": 0,
                    },
                }).to_string(),
            })
        };
        let page_a = single("e-a", "ref-a");
        let page_b = single("e-b", "ref-b");
        let clip_a = canonical_clip_entry(&page_a);
        let clip_b = canonical_clip_entry(&page_b);
        assert_eq!(
            canonical_clip_entry_slot(&clip_a),
            ("m1".to_string(), "page:ref-a".to_string())
        );
        assert_eq!(
            canonical_clip_entry_slot(&clip_a),
            canonical_stored_entry_slot(&page_a),
            "candidate and stored constructions agree"
        );
        let taken = vec![canonical_stored_entry_slot(&page_a)];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[canonical_clip_entry_slot(&clip_b)]),
            None,
            "a different single page of the same version does not collide"
        );
        assert_eq!(
            canonical_first_slot_collision(&taken, &[canonical_clip_entry_slot(&clip_a)]),
            Some(("m1".to_string(), "page:ref-a".to_string())),
            "the same single page pasted back onto itself collides"
        );
        // A whole-group clip still keys its version slot.
        let whole = entry("e-w", "v1", "{\"mode\":\"locked\"}");
        assert_eq!(
            canonical_clip_entry_slot(&canonical_clip_entry(&whole)),
            ("m1".to_string(), "fixed:v1".to_string())
        );
    }

    #[test]
    fn slot_collision_blocks_only_the_same_slot() {
        // The paste-layer duplicate check (acceptance 4/6 at
        // this layer): a candidate fails only when its exact
        // slot is taken — by a stored entry or by an earlier
        // candidate of the same payload.
        let fixed = |v: &str| ("m1".to_string(), format!("fixed:{v}"));
        let latest = ("m1".to_string(), "latest".to_string());
        // Stored fixed:v1 blocks fixed:v1 only.
        let taken = vec![fixed("v1")];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[fixed("v1")]),
            Some(fixed("v1"))
        );
        assert_eq!(canonical_first_slot_collision(&taken, &[fixed("v2")]), None);
        assert_eq!(canonical_first_slot_collision(&taken, &[latest.clone()]), None);
        // Stored latest blocks a second latest only.
        let taken = vec![latest.clone()];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[latest]),
            Some(("m1".to_string(), "latest".to_string()))
        );
        assert_eq!(canonical_first_slot_collision(&taken, &[fixed("v1")]), None);
        // Multi-version paste (acceptance 6): one of three
        // pasted versions already occupies its slot — the
        // collision is found, and the caller fails the whole
        // paste before committing anything.
        let taken = vec![fixed("v2")];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[fixed("v1"), fixed("v2"), fixed("v3")]),
            Some(fixed("v2"))
        );
        // A payload colliding with itself is also caught.
        assert_eq!(
            canonical_first_slot_collision(&[], &[fixed("v1"), fixed("v1")]),
            Some(fixed("v1"))
        );
    }

    #[test]
    fn version_paste_rows_keep_each_versions_identity() {
        // Acceptance 7 at the row level: a multi-version
        // paste builds one row per version, in selection
        // order, each pinning its own version.
        let stored = vec![entry("e0", "v9", "{\"mode\":\"locked\"}")];
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let new_rows = vec![
            canonical_version_paste_row("v1", "zh"),
            canonical_version_paste_row("v2", "zh"),
        ];
        let rows = canonical_spliced_rows(&rows, 1, &new_rows);
        assert_eq!(rows.len(), 3);
        assert_eq!(s(&rows[1], "version_id"), "v1");
        assert_eq!(s(&rows[1], "policy_json"), "{\"mode\":\"locked\"}");
        assert_eq!(s(&rows[2], "version_id"), "v2");
        assert_eq!(s(&rows[2], "policy_json"), "{\"mode\":\"locked\"}");
    }

    #[test]
    fn pick_entry_follows_the_explicit_strategy() {
        // Ruling 2026-12-06 03:26: the panel's second stage
        // names the strategy and the built row obeys it
        // exactly — above all, a fixed pick naming the
        // module's current latest formal (v2 here) stays a
        // pin. The landing rule would have made it
        // follow-latest; the pick flow must not, because the
        // latest slot and the fixed:v2 slot are different
        // slots that coexist.
        let versions = versions_fixture();
        let latest = canonical_pick_entry(&versions, None, "zh").unwrap();
        assert_eq!(s(&latest, "version_id"), "v2");
        assert_eq!(s(&latest, "policy_json"), "{\"mode\":\"latest\"}");
        let fixed_newest = canonical_pick_entry(&versions, Some("v2"), "zh").unwrap();
        assert_eq!(s(&fixed_newest, "version_id"), "v2");
        assert_eq!(s(&fixed_newest, "policy_json"), "{\"mode\":\"locked\"}");
        let fixed_older = canonical_pick_entry(&versions, Some("v1"), "zh").unwrap();
        assert_eq!(s(&fixed_older, "version_id"), "v1");
        assert_eq!(s(&fixed_older, "policy_json"), "{\"mode\":\"locked\"}");
        // Drafts are never a fixed option (fixed-purity), and
        // an unknown version builds nothing.
        assert!(canonical_pick_entry(&versions, Some("v3"), "zh").is_none());
        assert!(canonical_pick_entry(&versions, Some("gone"), "zh").is_none());
    }

    #[test]
    fn pick_block_reason_greys_only_the_held_slot() {
        // Ruling 2026-12-06 03:26 acceptance: an occupied
        // slot greys out with its reason while the module's
        // other slots stay offerable. In particular a held
        // latest slot does NOT grey the fixed option naming
        // the very version the latest entry resolves to.
        let slot = |kind: &str| ("m1".to_string(), kind.to_string());
        let taken = vec![slot("latest")];
        assert_eq!(
            canonical_pick_block_reason(&taken, "m1", None),
            Some("该模块已有一条保持最新条目")
        );
        assert_eq!(canonical_pick_block_reason(&taken, "m1", Some("v1")), None);
        let taken = vec![slot("fixed:v1")];
        assert_eq!(
            canonical_pick_block_reason(&taken, "m1", Some("v1")),
            Some("该版本已在本索引中")
        );
        assert_eq!(canonical_pick_block_reason(&taken, "m1", None), None);
        assert_eq!(canonical_pick_block_reason(&taken, "m1", Some("v2")), None);
        // Another module's held slots never grey this module.
        assert_eq!(canonical_pick_block_reason(&taken, "m2", Some("v1")), None);
        // A full house — the state after inserting latest +
        // fixed:v1 + fixed:v2 of one module — greys every
        // option of that module: a second identical round has
        // nothing left to offer, before the core ever has to
        // refuse it (its own refusal is covered in core).
        let taken = vec![slot("latest"), slot("fixed:v1"), slot("fixed:v2")];
        assert!(canonical_pick_block_reason(&taken, "m1", None).is_some());
        assert!(canonical_pick_block_reason(&taken, "m1", Some("v1")).is_some());
        assert!(canonical_pick_block_reason(&taken, "m1", Some("v2")).is_some());
    }

    #[test]
    fn pick_default_is_latest_then_the_newest_free_fixed() {
        // Ruling 2026-12-06 03:26: picking a module starts
        // it at follow-latest by default; only when that slot
        // is taken does the default fall to the newest formal
        // whose fixed slot is still free. Drafts never start
        // a module.
        let versions = versions_fixture();
        assert_eq!(canonical_pick_default(&[], "m1", &versions), Some(None));
        let taken = vec![("m1".to_string(), "latest".to_string())];
        assert_eq!(
            canonical_pick_default(&taken, "m1", &versions),
            Some(Some("v2".to_string())),
            "v2 (1.1.0) is the newest formal and its fixed slot is free"
        );
        let taken = vec![
            ("m1".to_string(), "latest".to_string()),
            ("m1".to_string(), "fixed:v2".to_string()),
        ];
        assert_eq!(
            canonical_pick_default(&taken, "m1", &versions),
            Some(Some("v1".to_string()))
        );
        let taken = vec![
            ("m1".to_string(), "latest".to_string()),
            ("m1".to_string(), "fixed:v2".to_string()),
            ("m1".to_string(), "fixed:v1".to_string()),
        ];
        assert_eq!(canonical_pick_default(&taken, "m1", &versions), None);
        let drafts = vec![json!({ "id": "v3", "kind": "draft", "number": null })];
        assert_eq!(canonical_pick_default(&[], "m1", &drafts), None);
    }

    #[test]
    fn pick_slots_are_the_commit_slots() {
        // The panel's greying and the core's authoritative
        // check share one slot space: the slot of the row a
        // pick builds is exactly the slot the panel tested,
        // so an offered pick can only be refused by the core
        // when the index changed underneath the panel.
        let versions = versions_fixture();
        for version_id in [None, Some("v1"), Some("v2")] {
            let row = canonical_pick_entry(&versions, version_id, "zh").unwrap();
            assert_eq!(
                canonical_entry_slot("m1", &s(&row, "version_id"), &s(&row, "policy_json")),
                canonical_pick_slot("m1", version_id),
            );
        }
    }

    #[test]
    fn copied_entry_row_drops_the_entry_id_but_keeps_the_rest() {
        // Line L4 + line O: a copy must be born with a fresh
        // ID, so the payload's entry_id is stripped — by
        // parse-and-patch, so every other payload field
        // survives verbatim.
        let stored = entry("e-stable", "v1", "{\"mode\":\"locked\"}");
        let clip = canonical_clip_entry(&stored);
        assert_eq!(clip.entry_id, "e-stable");
        let row = canonical_copied_entry_row(&clip);
        assert_eq!(canonical_entry_id(&row), "", "the copy claims no ID");
        let payload = canonical_entry_payload(&row);
        assert_eq!(
            payload.get("module_id").and_then(Value::as_str),
            Some("m1"),
            "the patch keeps the payload's other fields"
        );
        assert_eq!(
            payload.get("version_id").and_then(Value::as_str),
            Some("v1")
        );
        assert_eq!(s(&row, "policy_json"), s(&stored, "policy_json"));
    }

    #[test]
    fn moved_entry_row_keeps_the_payload_verbatim() {
        // A move carries the stored row untouched: same-index
        // moves keep the entry_id by the core's parent-head
        // rule, and the patch discipline (line O) is what
        // makes that possible — the payload is never rebuilt.
        let stored = entry("e-stable", "v1", "{\"mode\":\"latest\"}");
        let clip = canonical_clip_entry(&stored);
        let row = canonical_moved_entry_row(&clip);
        assert_eq!(s(&row, "entry_json"), s(&stored, "entry_json"));
        assert_eq!(canonical_entry_id(&row), "e-stable");
    }

    #[test]
    fn spliced_rows_insert_in_order_at_the_position() {
        // SS5.1/SS7.1: multi-row pastes land contiguously, in
        // the incoming (selection) order, at the resolved
        // position — never re-sorted, never appended by
        // default.
        let rows = vec![entry("a", "v1", "{}"), entry("b", "v1", "{}")];
        let new = vec![entry("x", "v2", "{}"), entry("y", "v2", "{}")];
        let out = canonical_spliced_rows(&rows, 1, &new);
        let ids: Vec<String> = out.iter().map(canonical_entry_id).collect();
        assert_eq!(ids, ["a", "x", "y", "b"]);
        let out = canonical_spliced_rows(&rows, 99, &new);
        let ids: Vec<String> = out.iter().map(canonical_entry_id).collect();
        assert_eq!(ids, ["a", "b", "x", "y"], "the position clamps to the tail");
    }

    #[test]
    fn pairing_follows_entry_id_not_position() {
        let stored = vec![entry("a", "v1", "{}"), entry("b", "v2", "{}")];
        let resolved = vec![entry("b", "v2", "{}"), entry("a", "v1", "{}")];
        let pairs = canonical_pair_entries(&stored, &resolved);
        assert_eq!(canonical_entry_id(&pairs[0].1), "a");
        assert_eq!(canonical_entry_id(&pairs[1].1), "b");
    }

    // ------------------------------------------------------------------
    // Folder sections of the index list (line DF3, gap G1/G8)
    // ------------------------------------------------------------------

    fn section_folders() -> Vec<Value> {
        vec![
            json!({ "id": "fa", "scope": "index", "parent_id": "", "name": "甲", "note": "甲备注", "sort": 2 }),
            json!({ "id": "fb", "scope": "index", "parent_id": "fa", "name": "乙", "note": "", "sort": 1 }),
            json!({ "id": "fc", "scope": "index", "parent_id": "", "name": "丙", "note": "", "sort": 1 }),
            json!({ "id": "fz", "scope": "content", "parent_id": "", "name": "他域", "note": "", "sort": 0 }),
        ]
    }

    fn section_indexes() -> Vec<Value> {
        vec![
            json!({ "id": "i-b", "name": "乙夹索引", "folder_id": "fb" }),
            json!({ "id": "i-root", "name": "无夹索引", "folder_id": "" }),
            json!({ "id": "i-a", "name": "甲夹索引", "folder_id": "fa" }),
            json!({ "id": "i-gone", "name": "悬空索引", "folder_id": "f-gone" }),
        ]
    }

    fn section_keys(sections: &[CanonicalIndexSection]) -> Vec<String> {
        sections.iter().map(|sec| sec.key.clone()).collect()
    }

    #[test]
    fn sections_group_by_folder_with_chain_labels_notes_and_tree_order() {
        // Field caliber of the shared group header (user
        // ruling 2026-12-05): the label is the ancestor
        // chain joined with "/", the note rides beside it
        // (a real folder's empty note still opens the
        // slot), the pseudo sections carry no note slot,
        // and the sections follow the folder tree — 丙
        // (sort 1) before 甲 (sort 2), 甲's child directly
        // after it — the folder-less bucket first (the
        // sidebar's 未分类 seat, user ruling 2026-12-12),
        // the dangling bucket after every known folder.
        let sections = canonical_index_sections(
            &section_indexes(),
            &section_folders(),
            &[],
            None,
        );
        assert_eq!(
            section_keys(&sections),
            ["__root__", "fc", "fa", "fb", "f-gone"]
        );
        let by_key = |key: &str| sections.iter().find(|sec| sec.key == key).unwrap();
        assert_eq!(by_key("fa").label, "甲");
        assert_eq!(by_key("fa").note.as_deref(), Some("甲备注"));
        assert_eq!(by_key("fa").depth, 0);
        assert_eq!(by_key("fb").label, "甲/乙");
        assert_eq!(by_key("fb").note.as_deref(), Some(""));
        assert_eq!(by_key("fb").depth, 1);
        assert_eq!(by_key("f-gone").label, "未分类");
        assert_eq!(by_key("f-gone").note, None);
        assert_eq!(by_key("__root__").label, "根目录");
        assert_eq!(by_key("__root__").note, None);
        // 丙 holds no index: it still heads a header-only
        // section (empty folders show their group header).
        assert!(by_key("fc").rows.is_empty());
        assert_eq!(by_key("fc").note.as_deref(), Some(""));
        // The other scope's folder never sections here.
        assert!(!section_keys(&sections).contains(&"fz".to_string()));
        // Rows land in their folders' sections.
        assert_eq!(s(&by_key("fb").rows[0], "id"), "i-b");
        assert_eq!(s(&by_key("fa").rows[0], "id"), "i-a");
        assert_eq!(s(&by_key("__root__").rows[0], "id"), "i-root");
        assert_eq!(s(&by_key("f-gone").rows[0], "id"), "i-gone");
    }

    #[test]
    fn sections_main_index_first_then_list_order_within_a_folder() {
        // The legacy partition's within-section key carried
        // over: the folder's main index first, the rest in
        // list order (canonical rows carry no seat).
        let mut folders = section_folders();
        folders[0]["main_index_id"] = json!("i-a2");
        let indexes = vec![
            json!({ "id": "i-a1", "name": "一", "folder_id": "fa" }),
            json!({ "id": "i-a2", "name": "二", "folder_id": "fa" }),
            json!({ "id": "i-a3", "name": "三", "folder_id": "fa" }),
        ];
        let sections = canonical_index_sections(&indexes, &folders, &[], None);
        let fa = sections.iter().find(|sec| sec.key == "fa").unwrap();
        let ids: Vec<String> = fa.rows.iter().map(|row| s(row, "id")).collect();
        assert_eq!(ids, ["i-a2", "i-a1", "i-a3"]);
    }

    #[test]
    fn subtree_set_covers_descendants_the_sentinel_and_a_missing_anchor() {
        let folders = section_folders();
        let set = index_controls::folder_subtree(&folders, "index", "fa");
        assert!(set.contains("fa") && set.contains("fb"));
        assert!(!set.contains("fc"), "a sibling subtree stays out");
        assert!(!set.contains(""), "the root bucket is not a descendant");
        // The 未分类 sentinel names the folder-less bucket
        // only — top-level folders are not its children.
        let set = index_controls::folder_subtree(&folders, "index", "");
        assert_eq!(set.len(), 1);
        assert!(set.contains(""));
        // An anchor whose folder left the table degrades to
        // the singleton set (its own strict behavior).
        let set = index_controls::folder_subtree(&folders, "index", "f-gone");
        assert_eq!(set.len(), 1);
        assert!(set.contains("f-gone"));
    }

    #[test]
    fn sections_under_a_filter_show_only_the_anchors_subtree() {
        // The double-click filter state on this face: the
        // anchor's subtree sections, each folder sectioned
        // separately; folders outside the subtree — and
        // their header-only sections — stay out entirely.
        let folders = section_folders();
        let set = index_controls::folder_subtree(&folders, "index", "fa");
        let sections =
            canonical_index_sections(&section_indexes(), &folders, &[], Some(&set));
        assert_eq!(section_keys(&sections), ["fa", "fb"]);
        // The sentinel filter passes folder-less indexes
        // alone.
        let set = index_controls::folder_subtree(&folders, "index", "");
        let sections =
            canonical_index_sections(&section_indexes(), &folders, &[], Some(&set));
        assert_eq!(section_keys(&sections), ["__root__"]);
        assert_eq!(sections[0].rows.len(), 1);
    }

    #[test]
    fn create_index_body_carries_name_and_folder_only() {
        // Line G3 (ruling 2026-12-06 11:00): the create
        // body is name + the folder landing — never a group
        // (the local library files its own creates) and
        // never a scope (an index is born local; the scope
        // is chosen when a showroom deck is published).
        let filed = canonical_create_index_body("季度索引", "folder-1");
        assert_eq!(filed["name"], "季度索引");
        assert_eq!(filed["folder_id"], "folder-1");
        assert!(filed.get("group_id").is_none());
        assert!(filed.get("scope").is_none());
        let root = canonical_create_index_body("季度索引", "");
        assert_eq!(root["name"], "季度索引");
        assert!(root.get("folder_id").is_none());
        assert!(root.get("group_id").is_none());
        assert!(root.get("scope").is_none());
    }

    #[test]
    fn create_entries_latest_and_fixed_picks_coexist() {
        // The version-slot ruling (2026-12-06 02:19) at the
        // create door: one module may contribute its latest
        // slot AND fixed slots to the same new index — even
        // the fixed slot naming the very version the latest
        // entry currently anchors on.
        let versions = versions_fixture();
        let prepared = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v2".to_string()) }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions, "zh".to_string()),
        ];
        let rows = canonical_create_entries(&prepared).expect("the three slots are distinct");
        assert_eq!(rows.len(), 3);
        // The latest pick anchors on the newest formal with
        // a follow-latest policy (canonical_pick_entry's
        // explicit-strategy rule).
        assert_eq!(s(&rows[0], "version_id"), "v2");
        assert_eq!(s(&rows[0], "policy_json"), "{\"mode\":\"latest\"}");
        // A fixed pick on that same version still pins it.
        assert_eq!(s(&rows[1], "version_id"), "v2");
        assert_eq!(s(&rows[1], "policy_json"), "{\"mode\":\"locked\"}");
        assert_eq!(s(&rows[2], "version_id"), "v1");
        assert_eq!(s(&rows[2], "policy_json"), "{\"mode\":\"locked\"}");
    }

    #[test]
    fn create_entries_slot_collision_fails_the_whole_order() {
        // Line G3's whole-order rule (rulings 2026-12-06
        // 02:15/02:19): a duplicate slot inside the
        // selection fails the creation outright — no
        // partial row set is ever produced.
        let versions = versions_fixture();
        let dup_latest = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
        ];
        assert!(canonical_create_entries(&dup_latest).is_err());
        let dup_fixed = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions, "zh".to_string()),
        ];
        assert!(canonical_create_entries(&dup_fixed).is_err());
    }

    #[test]
    fn create_entries_unbuildable_pick_fails_the_whole_order() {
        // A fixed pick naming a draft (fixed-purity, ruling
        // 2026-12-06 00:12), or a pick whose anchor resolved
        // to no language at all, fails the whole creation —
        // the index is not created half-filled.
        let versions = versions_fixture();
        let draft_pin = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v3".to_string()) }, versions.clone(), "zh".to_string()),
        ];
        assert!(canonical_create_entries(&draft_pin).is_err());
        let no_language = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions, "".to_string()),
        ];
        assert!(canonical_create_entries(&no_language).is_err());
        // And the empty selection is the name-only create:
        // it builds no rows and is not an error.
        assert_eq!(canonical_create_entries(&[]).map(|r| r.len()), Ok(0));
    }

    #[test]
    fn canonical_folder_seats_start_unset() {
        // Line DF3 state: the face's folder seat, filter
        // anchor and scroll intent all start unset, and no
        // index folder is known before the first list read.
        let st = IndexState::default();
        assert!(st.canonical_folder.is_none());
        assert!(st.canonical_filter.is_none());
        assert!(st.canonical_scroll.is_none());
        assert!(st.canonical_index_folders.is_empty());
    }

    fn import_insert_ticket() -> CanonicalImportInsert {
        CanonicalImportInsert {
            index_id: "idx-1".to_string(),
            anchor: crate::page_ref_state::SeamAnchor {
                list: canonical_list_id_for("idx-1", "main"),
                before: Some("e1".to_string()),
                after: Some("e2".to_string()),
            },
        }
    }

    #[test]
    fn import_insert_plan_inserts_landed_modules_in_order_as_latest_picks() {
        // Line ZA: the composition's order is import first,
        // insertion second — the drain's plan turns the
        // landed modules into follow-latest picks in the
        // import's own landed order (the panel's default
        // strategy), to be spent by the standing insertion
        // at the ticket's seam.
        let ticket = import_insert_ticket();
        let landed = vec!["m2".to_string(), "m1".to_string()];
        match canonical_import_insert_plan(&ticket, Some("idx-1"), &landed, false) {
            CanonicalImportInsertPlan::InsertHere(picks) => {
                assert_eq!(
                    picks,
                    vec![
                        CanonicalPick {
                            module_id: "m2".to_string(),
                            version_id: None
                        },
                        CanonicalPick {
                            module_id: "m1".to_string(),
                            version_id: None
                        },
                    ]
                );
            }
            _ => panic!("expected InsertHere"),
        }
    }

    #[test]
    fn import_insert_plan_refuses_when_the_user_moved_on() {
        // Line ZA: the ticket's index is no longer the open
        // one (or the insert panel is in use) — the modules
        // stand in the library and nothing is inserted.
        let ticket = import_insert_ticket();
        let landed = vec!["m1".to_string()];
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-2"), &landed, false),
            CanonicalImportInsertPlan::NotInserted
        ));
        assert!(matches!(
            canonical_import_insert_plan(&ticket, None, &landed, false),
            CanonicalImportInsertPlan::NotInserted
        ));
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-1"), &landed, true),
            CanonicalImportInsertPlan::NotInserted
        ));
        // And an import that landed nothing inserts
        // nothing, whatever the face shows.
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-1"), &[], false),
            CanonicalImportInsertPlan::Nothing
        ));
    }

    #[test]
    fn import_insert_receipts_report_both_halves() {
        // Line ZA: the two failure receipts — the import
        // half never rolls back, so the receipt keeps the
        // import's own wording, names why the insertion did
        // not land, and says where the new modules stand.
        let import_msg = "导入完成：已新建模块「新模块」，包含 3 页";
        let left = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::NotInserted("你已离开原索引".to_string()),
        );
        assert!(left.starts_with(import_msg));
        assert!(left.contains("未插入（你已离开原索引）"));
        assert!(left.contains("新模块已在 #30 中"));
        let failed = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::NotInserted(
                "没有可插入的内容（所选版本槽已存在或暂无正式版）".to_string(),
            ),
        );
        assert!(failed.contains("所选版本槽已存在"));
        assert!(failed.contains("可从页面库插入"));
        // The success receipts: silent landing appends the
        // insertion's own line; a skipped-picks note rides
        // verbatim behind the import's wording.
        let plain = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::Inserted(None),
        );
        assert_eq!(plain, format!("{import_msg}；已插入到当前索引"));
        let noted = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::Inserted(Some("已插入 1 条，跳过 1 条".to_string())),
        );
        assert_eq!(noted, format!("{import_msg}；已插入 1 条，跳过 1 条"));
    }

    #[test]
    fn import_insert_ticket_starts_unset_and_retires_with_pick_sessions() {
        // Line ZA: no ticket stands before a seam import
        // starts one, and a language rebuild — which
        // clears insertion seams wholesale — retires a
        // standing ticket with the pick sessions, so its
        // import's terminal beat finds nothing to insert.
        let mut st = IndexState::default();
        assert!(st.canonical_import_insert.is_none());
        st.canonical_import_insert = Some(import_insert_ticket());
        st.clear_canonical_pick_session();
        assert!(st.canonical_import_insert.is_none());
        // A branch switch retires it on the same ground.
        st.canonical_import_insert = Some(import_insert_ticket());
        st.canonical_enter_branch("dev".to_string());
        assert!(st.canonical_import_insert.is_none());
    }

    #[test]
    fn index_pages_have_distinct_routes() {
        let mut state = IndexState::default();
        state.canonical_selected_id = Some("index".into());
        state.canonical_enter_branch("dev".into());
        state.route_to(IndexPage::History);
        state.history_commit = "old".into();
        state.canonical_compare = Some(("a".into(), "b".into()));
        let mut ids = std::collections::HashSet::new();
        for page in IndexPage::ALL {
            state.route_to(page);
            assert_eq!(state.page, page);
            assert_eq!(state.canonical_selected_id.as_deref(), Some("index"));
            assert_eq!(state.canonical_branch, "dev");
            assert!(state.history_commit.is_empty());
            assert!(state.canonical_compare.is_none());
            assert!(ids.insert(page.identity().0));
            assert_ne!(page.identity().0, "20.1.6");
        }
    }

    #[test]
    fn strategy_label_never_fakes_the_default() {
        assert_eq!(canonical_strategy_label("latest"), "始终最新");
        assert_eq!(canonical_strategy_label("reviewed"), "跟随审核版");
        assert_eq!(canonical_strategy_label("frozen"), "完全冻结");
        assert_eq!(canonical_strategy_label(""), "策略未知（旧数据）");
        assert_eq!(canonical_strategy_label("bogus"), "策略未知（旧数据）");
    }

    #[test]
    fn branch_name_refuses_path_breakers() {
        for ok in ["main", "dev-1", "分支甲", "v1.2"] {
            assert!(canonical_branch_name_valid(ok), "{ok}");
        }
        for bad in ["", " a", "a ", "a b", "a%b", "a&b", "a/b", "a?b", "a#b", "..", "a..b", "a+b", "a=b"] {
            assert!(!canonical_branch_name_valid(bad), "{bad}");
        }
    }

    #[test]
    fn cache_errors_expire_fast_successes_stand() {
        assert!(canonical_cache_fresh(true, 29, 30));
        assert!(!canonical_cache_fresh(true, 30, 30));
        assert!(canonical_cache_fresh(false, 2, 30));
        assert!(!canonical_cache_fresh(false, 3, 30));
    }

    #[test]
    fn publish_response_must_carry_pin_set_and_strategy() {
        let good = json!({"pin_set": {"commit_id": "c1"}, "publish_strategy": "frozen"});
        assert!(canonical_publish_response_ok(&good, "c1", Some("frozen")));
        assert!(!canonical_publish_response_ok(&good, "c2", Some("frozen")));
        assert!(!canonical_publish_response_ok(&good, "c1", Some("latest")));
        assert!(!canonical_publish_response_ok(&json!({"ok": true}), "c1", None));
        assert!(canonical_response_ok_flag(&json!({"ok": true})));
        assert!(!canonical_response_ok_flag(&json!({})));
    }
