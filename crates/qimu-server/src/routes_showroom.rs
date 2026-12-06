use super::*;

/// Attach the per-language name map (lang-names line B) to an
/// object payload: when the object carries names in other
/// languages (`Store::object_names_map` non-empty), the map
/// rides as a `names` key inside the object's own JSON object,
/// next to its base name. An empty map adds no key.
pub(crate) fn payload_with_names(store: &Store, kind: &str, id: &str, mut v: Value) -> Value {
    if let Ok(map) = store.object_names_map(kind, id) {
        if !map.is_empty() {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("names".to_string(), Value::Object(map));
            }
        }
    }
    v
}

/// An entry row's `unit_name` in the face's presented
/// language (lang-names line B): the unit's name in `lang`
/// via `Store::object_name`, falling back to the unit's base
/// name when no name exists for that language. `lang = None`
/// lets core fall back to the first-priority language, then
/// the base column.
pub(crate) fn presented_unit_name(
    store: &Store,
    unit: &Option<UnitRec>,
    lang: Option<&str>,
) -> Option<String> {
    unit.as_ref().map(|u| {
        store
            .object_name("unit", &u.id, lang)
            .ok()
            .flatten()
            .unwrap_or_else(|| u.name.clone())
    })
}

// ---------------- attachments / showroom ----------------

#[derive(Deserialize)]
pub(crate) struct AttachmentReq {
    parent_type: String,
    parent_id: String,
    filename: String,
    data_base64: String,
}

/// Attachment parent ACL (audit M3): an attachment inherits its
/// parent object's visibility. unit/index parents resolve to
/// their group; a showroom parent resolves through the item
/// access rule. Unknown parent types and invisible parents both
/// answer 404 — attachments never widen access to their parent.
pub(crate) fn attachment_parent_check(
    st: &St,
    user: &UserRec,
    parent_type: &str,
    parent_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    match parent_type {
        "unit" => {
            let unit = store.get_unit(parent_id).map_err(|_| not_found())?;
            if !store.unit_access(user, &unit).map_err(bad)? {
                return Err(not_found());
            }
        }
        "index" => {
            let index = store.get_index(parent_id).map_err(|_| not_found())?;
            if !store.index_access(user, &index).map_err(bad)? {
                return Err(not_found());
            }
        }
        "showroom" => {
            let item = store
                .get_showroom(parent_id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.showroom_item_access(user, &item).map_err(bad)? {
                return Err(not_found());
            }
        }
        _ => return Err(bad(format!("未知附件父对象类型：{parent_type}"))),
    }
    Ok(())
}

pub(crate) async fn add_attachment(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AttachmentReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    attachment_parent_check(&st, &user, &req.parent_type, &req.parent_id)?;
    let bytes = b64d(&req.data_base64)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .insert_attachment(
            &req.parent_type,
            &req.parent_id,
            &req.filename,
            &bytes,
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!(rec)))
}

pub(crate) async fn list_attachments(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let parent = q.get("parent_id").cloned().unwrap_or_default();
    let rows = {
        let store = st.store.lock().unwrap();
        store.list_attachments(&parent).map_err(bad)?
    };
    // The list door names only a parent id; the parent type
    // rides on the rows themselves. An empty list leaks nothing
    // and needs no check; a non-empty one must pass the parent
    // ACL before any row is served (audit M3).
    if let Some(first) = rows.first() {
        attachment_parent_check(&st, &user, &first.parent_type, &first.parent_id)?;
    }
    Ok(Json(json!({ "attachments": rows })))
}

pub(crate) async fn download_attachment(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let rec = {
        let store = st.store.lock().unwrap();
        store.get_attachment(&id).map_err(|_| not_found())?
    };
    attachment_parent_check(&st, &user, &rec.parent_type, &rec.parent_id)?;
    let store = st.store.lock().unwrap();
    let bytes = store.file_get(&rec.hash).map_err(bad)?;
    Ok(Json(json!({
        "filename": rec.filename,
        "data_base64": b64e(&bytes),
    })))
}


pub(crate) fn showroom_source_commit(
    store: &Store,
    index_id: &str,
    published_tag_id: Option<&str>,
) -> SResult<String> {
    let tag = match published_tag_id {
        Some(tag_id) => store
            .list_tags(index_id)?
            .into_iter()
            .find(|tag| tag.id == tag_id)
            .ok_or("发布版本不存在或不属于该索引")?,
        None => latest_published_tag(store, index_id, "main")?
            .ok_or("请先发布索引版本，再推送到演示厅")?,
    };
    if tag.branch != "main" {
        return Err("只能推送主分支的发布版本".into());
    }
    Ok(store.get_commit(&tag.commit_id)?.id)
}

#[derive(Deserialize)]
pub(crate) struct ShowroomFolderReq {
    /// Empty / null clears the assignment ("未分类").
    folder_id: Option<String>,
}

