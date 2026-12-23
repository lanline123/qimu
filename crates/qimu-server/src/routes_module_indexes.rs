use super::*;
use qimu_core::module_model::ModuleIndexEntry;

#[derive(Deserialize)]
pub(crate) struct ModuleIndexCreateReq {
    name: String,
    group_id: String,
    #[serde(default)]
    folder_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexUpdateReq {
    name: String,
    #[serde(default)]
    folder_id: String,
    /// The index's wall note (line DF4, gap G4). Defaults to
    /// empty like the folder: callers send the index's full
    /// current record with the one field they mean to change.
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexBranchReq {
    name: String,
    // Value, not String: a non-string is refused explicitly
    // by name below instead of a generic deserialization
    // rejection (the local dispatch validates identically).
    #[serde(default)]
    from_branch: Option<Value>,
    #[serde(default)]
    from_commit: Option<Value>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexPinReq {
    #[serde(default)]
    tag: Option<Value>,
    commit_id: String,
    /// Publish strategy tier chosen with this publish
    /// (line B2): `latest` / `reviewed` / `frozen`. Absent
    /// leaves the index's stored policy untouched (absent
    /// policy = the default tier, the standing behaviour);
    /// an unknown spelling is refused by name.
    #[serde(default)]
    publish_strategy: Option<Value>,
}

/// An optional string field, validated explicitly: absent or
/// null is `None`, a string is `Some`, anything else is an
/// error naming the field.
fn optional_string_field(
    value: &Option<Value>,
    field: &str,
) -> Result<Option<String>, (StatusCode, Json<Value>)> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(bad(format!("{field} 必须是字符串"))),
    }
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexCommitReq {
    #[serde(default)]
    message: String,
    entries: Vec<ModuleIndexEntry>,
    /// Caller's display language for resolved reads of the new
    /// commit (ruling 2026-12-06 00:09); a `language` query value
    /// takes precedence when both are present.
    #[serde(default)]
    language: Option<String>,
}

fn module_index_for_access(
    st: &St,
    user: &UserRec,
    index_id: &str,
    capability: &str,
) -> Result<qimu_core::module_model::ModuleIndex, (StatusCode, Json<Value>)> {
    let index = st.store.lock().unwrap()
        .get_module_index(index_id).map_err(bad)?.ok_or_else(not_found)?;
    if capability == "read" {
        if !st.store.lock().unwrap().can_see_group(user, &index.group_id).map_err(bad)? {
            return Err(forbidden());
        }
    } else {
        need_cap(st, user, &index.group_id, capability)?;
    }
    Ok(index)
}

pub(crate) async fn list_module_indexes_v2(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let mut indexes = Vec::new();
    for index in store.list_module_indexes().map_err(bad)? {
        if !index.group_id.is_empty() && store.can_see_group(&user, &index.group_id).map_err(bad)? {
            indexes.push(index);
        }
    }
    Ok(Json(json!({ "indexes": indexes })))
}

pub(crate) async fn create_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleIndexCreateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let index = st.store.lock().unwrap()
        .create_module_index_in_group(&req.name, &req.group_id, &req.folder_id)
        .map_err(bad)?;
    Ok(Json(json!({ "index": index })))
}

pub(crate) async fn get_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = module_index_for_access(&st, &user, &index_id, "read")?;
    let branches = st.store.lock().unwrap().list_module_index_branches(&index_id).map_err(bad)?;
    Ok(Json(json!({ "index": index, "branches": branches })))
}

pub(crate) async fn update_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexUpdateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    st.store.lock().unwrap()
        .update_module_index(&index_id, &req.name, &req.folder_id, &req.note).map_err(bad)?;
    let index = st.store.lock().unwrap().get_module_index(&index_id).map_err(bad)?.ok_or_else(not_found)?;
    Ok(Json(json!({ "index": index })))
}

