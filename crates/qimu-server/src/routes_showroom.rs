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

// ---------------- attachments / showroom / assemblies ----------------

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

#[derive(Deserialize)]
pub(crate) struct ShowroomReq {
    title: String,
    intro: Option<String>,
    source_index_id: Option<String>,
    /// Canonical anchor (line SR1-a): the module index being
    /// published, when the push comes from a canonical index.
    /// Wins over `source_index_id` when both are sent; the
    /// item then anchors on the module index + its pin board
    /// and no legacy pins are written.
    canon_index_id: Option<String>,
    /// The module-index commit to freeze the canonical
    /// anchor at. Absent = the index's main-branch head at
    /// submit time.
    canon_commit_id: Option<String>,
    published_tag_id: Option<String>,
    /// The push summary's confirmed resolution: one version id
    /// per entry of the published tag's commit, in entry order —
    /// exactly the set the submitter saw and confirmed. The item
    /// is pinned to these versions (publish pins), so the formal
    /// version never drifts from the confirmed set. Absent from
    /// older clients: the server then captures the resolution at
    /// submit time instead.
    pinned_versions: Option<Vec<String>>,
    /// Showroom folder to file the item under (folders of scope
    /// `showroom`), chosen in the publish dialog.
    folder_id: Option<String>,
    /// The folder NAME the content lived under on the
    /// submitter's side (relay-model filing, user ruling
    /// 2026-12-04): with no folder id pointed at, the item
    /// files under the showroom folder of this name on this
    /// server; an unmatched name leaves it in 「未分类」.
    folder_name: Option<String>,
    /// Publication scope (§7.8): `org_public` | `parent_org` |
    /// `dept_sub` | `dept` | `private` | `group:<custom_group_id>`.
    /// Absent (older clients) keeps the historical org_public.
    scope: Option<String>,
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

pub(crate) async fn submit_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ShowroomReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Canonical anchor (line SR1-a): resolve and validate the
    // module index + the commit to freeze BEFORE the legacy
    // path runs; a request carrying one publishes through the
    // canonical pin board and never touches the legacy pins.
    // The capability check runs outside the store lock, like
    // the legacy source-group check below (need_cap locks the
    // store itself).
    let canon_anchor: Option<(String, String)> = match req
        .canon_index_id
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        Some(index_id) => {
            let (group_id, commit_id) = {
                let store = st.store.lock().unwrap();
                let index = store
                    .get_module_index(index_id)
                    .map_err(bad)?
                    .ok_or_else(not_found)?;
                let commit_id = match req.canon_commit_id.as_deref().filter(|s| !s.is_empty()) {
                    Some(cid) => {
                        let commit = store
                            .get_module_index_commit(cid)
                            .map_err(bad)?
                            .ok_or_else(not_found)?;
                        if commit.index_id != index.id {
                            return Err(bad("推送的提交不属于该索引".to_string()));
                        }
                        commit.id
                    }
                    None => store
                        .get_module_index_branch_head(index_id, "main")
                        .map_err(bad)?
                        .ok_or_else(|| {
                            bad("请先在索引中提交内容，再推送到演示厅".to_string())
                        })?,
                };
                (index.group_id, commit_id)
            };
            need_cap(&st, &user, &group_id, "publish")?;
            Some((index_id.to_string(), commit_id))
        }
        None => None,
    };
    let legacy_source = if canon_anchor.is_some() {
        None
    } else {
        req.source_index_id.as_deref()
    };
    let source_group = match legacy_source {
        Some(id) => {
            let store = st.store.lock().unwrap();
            Some(store.get_index(id).map_err(|_| not_found())?.group_id)
        }
        None => None,
    };
    if let Some(group_id) = &source_group {
        need_cap(&st, &user, group_id, "publish")?;
    }
    let mut store = st.store.lock().unwrap();
    let commit_id = match legacy_source {
        Some(iid) => {
            showroom_source_commit(&store, iid, req.published_tag_id.as_deref()).map_err(bad)?
        }
        None => String::new(),
    };
    // Publish pins for the new item (unified content model F):
    // the confirmed version set of the push summary. Supplied
    // pins are validated against the tag commit exactly the way
    // the submission-package builder validates them — count,
    // rendition ownership, formally published status — plus
    // equality with the resolution the summary displayed (pin
    // audit N2: the shape checks alone cannot catch a same-shape
    // swap), and a mismatch rejects the push as a stale summary
    // rather than pinning something the submitter never saw.
    // Absent pins (older clients) are captured at submit time
    // under the same published-status caliber: a resolution
    // landing on a draft is never pinned.
    let pins: Vec<String> = if commit_id.is_empty() {
        Vec::new()
    } else {
        let commit = store.get_commit(&commit_id).map_err(bad)?;
        match &req.pinned_versions {
            Some(supplied) => {
                if supplied.len() != commit.entries.len() {
                    return Err(bad("推送摘要已过期，请重新读取后再提交"));
                }
                for (e, vid) in commit.entries.iter().zip(supplied.iter()) {
                    let v = store.get_version(vid).map_err(bad)?;
                    if v.rendition_id != e.rendition_id.0 {
                        return Err(bad("推送摘要与发布版本不匹配，请重新读取后再提交"));
                    }
                    if v.status != "normal" {
                        return Err(bad("推送摘要中的内容块版本已失效，请重新发布后再提交"));
                    }
                    // Equality with the resolution the summary
                    // displayed: a locked entry pins its locked
                    // version, a follow-latest entry pins the
                    // version it resolves to at this moment — the
                    // mirror of the landing transaction's
                    // follow-latest equality check. Anything else
                    // is a summary the submitter never confirmed.
                    let expected = match &e.policy {
                        EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                        EntryPolicy::FollowLatest => store
                            .resolve_entry_version(e)
                            .map_err(bad)?
                            .map(|rv| rv.id),
                    };
                    if expected.as_deref() != Some(vid.as_str()) {
                        return Err(bad("推送摘要已过期，请重新读取后再提交"));
                    }
                }
                supplied.clone()
            }
            None => commit
                .entries
                .iter()
                .map(|e| {
                    // Same caliber as the supplied path: the
                    // submit-time capture pins only formally
                    // published (normal) versions. The bare
                    // resolution can land on a draft (a
                    // follow-latest entry whose newest version is
                    // still a draft); pinning it would make an
                    // unreviewed draft the item's formal version.
                    let v = store
                        .resolve_entry_version(e)
                        .map_err(bad)?
                        .ok_or_else(|| bad("内容块尚无已发布版本，请先发布后再推送"))?;
                    if v.status != "normal" {
                        return Err(bad("内容块的最新版本仍是草稿，请先发布后再推送"));
                    }
                    Ok(v.id)
                })
                .collect::<Result<Vec<String>, _>>()?,
        }
    };
    // Target folder and publication scope are the publish dialog's two
    // choices; both are validated here rather than trusted, because
    // either one silently mis-set publishes to the wrong place or the
    // wrong audience.
    // Relay-model filing (user ruling 2026-12-04): a
    // pointed id wins; otherwise the carried folder name
    // resolves against this server's showroom tree.
    let resolved_folder = match req.folder_name.as_deref() {
        Some(n) if !n.trim().is_empty() => {
            store.folder_id_by_name("showroom", n).map_err(bad)?
        }
        _ => None,
    };
    let folder_id = match req.folder_id.as_deref() {
        Some(f) if !f.is_empty() => {
            if !store.showroom_folder_ok(f).map_err(bad)? {
                return Err(bad("目标文件夹不存在（须为演示厅目录）".to_string()));
            }
            Some(f)
        }
        _ => resolved_folder.as_deref(),
    };
    let scope = store
        .validate_showroom_scope(
            req.scope
                .as_deref()
                .unwrap_or(qimu_core::store::SCOPE_ORG_PUBLIC),
            &user.id,
        )
        .map_err(bad)?;
    // Two-gate chain (relay-model DESIGN §2.3): the scope
    // and the submitter decide which gate the item enters
    // at — the department gate, or straight to the admin
    // queue when no department gate applies.
    let initial_state = store
        .review_initial_state(&scope, &user)
        .map_err(bad)?;
    let rec = match &canon_anchor {
        Some((index_id, canon_commit_id)) => {
            let rec = store
                .insert_showroom_canonical(
                    &req.title,
                    req.intro.as_deref().unwrap_or(""),
                    index_id,
                    canon_commit_id,
                    &user.id,
                    &initial_state,
                    folder_id,
                    &scope,
                )
                .map_err(bad)?;
            // The canonical publish freeze: the index's pin
            // board now holds this commit's resolved versions
            // (the same board the #20.1.3 published face
            // reads). No legacy showroom_pins are written for
            // a canon-anchored item — the board IS its pins.
            store
                .set_module_index_pins(index_id, canon_commit_id)
                .map_err(bad)?;
            rec
        }
        None => {
            let rec = store
                .insert_showroom(
                    &req.title,
                    req.intro.as_deref().unwrap_or(""),
                    req.source_index_id.as_deref(),
                    (!commit_id.is_empty()).then_some(commit_id.as_str()),
                    &user.id,
                    &initial_state,
                    folder_id,
                    &scope,
                )
                .map_err(bad)?;
            if !pins.is_empty() {
                store.set_showroom_pins(&rec.id, &commit_id, &pins).map_err(bad)?;
            }
            rec
        }
    };
    // Message center: a reference-style submission also
    // enters the approval queue — notify the gate's
    // reviewer set. Best-effort.
    if initial_state == "pending_dept" {
        store.notify_dept_reviewers(
            &user.id,
            "pending_review",
            "新的演示待部门审核",
            &format!(
                "{} 提交了《{}》，等待本部门审核。",
                user.display_name, req.title
            ),
            "showroom",
            &rec.id,
        );
    } else {
        store.notify_supers(
            "pending_review",
            "新的演示待审批",
            &format!("{} 提交了《{}》，等待审批。", user.display_name, req.title),
            "showroom",
            &rec.id,
        );
    }
    let mut value = serde_json::to_value(&rec).unwrap_or(Value::Null);
    value = payload_with_names(&store, "showroom", &rec.id, value);
    value["submitted_by"] = json!(user.display_name);
    value["submitted_by_id"] = json!(user.id);
    Ok(Json(value))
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
    // global content-language preference head and `top` its
    // fallback pick — the same parameter pair the snapshot
    // door takes. A caller naming neither (an older client)
    // gets the raw pinned rows, byte-identical to before.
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
            let entries = showroom_commit(&st, &item)
                .map(|commit| match present {
                    Some((lang, top)) => {
                        resolved_entries_showroom_present(&st, &item, &commit, (lang, top))
                    }
                    None => resolved_entries_showroom(&st, &item, &commit),
                })
                .unwrap_or_default();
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

