//! The member-side distribution channel for published
//! canonical presentations (line VP, the P0 prerequisite of
//! plan VG): list the approved (live) canonical presentations
//! a caller may reach, read one presentation's resolved
//! entry/page sequence, and fetch one presentation's
//! object-level bundle for landing.
//!
//! The publish side (POST /v1/showroom, the two-gate review)
//! is untouched — this file is read-only and serves only
//! canon-anchored items. Every read runs under the item
//! access rule the showroom list already enforces
//! (`showroom_item_access`; guests keep exactly their
//! standing set — live org_public items — via
//! `guest_item_visible`), and a presentation that fails any
//! gate answers 404, never a partial object: the channel
//! must not widen access beyond the item's own audience.
//! The presentation object itself is core's
//! `CanonPresentation` — the pin-board-first unified
//! resolution read, entry for entry the #20.1.3 published
//! face's read — so the wall, the detail faces and a landed
//! copy can never disagree about what a presentation is.

use super::*;

/// The `scope` query bucket → the publication tiers it
/// names. The tiers are the §7.8 set the publish dialog
/// froze at publish time; the bucket is only a read filter
/// over them (the walls' zones: org / dept / group / plaza).
fn scope_bucket_matches(scope: &str, bucket: Option<&str>) -> Result<bool, (StatusCode, Json<Value>)> {
    match bucket {
        None => Ok(true),
        Some("org") => Ok(matches!(scope, "org_public" | "parent_org")),
        Some("dept") => Ok(matches!(scope, "dept" | "dept_sub")),
        Some("group") => Ok(scope.starts_with("group:")),
        Some("public") => Ok(scope == "org_public"),
        Some("private") => Ok(scope == "private"),
        Some(other) => Err(bad(format!("未知的范围筛选：{other}"))),
    }
}