pub(crate) async fn delete_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Soft delete behind the publish gate, like every other
    // index-level write on this face: the index moves into
    // the recycle bin and can be restored; only the purge
    // route below removes it for good (user ruling
    // 2026-12-21, superseding the DF4 hard-delete caliber).
    // The response shape is unchanged.
    module_index_for_access(&st, &user, &index_id, "publish")?;
    st.store.lock().unwrap()
        .delete_module_index(&index_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// The recycle bin's index rows on this face (ruling
/// 2026-12-21), filtered exactly as the live list above:
/// a row shows only when its group is non-empty and the
/// caller can see that group — the bin widens nothing.
pub(crate) async fn list_trashed_module_indexes_v2(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let mut indexes = Vec::new();
    for index in store.list_trashed_module_indexes().map_err(bad)? {
        if !index.group_id.is_empty() && store.can_see_group(&user, &index.group_id).map_err(bad)? {
            indexes.push(index);
        }
    }
    Ok(Json(json!({ "indexes": indexes })))
}

/// Gate a bin write (restore / purge) on the publish
/// capability of the binned row's group — the same gate
/// the delete that binned it took. The row is read from
/// the bin listing, not `get_module_index`: a binned
/// index no longer reads as a live one, and an id that
/// is not in the bin (live or missing alike) is a 404
/// here, so neither write can touch a live index.
fn trashed_module_index_for_access(
    st: &St,
    user: &UserRec,
    index_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let group_id = st.store.lock().unwrap()
        .list_trashed_module_indexes().map_err(bad)?
        .into_iter()
        .find(|index| index.id == index_id)
        .map(|index| index.group_id)
        .ok_or_else(not_found)?;
    need_cap(st, user, &group_id, "publish")
}

pub(crate) async fn restore_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    trashed_module_index_for_access(&st, &user, &index_id)?;
    st.store.lock().unwrap()
        .restore_module_index(&index_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn purge_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // The bin's manual purge (ruling 2026-12-21): no
    // automatic expiry, publish-gated like the delete.
    trashed_module_index_for_access(&st, &user, &index_id)?;
    st.store.lock().unwrap()
        .purge_module_index(&index_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn create_module_index_branch_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexBranchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let from_branch = optional_string_field(&req.from_branch, "from_branch")?;
    let from_commit = optional_string_field(&req.from_commit, "from_commit")?;
    if from_branch.is_some() && from_commit.is_some() {
        return Err(bad("from_commit 与 from_branch 不能同时提供"));
    }
    let store = st.store.lock().unwrap();
    if let Some(commit) = from_commit.as_deref() {
        store.fork_module_index_commit(&index_id, &req.name, commit).map_err(bad)?;
    } else {
        store.create_module_index_branch(&index_id, &req.name, from_branch.as_deref()).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn module_index_commit_graph_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let graph = st.store.lock().unwrap().module_index_commit_graph(&index_id).map_err(bad)?;
    Ok(Json(graph))
}

pub(crate) async fn list_module_index_branches_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let branches = st.store.lock().unwrap().list_module_index_branches(&index_id).map_err(bad)?;
    Ok(Json(json!({ "branches": branches })))
}

pub(crate) async fn get_module_index_branch_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path((index_id, branch)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String,String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let store = st.store.lock().unwrap();
    let branches = store.list_module_index_branches(&index_id).map_err(bad)?;
    if !branches.iter().any(|(name, _)| name == &branch) {
        return Err(not_found());
    }
    let head = store.get_module_index_branch_head(&index_id, &branch).map_err(bad)?;
    let Some(commit_id) = head else {
        return Ok(Json(json!({ "branch": branch, "head": null, "entries": [], "stored_entries": [] })));
    };
    let commit = store.get_module_index_commit(&commit_id).map_err(bad)?.ok_or_else(not_found)?;
    let entries = store.read_module_index_entries_resolved_for_language(&commit_id, query.get("language").map(String::as_str)).map_err(bad)?;
    // Stored truth rides along, as on the local face: the working
    // face reads policy labels and its commit base from the stored
    // entries and pairs them with the resolved rows by entry_id.
    let stored_entries = store.read_module_index_entries(&commit_id).map_err(bad)?;
    let mut result = json!({ "branch": branch, "head": commit, "entries": entries, "stored_entries": stored_entries });
    if query.get("wall").map(String::as_str) == Some("1") {
        if let Ok((pages, first)) = store.index_wall_counts(&entries) {
            result["page_count"] = json!(pages);
            result["first_page_count"] = json!(first);
        }
    }
    Ok(Json(result))
}

pub(crate) async fn list_module_index_commits_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path((index_id, branch)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let store = st.store.lock().unwrap();
    let branches = store.list_module_index_branches(&index_id).map_err(bad)?;
    if !branches.iter().any(|(name, _)| name == &branch) {
        return Err(not_found());
    }
    let commits = store.list_module_index_commits(&index_id, &branch).map_err(bad)?;
    Ok(Json(json!({ "commits": commits })))
}

pub(crate) async fn commit_module_index_branch_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path((index_id, branch)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String,String>>,
    Json(req): Json<ModuleIndexCommitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    for entry in &req.entries {
        let version = st.store.lock().unwrap()
            .get_module_version(&entry.version_id).map_err(bad)?.ok_or_else(not_found)?;
        module_for_access(&st, &user, &version.module_id, "read")?;
    }
    let commit_id = st.store.lock().unwrap()
        .commit_module_index_entries(&index_id, &branch, &user.display_name, &req.message, &req.entries)
        .map_err(bad)?;
    let store = st.store.lock().unwrap();
    let commit = store.get_module_index_commit(&commit_id).map_err(bad)?.ok_or_else(not_found)?;
    let requested_language = query.get("language").map(String::as_str).or(req.language.as_deref());
    let entries = store.read_module_index_entries_resolved_for_language(&commit_id, requested_language).map_err(bad)?;
    Ok(Json(json!({ "commit": commit, "entries": entries })))
}

/// Move entries between two indexes (or two branches of
/// one index) in ONE transaction: the server leg of the
/// cut-paste across lists, whose local dispatch twin calls
/// the same core door. Both heads are rewritten or
/// neither — the request carries both sides' expected
/// entry sets, and core refuses when either head moved
/// since the cut. Publish on BOTH indexes gates the
/// write (both heads change), and every entry either
/// side carries must name a version the caller can read,
/// like the branch commit above.
pub(crate) async fn move_index_entries_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<qimu_core::module_model::IndexMoveRequest>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &req.source, "publish")?;
    module_index_for_access(&st, &user, &req.target, "publish")?;
    for entry in req.source_before.iter().chain(req.target_before.iter()) {
        let version = st.store.lock().unwrap()
            .get_module_version(&entry.version_id).map_err(bad)?.ok_or_else(not_found)?;
        module_for_access(&st, &user, &version.module_id, "read")?;
    }
    let mut store = st.store.lock().unwrap();
    store.move_index_entries_atomic(&req, &user.display_name).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexMergeReq {
    #[serde(default)]
    expected_heads: Option<[Option<String>; 2]>,
    target_branch: String,
    source_branch: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    resolutions: Vec<qimu_core::module_model::IndexMergeResolution>,
}

/// The branch merge preview (line YU): the three-way plan
/// of merging the source branch into the target branch —
/// what settles automatically and what needs the user's
/// ruling. Read-only; the landing recomputes it inside
/// its transaction.
pub(crate) async fn plan_module_index_branch_merge_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let plan = st.store.lock().unwrap()
        .plan_module_index_branch_merge(&index_id, &req.target_branch, &req.source_branch)
        .map_err(bad)?;
    Ok(Json(json!({ "plan": plan })))
}