pub(crate) async fn review_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReviewReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let note = req.note.as_deref().unwrap_or("");
    // The review door speaks exactly two states (audit L2).
    if !matches!(req.state.as_str(), "live" | "rejected") {
        return Err(bad(format!("未知的审核状态：{}", req.state)));
    }
    if req.state == "rejected" && note.trim().is_empty() {
        return Err(bad("驳回必须填写理由（会原样回到提交人）"));
    }
    let store = st.store.lock().unwrap();
    // The prior state decides who may decide AND what the
    // decision means (relay-model DESIGN §2.3): a pending
    // row waits at one of the two chain gates; a live row
    // makes this call a takedown （下线）, super only, with
    // its historical semantics. The row's submitted_by is
    // the owner's user id (the submit face stores it; only
    // its JSON rendering swaps in the display name).
    let prior = store
        .get_showroom_any(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // The decision-moment version snapshot for the review
    // trail: the item's pinned version set, exactly what
    // the reviewer saw. A canon-anchored item's pin set is
    // the index's canonical pin board (line SR1-a).
    let versions_json = match &prior.canon_index_id {
        Some(index_id) => serde_json::to_string(
            &store
                .list_module_index_pins(index_id)
                .map_err(bad)?
                .map(|set| {
                    set.pins
                        .iter()
                        .map(|pin| pin.version_id.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        )
        .unwrap_or_else(|_| "[]".to_string()),
        None => serde_json::to_string(&store.showroom_pins(&id).map_err(bad)?)
            .unwrap_or_else(|_| "[]".to_string()),
    };
    let make_event = |gate: &str, decision: &str, note: &str| ReviewEvent {
        id: qimu_core::auth::new_id("rev"),
        subject_kind: "showroom".to_string(),
        subject_id: id.clone(),
        gate: gate.to_string(),
        actor_id: user.id.clone(),
        actor_name: user.display_name.clone(),
        decision: decision.to_string(),
        note: note.to_string(),
        scope: prior.scope.clone(),
        versions_json: versions_json.clone(),
        at_ms: qimu_core::auth::now_ms(),
    };
    // Notifications are best-effort: the decision they
    // describe has already committed when they run.
    match prior.state.as_str() {
        "pending_dept" => {
            // Gate one: a head of the submitter's
            // department subtree (a super may also act —
            // the same operational fallback as the
            // submission door).
            let allowed = user.role == "super"
                || store
                    .can_review_dept_gate(&user, &prior.submitted_by)
                    .map_err(bad)?;
            if !allowed {
                return Err(forbidden());
            }
            if req.state == "rejected" {
                // The stamp stores the reviewer's user id
                // (DESIGN §2.4); list faces resolve it back.
                store
                    .review_showroom(&id, "rejected", note, &user.id)
                    .map_err(bad)?;
                store
                    .insert_review_event(&make_event("dept", "rejected", note))
                    .map_err(bad)?;
                let _ = store.notify_user(
                    &prior.submitted_by,
                    "rejected",
                    "演示申请被驳回",
                    &format!("《{}》未通过审批。驳回理由：{note}", prior.title),
                    "showroom",
                    &id,
                );
            } else if scope_review_tier(&prior.scope) == "dept" {
                // Department scope: gate one is the whole
                // chain — approval publishes.
                store
                    .review_showroom(&id, "live", note, &user.id)
                    .map_err(bad)?;
                store
                    .insert_review_event(&make_event("dept", "approved", note))
                    .map_err(bad)?;
                let _ = store.notify_user(
                    &prior.submitted_by,
                    "approved",
                    "演示已通过并发布",
                    &format!("《{}》已通过审批并发布。", prior.title),
                    "showroom",
                    &id,
                );
            } else {
                // Org / legacy scope: gate one passes the
                // item on to the admin gate. The row's
                // single-slot stamp stays untouched — gate
                // one is not its final decision.
                store.advance_showroom_dept_gate(&id).map_err(bad)?;
                store
                    .insert_review_event(&make_event("dept", "approved", note))
                    .map_err(bad)?;
                store.notify_supers(
                    "pending_review",
                    "演示已过部门审核，待管理员发布",
                    &format!("《{}》已通过部门审核，等待管理员发布。", prior.title),
                    "showroom",
                    &id,
                );
                return Ok(Json(json!({ "ok": true, "stage": "pending_admin" })));
            }
        }
        "pending_admin" => {
            // Gate two — the historical single super gate,
            // unchanged.
            if user.role != "super" {
                return Err(forbidden());
            }
            store
                .review_showroom(&id, &req.state, note, &user.id)
                .map_err(bad)?;
            store
                .insert_review_event(&make_event(
                    "admin",
                    if req.state == "live" {
                        "approved"
                    } else {
                        "rejected"
                    },
                    note,
                ))
                .map_err(bad)?;
            if req.state == "live" {
                let _ = store.notify_user(
                    &prior.submitted_by,
                    "approved",
                    "演示已通过并发布",
                    &format!("《{}》已通过审批并发布。", prior.title),
                    "showroom",
                    &id,
                );
            } else {
                let _ = store.notify_user(
                    &prior.submitted_by,
                    "rejected",
                    "演示申请被驳回",
                    &format!("《{}》未通过审批。驳回理由：{note}", prior.title),
                    "showroom",
                    &id,
                );
            }
        }
        "live" if req.state == "rejected" => {
            // Takedown: super only, historical semantics.
            if user.role != "super" {
                return Err(forbidden());
            }
            store
                .review_showroom(&id, "rejected", note, &user.id)
                .map_err(bad)?;
            store
                .insert_review_event(&make_event("admin", "withdrawn", note))
                .map_err(bad)?;
            let _ = store.notify_user(
                &prior.submitted_by,
                "offline",
                "演示已被下线",
                &format!("《{}》已被下线。下线理由：{note}", prior.title),
                "showroom",
                &id,
            );
        }
        _ => return Err(bad("该演示不在可审核状态")),
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod publish_scope_route_tests {
    //! Line SR3-c's end-to-end evidence: a canonical index
    //! published with a scope chosen at publish time (user
    //! ruling 2026-12-06 11:03) enters the standing two-gate
    //! review chain, stays invisible while it waits — even to
    //! ordinary members inside the chosen scope — and after
    //! approval is visible inside the scope and nowhere
    //! outside it, across the list read and the export door
    //! alike. The fixture's canonical content is built
    //! through the core's own model doors (module → draft →
    //! formal → index → commit), the same objects the
    //! canonical faces and the review face present.
    use super::*;
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;
    use qimu_core::store::Store;

    struct Cast {
        st: St,
        super_tok: String,
        head_tok: String,
        member_tok: String,
        peer_tok: String,
        outsider_tok: String,
        index_id: String,
        formal_id: String,
    }

    /// One group, two departments. memberA (dept A, publish
    /// grant on the group) owns the canonical content; headA
    /// heads dept A; peerA2 sits in dept A with NO grants, so
    /// the scope alone decides what they see; memberB sits in
    /// dept B, likewise grant-free.
    fn fixture(tag: &str) -> Cast {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-publish-{tag}-{}",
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

        // The canonical content: one module, one formal
        // version carrying one zh page (the commit validation
        // requires the entry's language to exist as a group
        // in the referenced version), one index entry pinned
        // latest.
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                b"sr3c-fixture-page",
                "fp-fixture-1",
                "页一",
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
        store
            .commit_module_index_entries(&index.id, "main", "membera", "c1", &[entry])
            .unwrap();

        let (super_tok, _) = store.login("root", "test-password").unwrap();
        let (head_tok, _) = store.login("heada", "test-password").unwrap();
        let (member_tok, _) = store.login("membera", "test-password").unwrap();
        let (peer_tok, _) = store.login("peera", "test-password").unwrap();
        let (outsider_tok, _) = store.login("memberb", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            translate_jobs: std::sync::Mutex::new(std::collections::HashMap::new()),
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
            member_tok,
            peer_tok,
            outsider_tok,
            index_id: index.id,
            formal_id: formal.id,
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

    /// The string field of a payload object (the server
    /// crate has no shared `s` reader; the tests keep their
    /// own, like the client keeps its).
    fn s(v: &Value, key: &str) -> String {
        v.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    async fn submit(cast: &Cast, scope: &str) -> Value {
        let Json(value) = submit_showroom(
            State(cast.st.clone()),
            headers(&cast.member_tok),
            Json(ShowroomReq {
                title: "发布演示".to_string(),
                intro: None,
                source_index_id: None,
                canon_index_id: Some(cast.index_id.clone()),
                canon_commit_id: None,
                published_tag_id: None,
                pinned_versions: None,
                folder_id: None,
                folder_name: None,
                scope: Some(scope.to_string()),
            }),
        )
        .await
        .unwrap();
        value
    }

    async fn list_ids(cast: &Cast, token: Option<&str>, state: Option<&str>) -> Vec<String> {
        let mut q: HashMap<String, String> = HashMap::new();
        if let Some(state) = state {
            q.insert("state".to_string(), state.to_string());
        }
        let hdrs = token.map(headers).unwrap_or_default();
        let Json(value) = list_showroom(State(cast.st.clone()), hdrs, Query(q))
            .await
            .unwrap();
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| s(it, "id"))
            .collect()
    }

    async fn list_item(cast: &Cast, token: &str, state: &str, id: &str) -> Value {
        let mut q: HashMap<String, String> = HashMap::new();
        q.insert("state".to_string(), state.to_string());
        let Json(value) = list_showroom(
            State(cast.st.clone()),
            headers(token),
            Query(q),
        )
        .await
        .unwrap();
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| s(it, "id") == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    async fn review(cast: &Cast, token: &str, id: &str, state: &str, note: &str) -> Api<Value> {
        review_showroom(
            State(cast.st.clone()),
            headers(token),
            Path(id.to_string()),
            Json(ReviewReq {
                state: state.to_string(),
                note: Some(note.to_string()),
            }),
        )
        .await
    }

    #[tokio::test]
    async fn dept_scope_publish_waits_at_the_dept_gate_then_reaches_only_the_department() {
        let cast = fixture("dept");
        let item = submit(&cast, "dept").await;
        let id = s(&item, "id");
        // A dept tier enters at the department gate.
        assert_eq!(item["state"], "pending_dept");
        assert_eq!(item["canon_index_id"], cast.index_id.as_str());

        // Waiting means invisible: not to the scope's own
        // ordinary members, not to outsiders, not to guests —
        // on the live list every audience reads.
        for token in [&cast.peer_tok, &cast.outsider_tok] {
            assert!(
                !list_ids(&cast, Some(token), Some("live")).await.contains(&id),
                "pending item leaked into a live list"
            );
        }
        assert!(!list_ids(&cast, None, Some("live")).await.contains(&id));
        // The responsible head's queue holds it; an outsider
        // cannot decide it.
        assert!(list_ids(&cast, Some(&cast.head_tok), Some("pending"))
            .await
            .contains(&id));
        assert!(review(&cast, &cast.outsider_tok, &id, "live", "").await.is_err());

        // The dept gate is the chain's end for a dept tier.
        review(&cast, &cast.head_tok, &id, "live", "").await.unwrap();
        let seen = list_item(&cast, &cast.peer_tok, "live", &id).await;
        assert_eq!(seen["state"], "live");
        // The in-scope read presents the canonical entries —
        // the same resolution the review face renders.
        assert_eq!(seen["canon_entries"][0]["version_id"], cast.formal_id.as_str());
        assert!(list_ids(&cast, Some(&cast.peer_tok), Some("live"))
            .await
            .contains(&id));
        // Outside the scope it stays invisible, on the list
        // and at the export door alike; guests never see a
        // department-scoped item.
        assert!(!list_ids(&cast, Some(&cast.outsider_tok), Some("live"))
            .await
            .contains(&id));
        assert!(!list_ids(&cast, None, Some("live")).await.contains(&id));
        let req: crate::routes_index::ExportReq =
            serde_json::from_value(json!({ "kind": "personal", "include_notes": false }))
                .unwrap();
        assert!(crate::routes_social::export_showroom(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path(id.clone()),
            Json(req),
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn org_scope_publish_crosses_both_gates_before_anyone_sees_it() {
        let cast = fixture("org");
        let item = submit(&cast, "org_public").await;
        let id = s(&item, "id");
        assert_eq!(item["state"], "pending_dept");

        // The department gate alone does not publish an
        // org-wide item: after the head approves, it waits at
        // the admin gate and no live list holds it yet.
        review(&cast, &cast.head_tok, &id, "live", "").await.unwrap();
        for token in [&cast.peer_tok, &cast.outsider_tok, &cast.member_tok] {
            assert!(
                !list_ids(&cast, Some(token), Some("live")).await.contains(&id),
                "org item went live after only the dept gate"
            );
        }
        assert!(list_ids(&cast, Some(&cast.super_tok), Some("pending"))
            .await
            .contains(&id));

        // The admin gate publishes it — to the whole
        // organization, guests included (org_public is the
        // guest-visible tier).
        review(&cast, &cast.super_tok, &id, "live", "").await.unwrap();
        assert!(list_ids(&cast, Some(&cast.outsider_tok), Some("live"))
            .await
            .contains(&id));
        assert!(list_ids(&cast, None, Some("live")).await.contains(&id));
    }

    #[tokio::test]
    async fn rejected_publish_stays_with_the_submitter_and_the_reviewer() {
        let cast = fixture("reject");
        let item = submit(&cast, "dept").await;
        let id = s(&item, "id");
        review(&cast, &cast.head_tok, &id, "rejected", "内容需补充")
            .await
            .unwrap();
        // A rejected item is not public stock: an in-scope
        // peer's full list does not hold it, while the
        // submitter and the deciding head keep it in theirs.
        assert!(!list_ids(&cast, Some(&cast.peer_tok), None)
            .await
            .contains(&id));
        assert!(list_ids(&cast, Some(&cast.member_tok), None)
            .await
            .contains(&id));
        assert!(list_ids(&cast, Some(&cast.head_tok), None)
            .await
            .contains(&id));
    }
}