/// The one read gate of this channel: the item must exist,
/// be canon-anchored and be reachable by the caller under
/// the standing item access rule (guests: the standing
/// guest set). Anything else is a 404 — an item outside the
/// caller's audience is indistinguishable from no item.
fn presentation_item_for_read(
    st: &St,
    user: &Option<UserRec>,
    id: &str,
) -> Result<qimu_core::store::ShowroomRec, (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let item = store
        .get_showroom_any(id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if item.canon_index_id.is_none() {
        return Err(not_found());
    }
    let allowed = match user {
        None => store.guest_item_visible(&item),
        Some(u) => store.showroom_item_access(u, &item).map_err(bad)?,
    };
    if !allowed {
        return Err(not_found());
    }
    Ok(item)
}

/// The wire presentation of one item, mirroring the
/// showroom list's: the record, its per-language names, and
/// the submitter rendered as display name with the stable
/// id alongside.
fn presentation_item_value(
    st: &St,
    item: &qimu_core::store::ShowroomRec,
    submitter_names: &std::collections::HashMap<String, String>,
) -> Value {
    let mut value = serde_json::to_value(item).unwrap_or(Value::Null);
    {
        let store = st.store.lock().unwrap();
        value = payload_with_names(&store, "showroom", &item.id, value);
    }
    value["submitted_by_id"] = json!(item.submitted_by.clone());
    if let Some(name) = submitter_names.get(&item.submitted_by) {
        value["submitted_by"] = json!(name);
    }
    if let Some(name) = submitter_names.get(&item.reviewed_by) {
        value["reviewed_by"] = json!(name);
    }
    value
}

/// GET /v1/presentations — the approved canonical
/// presentations the caller may reach, optionally narrowed
/// to one scope bucket (`scope=org|dept|group|public|
/// private`). Each row is the item plus its presentation
/// summary (entry count, page count, landed languages,
/// cover page) read through the unified resolution chain
/// in the caller's presented language (`lang`, optional),
/// and the `canon_entries` payload the showroom list
/// attaches to the same records (line VX: the walls'
/// cover / language machinery reads it).
/// A row whose anchor no longer resolves presents a zero
/// summary rather than failing the whole list — the same
/// posture the showroom list takes toward broken rows.
pub(crate) async fn list_presentations(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let bucket = q.get("scope").map(|s| s.as_str()).filter(|s| !s.is_empty());
    // Validate the bucket before any row is read: an unknown
    // bucket is a caller error, not an empty list.
    scope_bucket_matches("", bucket)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    // Phase one, under the store lock: filter to the
    // caller's live canonical set and read each row's
    // presentation summary. The lock is then dropped before
    // the per-item wire presentation, which locks again per
    // item (the showroom list's own pattern).
    let (kept, summaries, submitter_names) = {
        let store = st.store.lock().unwrap();
        let mut items = store.list_showroom(Some("live")).map_err(bad)?;
        items.retain(|item| item.canon_index_id.is_some());
        match &user {
            None => items.retain(|item| store.guest_item_visible(item)),
            Some(u) => {
                items.retain(|item| store.showroom_item_access(u, item).unwrap_or(false))
            }
        }
        let mut kept = Vec::new();
        for item in items {
            if scope_bucket_matches(&item.scope, bucket)? {
                kept.push(item);
            }
        }
        let mut summaries = Vec::with_capacity(kept.len());
        for item in &kept {
            let summary = store
                .read_canon_presentation(
                    item.canon_index_id.as_deref().unwrap_or_default(),
                    item.canon_commit_id.as_deref(),
                    lang,
                )
                .ok()
                .map(|presentation| {
                    let cover = presentation
                        .entries
                        .iter()
                        .find_map(|e| e.pages.first().map(|p| p.page_id.clone()));
                    (
                        presentation.entries.len(),
                        presentation.page_count(),
                        presentation.languages(),
                        cover,
                    )
                })
                .unwrap_or((0, 0, Vec::new(), None));
            summaries.push(summary);
        }
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        (kept, summaries, submitter_names)
    };
    let mut rows = Vec::with_capacity(kept.len());
    for (item, (entry_count, page_count, languages, cover_page_id)) in
        kept.iter().zip(summaries)
    {
        let mut value = presentation_item_value(&st, item, &submitter_names);
        value["entry_count"] = json!(entry_count);
        value["page_count"] = json!(page_count);
        value["languages"] = json!(languages);
        value["cover_page_id"] = json!(cover_page_id);
        // The wall presentation rides the same payload the
        // showroom list attaches to the same records (line
        // VX): `canon_entries` — the pin board read through
        // the unified resolution chain in the caller's
        // presented language — is what the walls' cover /
        // language machinery consumes, and the retired
        // legacy resolution leaves `resolved_entries`
        // empty, exactly as the showroom list presents it.
        value["resolved_entries"] = json!([]);
        if let Some(canon_index_id) = &item.canon_index_id {
            let store = st.store.lock().unwrap();
            if let Ok(canon_entries) = store.read_showroom_canon_entries(
                canon_index_id,
                item.canon_commit_id.as_deref(),
                lang,
            ) {
                value["canon_entries"] = json!(canon_entries);
            }
        }
        rows.push(value);
    }
    Ok(Json(json!({ "items": rows })))
}

/// GET /v1/presentations/:id — one presentation's full
/// object: the item plus its resolved entry/page sequence
/// (`presentation`, core's `CanonPresentation` with its
/// page count alongside).
pub(crate) async fn get_presentation(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let item = presentation_item_for_read(&st, &user, &id)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    // The read and the name map run under the lock; the
    // item's wire presentation (which locks again) is built
    // after it drops.
    let (presentation, submitter_names) = {
        let store = st.store.lock().unwrap();
        let presentation = store
            .read_canon_presentation(
                item.canon_index_id.as_deref().unwrap_or_default(),
                item.canon_commit_id.as_deref(),
                lang,
            )
            .map_err(bad)?;
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        (presentation, submitter_names)
    };
    let mut presentation_value =
        serde_json::to_value(&presentation).unwrap_or(Value::Null);
    presentation_value["page_count"] = json!(presentation.page_count());
    Ok(Json(json!({
        "item": presentation_item_value(&st, &item, &submitter_names),
        "presentation": presentation_value,
    })))
}

/// GET /v1/presentations/:id/fetch — the object-level
/// bundle a landing consumes: the presentation as a
/// format-2 canonical manifest (modules / formal versions
/// with their presented language groups / entries as
/// resolved) plus every page's single-page package bytes,
/// keyed by the content hash the manifest declares. The
/// landing verifies each file against its declared hash
/// before anything is written.
pub(crate) async fn fetch_presentation(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let item = presentation_item_for_read(&st, &user, &id)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    let store = st.store.lock().unwrap();
    let (manifest, files) = store
        .build_canon_presentation_fetch(
            item.canon_index_id.as_deref().unwrap_or_default(),
            item.canon_commit_id.as_deref(),
            lang,
        )
        .map_err(bad)?;
    let files: Vec<Value> = files
        .into_iter()
        .map(|(content_hash, bytes)| {
            json!({ "content_hash": content_hash, "data_base64": b64e(&bytes) })
        })
        .collect();
    Ok(Json(json!({
        "item_id": item.id,
        "manifest": manifest,
        "files": files,
    })))
}

#[cfg(test)]
mod presentation_channel_tests {
    //! Line VP's end-to-end evidence for the member-side
    //! channel: a canonical index published at the dept tier
    //! crosses the standing two-gate chain, and only then —
    //! and only inside its scope — does the new channel list
    //! it, read its page sequence and hand over its fetch
    //! bundle. While it waits, and outside its scope, all
    //! three doors answer as if it were not there. The
    //! fixture follows the SR3-c publish-scope fixture's
    //! cast and builds its content through the core's own
    //! model doors.
    use super::*;
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;
    use qimu_core::store::Store;

    struct Cast {
        st: St,
        super_tok: String,
        head_tok: String,
        peer_tok: String,
        outsider_tok: String,
        item_id: String,
    }

    fn fixture(tag: &str) -> Cast {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-presentations-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut store = Store::open(&root).unwrap();
        let group = store.create_group("工作组").unwrap();
        let dept_a = store.create_department("A部", None).unwrap();
        let dept_b = store.create_department("B部", None).unwrap();
        store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        store
            .create_user(
                "heada",
                "HeadA",
                "test-password",
                Some(&dept_a.id),
                "dept_admin",
            )
            .unwrap();
        store
            .create_user(
                "membera",
                "MemberA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "peera",
                "PeerA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "memberb",
                "MemberB",
                "test-password",
                Some(&dept_b.id),
                "member",
            )
            .unwrap();
        let (_, member_a) = store.login("membera", "test-password").unwrap();
        store
            .add_grant(&group.id, "user", &member_a.id, "publish")
            .unwrap();

        // One module, one formal version, two zh pages with
        // distinct bytes (so the fetch bundle carries two
        // files), one latest entry.
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                b"vp-fixture-page-one",
                "fp-vp-1",
                "页一",
                "",
                "讲稿一",
            )
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                b"vp-fixture-page-two",
                "fp-vp-2",
                "页二",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("发布索引", &group.id, "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-a",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        let commit_id = store
            .commit_module_index_entries(&index.id, "main", "membera", "c1", &[entry])
            .unwrap();
        // Publish at the dept tier through the submit door's
        // own store writes (the door itself is covered by the
        // SR3-c route tests): the item waits at the dept
        // gate, and the publish freeze sets the pin board.
        let item = store
            .insert_showroom_canonical(
                "发布演示",
                "",
                &index.id,
                &commit_id,
                &member_a.id,
                "pending_dept",
                None,
                "dept",
            )
            .unwrap();
        store
            .set_module_index_pins(&index.id, &commit_id)
            .unwrap();
        let item_id = item.id.clone();

        let (super_tok, _) = store.login("root", "test-password").unwrap();
        let (head_tok, _) = store.login("heada", "test-password").unwrap();
        let (peer_tok, _) = store.login("peera", "test-password").unwrap();
        let (outsider_tok, _) = store.login("memberb", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            guest_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            shutdown: shutdown_tx,
            migration: MigHub {
                sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
                notify: tokio::sync::Notify::new(),
            },
            stats_last: std::sync::Mutex::new(None),
            storage_apply_error: std::sync::Mutex::new(None),
            storage_migration: std::sync::Mutex::new(None),
            http_port: std::sync::atomic::AtomicU16::new(8730),
        });

        Cast {
            st,
            super_tok,
            head_tok,
            peer_tok,
            outsider_tok,
            item_id,
        }
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    fn query(pairs: &[(&str, &str)]) -> Query<HashMap<String, String>> {
        Query(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    async fn list_ids(cast: &Cast, token: Option<&str>) -> Vec<String> {
        let hdrs = token.map(headers).unwrap_or_default();
        let Json(value) = list_presentations(State(cast.st.clone()), hdrs, query(&[]))
            .await
            .unwrap();
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| it["id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    #[tokio::test]
    async fn channel_opens_only_after_approval_and_only_inside_the_scope() {
        let cast = fixture("dept");
        let id = cast.item_id.clone();
        assert!(!id.is_empty());

        // Waiting at the dept gate: the channel does not
        // list it for the scope's own members, and the
        // detail door answers 404 for them.
        assert!(!list_ids(&cast, Some(&cast.peer_tok)).await.contains(&id));
        assert!(get_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());

        // The dept gate approves (the chain's end for a dept
        // tier) — the channel opens, inside the scope only.
        review_showroom(
            State(cast.st.clone()),
            headers(&cast.head_tok),
            Path(id.clone()),
            Json(ReviewReq {
                state: "live".to_string(),
                note: Some(String::new()),
            }),
        )
        .await
        .unwrap();

        let Json(list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[]),
        )
        .await
        .unwrap();
        let row = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["id"].as_str() == Some(id.as_str()))
            .expect("approved in-scope presentation is listed")
            .clone();
        assert_eq!(row["page_count"], 2);
        assert_eq!(row["entry_count"], 1);
        assert_eq!(row["languages"], json!(["zh"]));
        assert!(row["cover_page_id"].as_str().is_some_and(|s| !s.is_empty()));
        // The dept bucket holds it; the public bucket does not.
        let Json(dept_list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[("scope", "dept")]),
        )
        .await
        .unwrap();
        assert_eq!(dept_list["items"].as_array().unwrap().len(), 1);
        let Json(public_list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[("scope", "public")]),
        )
        .await
        .unwrap();
        assert!(public_list["items"].as_array().unwrap().is_empty());

        // Detail: the resolved page sequence, notes included.
        let Json(detail) = get_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .unwrap();
        assert_eq!(detail["presentation"]["page_count"], 2);
        let pages = &detail["presentation"]["entries"][0]["pages"];
        assert_eq!(pages.as_array().unwrap().len(), 2);
        assert_eq!(pages[0]["title"], "页一");
        assert_eq!(pages[0]["notes_text"], "讲稿一");
        assert_eq!(
            detail["presentation"]["entries"][0]["follow_latest"],
            json!(true)
        );

        // Fetch: one version, one group, two files.
        let Json(bundle) = fetch_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .unwrap();
        assert_eq!(bundle["manifest"]["format"], 2);
        assert_eq!(bundle["manifest"]["versions"].as_array().unwrap().len(), 1);
        assert_eq!(
            bundle["manifest"]["versions"][0]["groups"][0]["pages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(bundle["files"].as_array().unwrap().len(), 2);

        // Outside the scope and for guests, the item is not
        // there: not listed, detail and fetch both 404.
        assert!(!list_ids(&cast, Some(&cast.outsider_tok)).await.contains(&id));
        assert!(!list_ids(&cast, None).await.contains(&id));
        assert!(get_presentation(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());
        assert!(fetch_presentation(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());
        // A super admin reaches it regardless of scope.
        assert!(list_ids(&cast, Some(&cast.super_tok)).await.contains(&id));
    }
}