/// POST /v1/showroom/:id/folder — re-file an item in the showroom
/// folder tree. The plaza groups by this column, so it is shared state,
/// not a local view preference: only the submitter or a super admin may
/// move an item. Other callers get a 403 and keep their local
/// assignment instead of moving the item for everyone.
pub(crate) async fn set_showroom_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ShowroomFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let item = store
        .get_showroom_any(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if user.role != "super" && item.submitted_by != user.id {
        return Err(bad("只有提交人或管理员可以调整演示条目所在文件夹".to_string()));
    }
    store
        .set_showroom_folder(&id, req.folder_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn list_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    // Anonymous-readable (user ruling 2026-11-23): guests only
    // ever see published (live) items; the own-submissions widening
    // for non-super users applies to authenticated users only.
    let user = auth_opt(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Two-gate chain (relay-model DESIGN §2.3): `pending` on
    // the wire names the CALLER's queue — the admin gate
    // (pending_admin) for a super admin, the department
    // gate (pending_dept) for a department head. Members
    // keep the word unmapped; the access filter below
    // limits them to their own rows either way.
    let state_owned: Option<String> =
        match (q.get("state").map(|s| s.as_str()), user.as_ref()) {
            (Some("pending"), Some(u)) if u.role == "super" => {
                Some("pending_admin".to_string())
            }
            (Some("pending"), Some(u)) if u.role == "dept_admin" => {
                Some("pending_dept".to_string())
            }
            (s, _) => s.map(|x| x.to_string()),
        };
    let state = state_owned.as_deref();
    let mut items = store.list_showroom(state).map_err(bad)?;
    match &user {
        None => items.retain(|item| store.guest_item_visible(item)),
        Some(u) if u.role != "super" => {
            // Department-gate queue + handled records for a
            // head: their gate's pending rows and the rows
            // carrying their decisions stay visible even
            // where the scope-derived access would not
            // reach them — the head reviews FOR the
            // department; the scope filter guards wall
            // consumption, not the review queue.
            let decided: std::collections::HashSet<String> =
                if u.role == "dept_admin" {
                    store
                        .decided_subject_ids(&u.id, "showroom")
                        .unwrap_or_default()
                } else {
                    Default::default()
                };
            items.retain(|item| {
                store.showroom_item_access(u, item).unwrap_or(false)
                    || (u.role == "dept_admin"
                        && ((item.state == "pending_dept"
                            && store
                                .can_review_dept_gate(u, &item.submitted_by)
                                .unwrap_or(false))
                            || decided.contains(&item.id)))
            });
        }
        _ => {}
    }
    // Wire presentation of the submitter: rows store the stable
    // user id in submitted_by (ownership checks compare ids);
    // clients keep seeing the display name, with the id alongside
    // as submitted_by_id. Legacy rows stamped with a display name
    // resolve to no id and pass through unchanged.
    let submitter_names: std::collections::HashMap<String, String> = store
        .list_users()
        .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
        .unwrap_or_default();
    drop(store);
    // The list face's language presentation (wall
    // language-follow fix point 3): `lang` names the caller's
    // global content-language preference head — it steers
    // the canonical entries' presentation below (the legacy
    // pinned-rows presentation it once drove was retired
    // with the pin stack, line R6).
    let present = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .map(|lang| {
            (
                lang,
                q.get("top")
                    .map(|s| s.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(lang),
            )
        });
    let items = items
        .into_iter()
        .map(|item| {
            // Legacy-anchored items no longer resolve entries
            // here (line R6): the legacy resolution chain was
            // retired with the pin stack, so a legacy row
            // presents an empty entry list; canonical items
            // present through `canon_entries` below.
            let entries: Vec<Value> = Vec::new();
            let mut value = serde_json::to_value(&item).unwrap_or(Value::Null);
            {
                let store = st.store.lock().unwrap();
                value = payload_with_names(&store, "showroom", &item.id, value);
            }
            value["submitted_by_id"] = json!(item.submitted_by.clone());
            if let Some(name) = submitter_names.get(&item.submitted_by) {
                value["submitted_by"] = json!(name);
            }
            // Same id→name presentation for the reviewer
            // stamp (chain rows store the reviewer's id).
            if let Some(name) = submitter_names.get(&item.reviewed_by) {
                value["reviewed_by"] = json!(name);
            }
            value["resolved_entries"] = json!(entries);
            // Canonical anchor (line SR1-a): a canon-anchored
            // item presents through the index's pin board +
            // unified resolution chain — the same read the
            // #20.1.3 published face serves, in the caller's
            // presented language when one was named (the
            // chain's own base-language order covers the
            // fallback, so the legacy `top` parameter has no
            // canonical counterpart). Legacy items carry no
            // `canon_entries` key at all.
            if let Some(canon_index_id) = &item.canon_index_id {
                let store = st.store.lock().unwrap();
                if let Ok(canon_entries) = store.read_showroom_canon_entries(
                    canon_index_id,
                    item.canon_commit_id.as_deref(),
                    present.map(|(lang, _)| lang),
                ) {
                    value["canon_entries"] = json!(canon_entries);
                }
            }
            value
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
pub(crate) struct ReviewReq {
    pub(crate) state: String, // live | rejected
    /// Rejection reason (required when rejecting — the prototype
    /// sends it back to the submitter verbatim). Approvals may
    /// carry an optional note too.
    pub(crate) note: Option<String>,
}