/// The branch merge landing (line YU): ONE new commit on
/// the target branch through the standing commit door, or
/// nothing at all — an unresolved conflict or a refused
/// commit rolls the whole merge back.
pub(crate) async fn merge_module_index_branches_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let outcome = st.store.lock().unwrap()
        .merge_module_index_branches_checked(
            &index_id,
            &req.target_branch,
            &req.source_branch,
            &user.display_name,
            &req.message,
            &req.resolutions,
            req.expected_heads,
        )
        .map_err(bad)?;
    Ok(Json(json!({ "outcome": outcome })))
}

pub(crate) async fn get_module_index_commit_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path((index_id, commit_id)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String,String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let store = st.store.lock().unwrap();
    let commit = store.get_module_index_commit(&commit_id).map_err(bad)?.ok_or_else(not_found)?;
    if commit.index_id != index_id { return Err(not_found()); }
    let entries = store.read_module_index_entries_resolved_for_language(&commit_id, query.get("language").map(String::as_str)).map_err(bad)?;
    Ok(Json(json!({ "commit": commit, "entries": entries })))
}

/// The two-commit comparison of one index (line YV): the
/// history face's 对比 read — core's read-only diff of the
/// two named commits' stored entry sets, aligned by the
/// entries' stable IDs. Both commits must belong to this
/// index, like the single-commit read above.
pub(crate) async fn compare_module_index_commits_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Query(query): Query<std::collections::HashMap<String,String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let from = query.get("from").cloned().unwrap_or_default();
    let to = query.get("to").cloned().unwrap_or_default();
    if from.is_empty() || to.is_empty() {
        return Err(bad("对比需要两个提交"));
    }
    let store = st.store.lock().unwrap();
    for commit_id in [&from, &to] {
        let commit = store.get_module_index_commit(commit_id).map_err(bad)?.ok_or_else(not_found)?;
        if commit.index_id != index_id { return Err(not_found()); }
    }
    let diff = store.diff_module_index_commits(&from, &to).map_err(bad)?;
    Ok(Json(json!({ "diff": diff })))
}

