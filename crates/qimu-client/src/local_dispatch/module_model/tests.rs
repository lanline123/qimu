//! Tests for `super` (the canonical module-model dispatch),
//! extracted verbatim from `module_model.rs` (converge batch 2).

use super::*;

fn root() -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "qimu-module-dispatch-{}-{stamp}",
        std::process::id()
    ))
}

fn call(local: &LocalStore, method: &str, path: &[&str], query: &str, body: Value) -> Value {
    dispatch(local, method, path, query, &body)
        .expect("canonical route is claimed")
        .expect("canonical route succeeds")
}

/// The exact seat `App::call_work` reads (line G3's
/// local-only evidence): a call reaches REST only when
/// this outcome is NotHeld or NoRoute, so an Answered
/// outcome — success or honest local error alike —
/// proves the call never left the machine.
fn call_work_seat(
    local: &LocalStore,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Value, String> {
    match local.dispatch_ui_outcome(method, path, Some(&body)) {
        crate::local_dispatch::DispatchOutcome::Answered(r) => r,
        _ => panic!("{method} {path} was not answered by the local library"),
    }
}

/// Line WJ: the #20 wall's drag reseat through the
/// dispatch face — the reorder arm takes a folder
/// group's full new order and the list read carries the
/// seats back; an empty order is refused, and an order
/// naming a missing index fails without writing.
#[test]
fn local_index_reorder_route_numbers_the_seats() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let mut ids: Vec<String> = Vec::new();
    for name in ["Seat A", "Seat B", "Seat C"] {
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":name,"group_id":local.default_group_id,"folder_id":"folder-x"
            }),
        )["index"]
            .clone();
        assert_eq!(index["seat"], 0, "a fresh index is unseated");
        ids.push(index["id"].as_str().unwrap().to_string());
    }
    let landed = call(
        &local,
        "POST",
        &["v1", "module-indexes", "reorder"],
        "",
        json!({ "index_ids": [ids[2], ids[0], ids[1]] }),
    );
    assert_eq!(landed["ok"], true);
    let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}))["indexes"]
        .as_array()
        .unwrap()
        .clone();
    let seat_of = |id: &str| {
        listed.iter().find(|ix| ix["id"] == id).unwrap()["seat"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(seat_of(&ids[2]), 1);
    assert_eq!(seat_of(&ids[0]), 2);
    assert_eq!(seat_of(&ids[1]), 3);
    // An empty order is refused by the arm itself.
    assert!(dispatch(
        &local,
        "POST",
        &["v1", "module-indexes", "reorder"],
        "",
        &json!({ "index_ids": [] })
    )
    .expect("route is claimed")
    .is_err());
    // An order naming a missing index fails whole: the
    // valid id's seat does not move.
    assert!(dispatch(
        &local,
        "POST",
        &["v1", "module-indexes", "reorder"],
        "",
        &json!({ "index_ids": [ids[1], "missing"] })
    )
    .expect("route is claimed")
    .is_err());
    assert_eq!(
        local
            .store
            .lock()
            .unwrap()
            .get_module_index(&ids[1])
            .unwrap()
            .unwrap()
            .seat,
        3
    );
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Line YW: the create-from-template provenance write
/// through the dispatch face — the finish's POST names
/// the template source, and the lineage read (the
/// 派生关系 tab's door) shows it from BOTH ends with
/// kind "template"; a write naming no source, or the
/// index itself, is refused without touching the
/// ledger.
#[test]
fn local_index_lineage_route_records_template_provenance() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let mut ids: Vec<String> = Vec::new();
    for name in ["模板源", "派生索引"] {
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({ "name": name, "group_id": local.default_group_id.clone() }),
        )["index"]
            .clone();
        ids.push(index["id"].as_str().unwrap().to_string());
    }
    let (source_id, child_id) = (ids[0].clone(), ids[1].clone());
    let posted = call(
        &local,
        "POST",
        &["v1", "module-indexes", &child_id, "lineage"],
        "",
        json!({
            "source_index_id": source_id,
            "source_index_name": "模板源",
            "kind": "template",
        }),
    );
    assert_eq!(posted["ok"], true);
    let from_child = call(
        &local,
        "GET",
        &["v1", "module-indexes", &child_id, "lineage"],
        "",
        json!({}),
    )["lineage"]
        .clone();
    let source = &from_child["source"];
    assert_eq!(source["index_id"], source_id);
    assert_eq!(source["name"], "模板源");
    assert_eq!(source["kind"], "template");
    assert_eq!(source["exists"], true);
    let from_source = call(
        &local,
        "GET",
        &["v1", "module-indexes", &source_id, "lineage"],
        "",
        json!({}),
    )["lineage"]
        .clone();
    let derived = from_source["derived"].as_array().unwrap();
    assert_eq!(derived.len(), 1);
    assert_eq!(derived[0]["index_id"], child_id);
    assert_eq!(derived[0]["kind"], "template");
    // A write naming no source is refused, and so is a
    // write naming the index itself; neither touches
    // the ledger the good write left.
    for bad in [
        json!({ "source_index_id": "", "kind": "template" }),
        json!({ "source_index_id": child_id, "kind": "template" }),
    ] {
        assert!(dispatch(
            &local,
            "POST",
            &["v1", "module-indexes", &child_id, "lineage"],
            "",
            &bad,
        )
        .expect("route is claimed")
        .is_err());
    }
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Line VN: the canonical #106 trio end to end through the
/// dispatch face — the version edit lock claims and
/// releases, a whole-deck save lands on a draft (empty base
/// = every slide a new entity), an in-place slide edit
/// keeps both page entities, a dropped slide loses only
/// its reference, a stale base refuses wholesale, and a
/// formal version refuses the deck save in core.
/// Line YC: the in-use pin routes — pinning through the
/// route moves the wall list's follow-latest resolution
/// (and its `pinned` flag) onto the pinned version, and
/// the clear route returns the module to the derived
/// resolution. A draft pin is refused by the route.
#[test]
fn local_in_use_pin_routes_move_the_wall_resolution() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1", "modules"], "", json!({
        "name":"Pin module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"]
        .clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    assert!(module["pinned_in_use_version_id"].is_null());
    let mut formal_ids: Vec<String> = Vec::new();
    for _ in 0..2 {
        let version = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({"language":"en"}),
        );
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "formalize"],
            "",
            json!({"increment":"minor"}),
        )["version"]
            .clone();
        formal_ids.push(formal["id"].as_str().unwrap().to_string());
    }
    let listed = |local: &LocalStore| -> Value {
        call(local, "GET", &["v1", "modules"], "language=en", json!({}))["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == module_id)
            .unwrap()
            .clone()
    };
    // Unpinned: the wall resolution is the derived
    // greatest number (the second formal), unpinned.
    let row = listed(&local);
    assert_eq!(row["latest_resolution"]["version_id"], formal_ids[1]);
    assert_eq!(row["latest_resolution"]["pinned"], false);

    // Pin the FIRST formal through the route: the
    // module record carries the pin and the wall
    // resolution follows it, flagged as pinned.
    let pinned = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "in-use-pin"],
        "",
        json!({ "version_id": formal_ids[0] }),
    )["module"]
        .clone();
    assert_eq!(pinned["pinned_in_use_version_id"], formal_ids[0]);
    let row = listed(&local);
    assert_eq!(row["latest_resolution"]["version_id"], formal_ids[0]);
    assert_eq!(row["latest_resolution"]["pinned"], true);

    // A draft refuses the pin through the route.
    let draft = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    assert!(dispatch(
        &local,
        "POST",
        &["v1", "modules", &module_id, "in-use-pin"],
        "",
        &json!({ "version_id": draft["id"] })
    )
    .expect("pin route is claimed")
    .is_err());

    // Clear: the derived resolution answers again.
    let cleared = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "in-use-pin", "clear"],
        "",
        json!({}),
    )["module"]
        .clone();
    assert!(cleared["pinned_in_use_version_id"].is_null());
    let row = listed(&local);
    assert_eq!(row["latest_resolution"]["version_id"], formal_ids[1]);
    assert_eq!(row["latest_resolution"]["pinned"], false);
}

#[test]
fn local_editor_trio_claims_locks_and_replaces_a_draft_deck() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Editor module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let version = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let version_id = version["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "languages"],
        "",
        json!({"language":"en"}),
    );
    let base_of = |saved: &Value| -> Vec<Value> {
        saved["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                json!({
                    "reference_id": p["reference_id"],
                    "page_id": p["id"],
                    "content_hash": p["content_hash"],
                })
            })
            .collect()
    };
    let replace = |local: &LocalStore, deck: &[u8], base: Vec<Value>| {
        dispatch(
            local,
            "POST",
            &["v1", "module-versions", &version_id, "replace-deck"],
            "",
            &json!({
                "language": "en",
                "data_base64": b64_encode(deck),
                "base": base,
            }),
        )
        .expect("replace-deck route is claimed")
    };

    // Empty base: both slides land as new page entities.
    let deck = deck_bytes_multi(&["Alpha", "Beta"]);
    let saved = replace(&local, &deck, Vec::new()).expect("first deck save lands");
    assert_eq!(saved["page_count"], 2);
    assert_eq!(saved["added"], 2);
    assert_eq!(saved["kept"], 0);

    // The editor lock claims under the version's key. A
    // successful claim echoes no holder row: core's
    // claim_edit_lock returns the holder only on
    // contention (the legacy arm answers the identical
    // shape, and the editor's open job reads `holder`
    // only on its contention branch). The standing row
    // is read back from the store instead.
    let claim = call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "edit-lock"],
        "",
        json!({"lock_key": format!("mver:{version_id}")}),
    );
    assert_eq!(claim["claimed"], true);
    assert!(claim["holder"].is_null());
    let lock_key = format!("mver:{version_id}");
    let holder = local
        .store
        .lock()
        .unwrap()
        .edit_lock_holder(&lock_key)
        .unwrap()
        .expect("the claimed lock row stands");
    assert_eq!(holder.lock_key, lock_key);
    assert_eq!(holder.version_id, version_id);

    // A base that does not match the live group refuses
    // the whole save — nothing is written.
    let stale = replace(
        &local,
        &deck_bytes_multi(&["Alpha"]),
        vec![json!({"reference_id":"x","page_id":"y","content_hash":"z"})],
    )
    .expect_err("a stale base must refuse the save");
    assert!(stale.contains("已被其他窗口修改"), "{stale}");

    // Editing one slide's text modifies that page entity in
    // place; the untouched slide is kept byte for byte.
    let edited = deck_bytes_multi(&["Alpha", "Beta II"]);
    let saved2 = replace(&local, &edited, base_of(&saved)).expect("edit save lands");
    assert_eq!(saved2["kept"], 1);
    assert_eq!(saved2["modified"], 1);
    assert_eq!(saved2["pages"][0]["id"], saved["pages"][0]["id"]);
    assert_eq!(saved2["pages"][1]["id"], saved["pages"][1]["id"]);

    // Dropping a slide removes only its reference.
    let saved3 = replace(
        &local,
        &deck_bytes_multi(&["Alpha"]),
        base_of(&saved2),
    )
    .expect("shrinking save lands");
    assert_eq!(saved3["page_count"], 1);
    assert_eq!(saved3["removed"], 1);
    assert_eq!(saved3["pages"][0]["id"], saved["pages"][0]["id"]);

    // Unlock by key identity, then the key claims fresh.
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "edit-unlock"],
        "",
        json!({"lock_key": format!("mver:{version_id}")}),
    );
    let reclaim = call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "edit-lock"],
        "",
        json!({"lock_key": format!("mver:{version_id}")}),
    );
    assert_eq!(reclaim["claimed"], true);

    // Once formal, the version refuses whole-deck saves.
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "formalize"],
        "",
        json!({"increment":"patch"}),
    );
    let refused = replace(&local, &deck, base_of(&saved3))
        .expect_err("a formal version must refuse the deck save");
    assert!(refused.contains("正式版本不能"), "{refused}");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Line A2 regression: a whole-deck save must land the deck
