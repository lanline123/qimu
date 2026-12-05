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
    #[serde(default)]
    from_branch: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleIndexPinReq {
    commit_id: String,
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
    // Hard delete behind the publish gate, like every other
    // index-level write on this face (line DF4, gap G4):
    // canonical indexes have no recycle bin, and the face
    // confirms before it sends this.
    module_index_for_access(&st, &user, &index_id, "publish")?;
    st.store.lock().unwrap()
        .delete_module_index(&index_id).map_err(bad)?;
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
    st.store.lock().unwrap()
        .create_module_index_branch(&index_id, &req.name, req.from_branch.as_deref()).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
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
    Ok(Json(json!({ "branch": branch, "head": commit, "entries": entries, "stored_entries": stored_entries })))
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

pub(crate) async fn set_module_index_pins_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(index_id): Path<String>,
    Json(req): Json<ModuleIndexPinReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_index_for_access(&st, &user, &index_id, "publish")?;
    let pin_set = st.store.lock().unwrap()
        .set_module_index_pins(&index_id, &req.commit_id).map_err(bad)?;
    Ok(Json(json!({ "pin_set": pin_set })))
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
    let entries = store.read_module_index_pins_resolved_for_language(&index_id, query.get("language").map(String::as_str)).map_err(bad)?;
    Ok(Json(json!({ "pin_set": pin_set, "entries": entries })))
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