pub(crate) async fn manage_release_v2(State(st):State<St>,headers:HeaderMap,Path(id):Path<String>,Json(body):Json<Value>)->Api<Value>{
    let user=auth(&st,&headers)?;
    module_index_for_access(&st,&user,&id,"publish")?;
    st.store.lock().unwrap().manage_index_release(&id,&body).map_err(bad)?;
    Ok(Json(json!({"ok":true})))
}

pub(crate) async fn tag_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<Value>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let tag = st.store.lock().unwrap().tag_index_commit(
        &index_id, req["branch"].as_str(), req["commit_id"].as_str(), req["tag"].as_str(),
    ).map_err(bad)?;
    Ok(Json(json!(tag)))
}

pub(crate) async fn set_module_index_pins_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexPinReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let publish_strategy = optional_string_field(&req.publish_strategy, "publish_strategy")?;
    let strategy = match publish_strategy.as_deref() {
        Some(raw) => Some(
            qimu_core::module_model::PublishStrategy::parse(raw).map_err(bad)?,
        ),
        None => None,
    };
    let tag = optional_string_field(&req.tag, "tag")?;
    let mut store = st.store.lock().unwrap();
    let pin_set = store
        .publish_index_commit(&index_id, &req.commit_id, strategy, tag.as_deref())
        .map_err(bad)?;
    let publish_strategy = store.get_module_index_publish_strategy(&index_id).map_err(bad)?;
    Ok(Json(json!({ "pin_set": pin_set, "publish_strategy": publish_strategy.as_str() })))
}

pub(crate) async fn get_module_index_pins_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Query(query): Query<std::collections::HashMap<String,String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let store = st.store.lock().unwrap();
    let pin_set = store.list_module_index_pins(&index_id).map_err(bad)?;
    // The published face honours the publish strategy, the
    // same surface read the local dispatch serves: 始终最新
    // follows a newer formal at read time, 跟随审核版 stands
    // on the reviewed board, 完全冻结 presents it verbatim.
    let entries = store.read_module_index_pins_resolved_for_surface(&index_id, qimu_core::module_model::StrategySurface::Showroom, query.get("language").map(String::as_str)).map_err(bad)?;
    let publish_strategy = store.get_module_index_publish_strategy(&index_id).map_err(bad)?;
    Ok(Json(json!({ "pin_set": pin_set, "entries": entries, "publish_strategy": publish_strategy.as_str() })))
}

