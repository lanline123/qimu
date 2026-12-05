use super::*;
use qimu_core::module_model::{VersionKind, VersionMergeRequest};

#[derive(Deserialize)]
pub(crate) struct ModuleCreateReq {
    name: String,
    #[serde(default)]
    description: String,
    group_id: String,
    #[serde(default)]
    folder_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleUpdateReq {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionCreateReq {
    kind: VersionKind,
    #[serde(default)]
    number: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleFormalizeReq {
    number: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageCreateReq {
    language: String,
    content_hash: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageUpdateReq {
    content_hash: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageReorderReq {
    language: String,
    ordered_page_ids: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleLanguageReq {
    language: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleCorrespondenceReq {
    left_group_id: String,
    right_group_id: String,
    #[serde(default = "default_correspondence_relation")]
    relation: String,
}

fn default_correspondence_relation() -> String { "corresponds".into() }

#[derive(Deserialize)]
pub(crate) struct ModuleVersionMergeReq {
    subject_version_id: String,
    consumed_version_ids: Vec<String>,
}

pub(crate) fn module_for_access(st: &St, user: &UserRec, module_id: &str, cap: &str) -> Result<qimu_core::module_model::Module, (StatusCode, Json<Value>)> {
    let module = {
        let store = st.store.lock().unwrap();
        store.get_module_record(module_id).map_err(bad)?.ok_or_else(not_found)?
    };
    if cap == "read" {
        let visible = st.store.lock().unwrap()
            .can_see_group(user, &module.group_id).map_err(bad)?;
        if !visible { return Err(forbidden()); }
    } else {
        need_cap(st, user, &module.group_id, cap)?;
    }
    Ok(module)
}

pub(crate) async fn list_modules_v2(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let modules = {
        let store = st.store.lock().unwrap();
        let mut visible = Vec::new();
        for module in store.list_module_records().map_err(bad)? {
            if !module.group_id.is_empty() && store.can_see_group(&user, &module.group_id).map_err(bad)? {
                visible.push(module);
            }
        }
        visible
    };
    Ok(Json(json!({ "modules": modules })))
}

pub(crate) async fn create_module_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleCreateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let module = st.store.lock().unwrap()
        .create_module_in_group(&req.name, &req.description, &req.group_id, &req.folder_id)
        .map_err(bad)?;
    Ok(Json(json!({ "module": module })))
}

pub(crate) async fn get_module_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let module = module_for_access(&st, &user, &id, "read")?;
    let versions = st.store.lock().unwrap().list_module_versions(&id).map_err(bad)?;
    Ok(Json(json!({ "module": module, "versions": versions })))
}

pub(crate) async fn update_module_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ModuleUpdateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &id, "publish")?;
    let store = st.store.lock().unwrap();
    store.update_module_record(&id, &req.name, &req.description).map_err(bad)?;
    let module = store.get_module_record(&id).map_err(bad)?.ok_or_else(not_found)?;
    Ok(Json(json!({ "module": module })))
}

pub(crate) async fn create_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(req): Json<ModuleVersionCreateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    let version = st.store.lock().unwrap()
        .create_module_version(&module_id, req.kind, req.number.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
}

pub(crate) async fn formalize_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModuleFormalizeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    let version = st.store.lock().unwrap()
        .formalize_module_version(&version_id, &req.number)
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
}

pub(crate) async fn get_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    let module = module_for_access(&st, &user, &version.module_id, "read")?;
    let languages = st.store.lock().unwrap().list_module_languages(&version_id).map_err(bad)?;
    Ok(Json(json!({ "module": module, "version": version, "languages": languages })))
}

pub(crate) async fn list_module_languages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "read")?;
    let languages = st.store.lock().unwrap().list_module_languages(&version_id).map_err(bad)?;
    Ok(Json(json!({ "version_id": version_id, "languages": languages })))
}

pub(crate) async fn ensure_module_language_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModuleLanguageReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    let (language, group) = st.store.lock().unwrap()
        .ensure_module_language(&version_id, &req.language).map_err(bad)?;
    Ok(Json(json!({ "language": language, "page_group": group })))
}

pub(crate) async fn delete_module_language_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path((version_id, language)): Path<(String,String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    st.store.lock().unwrap().delete_module_language(&version_id, &language).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn add_module_correspondence_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModuleCorrespondenceReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    let languages = st.store.lock().unwrap().list_module_languages(&version_id).map_err(bad)?;
    let valid_left = languages.iter().any(|l| l.page_group_id == req.left_group_id);
    let valid_right = languages.iter().any(|l| l.page_group_id == req.right_group_id);
    if !valid_left || !valid_right {
        return Err(bad("对应关系中的页面组必须属于当前版本"));
    }
    st.store.lock().unwrap()
        .add_module_group_correspondence(&req.left_group_id, &req.right_group_id, &req.relation)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn delete_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    st.store.lock().unwrap().delete_module_version(&version_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn list_module_pages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Query(query): Query<std::collections::HashMap<String,String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "read")?;
    let language = query.get("language").map(String::as_str).unwrap_or("");
    if language.is_empty() {
        return Err(bad("language 参数不能为空"));
    }
    let pages = st.store.lock().unwrap().list_module_pages(&version_id, language).map_err(bad)?;
    Ok(Json(json!({ "version_id": version_id, "language": language, "pages": pages })))
}

pub(crate) async fn append_module_page_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModulePageCreateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    let page = st.store.lock().unwrap()
        .append_module_page(&version_id, &req.language, &req.content_hash, &req.title, &req.description)
        .map_err(bad)?;
    Ok(Json(json!({ "page": page })))
}

pub(crate) async fn update_module_page_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
    Json(req): Json<ModulePageUpdateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let page_version = {
        let store = st.store.lock().unwrap();
        store.get_module_version_for_page(&page_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &page_version.module_id, "publish")?;
    st.store.lock().unwrap()
        .update_module_page(&page_id, &req.content_hash, &req.title, &req.description)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn delete_module_page_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version_for_page(&page_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    st.store.lock().unwrap().delete_module_page(&page_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn reorder_module_pages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModulePageReorderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    st.store.lock().unwrap()
        .reorder_module_pages(&version_id, &req.language, &req.ordered_page_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn merge_module_versions_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleVersionMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let ids = std::iter::once(req.subject_version_id.as_str())
        .chain(req.consumed_version_ids.iter().map(String::as_str))
        .collect::<Vec<_>>();
    let versions = {
        let store = st.store.lock().unwrap();
        ids.iter().map(|id| store.get_module_version(id).map_err(bad)?.ok_or_else(not_found))
            .collect::<Result<Vec<_>,_>>()?
    };
    for version in &versions {
        module_for_access(&st, &user, &version.module_id, "publish")?;
    }
    let outcome = st.store.lock().unwrap()
        .merge_module_versions(&VersionMergeRequest {
            subject_version_id: req.subject_version_id,
            consumed_version_ids: req.consumed_version_ids,
        })
        .map_err(bad)?;
    Ok(Json(json!({ "outcome": outcome })))
}