/// as submitted even when one page entity is referenced
/// twice in the group, and must not rewrite a formal
/// version through a page a draft shares with it. Before
/// the copy-on-write fork, A,A edited to A,B landed as B,B
/// (the fingerprint pass kept the first A, then the
/// same-position pairing replaced the shared entity in
/// place under both references), and a draft copied from a
/// formal version rewrote the formal version's page on
/// save despite the formal-refusal gate.
#[test]
fn local_editor_deck_save_forks_shared_pages_instead_of_rewriting_them() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1", "modules"], "", json!({
        "name":"Fork module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"]
        .clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let make_draft = |local: &LocalStore| -> String {
        call(
            local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let replace = |local: &LocalStore, version_id: &str, deck: &[u8]| -> Value {
        let base: Vec<Value> = local
            .store
            .lock()
            .unwrap()
            .list_module_pages(version_id, "en")
            .unwrap()
            .iter()
            .map(|p| {
                json!({
                    "reference_id": p.reference_id,
                    "page_id": p.id,
                    "content_hash": p.content_hash,
                })
            })
            .collect();
        call(
            local,
            "POST",
            &["v1", "module-versions", version_id, "replace-deck"],
            "",
            json!({
                "language": "en",
                "data_base64": b64_encode(deck),
                "base": base,
            }),
        )
    };

    // A,A -> A,B: the kept occurrence stays the original
    // entity with its original content; only the edited
    // occurrence moves, onto a forked entity.
    let draft = make_draft(&local);
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft, "languages"],
        "",
        json!({"language":"en"}),
    );
    let saved = replace(&local, &draft, &deck_bytes_multi(&["Alpha"]));
    let page_a = saved["pages"][0]["id"].as_str().unwrap().to_string();
    let hash_a = saved["pages"][0]["content_hash"].clone();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft, "page-references"],
        "",
        json!({"language":"en","page_id":page_a}),
    );
    let saved = replace(&local, &draft, &deck_bytes_multi(&["Alpha", "Beta"]));
    assert_eq!(saved["kept"], 1);
    assert_eq!(saved["modified"], 1);
    assert_eq!(saved["pages"][0]["id"].as_str().unwrap(), page_a);
    assert_eq!(saved["pages"][0]["content_hash"], hash_a);
    assert_ne!(saved["pages"][1]["id"].as_str().unwrap(), page_a);
    assert_ne!(saved["pages"][1]["content_hash"], hash_a);
    assert_ne!(
        saved["pages"][0]["fingerprint"], saved["pages"][1]["fingerprint"],
        "A,A edited to A,B must not land as B,B"
    );

    // A,A -> B1,B2: divergent edits of one entity fork
    // apart instead of the last in-place write winning.
    let draft2 = make_draft(&local);
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft2, "languages"],
        "",
        json!({"language":"en"}),
    );
    let saved = replace(&local, &draft2, &deck_bytes_multi(&["Alpha"]));
    let page_a2 = saved["pages"][0]["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft2, "page-references"],
        "",
        json!({"language":"en","page_id":page_a2}),
    );
    let saved = replace(
        &local,
        &draft2,
        &deck_bytes_multi(&["Beta one", "Beta two"]),
    );
    assert_eq!(saved["modified"], 2);
    assert_ne!(saved["pages"][0]["id"], saved["pages"][1]["id"]);
    assert_ne!(
        saved["pages"][0]["fingerprint"], saved["pages"][1]["fingerprint"],
        "A,A edited to B1,B2 must not land as B2,B2"
    );

    // Draft/formal isolation: a draft copied from a formal
    // version shares its page entity; saving an edit on
    // the draft forks, leaving the formal version's page
    // identity and content untouched.
    let source = make_draft(&local);
    call(
        &local,
        "POST",
        &["v1", "module-versions", &source, "languages"],
        "",
        json!({"language":"en"}),
    );
    let saved = replace(&local, &source, &deck_bytes_multi(&["Alpha"]));
    let formal_page = saved["pages"][0]["id"].as_str().unwrap().to_string();
    let formal_hash = saved["pages"][0]["content_hash"].clone();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &source, "formalize"],
        "",
        json!({"increment":"patch"}),
    );
    let copied = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions", "copy"],
        "",
        json!({"source_version_id": source}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let saved = replace(&local, &copied, &deck_bytes_multi(&["Beta"]));
    assert_eq!(saved["modified"], 1);
    assert_ne!(
        saved["pages"][0]["id"].as_str().unwrap(), formal_page,
        "the draft save must fork off the formal version's page"
    );
    let formal_pages = local
        .store
        .lock()
        .unwrap()
        .list_module_pages(&source, "en")
        .unwrap();
    assert_eq!(formal_pages.len(), 1);
    assert_eq!(formal_pages[0].id, formal_page);
    assert_eq!(formal_pages[0].content_hash, formal_hash.as_str().unwrap());

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_version_routes_formalize_move_without_changing_identity_and_merge_by_subject() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Lifecycle module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();

    let draft_a = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_b = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    assert_ne!(
        draft_a["id"], draft_b["id"],
        "each new draft must be an independent version object"
    );
    assert_eq!(draft_a["number"], Value::Null);
    assert_eq!(draft_b["number"], Value::Null);

    let formal_a = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_a["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_b = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_b["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    assert_eq!(
        formal_a["id"], draft_a["id"],
        "formalization must preserve the draft identity"
    );
    assert_eq!(formal_b["id"], draft_b["id"]);
    assert_eq!(formal_a["kind"], "formal");

    // A drop that does not change the order is a no-op, not a new
    // formal release. A real move keeps the ID and obtains a new number.
    let before = call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
        .as_array()
        .unwrap()
        .clone();
    let unchanged_order = before.iter().map(|v| v["id"].clone()).collect::<Vec<_>>();
    let no_op = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions", "reorder"],
        "",
        json!({
            "moved_version_id":formal_a["id"],"ordered_version_ids":unchanged_order
        }),
    )["version"]
        .clone();
    assert_eq!(no_op["number"], formal_a["number"]);
    let moved_order = vec![formal_b["id"].clone(), formal_a["id"].clone()];
    let moved = call(&local, "POST", &["v1","modules",module_id,"versions","reorder"], "", json!({
        "moved_version_id":formal_a["id"],"ordered_version_ids":moved_order,"increment":"minor"
    }))["version"].clone();
    assert_eq!(moved["id"], formal_a["id"]);
    assert_ne!(moved["number"], formal_a["number"]);

    // Draft as merge subject consumes a formal source but remains a
    // draft and keeps the subject ID.
    let draft_subject = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_merge = call(
        &local,
        "POST",
        &["v1", "module-versions", "merge"],
        "",
        json!({
            "subject_version_id":draft_subject["id"],"consumed_version_ids":[moved["id"]]
        }),
    )["outcome"]
        .clone();
    assert_eq!(draft_merge["survivor_version_id"], draft_subject["id"]);
    let active_after_draft_merge =
        call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
            .as_array()
            .unwrap()
            .clone();
    let survivor = active_after_draft_merge
        .iter()
        .find(|v| v["id"] == draft_subject["id"])
        .unwrap();
    assert_eq!(survivor["kind"], "draft");
    assert_eq!(survivor["number"], Value::Null);
    assert!(
        !active_after_draft_merge
            .iter()
            .any(|v| v["id"] == moved["id"])
    );

    // Formal as merge subject consumes a draft source but retains its
    // formal number and identity.
    let formal_subject_draft = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_subject = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            formal_subject_draft["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"major"
        }),
    )["version"]
        .clone();
    let draft_source = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_number = formal_subject["number"].clone();
    let formal_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
        "subject_version_id":formal_subject["id"],"consumed_version_ids":[draft_source["id"]]
    }))["outcome"].clone();
    assert_eq!(formal_merge["survivor_version_id"], formal_subject["id"]);
    let active_after_formal_merge =
        call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
            .as_array()
            .unwrap()
            .clone();
    let formal_survivor = active_after_formal_merge
        .iter()
        .find(|v| v["id"] == formal_subject["id"])
        .unwrap();
    assert_eq!(formal_survivor["kind"], "formal");
    assert_eq!(formal_survivor["number"], formal_number);

    // Draft + draft keeps the designated draft subject.
    let draft_subject_2 = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_source_2 = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_draft_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
        "subject_version_id":draft_subject_2["id"],"consumed_version_ids":[draft_source_2["id"]]
    }))["outcome"].clone();
    assert_eq!(
        draft_draft_merge["survivor_version_id"],
        draft_subject_2["id"]
    );

    // Formal + formal keeps the designated formal subject and its number.
    let formal_subject_2_draft = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_source_2_draft = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_subject_2 = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            formal_subject_2_draft["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_source_2 = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            formal_source_2_draft["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_number_2 = formal_subject_2["number"].clone();
    let formal_formal_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
        "subject_version_id":formal_subject_2["id"],"consumed_version_ids":[formal_source_2["id"]]
    }))["outcome"].clone();
    assert_eq!(
        formal_formal_merge["survivor_version_id"],
        formal_subject_2["id"]
    );
    let final_versions =
        call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
            .as_array()
            .unwrap()
            .clone();
    let formal_subject_2_after = final_versions
        .iter()
        .find(|v| v["id"] == formal_subject_2["id"])
        .unwrap();
    assert_eq!(formal_subject_2_after["kind"], "formal");
    assert_eq!(formal_subject_2_after["number"], formal_number_2);
    assert!(
        !final_versions
            .iter()
            .any(|v| v["id"] == formal_source_2["id"])
    );

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_merge_route_preserves_versions_and_dissolves_source() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module_a = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Target module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let a_id = module_a["id"].as_str().unwrap();
    let module_b = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Source module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let b_id = module_b["id"].as_str().unwrap();

    // Both modules own a formal 1.0.0 — legal while they are
    // separate modules, and exactly the collision a naive transfer
    // would produce.
    let a_draft = call(
        &local,
        "POST",
        &["v1", "modules", a_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let a_formal = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            a_draft["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    assert_eq!(a_formal["number"], "1.0.0");
    let b_draft = call(
        &local,
        "POST",
        &["v1", "modules", b_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let b_formal = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            b_draft["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    assert_eq!(b_formal["number"], "1.0.0");
    let b_extra_draft = call(
        &local,
        "POST",
        &["v1", "modules", b_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();

    let outcome = call(
        &local,
        "POST",
        &["v1", "modules", "merge"],
        "",
        json!({
            "source_module_id": b_id, "target_module_id": a_id
        }),
    )["outcome"]
        .clone();
    assert_eq!(outcome["dissolved_module_id"], b_id);
    assert_eq!(outcome["target_module_id"], a_id);
    assert!(outcome.get("demoted_formal_count").is_none());
    assert_eq!(
        outcome["transferred_version_ids"].as_array().unwrap().len(),
        2
    );

    // The source module is gone.
    let gone = dispatch(&local, "GET", &["v1", "modules", b_id], "", &json!({}))
        .expect("canonical route is claimed");
    assert!(gone.is_err(), "a dissolved module must not be readable");

    // A's own formal version is untouched; B's formal arrived
    // still formal (ruling 2026-12-20), renumbered past the
    // 1.0.0 collision, and B's draft stayed a draft.
    let a_after = call(&local, "GET", &["v1", "modules", a_id], "", json!({}));
    let versions = a_after["versions"].as_array().unwrap();
    let a_formal_after = versions.iter().find(|v| v["id"] == a_formal["id"]).unwrap();
    assert_eq!(a_formal_after["kind"], "formal");
    assert_eq!(a_formal_after["number"], "1.0.0");
    let b_formal_after = versions.iter().find(|v| v["id"] == b_formal["id"]).unwrap();
    assert_eq!(b_formal_after["kind"], "formal");
    assert_eq!(b_formal_after["number"], "1.0.1");
    let b_draft_after = versions
        .iter()
        .find(|v| v["id"] == b_extra_draft["id"])
        .unwrap();
    assert_eq!(b_draft_after["kind"], "draft");
    assert_eq!(b_draft_after["number"], Value::Null);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Line YO: the #30 drop's probe-and-bind wiring through
/// the dispatch face — the check arm answers eligibility
/// without writing, the bind arm moves the source formal's
/// page groups under the target's in-use version, and a
/// two-formal source is refused with its block code.
#[test]
fn local_simple_bind_routes_probe_then_bind() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let make_module = |name: &str| -> String {
        call(&local, "POST", &["v1", "modules"], "", json!({
                "name": name, "description": "", "group_id": local.default_group_id.clone(), "folder_id": ""
            }))["module"]["id"].as_str().unwrap().to_string()
    };
    let make_formal = |module_id: &str, language: &str, title: &str| -> String {
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind": "draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "pages"],
            "",
            json!({"language": language, "content_hash": format!("hash-{title}"), "title": title, "description": ""}),
        );
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "formalize"],
            "",
            json!({"increment": "patch"}),
        )["version"]
            .clone();
        formal["id"].as_str().unwrap().to_string()
    };

    let a_id = make_module("Bind target");
    let a_formal = make_formal(&a_id, "zh", "A zh page");
    let b_id = make_module("Bind source");
    let b_formal = make_formal(&b_id, "en", "B en page");
    // A spare draft rides along on the source.
    call(
        &local,
        "POST",
        &["v1", "modules", &b_id, "versions"],
        "",
        json!({"kind": "draft"}),
    );

    let probe = call(
        &local,
        "POST",
        &["v1", "modules", "simple-bind-check"],
        "",
        json!({"source_module_id": b_id.as_str(), "target_module_id": a_id.as_str()}),
    )["probe"]
        .clone();
    assert_eq!(probe["eligible"], true, "probe: {probe}");
    assert_eq!(probe["anchor_version_id"], a_formal.as_str());
    assert_eq!(probe["source_formal_version_id"], b_formal.as_str());
    assert_eq!(probe["source_languages"], json!(["en"]));
    // The probe wrote nothing: the source still stands.
    let b_check = call(&local, "GET", &["v1", "modules", &b_id], "", json!({}));
    assert_eq!(b_check["versions"].as_array().unwrap().len(), 2);

    let outcome = call(
        &local,
        "POST",
        &["v1", "modules", "merge-simple-bind"],
        "",
        json!({"source_module_id": b_id.as_str(), "target_module_id": a_id.as_str()}),
    )["outcome"]
        .clone();
    assert_eq!(outcome["anchor_version_id"], a_formal.as_str());
    assert_eq!(outcome["source_formal_version_id"], b_formal.as_str());
    assert_eq!(outcome["moved_language_count"], 1);
    assert_eq!(outcome["moved_page_count"], 1);
    assert_eq!(outcome["dissolved_module_id"], b_id.as_str());

    // The anchor now serves the moved en group.
    let en_pages = call(
        &local,
        "GET",
        &["v1", "module-versions", &a_formal, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(en_pages["pages"].as_array().unwrap().len(), 1);
    assert_eq!(en_pages["pages"][0]["title"], "B en page");
    // The source module is gone.
    let gone = dispatch(&local, "GET", &["v1", "modules", &b_id], "", &json!({}))
        .expect("canonical route is claimed");
    assert!(gone.is_err(), "a bound source module must not be readable");

    // A source with two active formals is refused with its
    // block code, and the bind arm rejects it whole.
    let c_id = make_module("Two-formal source");
    make_formal(&c_id, "zh", "C one");
    make_formal(&c_id, "en", "C two");
    let probe = call(
        &local,
        "POST",
        &["v1", "modules", "simple-bind-check"],
        "",
        json!({"source_module_id": c_id.as_str(), "target_module_id": a_id.as_str()}),
    )["probe"]
        .clone();
    assert_eq!(probe["eligible"], false);
    assert_eq!(probe["blocked_code"], "source_formal_not_unique");
    let refused = dispatch(
        &local,
        "POST",
        &["v1", "modules", "merge-simple-bind"],
        "",
        &json!({"source_module_id": c_id.as_str(), "target_module_id": a_id.as_str()}),
    )
    .expect("canonical route is claimed");
    assert!(refused.is_err(), "an ineligible bind must fail whole");
    let c_check = call(&local, "GET", &["v1", "modules", &c_id], "", json!({}));
    assert_eq!(c_check["versions"].as_array().unwrap().len(), 2);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}
#[test]
fn local_module_and_index_routes_use_the_canonical_model() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Test module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let version = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({
            "kind":"draft"
        }),
    )["version"]
        .clone();
    let version_id = version["id"].as_str().unwrap();
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "languages"],
        "",
        json!({"language":"en"}),
    );
    let created_page = call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "pages"],
        "",
        json!({
            "language":"en","content_hash":"page-hash","title":"Page 1","description":""
        }),
    )["page"]
        .clone();
    let pages = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(pages["pages"].as_array().unwrap().len(), 1);
    let fallback = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=fr&base_languages=en,zh",
        json!({}),
    );
    assert_eq!(fallback["language"], "en");
    assert_eq!(fallback["fallback"], true);
    let second_version = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({
            "kind":"draft"
        }),
    )["version"]
        .clone();
    let second_id = second_version["id"].as_str().unwrap();
    let shared = call(
        &local,
        "POST",
        &["v1", "module-versions", second_id, "page-references"],
        "",
        json!({
            "language":"en","page_id":created_page["id"]
        }),
    )["page"]
        .clone();
    assert_eq!(
        shared["id"], created_page["id"],
        "page reference must reuse the global entity"
    );
    assert_ne!(
        shared["reference_id"], created_page["reference_id"],
        "each placement has its own identity"
    );

    // Editing through the globally shared page ID changes the
    // single entity observed from every module-version placement.
    call(
        &local,
        "PUT",
        &["v1", "module-pages", created_page["id"].as_str().unwrap()],
        "",
        json!({
            "content_hash":"edited-hash","title":"Edited globally","description":"shared edit"
        }),
    );
    let first_after_edit = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    let second_after_edit = call(
        &local,
        "GET",
        &["v1", "module-versions", second_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(first_after_edit["pages"][0]["title"], "Edited globally");
    assert_eq!(second_after_edit["pages"][0]["title"], "Edited globally");

    // The same entity can occupy different positions in different
    // page groups; changing one group's order cannot reorder another.
    let other_page = call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "pages"],
        "",
        json!({
            "language":"en","content_hash":"other-hash","title":"Other page","description":""
        }),
    )["page"]
        .clone();
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "pages", "reorder"],
        "",
        json!({
            "language":"en","ordered_reference_ids":[other_page["reference_id"],created_page["reference_id"]]
        }),
    );
    let first_after_reorder = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    let second_after_reorder = call(
        &local,
        "GET",
        &["v1", "module-versions", second_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(first_after_reorder["pages"][0]["id"], other_page["id"]);
    assert_eq!(second_after_reorder["pages"][0]["id"], created_page["id"]);

    call(
        &local,
        "DELETE",
        &[
            "v1",
            "module-page-references",
            shared["reference_id"].as_str().unwrap(),
        ],
        "",
        json!({}),
    );
    // The first version's group holds TWO pages at this point: the
    // shared page (its own reference) and the other page appended
    // above. Deleting the second version's placement removes only
    // that one reference (handover §7.2), so both pages of the first
    // group must survive — the expected count is 2, not 1.
    assert_eq!(
        call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({})
        )["pages"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "deleting one placement must not delete another reference to the shared page"
    );
    assert_eq!(
        call(
            &local,
            "GET",
            &["v1", "module-versions", second_id, "pages"],
            "language=en",
            json!({})
        )["pages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Test index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap();
    let commit = call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[{
                "version_id":version_id,"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"
            }]
        }),
    );
    assert_eq!(commit["entries"].as_array().unwrap().len(), 1);
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id, "branches", "main"],
        "",
        json!({}),
    );
    assert_eq!(head["entries"].as_array().unwrap().len(), 1);
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn g3_new_index_flow_is_answered_locally_end_to_end() {
    // Line G3 (ruling 2026-12-06 11:00): a new index is
    // born in the LOCAL library only. This drives the
    // exact call sequence the build session's finish
    // runs (the retired one-step create dialog ran the
    // same shared write path) — module reads, the create (name + folder
    // landing, no group, no scope), the first commit
    // with the picked entries — through the call_work
    // seat: every call must be Answered by the local
    // dispatcher, which is the mechanical proof that no
    // organization request is emitted anywhere in the
    // flow (call_work falls through to REST only on
    // NotHeld / NoRoute).
    let root = root();
    let local = LocalStore::open(&root).unwrap();

    // Fixture: one module with two formals (1.0.0 and
    // the newer one), each carrying a zh group.
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"G3 module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let mut formal_ids: Vec<String> = Vec::new();
    for hash in ["g3-p1", "g3-p2"] {
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap();
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "pages"],
            "",
            json!({
                "language":"zh","content_hash":hash,"title":"Page","description":""
            }),
        );
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "formalize"],
            "",
            json!({"increment":"patch"}),
        )["version"]
            .clone();
        formal_ids.push(formal["id"].as_str().unwrap().to_string());
    }
    let (v_old, v_new) = (formal_ids[0].clone(), formal_ids[1].clone());

    // The dialog's reads are local answers too.
    let modules = call_work_seat(&local, "GET", "/v1/modules", json!({}))
        .expect("module list is a local answer");
    assert!(
        modules["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == module_id)
    );
    call_work_seat(
        &local,
        "GET",
        &format!("/v1/modules/{module_id}"),
        json!({}),
    )
    .expect("module detail is a local answer");

    // The create: the face's body — name + folder
    // landing, no group_id, no scope (ruling 2026-12-06
    // 11:00).
    let created = call_work_seat(
        &local,
        "POST",
        "/v1/module-indexes",
        json!({
            "name": "G3 验收索引", "folder_id": "g3-folder"
        }),
    )
    .expect("the create is answered locally");
    let index = created["index"].clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    assert_eq!(index["folder_id"], "g3-folder");
    assert!(
        index.get("scope").is_none(),
        "a canonical index carries no scope"
    );

    // The first commit: the dialog's picks — the
    // module's latest slot plus a fixed slot on the
    // older formal, in canonical_pick_entry's row shape.
    let commit_path = format!("/v1/module-indexes/{index_id}/branches/main/commits");
    call_work_seat(&local, "POST", &commit_path, json!({
        "message": "创建索引",
        "entries": [
            { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" },
            { "version_id": v_old, "language": "zh", "policy_json": "{\"mode\":\"locked\"}", "entry_json": "{}" }
        ]
    })).expect("the first commit is answered locally");

    // DB final state: the index stands in the local
    // library with both entries on its head.
    let head = call_work_seat(
        &local,
        "GET",
        &format!("/v1/module-indexes/{index_id}/branches/main"),
        json!({}),
    )
    .expect("the head read is a local answer");
    let stored = head["stored_entries"].as_array().unwrap();
    assert_eq!(stored.len(), 2);
    assert!(
        stored
            .iter()
            .any(|e| e["version_id"] == v_new && e["policy_json"] == "{\"mode\":\"latest\"}")
    );
    assert!(
        stored
            .iter()
            .any(|e| e["version_id"] == v_old && e["policy_json"] == "{\"mode\":\"locked\"}")
    );
    let listed = local.store.lock().unwrap().list_module_indexes().unwrap();
    let mine: Vec<_> = listed
        .iter()
        .filter(|ix| ix.name == "G3 验收索引")
        .collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].folder_id, "g3-folder");

    // A slot collision inside one commit fails the
    // WHOLE order at the same seat (rulings 2026-12-06
    // 02:15/02:19): two fresh rows claiming the module's
    // latest slot are refused, and the head does not
    // move.
    let clash = call_work_seat(
        &local,
        "POST",
        &commit_path,
        json!({
            "message": "撞槽",
            "entries": [
                { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" },
                { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" }
            ]
        }),
    );
    assert!(
        clash.is_err(),
        "a duplicate slot must refuse the whole commit"
    );
    let head_after = call_work_seat(
        &local,
        "GET",
        &format!("/v1/module-indexes/{index_id}/branches/main"),
        json!({}),
    )
    .expect("the head read is a local answer");
    assert_eq!(head_after["stored_entries"].as_array().unwrap().len(), 2);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn pages_read_falls_back_by_the_persisted_base_language_order() {
    // T21 end to end (handover §3.3): with no `base_languages`
    // query override, the pages route resolves through the
    // persisted global base-language setting — the same
    // `base_languages` store the settings card writes.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Fallback module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let version = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({
            "kind":"draft"
        }),
    )["version"]
        .clone();
    let version_id = version["id"].as_str().unwrap();
    // The version carries Chinese and Japanese content only.
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "languages"],
        "",
        json!({"language":"zh"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "languages"],
        "",
        json!({"language":"ja"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "pages"],
        "",
        json!({
            "language":"zh","content_hash":"zh-hash","title":"Chinese page","description":""
        }),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", version_id, "pages"],
        "",
        json!({
            "language":"ja","content_hash":"ja-hash","title":"Japanese page","description":""
        }),
    );

    // Persisted base order [zh, ja]: an English request falls
    // back to Chinese through the setting alone.
    local
        .store
        .lock()
        .unwrap()
        .set_base_lang_order(&["zh".to_string(), "ja".to_string()])
        .unwrap();
    let fell_back = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(fell_back["language"], "zh");
    assert_eq!(fell_back["fallback"], true);
    assert_eq!(fell_back["pages"].as_array().unwrap().len(), 1);
    assert_eq!(fell_back["pages"][0]["title"], "Chinese page");
    // Fallback is a read: it must not create an English group.
    let languages = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "languages"],
        "",
        json!({}),
    );
    assert_eq!(
        languages["languages"].as_array().unwrap().len(),
        2,
        "fallback must not create the requested language"
    );

    // Reordering the persisted setting retargets the fallback.
    local
        .store
        .lock()
        .unwrap()
        .set_base_lang_order(&["ja".to_string(), "zh".to_string()])
        .unwrap();
    let reordered = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(reordered["language"], "ja");
    assert_eq!(reordered["fallback"], true);
    assert_eq!(reordered["pages"][0]["title"], "Japanese page");

    // A language the version actually has is used directly,
    // with no fallback, whatever the setting says.
    let direct = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=ja",
        json!({}),
    );
    assert_eq!(direct["language"], "ja");
    assert_eq!(direct["fallback"], false);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn index_branch_read_reports_entries_in_the_requested_language() {
    // Line L2 / audit G-07 at the seam the #20.1.1 face
    // consumes: the branch read's resolved entries report
    // the language the presentation lands in for the
    // requested language -- for a FIXED entry too (before
    // line L2 a fixed entry reported its stored language
    // verbatim, so an English read of a Chinese-stored pin
    // still claimed Chinese while its pages were English).
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Entry language module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let draft = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_id = draft["id"].as_str().unwrap();
    call(
        &local,
        "POST",
        &["v1", "module-versions", draft_id, "languages"],
        "",
        json!({"language":"zh"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", draft_id, "languages"],
        "",
        json!({"language":"en"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", draft_id, "pages"],
        "",
        json!({
            "language":"zh","content_hash":"zh-hash","title":"Chinese page","description":""
        }),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", draft_id, "pages"],
        "",
        json!({
            "language":"en","content_hash":"en-hash","title":"English page","description":""
        }),
    );
    let formal = call(
        &local,
        "POST",
        &["v1", "module-versions", draft_id, "formalize"],
        "",
        json!({"increment":"patch"}),
    )["version"]
        .clone();
    let formal_id = formal["id"].as_str().unwrap();
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Entry language index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap();
    // A fixed entry stored against Chinese.
    call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"pin","entries":[{
                "version_id":formal_id,"language":"zh","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"
            }]
        }),
    );
    // An English read reports the pinned version's English
    // landing, not the stored Chinese; the stored half of
    // the response keeps the stored truth verbatim.
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id, "branches", "main"],
        "language=en",
        json!({}),
    );
    assert_eq!(head["entries"][0]["language"], "en");
    assert_eq!(head["stored_entries"][0]["language"], "zh");
    // A Chinese read reports Chinese.
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id, "branches", "main"],
        "language=zh",
        json!({}),
    );
    assert_eq!(head["entries"][0]["language"], "zh");
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_index_reads_resolve_latest_and_consumed_versions() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Resolution module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();

    let draft_a = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_b = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_a = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_a["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_b = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_b["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    assert_eq!(formal_a["number"], "1.0.0");
    assert_eq!(formal_b["number"], "1.0.1");
    for version in [&formal_a, &formal_b] {
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                version["id"].as_str().unwrap(),
                "languages",
            ],
            "",
            json!({"language":"en"}),
        );
    }

    // The follow-latest entry and the locked entry live in
    // two indexes over the same module (a fixture shape from
    // line O's one-entry-per-module era, kept as-is); the
    // resolution behavior under test is unchanged.
    let index_latest = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Resolution index (latest)","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_latest_id = index_latest["id"].as_str().unwrap().to_string();
    let index_locked = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Resolution index (locked)","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_locked_id = index_locked["id"].as_str().unwrap().to_string();
    let commit_latest = call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            &index_latest_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[
                {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
            ]
        }),
    );
    let commit_latest_id = commit_latest["commit"]["id"].as_str().unwrap().to_string();
    let commit_locked = call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            &index_locked_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[
                {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
            ]
        }),
    );
    let commit_locked_id = commit_locked["commit"]["id"].as_str().unwrap().to_string();

    // Follow-latest resolves to the greatest active formal number
    // (1.0.1); the locked entry still points at its own version.
    let head_latest = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_latest_id, "branches", "main"],
        "",
        json!({}),
    );
    assert_eq!(head_latest["entries"][0]["version_id"], formal_b["id"]);
    let head_locked = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_locked_id, "branches", "main"],
        "",
        json!({}),
    );
    assert_eq!(head_locked["entries"][0]["version_id"], formal_b["id"]);

    // Consume 1.0.1 into the 1.0.0 subject. Both indexes' branch
    // heads and historical commits now resolve every entry to the
    // survivor through the API; no stored reference is left
    // unresolvable.
    call(
        &local,
        "POST",
        &["v1", "module-versions", "merge"],
        "",
        json!({
            "subject_version_id":formal_a["id"],"consumed_version_ids":[formal_b["id"]]
        }),
    );
    for (index_id, commit_id) in [
        (&index_latest_id, &commit_latest_id),
        (&index_locked_id, &commit_locked_id),
    ] {
        let head_after = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head_after["entries"][0]["version_id"], formal_a["id"]);
        let historical = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "commits", commit_id],
            "",
            json!({}),
        );
        assert_eq!(historical["entries"][0]["version_id"], formal_a["id"]);
    }

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_index_commit_enforces_version_slots_and_stamps_entry_ids() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Uniqueness module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();

    let draft_a = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_b = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_a = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_a["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_b = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_b["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    for version in [&formal_a, &formal_b] {
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                version["id"].as_str().unwrap(),
                "languages",
            ],
            "",
            json!({"language":"en"}),
        );
    }

    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Uniqueness index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();

    // Entry uniqueness is per version slot (rulings
    // 2026-12-06 02:15/02:19, superseding line O's
    // one-entry-per-module rule and this test's former
    // shape): a follow-latest entry and a fixed entry of
    // the same module occupy different slots, so the very
    // commit the old rule rejected now lands — both
    // entries come back with distinct stable entry IDs
    // stamped into their payloads.
    let commit = call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            &index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[
                {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"},
                {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
            ]
        }),
    );
    assert_eq!(commit["entries"].as_array().unwrap().len(), 2);
    let mut stamped_ids = Vec::new();
    for entry in commit["entries"].as_array().unwrap() {
        let payload: Value =
            serde_json::from_str(entry["entry_json"].as_str().unwrap()).unwrap();
        let entry_id = payload["entry_id"]
            .as_str()
            .expect("entry_id stamped at commit");
        assert!(!entry_id.is_empty());
        stamped_ids.push(entry_id.to_string());
    }
    assert_ne!(
        stamped_ids[0], stamped_ids[1],
        "each entry is born with its own ID"
    );

    // Same-slot duplicates are still rejected whole, with
    // the module and the slot identified in the error:
    // the same version pinned twice...
    let rejected = dispatch(&local, "POST", &["v1","module-indexes",&index_id,"branches","main","commits"], "", &json!({
        "message":"dup-fixed","entries":[
            {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"},
            {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
        ]
    })).expect("canonical route is claimed");
    let err = rejected.expect_err("duplicate fixed slot must be rejected");
    assert!(err.contains(&module_id), "{err}");
    assert!(err.contains(formal_a["id"].as_str().unwrap()), "{err}");
    assert!(err.contains("more than once"), "{err}");
    // ...and a second follow-latest entry for the module.
    let rejected = dispatch(&local, "POST", &["v1","module-indexes",&index_id,"branches","main","commits"], "", &json!({
        "message":"dup-latest","entries":[
            {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"},
            {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
        ]
    })).expect("canonical route is claimed");
    let err = rejected.expect_err("duplicate latest slot must be rejected");
    assert!(err.contains(&module_id), "{err}");
    assert!(err.contains("more than one"), "{err}");

    // Both rejections left the head exactly as it was.
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "branches", "main"],
        "",
        json!({}),
    );
    assert_eq!(head["entries"].as_array().unwrap().len(), 2);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_index_compare_reports_the_diff_between_two_commits() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Compare module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let draft = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"].clone();
    let formal = call(
        &local,
        "POST",
        &["v1", "module-versions", draft["id"].as_str().unwrap(), "formalize"],
        "",
        json!({"increment":"patch"}),
    )["version"].clone();
    call(
        &local,
        "POST",
        &["v1", "module-versions", formal["id"].as_str().unwrap(), "languages"],
        "",
        json!({"language":"en"}),
    );
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({"name":"Compare index","group_id":local.default_group_id,"folder_id":""}),
    )["index"].clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    let first = call(
        &local,
        "POST",
        &["v1", "module-indexes", &index_id, "branches", "main", "commits"],
        "",
        json!({"message":"first","entries":[
            {"version_id":formal["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
        ]}),
    );
    let first_id = first["commit"]["id"].as_str().unwrap().to_string();
    // Second commit: the same entry re-committed as fixed —
    // one slot change, nothing else.
    let stored_entry = first["entries"][0].clone();
    let second = call(
        &local,
        "POST",
        &["v1", "module-indexes", &index_id, "branches", "main", "commits"],
        "",
        json!({"message":"second","entries":[
            {"version_id":formal["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":stored_entry["entry_json"]}
        ]}),
    );
    let second_id = second["commit"]["id"].as_str().unwrap().to_string();
    let compared = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "compare"],
        &format!("from={first_id}&to={second_id}"),
        json!({}),
    );
    let diff = &compared["diff"];
    assert_eq!(diff["from_commit_id"], first_id);
    assert_eq!(diff["to_commit_id"], second_id);
    assert_eq!(diff["added"].as_array().unwrap().len(), 0);
    assert_eq!(diff["removed"].as_array().unwrap().len(), 0);
    assert_eq!(diff["moved"].as_array().unwrap().len(), 0);
    let slot_changes = diff["slot_changes"].as_array().unwrap();
    assert_eq!(slot_changes.len(), 1);
    assert_eq!(slot_changes[0]["from_latest"], true);
    assert_eq!(slot_changes[0]["to_latest"], false);
    // A missing half of the pair is an error, not an
    // empty diff.
    let rejected = dispatch(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "compare"],
        &format!("from={first_id}"),
        &json!({}),
    );
    assert!(matches!(rejected, Some(Err(_))));

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_index_update_carries_note_and_delete_bins_the_index() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Managed index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    assert_eq!(index["note"], "", "a fresh index carries an empty note");

    // Rename + move + note in one PUT (line DF4, gap G4);
    // the response and the list read both carry the whole
    // record afterwards.
    let updated = call(
        &local,
        "PUT",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({
            "name":"Managed index II","folder_id":"folder-9","note":"墙面备注"
        }),
    )["index"]
        .clone();
    assert_eq!(updated["name"], "Managed index II");
    assert_eq!(updated["folder_id"], "folder-9");
    assert_eq!(updated["note"], "墙面备注");
    let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
    assert_eq!(listed["indexes"][0]["note"], "墙面备注");

    // DELETE moves the index into the recycle bin (user
    // ruling 2026-12-21): live reads then fail and the
    // live list is empty, the bin list carries the row
    // with its record intact, and a second delete errors
    // rather than silently succeeding.
    call(
        &local,
        "DELETE",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({}),
    );
    let after = dispatch(
        &local,
        "GET",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        &json!({}),
    )
    .expect("canonical route is claimed");
    assert!(after.is_err(), "a binned index no longer reads as live");
    let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
    assert_eq!(listed["indexes"].as_array().unwrap().len(), 0);
    let trashed = call(
        &local,
        "GET",
        &["v1", "module-indexes", "trashed"],
        "",
        json!({}),
    );
    let rows = trashed["indexes"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "the bin holds the deleted index");
    assert_eq!(rows[0]["id"], index_id);
    assert_eq!(rows[0]["name"], "Managed index II");
    assert_eq!(rows[0]["folder_id"], "folder-9");
    assert_eq!(rows[0]["note"], "墙面备注");
    assert!(
        rows[0]["trashed_ms"].as_i64().unwrap_or_default() > 0,
        "the bin row carries its trash stamp"
    );
    let again = dispatch(
        &local,
        "DELETE",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        &json!({}),
    )
    .expect("canonical route is claimed");
    assert!(again.is_err(), "deleting a binned index errors");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Ruling 2026-12-21: the index bin's restore and purge
/// routes — a binned index comes back whole through
/// restore, and only purge removes it for good. The
/// static `trashed` segment reads as the bin list, never
/// as an index id, and neither bin write touches a live
/// or missing index.
#[test]
fn local_module_index_trash_restore_and_purge_routes() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Binned index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();

    // Neither bin write touches a live index.
    for action in ["restore", "purge"] {
        let refused = dispatch(
            &local,
            "POST",
            &["v1", "module-indexes", index_id.as_str(), action],
            "",
            &json!({}),
        )
        .expect("canonical route is claimed");
        assert!(refused.is_err(), "{action} on a live index is refused");
    }
    // The bin starts empty, and the static segment is the
    // bin list rather than a (missing) index named
    // "trashed".
    let trashed = call(
        &local,
        "GET",
        &["v1", "module-indexes", "trashed"],
        "",
        json!({}),
    );
    assert_eq!(trashed["indexes"].as_array().unwrap().len(), 0);

    // Bin it, restore it: the live list and read carry it
    // again and the bin empties.
    call(
        &local,
        "DELETE",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({}),
    );
    let restored = call(
        &local,
        "POST",
        &["v1", "module-indexes", index_id.as_str(), "restore"],
        "",
        json!({}),
    );
    assert_eq!(restored["ok"], true);
    let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
    assert_eq!(listed["indexes"].as_array().unwrap().len(), 1);
    assert_eq!(listed["indexes"][0]["id"], index_id);
    let read = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({}),
    );
    assert_eq!(read["index"]["name"], "Binned index");
    let trashed = call(
        &local,
        "GET",
        &["v1", "module-indexes", "trashed"],
        "",
        json!({}),
    );
    assert_eq!(trashed["indexes"].as_array().unwrap().len(), 0);

    // Bin it again and purge: gone from live and bin
    // alike, and a second purge (or a restore) errors.
    call(
        &local,
        "DELETE",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({}),
    );
    let purged = call(
        &local,
        "POST",
        &["v1", "module-indexes", index_id.as_str(), "purge"],
        "",
        json!({}),
    );
    assert_eq!(purged["ok"], true);
    let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
    assert_eq!(listed["indexes"].as_array().unwrap().len(), 0);
    let trashed = call(
        &local,
        "GET",
        &["v1", "module-indexes", "trashed"],
        "",
        json!({}),
    );
    assert_eq!(trashed["indexes"].as_array().unwrap().len(), 0);
    for action in ["restore", "purge"] {
        let refused = dispatch(
            &local,
            "POST",
            &["v1", "module-indexes", index_id.as_str(), action],
            "",
            &json!({}),
        )
        .expect("canonical route is claimed");
        assert!(refused.is_err(), "{action} after purge errors");
    }

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_index_reads_resolve_latest_per_requested_language() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Per-language module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();

    let draft_a = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_b = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let formal_a = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_a["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    let formal_b = call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            draft_b["id"].as_str().unwrap(),
            "formalize",
        ],
        "",
        json!({
            "increment":"patch"
        }),
    )["version"]
        .clone();
    assert_eq!(formal_a["number"], "1.0.0");
    assert_eq!(formal_b["number"], "1.0.1");
    // 1.0.0 carries Chinese and English; the newer 1.0.1 is
    // Chinese only.
    for language in ["zh", "en"] {
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                formal_a["id"].as_str().unwrap(),
                "languages",
            ],
            "",
            json!({"language":language}),
        );
    }
    call(
        &local,
        "POST",
        &[
            "v1",
            "module-versions",
            formal_b["id"].as_str().unwrap(),
            "languages",
        ],
        "",
        json!({"language":"zh"}),
    );

    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Per-language index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap();
    call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[
                {"version_id":formal_a["id"],"language":"zh","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
            ]
        }),
    );

    // No requested language: the entry's stored language (zh)
    // rules, and the Chinese latest is the newer 1.0.1.
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id, "branches", "main"],
        "",
        json!({}),
    );
    assert_eq!(head["entries"][0]["version_id"], formal_b["id"]);
    assert_eq!(head["entries"][0]["language"], "zh");
    // An explicit English read resolves per language instead:
    // the English latest is still 1.0.0, its only carrier.
    let head_en = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id, "branches", "main"],
        "language=en",
        json!({}),
    );
    assert_eq!(head_en["entries"][0]["version_id"], formal_a["id"]);
    assert_eq!(head_en["entries"][0]["language"], "en");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_wall_list_reads_canonical_modules_with_per_language_latest() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    // One module whose formal version carries a Chinese page
    // group with one page, and a second module holding only a
    // draft: the #30 wall list must present the first by its
    // per-language latest formal and the second as draft-only.
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Wall module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let draft = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_id = draft["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft_id, "languages"],
        "",
        json!({"language":"zh"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft_id, "pages"],
        "",
        json!({
            "language":"zh","content_hash":"wall-hash","title":"Wall page","description":""
        }),
    );
    let formal = call(
        &local,
        "POST",
        &["v1", "module-versions", &draft_id, "formalize"],
        "",
        json!({"increment":"patch"}),
    )["version"]
        .clone();
    assert_eq!(formal["number"], "1.0.0");

    let other = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Draft only","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let other_id = other["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "modules", &other_id, "versions"],
        "",
        json!({"kind":"draft"}),
    );

    // A draft-only module carrying pages — the shape a
    // canonical import lands (line UH): two drafts, the
    // older holding one Chinese page, the newer two. The
    // wall list must lend the card the newest draft as its
    // display cover while `latest_resolution` stays null.
    let imported = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Imported draft","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let imported_id = imported["id"].as_str().unwrap().to_string();
    let mut newest_imported_draft = String::new();
    for (hash, pages) in [("import-old", 1usize), ("import-new", 2usize)] {
        let d = call(
            &local,
            "POST",
            &["v1", "modules", &imported_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let d_id = d["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &d_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        for n in 0..pages {
            call(
                &local,
                "POST",
                &["v1", "module-versions", &d_id, "pages"],
                "",
                json!({
                    "language":"zh","content_hash":format!("{hash}-{n}"),"title":"Imported page","description":""
                }),
            );
        }
        if hash == "import-new" {
            newest_imported_draft = d_id;
        }
    }

    // Without a language the payload stays the bare records.
    let bare = call(&local, "GET", &["v1", "modules"], "", json!({}));
    let bare_row = bare["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == module["id"])
        .unwrap();
    assert!(bare_row.get("latest_resolution").is_none());

    let list = call(&local, "GET", &["v1", "modules"], "language=zh", json!({}));
    let modules = list["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 3);
    let row = modules.iter().find(|m| m["id"] == module["id"]).unwrap();
    assert_eq!(row["formal_count"], 1);
    assert_eq!(row["draft_count"], 0);
    let res = &row["latest_resolution"];
    assert_eq!(res["version_id"], formal["id"]);
    assert_eq!(res["number"], "1.0.0");
    assert_eq!(res["language"], "zh");
    assert_eq!(res["fell_back"], false);
    assert_eq!(res["page_count"], 1);
    // A module with a formal resolution never lends a
    // draft cover (line UH).
    assert_eq!(row["draft_cover"], Value::Null);
    // The 修订语言 gate (ruling 2026-12-06 23:35): one
    // version wearing one language group arms the item
    // and names both.
    assert_eq!(row["language_revision"]["version_id"], formal["id"]);
    assert_eq!(row["language_revision"]["language"], "zh");
    let other_row = modules.iter().find(|m| m["id"] == other["id"]).unwrap();
    assert_eq!(other_row["latest_resolution"], Value::Null);
    assert_eq!(other_row["formal_count"], 0);
    assert_eq!(other_row["draft_count"], 1);
    // One version but no language group at all: no set
    // to revise, the gate stays closed.
    assert_eq!(other_row["language_revision"], Value::Null);
    // A draft with no language group at all has nothing
    // to lend: the cover stays null and the card keeps
    // its text-only summary.
    assert_eq!(other_row["draft_cover"], Value::Null);
    let imported_row = modules.iter().find(|m| m["id"] == imported["id"]).unwrap();
    assert_eq!(imported_row["latest_resolution"], Value::Null);
    assert_eq!(imported_row["formal_count"], 0);
    assert_eq!(imported_row["draft_count"], 2);
    // Two versions: the gate stays closed however few
    // languages each one wears.
    assert_eq!(imported_row["language_revision"], Value::Null);
    let cover = &imported_row["draft_cover"];
    assert_eq!(cover["version_id"].as_str().unwrap(), newest_imported_draft);
    assert_eq!(cover["language"], "zh");
    assert_eq!(cover["fell_back"], false);
    assert_eq!(cover["page_count"], 2);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_revise_language_route_renames_the_only_group() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Revise","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let version = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let version_id = version["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "languages"],
        "",
        json!({"language":"zh"}),
    );
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "pages"],
        "",
        json!({
            "language":"zh","content_hash":"revise-0","title":"Page","description":""
        }),
    );

    let revised = call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "revise-language"],
        "",
        json!({"language":"en"}),
    );
    assert_eq!(revised["language"]["language"], "en");
    assert_eq!(revised["language"]["version_id"], version_id);
    let languages = call(
        &local,
        "GET",
        &["v1", "module-versions", &version_id, "languages"],
        "",
        json!({}),
    );
    assert_eq!(languages["languages"].as_array().unwrap().len(), 1);
    assert_eq!(languages["languages"][0]["language"], "en");
    // The page followed its group to the new language.
    let pages = call(
        &local,
        "GET",
        &["v1", "module-versions", &version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(pages["pages"].as_array().unwrap().len(), 1);

    // The wall payload's gate follows the rename.
    let list = call(&local, "GET", &["v1", "modules"], "language=en", json!({}));
    let row = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == module["id"])
        .unwrap();
    assert_eq!(row["language_revision"]["language"], "en");

    // A second language group closes the gate at the
    // route too — the core re-validates, not the payload.
    call(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "languages"],
        "",
        json!({"language":"ja"}),
    );
    let refused = dispatch(
        &local,
        "POST",
        &["v1", "module-versions", &version_id, "revise-language"],
        "",
        &json!({"language":"ko"}),
    )
    .expect("revise-language route is claimed");
    assert!(refused.is_err());

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_wall_drop_in_reuses_identical_imports() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    // The #30 wall's drop-in path (line Q): one new module per
    // dropped file, then one canonical import per module.
    // Explicitly created modules stay independent, but an
    // identical reimport into the same module reuses the
    // standing formal version (9133ee54 whole-group dedup,
    // user-confirmed with Codex; supersedes T24/T25).
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let encoded = b64_encode(&deck);
    let mut module_ids = Vec::new();
    for _ in 0..2 {
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"季度汇报","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        module_ids.push(module["id"].as_str().unwrap().to_string());
    }
    assert_ne!(module_ids[0], module_ids[1]);
    for module_id in &module_ids {
        let imported = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "import-pptx"],
            "",
            json!({
                "filename":"季度汇报.pptx","data_base64":encoded
            }),
        );
        assert_eq!(imported["page_count"], 2);
        assert_eq!(imported["version"]["kind"], "formal");
    }
    let first = module_ids[0].as_str();
    let again = call(
        &local,
        "POST",
        &["v1", "modules", first, "import-pptx"],
        "",
        json!({
            "filename":"季度汇报.pptx","data_base64":encoded
        }),
    );
    assert_eq!(again["version"]["kind"], "formal");
    let detail = call(&local, "GET", &["v1", "modules", first], "", json!({}));
    let formals = detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == "formal")
        .count();
    assert_eq!(formals, 1, "identical reimport reuses the formal, no second version");
    let second = module_ids[1].as_str();
    let detail_b = call(&local, "GET", &["v1", "modules", second], "", json!({}));
    assert_eq!(detail_b["versions"].as_array().unwrap().len(), 1);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn canonical_thumb_channel_resolves_renders_and_invalidates_on_edit() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Thumb module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let deck = deck_bytes_multi(&["封面页", "第二页"]);
    let encoded = b64_encode(&deck);
    let imported = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "import-pptx"],
        "",
        json!({
            "filename":"封面.pptx","data_base64":encoded
        }),
    );
    assert_eq!(imported["page_count"], 2);
    let version_id = imported["version"]["id"].as_str().unwrap().to_string();

    // The version's own language, read off the languages
    // route — every resolution below is pinned against it.
    let languages = call(
        &local,
        "GET",
        &["v1", "module-versions", &version_id, "languages"],
        "",
        json!({}),
    );
    let own_lang = languages["languages"][0]["language"]
        .as_str()
        .unwrap()
        .to_string();

    // Resolution: an exact-language request lands on the
    // first page; with the base order pinned to that
    // language, an absent language and the bare preference
    // default fall back onto the same group — the unified
    // chain, never the legacy version tables.
    let (page_id, language, hash) = local
        .module_version_page(&version_id, 0, Some(&own_lang))
        .expect("the imported version resolves its cover page");
    assert_eq!(language, own_lang);
    assert!(!page_id.is_empty());
    assert!(!hash.is_empty());
    {
        let store = local.store.lock().unwrap();
        store
            .set_base_lang_order(std::slice::from_ref(&own_lang))
            .unwrap();
    }
    let fell_back = local
        .module_version_page(&version_id, 0, Some("fr"))
        .expect("an absent language falls back through the base order");
    assert_eq!(fell_back, (page_id.clone(), own_lang.clone(), hash.clone()));
    let defaulted = local
        .module_version_page(&version_id, 0, None)
        .expect("the preference default resolves through the same chain");
    assert_eq!(defaulted.0, page_id);
    // Unknown ids and out-of-range pages resolve nothing.
    assert!(local.module_version_page("mv-missing", 0, None).is_none());
    assert!(local.module_version_page(&version_id, 9, None).is_none());

    // Render: the channel produces a real PNG, a second
    // read returns the same bytes (disk-cache hit), and
    // the dispatch arm serves those very bytes.
    let png = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
        .expect("the canonical thumb renders");
    assert!(
        png.starts_with(&[0x89, b'P', b'N', b'G']),
        "the thumb is a PNG"
    );
    let cached = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
        .expect("the cached thumb reads back");
    assert_eq!(cached, png);
    let served = call(
        &local,
        "GET",
        &["v1", "module-versions", &version_id, "thumb"],
        "",
        json!({}),
    );
    let served_bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        served["image_base64"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(served_bytes, png);
    // local_thumb — the in-process leg App::thumb walks —
    // answers the canonical id through the same channel.
    let via_thumb = crate::local_render::local_thumb(&local, &version_id, 0)
        .expect("local_thumb answers a canonical cover id");
    assert_eq!(via_thumb, png);
    // The arm answers an unknown version with an honest
    // local not_found, never a fallthrough.
    let miss = dispatch(
        &local,
        "GET",
        &["v1", "module-versions", "mv-missing", "thumb"],
        "",
        &json!({}),
    )
    .expect("the thumb route is claimed");
    assert!(miss.unwrap_err().contains("not_found"));

    // A content edit moves the page's content hash: the
    // resolution reports the new hash and the render
    // publishes under the new cache key instead of
    // serving stale pixels.
    let edited = deck_bytes_multi(&["改过的封面"]);
    let edited_b64 = b64_encode(&edited);
    call(
        &local,
        "PUT",
        &["v1", "module-pages", &page_id],
        "",
        json!({
            "data_base64": edited_b64, "fingerprint": "", "title": "", "description": ""
        }),
    );
    let (_, _, new_hash) = local
        .module_version_page(&version_id, 0, Some(&own_lang))
        .expect("the edited page still resolves");
    assert_ne!(new_hash, hash);
    let rendered = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
        .expect("the edited page re-renders");
    assert!(rendered.starts_with(&[0x89, b'P', b'N', b'G']));
    let new_key = format!("mvthumb-{page_id}-{new_hash}");
    let new_file = qimu_render::epoch_dir(&local.thumb_cache_dir(&new_key)).join("0.png");
    assert!(
        new_file.exists(),
        "the re-render published under the new content key"
    );

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_import_open_and_planned_commit_land_one_formal_version_per_block() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"计划导入","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let encoded = b64_encode(&deck);

    // Open: nothing is written, the default plan for a
    // sectionless deck is a single whole-deck block, and
    // no page is known yet.
    let opened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,"language":"zh"
        }),
    );
    assert_eq!(opened["plan"].as_array().unwrap().len(), 1);
    assert_eq!(opened["plan"][0]["pages"].as_array().unwrap().len(), 3);
    assert_eq!(opened["opened"]["known_pages"], 0);
    let detail = call(
        &local,
        "GET",
        &["v1", "modules", module_id.as_str()],
        "",
        json!({}),
    );
    assert_eq!(
        detail["versions"].as_array().unwrap().len(),
        0,
        "open writes nothing"
    );

    // The caller splits the plan by hand (the propose
    // shape) and commits it: one formal version per block
    // (line UJ — imports are born formal, each block
    // taking the module's next formal number).
    let plan = json!([
        {"name":"上半","pages":[0,1],"form":null,"lang":null},
        {"name":"下半","pages":[2],"form":null,"lang":null}
    ]);
    let landed = call(
        &local,
        "POST",
        &["v1", "modules", module_id.as_str(), "import-pptx"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,
            "opened":opened["opened"].clone(),"plan":plan
        }),
    );
    assert_eq!(landed["page_count"], 3);
    let versions = landed["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["page_count"], 2);
    assert_eq!(versions[1]["page_count"], 1);
    assert_eq!(versions[0]["version"]["kind"], "formal");
    assert_eq!(versions[0]["version"]["number"], "1.0.0");
    assert_eq!(versions[1]["version"]["kind"], "formal");
    assert_eq!(versions[1]["version"]["number"], "1.1.0");
    let detail = call(
        &local,
        "GET",
        &["v1", "modules", module_id.as_str()],
        "",
        json!({}),
    );
    assert_eq!(detail["versions"].as_array().unwrap().len(), 2);

    // Reopening the same deck now reports every page known.
    let reopened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,"language":"zh"
        }),
    );
    assert_eq!(reopened["opened"]["known_pages"], 3);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_import_commit_new_creates_a_module_per_block() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let encoded = b64_encode(&deck);
    let opened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,"language":"zh"
        }),
    );
    let plan = json!([
        {"name":"上半","pages":[0,1],"form":null,"lang":null},
        {"name":"下半","pages":[2],"form":null,"lang":null}
    ]);
    let landed = call(
        &local,
        "POST",
        &["v1", "module-imports", "commit"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,
            "opened":opened["opened"].clone(),"plan":plan,
            "group_id":local.default_group_id.clone(),"folder_id":""
        }),
    );
    assert_eq!(landed["page_count"], 3);
    let modules = landed["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 2, "one new module per block");
    assert_eq!(modules[0]["module"]["name"], "上半");
    assert_eq!(modules[1]["module"]["name"], "下半");
    assert_eq!(modules[0]["page_count"], 2);
    assert_eq!(modules[1]["page_count"], 1);
    let listed = call(&local, "GET", &["v1", "modules"], "", json!({}));
    assert_eq!(listed["modules"].as_array().unwrap().len(), 2);

    // Line UJ: each new module's imported version is
    // formal from birth with the first formal number,
    // and the list read's latest_resolution resolves it
    // immediately — an imported module never needs the
    // draft-cover fallback.
    assert_eq!(modules[0]["version"]["kind"], "formal");
    assert_eq!(modules[0]["version"]["number"], "1.0.0");
    assert_eq!(modules[1]["version"]["kind"], "formal");
    assert_eq!(modules[1]["version"]["number"], "1.0.0");
    let enriched = call(&local, "GET", &["v1", "modules"], "language=zh", json!({}));
    let enriched = enriched["modules"].as_array().unwrap();
    assert_eq!(enriched.len(), 2);
    for landed_module in modules {
        let entry = enriched
            .iter()
            .find(|e| e["id"] == landed_module["module"]["id"])
            .expect("the imported module is listed");
        assert_eq!(
            entry["latest_resolution"]["version_id"],
            landed_module["version"]["id"]
        );
        assert_eq!(entry["latest_resolution"]["number"], "1.0.0");
        assert_eq!(entry["draft_cover"], Value::Null);
    }

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_import_commit_new_also_builds_the_auto_index() {
    // Line P5-5 (design §5.2): the new-modules commit's
    // completion step builds one index over the landed
    // blocks — named after the file stem, one follow-latest
    // entry per block in plan order — and reports it in the
    // response; the planned commit into an existing module
    // builds none.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
    let encoded = b64_encode(&deck);
    let opened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,"language":"zh"
        }),
    );
    let plan = json!([
        {"name":"上半","pages":[0,1],"form":null,"lang":null},
        {"name":"下半","pages":[2],"form":null,"lang":null}
    ]);
    let landed = call(
        &local,
        "POST",
        &["v1", "module-imports", "commit"],
        "",
        json!({
            "filename":"计划.pptx","data_base64":encoded,
            "opened":opened["opened"].clone(),"plan":plan,
            "group_id":local.default_group_id.clone(),"folder_id":""
        }),
    );
    let index_id = landed["index_id"]
        .as_str()
        .expect("auto-index reported")
        .to_string();
    assert_eq!(landed["index_name"], "计划");
    assert_eq!(landed["index_warning"], Value::Null);
    assert_eq!(landed["index_failure_id"], Value::Null);

    let branch = call(
        &local,
        "GET",
        &[
            "v1",
            "module-indexes",
            index_id.as_str(),
            "branches",
            "main",
        ],
        "",
        json!({}),
    );
    assert_eq!(branch["head"]["message"], "导入自 计划.pptx");
    let stored = branch["stored_entries"].as_array().unwrap();
    assert_eq!(stored.len(), 2, "one entry per block, in plan order");
    let modules = landed["modules"].as_array().unwrap();
    assert_eq!(stored[0]["version_id"], modules[0]["version"]["id"]);
    assert_eq!(stored[1]["version_id"], modules[1]["version"]["id"]);
    assert!(
        stored
            .iter()
            .all(|e| e["policy_json"] == "{\"mode\":\"latest\"}")
    );
    // Resolved, the entries present the formal versions
    // just imported (line UJ).
    let resolved = branch["entries"].as_array().unwrap();
    assert_eq!(resolved[0]["version_id"], modules[0]["version"]["id"]);

    // No failure is recorded for a clean build.
    let failures = call(
        &local,
        "GET",
        &["v1", "module-imports", "index-failures"],
        "",
        json!({}),
    );
    assert_eq!(failures["failures"].as_array().unwrap().len(), 0);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_import_commit_files_the_auto_index_into_the_named_index_folder() {
    // Line P5-8 (the P5-5 leftover wiring): a commit
    // carrying `index_folder_id` — the shape the #20-side
    // entries now send — files the auto-index into that
    // index folder, while the modules themselves keep the
    // commit's own (content) folder.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let encoded = b64_encode(&deck);
    let opened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"落位.pptx","data_base64":encoded,"language":"zh"
        }),
    );
    let plan = opened["plan"].clone();
    let landed = call(
        &local,
        "POST",
        &["v1", "module-imports", "commit"],
        "",
        json!({
            "filename":"落位.pptx","data_base64":encoded,
            "opened":opened["opened"].clone(),"plan":plan,
            "group_id":local.default_group_id.clone(),"folder_id":"",
            "index_folder_id":"idx-folder-9"
        }),
    );
    let index_id = landed["index_id"]
        .as_str()
        .expect("auto-index reported")
        .to_string();
    let index = call(
        &local,
        "GET",
        &["v1", "module-indexes", index_id.as_str()],
        "",
        json!({}),
    );
    assert_eq!(index["index"]["folder_id"], "idx-folder-9");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_page_ref_ops_routes_copy_move_delete_and_reorder() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Ref ops module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let v1 = call(
        &local,
        "POST",
        &["v1", "modules", module_id.as_str(), "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let v2 = call(
        &local,
        "POST",
        &["v1", "modules", module_id.as_str(), "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let add = |version: &str, title: &str| -> Value {
        call(&local, "POST", &["v1","module-versions",version,"pages"], "", json!({
            "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
        }))["page"].clone()
    };
    let page_titles = |version: &str| -> Vec<String> {
        let listed = call(
            &local,
            "GET",
            &["v1", "module-versions", version, "pages"],
            "language=en",
            json!({}),
        );
        listed["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["title"].as_str().unwrap().to_string())
            .collect()
    };
    let a = add(&v1, "A");
    let b = add(&v1, "B");
    let x = add(&v2, "X");

    // Copy A into v2 behind X through the unified service.
    let copied = call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "copy"],
        "",
        json!({
            "source_reference_ids":[a["reference_id"].clone()],
            "anchor":{"group_id":x["group_id"].clone(),"before_reference_id":x["reference_id"].clone(),"after_reference_id":null}
        }),
    );
    let copied_ref = copied["inserted"][0]["reference_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(copied_ref, a["reference_id"].as_str().unwrap());
    assert_eq!(page_titles(&v2), vec!["X", "A"]);
    assert_eq!(
        page_titles(&v1),
        vec!["A", "B"],
        "copy leaves the source in place"
    );

    // Move B from v1 to the tail of v2 (anchor named by the
    // version language instead of a raw group ID).
    let moved = call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "move"],
        "",
        json!({
            "source_reference_ids":[b["reference_id"].clone()],
            "anchor":{"version_id":v2.clone(),"language":"en","before_reference_id":copied_ref.clone(),"after_reference_id":null}
        }),
    );
    assert_eq!(
        moved["removed"][0]["reference_id"],
        b["reference_id"].clone()
    );
    assert_eq!(page_titles(&v1), vec!["A"]);
    assert_eq!(page_titles(&v2), vec!["X", "A", "B"]);

    // Reorder v2 wholesale through the service.
    let listed = call(
        &local,
        "GET",
        &["v1", "module-versions", v2.as_str(), "pages"],
        "language=en",
        json!({}),
    );
    let mut ids: Vec<Value> = listed["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["reference_id"].clone())
        .collect();
    ids.reverse();
    call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "reorder"],
        "",
        json!({
            "group_id":x["group_id"].clone(),"ordered_reference_ids":ids
        }),
    );
    assert_eq!(page_titles(&v2), vec!["B", "A", "X"]);

    // Delete the copied reference; a missing source fails cleanly.
    call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "delete"],
        "",
        json!({
            "reference_ids":[copied_ref.clone()]
        }),
    );
    assert_eq!(page_titles(&v2), vec!["B", "X"]);
    let failed = dispatch(&local, "POST", &["v1","page-ref-ops","copy"], "", &json!({
        "source_reference_ids":["pref-missing"],
        "anchor":{"group_id":x["group_id"].clone(),"before_reference_id":null,"after_reference_id":null}
    })).expect("page-ref-ops route is claimed");
    assert!(
        failed.is_err(),
        "a missing source reference must fail the whole copy"
    );

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_from_refs_and_combine_routes_build_new_modules() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let make_module = |name: &str| -> (String, String) {
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":name,"description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        (module_id, version)
    };
    let add = |version: &str, title: &str| -> Value {
        call(&local, "POST", &["v1","module-versions",version,"pages"], "", json!({
            "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
        }))["page"].clone()
    };
    let (m1, v1) = make_module("Alpha");
    let (_m2, v2) = make_module("Beta");
    let a = add(&v1, "A");
    let b = add(&v1, "B");
    add(&v2, "X");

    // Per-page: one new single-page module per reference,
    // draft because the source version is a draft.
    let built = call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "from-refs"],
        "",
        json!({
            "reference_ids":[a["reference_id"].clone(), b["reference_id"].clone()],
            "mode":"per_page"
        }),
    );
    let built_modules = built["modules"].as_array().unwrap();
    assert_eq!(built_modules.len(), 2);
    assert_eq!(built_modules[0]["module"]["name"], "A");
    assert_eq!(built_modules[0]["version"]["kind"], "draft");

    // Group: one new module holding both pages.
    let grouped = call(
        &local,
        "POST",
        &["v1", "page-ref-ops", "from-refs"],
        "",
        json!({
            "reference_ids":[a["reference_id"].clone(), b["reference_id"].clone()],
            "mode":"group"
        }),
    );
    assert_eq!(grouped["modules"].as_array().unwrap().len(), 1);
    let grouped_version = grouped["modules"][0]["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let listed = call(
        &local,
        "GET",
        &["v1", "module-versions", grouped_version.as_str(), "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(listed["pages"].as_array().unwrap().len(), 2);

    // Combine: a new module named with the original's
    // formula; both sources survive.
    let combined = call(
        &local,
        "POST",
        &["v1", "modules", "combine"],
        "",
        json!({"module_ids":[m1.clone(), _m2.clone()]}),
    );
    assert_eq!(combined["module"]["name"], "Alpha 等 2 个模块组合");
    let still_there = call(
        &local,
        "GET",
        &["v1", "modules", m1.as_str()],
        "",
        json!({}),
    );
    assert_eq!(still_there["module"]["id"], m1);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}
#[test]
fn local_page_merge_routes_merge_and_unmerge() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Merge module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let v1 = call(
        &local,
        "POST",
        &["v1", "modules", module_id.as_str(), "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let add = |title: &str| -> Value {
        call(&local, "POST", &["v1","module-versions",v1.as_str(),"pages"], "", json!({
            "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
        }))["page"].clone()
    };
    let page_ids = |local: &LocalStore| -> Vec<String> {
        let listed = call(
            local,
            "GET",
            &["v1", "module-versions", v1.as_str(), "pages"],
            "language=en",
            json!({}),
        );
        listed["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap().to_string())
            .collect()
    };
    let w = add("W");
    let l = add("L");
    // Merging a page into itself is refused by the route.
    let failed = dispatch(
        &local,
        "POST",
        &["v1", "module-pages", "merge"],
        "",
        &json!({
            "winner_id": w["id"].clone(), "loser_id": w["id"].clone()
        }),
    )
    .expect("merge route is claimed");
    assert!(failed.is_err());
    let merged = call(
        &local,
        "POST",
        &["v1", "module-pages", "merge"],
        "",
        json!({
            "winner_id": w["id"].clone(), "loser_id": l["id"].clone(), "author": "tester"
        }),
    );
    assert_eq!(merged["record"]["winner_id"], w["id"].clone());
    assert_eq!(merged["record"]["loser_id"], l["id"].clone());
    assert_eq!(
        merged["record"]["reference_ids"][0],
        l["reference_id"].clone()
    );
    assert_eq!(merged["affected_module_ids"][0], module_id.clone());
    // Both rows now present the winner entity.
    assert_eq!(
        page_ids(&local),
        vec![w["id"].as_str().unwrap(), w["id"].as_str().unwrap()]
    );
    let merge_id = merged["record"]["id"].as_str().unwrap().to_string();
    let undone = call(
        &local,
        "POST",
        &["v1", "module-pages", "unmerge"],
        "",
        json!({
            "merge_id": merge_id
        }),
    );
    assert_eq!(
        undone["restored_reference_ids"][0],
        l["reference_id"].clone()
    );
    assert_eq!(
        page_ids(&local),
        vec![w["id"].as_str().unwrap(), l["id"].as_str().unwrap()]
    );
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_page_merge_preview_and_suspected_pairs_routes() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Preview module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let v1 = call(
        &local,
        "POST",
        &["v1", "modules", module_id.as_str(), "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let add = |title: &str| -> Value {
        call(&local, "POST", &["v1","module-versions",v1.as_str(),"pages"], "", json!({
            "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
        }))["page"].clone()
    };
    let w = add("W");
    let l = add("L");
    // The preview arm serves both sides with their
    // reference counts and a recommended winner; the two
    // pages tie at one reference each, so the earlier
    // registration (W) is recommended.
    let preview = call(
        &local,
        "POST",
        &["v1", "module-pages", "merge-preview"],
        "",
        json!({ "a_id": w["id"].clone(), "b_id": l["id"].clone() }),
    );
    assert_eq!(preview["a"]["id"], w["id"].clone());
    assert_eq!(preview["b"]["id"], l["id"].clone());
    assert_eq!(preview["a"]["ref_count"], 1);
    assert_eq!(preview["a"]["containers"][0], "Preview module");
    assert_eq!(preview["a"]["thumb_version_id"], v1.clone());
    assert_eq!(preview["default_winner"], w["id"].clone());
    assert!(preview["pinned_by"].is_null());
    // The suspected-pairs arm is claimed and answers in
    // the pairs shape (route-created pages carry no loose
    // signals, so the list is empty here; the derivation
    // itself is covered by the core test).
    let suspected = call(
        &local,
        "GET",
        &["v1", "module-pages", "suspected-pairs"],
        "",
        json!({}),
    );
    assert_eq!(suspected["pairs"], json!([]));
    // The organize-report arm (line C) answers in the
    // report shape, scoped by the modules query: the two
    // route-created pages share no signal, so the group
    // list is empty while the scan count names both pages.
    let organize = call(
        &local,
        "GET",
        &["v1", "module-pages", "organize-report"],
        &format!("modules={module_id}"),
        json!({}),
    );
    assert_eq!(organize["report"]["groups"], json!([]));
    assert_eq!(organize["report"]["scanned_pages"], 2);
    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Standard-alphabet base64 for the import route's
/// `data_base64` field (the dispatch face only decodes).
fn b64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// Minimal multi-slide deck, generated in-file (the stored-zip
// scaffold copied from qimu-core's import tests): one slide
// part per text, hand-written parts throughout.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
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

fn deck_bytes_multi(texts: &[&str]) -> Vec<u8> {
    let n = texts.len();
    let mut ct = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>             <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    );
    ct.push_str(
        "<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>"
    );
    for i in 1..=n {
        ct.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    ct.push_str(
        "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>             </Types>"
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
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"              xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>             <p:sldIdLst>{sld_ids}</p:sldIdLst>             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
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
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"                  xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>                 </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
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

#[test]
fn local_pin_board_routes_publish_and_share_the_resolution_chain() {
    // Line E, ruling 2026-12-06 00:16: the published face (pin
    // board) and the working face (branch head / historical
    // commit reads) resolve through ONE chain — exercised
    // here end to end through the routes the client calls.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Pin module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let mut formal_ids: Vec<String> = Vec::new();
    for _ in 0..2 {
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft["id"].as_str().unwrap(),
                "languages",
            ],
            "",
            json!({"language":"zh"}),
        );
        let formal = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        formal_ids.push(formal["id"].as_str().unwrap().to_string());
    }
    let (v1, v2) = (formal_ids[0].clone(), formal_ids[1].clone());

    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Pin index","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    let commit = call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            &index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"first","entries":[{
                "version_id":v1,"language":"zh","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"
            }]
        }),
    );
    let commit_id = commit["commit"]["id"].as_str().unwrap().to_string();

    // The branch-head read pairs stored truth with the resolved
    // read: stored policy/version are the commit base, resolved
    // rows are the presentation.
    let head = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "branches", "main"],
        "language=zh",
        json!({}),
    );
    assert_eq!(head["stored_entries"][0]["version_id"], v1);
    assert_eq!(
        head["stored_entries"][0]["policy_json"],
        "{\"mode\":\"locked\"}"
    );
    assert_eq!(head["entries"][0]["version_id"], v1);

    // Publish: the board freezes the presented identity (v1).
    let published = call(
        &local,
        "POST",
        &["v1", "module-indexes", &index_id, "pins"],
        "",
        json!({
            "commit_id": commit_id
        }),
    );
    assert_eq!(published["pin_set"]["pins"][0]["version_id"], v1);
    assert_eq!(published["pin_set"]["commit_id"], commit_id);
    let board = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "pins"],
        "language=zh",
        json!({}),
    );
    assert_eq!(board["entries"][0]["version_id"], v1);

    // Trash the pinned version. The historical commit read and
    // the published board land on the same survivor (v2, the
    // latest active formal) — one chain, both faces.
    call(
        &local,
        "DELETE",
        &["v1", "module-versions", &v1],
        "",
        json!({}),
    );
    let history = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "commits", &commit_id],
        "language=zh",
        json!({}),
    );
    assert_eq!(history["entries"][0]["version_id"], v2);
    let board_after = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "pins"],
        "language=zh",
        json!({}),
    );
    assert_eq!(board_after["entries"][0]["version_id"], v2);
    // The frozen board still records what was published.
    assert_eq!(board_after["pin_set"]["pins"][0]["version_id"], v1);

    // Unpublish empties the board; the index itself is intact.
    call(
        &local,
        "DELETE",
        &["v1", "module-indexes", &index_id, "pins"],
        "",
        json!({}),
    );
    let cleared = call(
        &local,
        "GET",
        &["v1", "module-indexes", &index_id, "pins"],
        "language=zh",
        json!({}),
    );
    assert_eq!(cleared["pin_set"], Value::Null);
    assert_eq!(cleared["entries"].as_array().unwrap().len(), 0);

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_page_routes_carry_speaker_notes() {
    // Line N1: notes are created with the page's canonical
    // content, read back on the pages list, updated through
    // the page edit route, and left alone by edits that do
    // not send the field.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Notes module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap();
    let version = call(
        &local,
        "POST",
        &["v1", "modules", module_id, "versions"],
        "",
        json!({
            "kind":"draft"
        }),
    )["version"]
        .clone();
    let version_id = version["id"].as_str().unwrap();
    let encoded = b64_encode(b"single-page-package");
    let created = call(&local, "POST", &["v1","module-versions",version_id,"pages"], "", json!({
        "language":"en","data_base64":encoded,"fingerprint":"fp-notes","title":"Noted page","description":"","notes_text":"route notes"
    }))["page"].clone();
    assert_eq!(created["notes_text"], "route notes");
    let page_id = created["id"].as_str().unwrap().to_string();

    let listed = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(listed["pages"][0]["notes_text"], "route notes");

    call(
        &local,
        "PUT",
        &["v1", "module-pages", &page_id],
        "",
        json!({
            "content_hash":created["content_hash"],"title":"Noted page","description":"","notes_text":"edited notes"
        }),
    );
    let after_edit = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(after_edit["pages"][0]["notes_text"], "edited notes");

    call(
        &local,
        "PUT",
        &["v1", "module-pages", &page_id],
        "",
        json!({
            "content_hash":created["content_hash"],"title":"Renamed page","description":""
        }),
    );
    let after_plain_edit = call(
        &local,
        "GET",
        &["v1", "module-versions", version_id, "pages"],
        "language=en",
        json!({}),
    );
    assert_eq!(
        after_plain_edit["pages"][0]["notes_text"], "edited notes",
        "an edit without the notes field must not clear the recorded notes"
    );

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_import_open_reports_a_whole_deck_duplicate_and_commit_still_lands() {
    // Line P5-2 (design V2 §3): the open route answers the
    // whole-deck duplicate verdict alongside the opened
    // state and plan (line P5-3's shapes), and the verdict
    // never vetoes the planned commit.
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let encoded = b64_encode(&deck);
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"源模块","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let imported = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "import-pptx"],
        "",
        json!({
            "filename":"季度汇报.pptx","language":"zh","data_base64":encoded
        }),
    );
    // Line UJ: the one-shot import is born formal — the
    // imported version itself is the formal anchor (no
    // separate formalize step exists for imports).
    let formal = imported["version"].clone();
    assert_eq!(formal["kind"], "formal");
    let formal_id = formal["id"].as_str().unwrap().to_string();

    // An index over the formal version — the shape the
    // auto-index port (line P5-5) will produce from an
    // import: one follow-latest entry on the module.
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"季度索引","group_id":local.default_group_id.clone(),"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &[
            "v1",
            "module-indexes",
            &index_id,
            "branches",
            "main",
            "commits",
        ],
        "",
        json!({
            "message":"entries",
            "entries":[{
                "version_id":formal_id,"language":"zh",
                "policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"
            }]
        }),
    );

    // Opening the same deck again reports the duplicate
    // with the existing index's identity — and the open
    // itself commits nothing.
    let opened = call(
        &local,
        "POST",
        &["v1", "module-imports", "open"],
        "",
        json!({
            "filename":"季度汇报.pptx","language":"zh","data_base64":encoded
        }),
    );
    let duplicate = &opened["duplicate"];
    assert_eq!(duplicate["index_id"], index_id);
    assert_eq!(duplicate["index_name"], "季度索引");
    assert_eq!(duplicate["page_count"], 2);
    assert_eq!(duplicate["published"], false);

    // "仍导入新的": the planned commit into another
    // module lands anyway — the prompt is not a veto at
    // any layer (design V2 §3.3).
    let other = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"目标模块","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let other_id = other["id"].as_str().unwrap().to_string();
    let committed = call(
        &local,
        "POST",
        &["v1", "modules", &other_id, "import-pptx"],
        "",
        json!({
            "filename":"季度汇报.pptx","data_base64":encoded,
            "opened":opened["opened"].clone(),"plan":opened["plan"].clone()
        }),
    );
    assert_eq!(committed["page_count"], 2);
    assert_eq!(committed["versions"].as_array().unwrap().len(), 1);
    assert_eq!(committed["versions"][0]["version"]["kind"], "formal");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_module_search_route_returns_canonical_hits() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let module = call(&local, "POST", &["v1","modules"], "", json!({
        "name":"Searchlight module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"].clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let draft = call(
        &local,
        "POST",
        &["v1", "modules", &module_id, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_id = draft["id"].as_str().unwrap().to_string();
    call(
        &local,
        "POST",
        &["v1", "module-versions", &draft_id, "pages"],
        "",
        json!({
            "language":"en","content_hash":"h1","title":"Searchlight page","description":""
        }),
    );
    call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({"name":"Searchlight index"}),
    );
    let hits = call(
        &local,
        "GET",
        &["v1", "module-search"],
        "q=searchlight&language=en",
        json!({}),
    );
    let kinds: Vec<&str> = hits["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"module"), "hits: {kinds:?}");
    assert!(kinds.contains(&"index"), "hits: {kinds:?}");
    assert!(kinds.contains(&"page"), "hits: {kinds:?}");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Line E: the duplicate / transfer paste family's holding
/// rule — a locally held object is answered by this library
/// and never reaches REST （本地路径不回退）; an object this
/// library does not hold is an organization/server object
/// and falls through (NotHeld) to the server routes; exactly
/// one side held is a cross-library move, refused locally.
#[test]
fn duplicate_transfer_family_falls_through_only_for_unheld_objects() {
    use crate::local_dispatch::DispatchOutcome;
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let make_module = |name: &str| -> String {
        call(&local, "POST", &["v1", "modules"], "", json!({
            "name":name,"description":"","group_id":local.default_group_id.clone(),"folder_id":"folder-a"
        }))["module"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let module_a = make_module("Held A");
    let module_b = make_module("Held B");
    let version_a = call(
        &local,
        "POST",
        &["v1", "modules", &module_a, "versions"],
        "",
        json!({"kind":"draft"}),
    )["version"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seat = |path: &str, body: Value| local.dispatch_ui_outcome("POST", path, Some(&body));

    // Duplicate: held answers locally with a fresh identity,
    // unheld falls through to the server route.
    match seat(
        &format!("/v1/modules/{module_a}/duplicate"),
        json!({ "folder_id": "folder-a" }),
    ) {
        DispatchOutcome::Answered(Ok(v)) => {
            assert_ne!(v["module"]["id"].as_str().unwrap(), module_a);
        }
        _ => panic!("held duplicate must answer locally"),
    }
    assert!(matches!(
        seat("/v1/modules/org-module/duplicate", json!({ "folder_id": "f" })),
        DispatchOutcome::NotHeld
    ));
    // Folder (cut paste) and reseat (landing seam) follow
    // the same rule; a mixed reseat batch refuses locally.
    assert!(matches!(
        seat("/v1/modules/org-module/folder", json!({ "folder_id": "f" })),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat("/v1/modules/reseat", json!({ "ids": ["org-module"], "before_id": null })),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat(
            "/v1/modules/reseat",
            json!({ "ids": [module_a.clone(), "org-module"], "before_id": null })
        ),
        DispatchOutcome::Answered(Err(_))
    ));
    assert!(matches!(
        seat(
            "/v1/modules/reseat",
            json!({ "ids": [module_a.clone()], "before_id": null })
        ),
        DispatchOutcome::Answered(Ok(_))
    ));
    // Transfer: neither side held falls through; one side
    // held is cross-library and refused here; both held
    // lands locally with identity kept.
    assert!(matches!(
        seat(
            "/v1/module-versions/org-version/transfer",
            json!({ "target_module_id": "org-module" })
        ),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat(
            &format!("/v1/module-versions/{version_a}/transfer"),
            json!({ "target_module_id": "org-module" })
        ),
        DispatchOutcome::Answered(Err(_))
    ));
    assert!(matches!(
        seat(
            "/v1/module-versions/org-version/transfer",
            json!({ "target_module_id": module_b.clone() })
        ),
        DispatchOutcome::Answered(Err(_))
    ));
    match seat(
        &format!("/v1/module-versions/{version_a}/transfer"),
        json!({ "target_module_id": module_b.clone() }),
    ) {
        DispatchOutcome::Answered(Ok(v)) => {
            assert_eq!(v["version"]["id"], version_a.as_str());
            assert_eq!(v["version"]["module_id"], module_b.as_str());
        }
        _ => panic!("held transfer must answer locally"),
    }
    // Version copy (the same zone's copy paste): unheld
    // pair falls through, one side held refuses locally.
    assert!(matches!(
        seat(
            "/v1/modules/org-module/versions/copy",
            json!({ "source_version_id": "org-version" })
        ),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat(
            "/v1/modules/org-module/versions/copy",
            json!({ "source_version_id": version_a.clone() })
        ),
        DispatchOutcome::Answered(Err(_))
    ));

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Tail line C: the index / product / material duplicate
/// family's holding rule, the line-E caliber on five arms
/// (index duplicate, index reorder, product duplicate,
/// material duplicate, material transfer) — locally held
/// answers here and never reaches REST, unheld falls
/// through (NotHeld) to the server routes, exactly one
/// side held (or a mixed reorder batch) is cross-library
/// and refused locally.
#[test]
fn index_product_material_duplicate_family_holding_rule() {
    use crate::local_dispatch::DispatchOutcome;
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let seat = |path: &str, body: Value| local.dispatch_ui_outcome("POST", path, Some(&body));
    let answered = |path: &str, body: Value| match seat(path, body) {
        DispatchOutcome::Answered(Ok(v)) => v,
        _ => panic!("{path} must answer locally"),
    };

    // Index duplicate + reorder.
    let index_id = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({ "name": "Held index", "group_id": local.default_group_id.clone(), "folder_id": "folder-a" }),
    )["index"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let copied = answered(
        &format!("/v1/module-indexes/{index_id}/duplicate"),
        json!({ "folder_id": "folder-a" }),
    );
    assert_ne!(copied["index"]["id"].as_str().unwrap(), index_id);
    assert!(matches!(
        seat("/v1/module-indexes/org-index/duplicate", json!({ "folder_id": "f" })),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat("/v1/module-indexes/reorder", json!({ "index_ids": ["org-index"] })),
        DispatchOutcome::NotHeld
    ));
    assert!(matches!(
        seat(
            "/v1/module-indexes/reorder",
            json!({ "index_ids": [index_id.clone(), "org-index"] })
        ),
        DispatchOutcome::Answered(Err(_))
    ));
    answered(
        "/v1/module-indexes/reorder",
        json!({ "index_ids": [index_id.clone()] }),
    );

    // Product duplicate: held deep-copies locally (copy
    // owned by this library's owner), unheld falls through.
    let product_id = answered("/v1/products", json!({ "name": "Held product" }))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let target_id = answered("/v1/products", json!({ "name": "Target product" }))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let material_id = answered(
        &format!("/v1/products/{product_id}/materials"),
        json!({ "kind": "intro", "title": "介绍", "body": "正文" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let copied = answered(&format!("/v1/products/{product_id}/duplicate"), json!({}));
    assert_ne!(copied["product"]["id"].as_str().unwrap(), product_id);
    assert_eq!(copied["materials"].as_array().unwrap().len(), 1);
    assert!(matches!(
        seat("/v1/products/org-product/duplicate", json!({})),
        DispatchOutcome::NotHeld
    ));

    // Material duplicate + transfer: neither side held
    // falls through, one side held refuses locally, both
    // held lands here (copy all fields / identity kept).
    for verb in ["duplicate", "transfer"] {
        assert!(matches!(
            seat(
                &format!("/v1/products/org-product/materials/org-material/{verb}"),
                json!({ "target_product_id": "org-target" })
            ),
            DispatchOutcome::NotHeld
        ));
        assert!(matches!(
            seat(
                &format!("/v1/products/{product_id}/materials/{material_id}/{verb}"),
                json!({ "target_product_id": "org-target" })
            ),
            DispatchOutcome::Answered(Err(_))
        ));
        assert!(matches!(
            seat(
                &format!("/v1/products/org-product/materials/org-material/{verb}"),
                json!({ "target_product_id": target_id.clone() })
            ),
            DispatchOutcome::Answered(Err(_))
        ));
    }
    let row = answered(
        &format!("/v1/products/{product_id}/materials/{material_id}/duplicate"),
        json!({ "target_product_id": target_id.clone() }),
    );
    assert_ne!(row["id"].as_str().unwrap(), material_id);
    assert_eq!(row["body"], "正文");
    let moved = answered(
        &format!("/v1/products/{product_id}/materials/{material_id}/transfer"),
        json!({ "target_product_id": target_id.clone() }),
    );
    assert_eq!(moved["id"], material_id.as_str());
    assert_eq!(moved["product_id"], target_id.as_str());

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Ruling 2026-12-21: the republish + import-stats
/// routes — a historical formal version republishes
/// under a chosen number (collision and draft sources
/// refused), and the stats read carries the ledger and
/// reference counts in the one agreed shape.
#[test]
fn local_republish_and_import_stats_routes() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let deck = deck_bytes_multi(&["第一页", "第二页"]);
    let encoded = b64_encode(&deck);
    let module_id = call(&local, "POST", &["v1", "modules"], "", json!({
        "name":"重发布模块","description":"","group_id":local.default_group_id.clone(),"folder_id":""
    }))["module"]["id"].as_str().unwrap().to_string();
    let import = |local: &LocalStore| {
        call(local, "POST", &["v1", "modules", &module_id, "import-pptx"], "",
            json!({ "filename":"汇报.pptx","language":"zh","data_base64":encoded }))
    };
    let first = import(&local);
    let source_id = first["version"]["id"].as_str().unwrap().to_string();
    assert_eq!(first["version"]["number"], "1.0.0");
    assert_eq!(first["reused"], false);
    // Same deck again: the standing version is reused,
    // no new formal number is taken, and the response
    // says so.
    let second = import(&local);
    assert_eq!(second["version"]["id"], source_id.as_str());
    assert_eq!(second["reused"], true);
    assert_eq!(second["page_order"], json!([]));

    let stats = call(&local, "GET", &["v1", "modules", &module_id, "import-stats"], "", json!({}));
    for field in ["batches", "occurrences", "reused", "last_created_ms",
                  "latest_index_refs", "fixed_index_refs",
                  "latest_demo_refs", "fixed_demo_refs"] {
        assert!(stats[field].is_number(), "import-stats carries {field}: {stats}");
    }
    assert!(stats["reused"].as_i64().unwrap() >= 1);
    assert!(stats["last_created_ms"].as_i64().unwrap() > 0);

    let republished = call(&local, "POST",
        &["v1", "module-versions", &source_id, "republish"], "",
        json!({ "number": "1.1.0" }));
    assert_eq!(republished["version"]["kind"], "formal");
    assert_eq!(republished["version"]["number"], "1.1.0");
    assert_ne!(republished["version"]["id"], source_id.as_str());
    // A taken active number and a draft source refuse.
    assert!(dispatch(&local, "POST",
        &["v1", "module-versions", &source_id, "republish"], "",
        &json!({ "number": "1.1.0" })).expect("route claimed").is_err());
    let draft_id = call(&local, "POST", &["v1", "modules", &module_id, "versions"], "",
        json!({ "kind": "draft" }))["version"]["id"].as_str().unwrap().to_string();
    assert!(dispatch(&local, "POST",
        &["v1", "module-versions", &draft_id, "republish"], "",
        &json!({ "number": "1.2.0" })).expect("route claimed").is_err());

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}

/// Branch creation and pin publishing validate their
/// optional string fields explicitly: giving both branch
/// origins, or a non-string from_commit/tag, is an error
/// naming the problem — never a silent fallback (the server
/// route validates identically).
#[test]
fn local_branch_and_pin_fields_are_validated_explicitly() {
    let root = root();
    let local = LocalStore::open(&root).unwrap();
    let index = call(
        &local,
        "POST",
        &["v1", "module-indexes"],
        "",
        json!({
            "name":"Field validation","group_id":local.default_group_id,"folder_id":""
        }),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    let branches = ["v1", "module-indexes", &index_id, "branches"];
    let rejected = |body: Value| {
        dispatch(&local, "POST", &branches, "", &body)
            .expect("canonical route is claimed")
            .expect_err("invalid branch fields must be rejected")
    };
    let err = rejected(json!({"name":"both","from_branch":"main","from_commit":"abc"}));
    assert!(err.contains("不能同时提供"), "{err}");
    let err = rejected(json!({"name":"typed","from_commit":123}));
    assert!(err.contains("from_commit 必须是字符串"), "{err}");
    let err = rejected(json!({"name":"typed","from_branch":123}));
    assert!(err.contains("from_branch 必须是字符串"), "{err}");
    // Neither rejection created a branch.
    let listed = call(&local, "GET", &branches, "", json!({}));
    assert_eq!(listed["branches"].as_array().unwrap().len(), 1, "{listed}");

    let pins = ["v1", "module-indexes", &index_id, "pins"];
    let err = dispatch(
        &local,
        "POST",
        &pins,
        "",
        &json!({"commit_id":"abc","tag":123}),
    )
    .expect("canonical route is claimed")
    .expect_err("non-string tag must be rejected");
    assert!(err.contains("tag 必须是字符串"), "{err}");

    drop(local);
    let _ = std::fs::remove_dir_all(root);
}