pub(crate) async fn clear_module_index_pins_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    st.store.lock().unwrap().clear_module_index_pins(&index_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexExportReq {
    #[serde(default)]
    snapshot: Option<Value>,
    /// Tier the landed file was exported at; recorded into the
    /// ledger snapshot so the record names its own quality.
    /// Untyped: `parse_image_quality` owns the refusal shape.
    #[serde(default)]
    image_quality: Option<Value>,
    kind: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    byte_count: i64,
}

/// The canonical export ledger of one index (line YQ):
/// the 导出记录 tab's read.
pub(crate) async fn list_module_index_exports_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let store = st.store.lock().unwrap();
    let mut snapshots = store.index_export_snapshots(&index_id).map_err(bad)?;
    let exports: Vec<Value> = store.list_module_index_exports(&index_id).map_err(bad)?
        .into_iter().map(|row| {
            let mut value = json!(row);
            if let Some(snapshot) = snapshots.remove(&row.id) {
                value["snapshot"] = snapshot;
            }
            value
        }).collect();
    Ok(Json(json!({ "exports": exports })))
}

/// Append one export to the index's ledger (line YQ):
/// the export seat calls this after the file has landed.
pub(crate) async fn record_module_index_export_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexExportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Ruling 2026-12-20: recording one's own export needs
    // only read — a read-only exporter must not be told the
    // export failed to reach the ledger.
    module_index_for_access(&st, &user, &index_id, "read")?;
    // The ledger always records the tier: the explicit field
    // wins, then a tier already inside the snapshot (the export
    // response carries it there), then original for old clients.
    // A retired tier in either place is refused with the shared
    // human error instead of being written into the ledger.
    let snapshot_quality = req
        .snapshot
        .as_ref()
        .and_then(|v| v.get("image_quality"));
    let quality = parse_image_quality(req.image_quality.as_ref().or(snapshot_quality))?;
    let quality_key = image_quality_key(quality)?;
    let mut snapshot = match req.snapshot.clone() {
        Some(Value::Object(map)) => Value::Object(map),
        Some(_) => return Err(bad("导出快照结构无效，未记录")),
        None => json!({}),
    };
    snapshot["image_quality"] = json!(quality_key);
    let mut store = st.store.lock().unwrap();
    let row = store.record_index_export_snapshot(
        &index_id, &req.kind, &req.file_name, req.byte_count, &snapshot,
    ).map_err(bad)?;
    Ok(Json(json!({ "export": row })))
}

/// The canonical lineage of one index (line YQ): the
/// 派生关系 tab's read, both directions.
pub(crate) async fn get_module_index_lineage_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "read")?;
    let lineage = st.store.lock().unwrap().module_index_lineage(&index_id).map_err(bad)?;
    Ok(Json(json!({ "lineage": lineage })))
}

/// The deck bytes of one canonical index (line SR3-d): the
/// share link form's server leg for a `module_index`
/// subject — core's canonical export snapshot over the
/// index's resolved entries, assembled with the entries'
/// speaker scripts written back, the same materialization
/// the local assembly (`LocalStore::assemble_product_
/// material_deck` over a module_index material) produces,
/// so the share takes the index's pages from one source
/// whichever seat assembles them. The gate is the share
/// value domain's own funnel (`module_index_access`): the
/// index's group visibility, or a live share of the index
/// reaching the caller — anything the caller may open
/// through a share, they may take as a file here.
#[derive(Deserialize, Default)]
pub(crate) struct ModuleIndexExportDeckReq {
    #[serde(default)]
    keep_layouts: Option<bool>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    commit_id: Option<String>,
    #[serde(default)]
    pins: bool,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    image_quality: Option<Value>,
}

pub(crate) async fn export_module_index_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    body: Option<Json<ModuleIndexExportDeckReq>>,
) -> Api<Value> {
    module_index_pptx_request(st, headers, index_id, body, false).await
}

pub(crate) async fn estimate_module_index_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    body: Option<Json<ModuleIndexExportDeckReq>>,
) -> Api<Value> {
    module_index_pptx_request(st, headers, index_id, body, true).await
}

async fn module_index_pptx_request(
    st: St,
    headers: HeaderMap,
    index_id: String,
    body: Option<Json<ModuleIndexExportDeckReq>>,
    estimate_only: bool,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let req = body.map(|Json(req)| req).unwrap_or_default();
    let keep_layouts = req.keep_layouts.unwrap_or(true);
    let image_quality = parse_image_quality(req.image_quality.as_ref())?;
    let estimate_slot = reserve_pptx_estimate(estimate_only, &user.id)?;
    let estimate_cancel = estimate_slot.as_ref().map(|g| g.cancel.clone());
    let _cancel_on_drop = estimate_cancel.clone().map(EstimateCancelOnDrop);
    let handle = tokio::task::spawn_blocking(move || {
        let estimate_slot = estimate_slot;
        let (pkgs, binding_scripts, bindings, source, derivative_plan, snapshot) = {
            let store = st.store.lock().unwrap();
            let index = store
                .get_module_index(&index_id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.module_index_access(&user, &index).map_err(bad)? {
                return Err(forbidden());
            }
            // Audit B1: when the caller names a selection (pin
            // board / history commit / branch), assemble exactly
            // that — the organization-index leg of the client's
            // current-view export/play — and return the version
            // snapshot for the export ledger. A bare {} keeps the
            // legacy share leg (standing material export).
            let named_selection = req.pins || req.commit_id.is_some() || req.branch.is_some();
            let (pkgs, binding_scripts, bindings, source, snapshot) = if named_selection {
                let requested = req.language.as_deref().filter(|s| !s.is_empty());
                let branch = req.branch.as_deref().unwrap_or("main");
                let commit_id = if req.pins {
                    store.list_module_index_pins(&index_id).map_err(bad)?
                        .ok_or_else(|| bad("尚未发布到钉板"))?.commit_id
                } else if let Some(id) = &req.commit_id {
                    id.clone()
                } else {
                    store.get_module_index_branch_head(&index_id, branch).map_err(bad)?
                        .ok_or_else(|| bad("当前分支还没有提交"))?
                };
                let commit = store.get_module_index_commit(&commit_id).map_err(bad)?
                    .filter(|c| c.index_id == index_id)
                    .ok_or_else(|| bad("找不到此索引的提交"))?;
                let entries = if req.pins {
                    store.read_module_index_pins_resolved_for_surface(
                        &index_id, qimu_core::module_model::StrategySurface::Showroom, requested,
                    ).map_err(bad)?
                } else {
                    store.read_module_index_entries_resolved_for_language(&commit_id, requested)
                        .map_err(bad)?
                };
                let (entries, missing_modules) = store.playable_index_entries(&index_id, req.pins, entries).map_err(bad)?;
                let (pkgs, bindings, scripts) = if req.pins {
                    store.strategy_export_material(&index_id, &entries).map_err(bad)?
                } else {
                    store.canon_export_material(&entries).map_err(bad)?
                };
                let rows: Vec<_> = bindings.iter().enumerate().map(|(i, binding)| json!({
                    "entry_id": entries.get(i)
                        .and_then(|e| serde_json::from_str::<serde_json::Value>(&e.entry_json).ok())
                        .and_then(|v| v.get("entry_id").and_then(serde_json::Value::as_str).map(str::to_owned))
                        .unwrap_or_default(),
                    "module_id": binding.unit_id,
                    "module_name": store.get_module_record(&binding.unit_id)
                        .ok().flatten().map(|m| m.name).unwrap_or_default(),
                    "version_id": binding.version_id,
                    "number": binding.version_semver,
                    "language": entries.get(i).map(|e| e.language.as_str()).unwrap_or_default(),
                    "page_count": binding.page_fps.len(),
                })).collect();
                let snapshot = json!({
                    "branch": if req.pins || req.commit_id.is_some() { commit.branch.as_str() } else { branch },
                    "commit_id": commit_id.clone(),
                    "entries": rows, "missing_modules": missing_modules,
                    "image_quality": image_quality_key(image_quality)?,
                });
                let source = SourceRef {
                    index_id: index_id.clone(),
                    branch: if req.pins || req.commit_id.is_some() {
                        commit.branch.clone()
                    } else {
                        branch.to_string()
                    },
                    commit_id: commit_id.clone(),
                    tag: None,
                };
                (pkgs, scripts, bindings, Some(source), snapshot)
            } else {
                let material = qimu_core::store::ProductMaterialRec {
                    id: String::new(),
                    product_id: String::new(),
                    kind: "ppt".to_string(),
                    title: String::new(),
                    ref_kind: "module_index".to_string(),
                    ref_id: index_id.clone(),
                    path: String::new(),
                    url: String::new(),
                    body: String::new(),
                    folder_id: String::new(),
                    sort: 0,
                    created_ms: 0,
                };
                let Some((pkgs, bindings, binding_scripts)) =
                    store.product_material_export(&material, req.language.as_deref()).map_err(bad)?
                else {
                    return Err(bad("该索引不是 canonical 引用"));
                };
                let snapshot = json!({
                    "branch": "",
                    "commit_id": "",
                    "entries": [],
                    "image_quality": image_quality_key(image_quality)?,
                });
                (pkgs, binding_scripts, bindings, None, snapshot)
            };
            if pkgs.is_empty() {
                return Err(bad("没有可导出的页面"));
            }
            let derivative_plan = export_image_plan(&store, &pkgs, image_quality, estimate_only)?;
            (pkgs, binding_scripts, bindings, source, derivative_plan, snapshot)
        };
        check_estimate_cancelled(&estimate_slot)?;
        let Json(mut response) = finish_material_deck(
            pkgs, bindings, source, binding_scripts, derivative_plan, estimate_only, keep_layouts, image_quality,
        )?;
        if !estimate_only {
            response["snapshot"] = snapshot;
        }
        Ok(Json(response))
    });
    await_export_worker(estimate_only, estimate_cancel, handle).await?
}

/// Index duplicate body (tail line C): `folder_id` absent
/// files the copy with its source, present (empty included)
/// files it there — the local dispatch's exact reading.
#[derive(Deserialize)]
pub(crate) struct ModuleIndexDuplicateReq {
    #[serde(default)]
    pub(crate) folder_id: Option<String>,
}

/// Index reorder body (tail line C): one folder group's
/// full new order, the local dispatch's exact shape.
#[derive(Deserialize)]
pub(crate) struct ModuleIndexReorderReq {
    #[serde(default)]
    pub(crate) index_ids: Vec<String>,
}

/// Duplicate an index's structure (tail line C, user ruling
/// 2026-12-15: 索引复制＝结构副本；the local dispatch's
/// POST /v1/module-indexes/:index_id/duplicate twin): every
/// branch head's entries verbatim into a fresh index in the
/// source's group — entry ids re-minted, referenced modules
/// and versions never copied, pin board / export ledger /
/// lineage stay behind (core `duplicate_index`, one
/// transaction). The copy is born in the source's group,
/// so publish on that group gates the write, mirroring the
/// module duplicate. Seat unseated; the caller reseats the
/// copy at the paste seam through the reorder route below.
pub(crate) async fn duplicate_module_index_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexDuplicateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let mut store = st.store.lock().unwrap();
    let index = store
        .duplicate_module_index(&index_id, req.folder_id.as_deref(), &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "index": index })))
}

/// Reseat one folder group's indexes in the submitted
/// order (tail line C, the local dispatch's POST
/// /v1/module-indexes/reorder twin): the duplicate/cut
/// paste's landing seam on the organization wall — without
/// it a server-side copy seats at the group end instead of
/// the seam it was pasted at. The body carries the group's
/// FULL new order and core numbers the seats by position
/// in one transaction; an empty order is refused in the
/// local face's words. Publish on every named index gates
/// the write.
pub(crate) async fn reorder_module_indexes_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleIndexReorderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if req.index_ids.is_empty() {
        return Err(bad("重排名单为空"));
    }
    for index_id in &req.index_ids {
        module_index_for_access(&st, &user, index_id, "publish")?;
    }
    let mut store = st.store.lock().unwrap();
    store.reseat_module_indexes(&req.index_ids).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}
