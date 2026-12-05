use super::*;
use qimu_core::module_model::{VersionKind, VersionMergeRequest};
use qimu_core::semver::Increment;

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
    #[serde(default)]
    kind: Option<VersionKind>,
    #[serde(default)]
    number: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleFormalizeReq {
    increment: Increment,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionMoveReq {
    moved_version_id: String,
    ordered_version_ids: Vec<String>,
    increment: Option<Increment>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionCopyReq {
    source_version_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageCreateReq {
    language: String,
    #[serde(default)]
    content_hash: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    /// Page content bytes (single-page package), base64. When
    /// present, the page is created with canonical-owned content
    /// (line C) and `content_hash` is ignored.
    #[serde(default)]
    data_base64: Option<String>,
    #[serde(default)]
    fingerprint: String,
    /// Speaker notes (讲稿) recorded on the new entity's
    /// canonical content record (line N1).
    #[serde(default)]
    notes_text: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageUpdateReq {
    #[serde(default)]
    content_hash: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    /// Replacement content bytes (single-page package), base64.
    /// When present, the shared entity's content is replaced through
    /// the canonical content service (line C) and `content_hash` is
    /// ignored.
    #[serde(default)]
    data_base64: Option<String>,
    #[serde(default)]
    fingerprint: String,
    /// Speaker notes (讲稿) replacing the entity's recorded
    /// notes when present (line N1); absent leaves them untouched.
    #[serde(default)]
    notes_text: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageReorderReq {
    language: String,
    ordered_reference_ids: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageReferenceReq {
    language: String,
    page_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleLanguageReq {
    language: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionMergeReq {
    subject_version_id: String,
    consumed_version_ids: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleMergeReq {
    source_module_id: String,
    target_module_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageMergeReq {
    winner_id: String,
    loser_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModulePageUnmergeReq {
    merge_id: String,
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
    if req.kind.is_some_and(|kind| kind != VersionKind::Draft) || req.number.is_some() {
        return Err(bad("新建模块版本只能创建草稿，正式版本必须通过正式化操作生成"));
    }
    let version = st.store.lock().unwrap()
        .create_module_version(&module_id, VersionKind::Draft, None)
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
        .formalize_module_version(&version_id, req.increment)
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

pub(crate) async fn delete_module_versions_batch_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(version_ids): Json<Vec<String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    {
        let store = st.store.lock().unwrap();
        for version_id in &version_ids {
            let version = store.get_module_version(version_id).map_err(bad)?.ok_or_else(not_found)?;
            if version.module_id != module_id {
                return Err(bad("批量删除只能包含同一模块的版本"));
            }
        }
    }
    st.store.lock().unwrap()
        .delete_module_versions(&version_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true, "deleted_count": version_ids.len() })))
}

pub(crate) async fn list_trashed_module_versions_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "read")?;
    let versions = st.store.lock().unwrap().list_trashed_module_versions(&module_id).map_err(bad)?;
    Ok(Json(json!({ "versions": versions })))
}

pub(crate) async fn restore_module_version_v2(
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
    // The outcome reports whether the restored formal version had to be
    // renumbered because its original number was reused meanwhile.
    let outcome = st.store.lock().unwrap()
        .restore_module_version(&version_id)
        .map_err(bad)?;
    Ok(Json(json!({
        "version": outcome.version,
        "renumbered": outcome.renumbered,
        "original_number": outcome.original_number
    })))
}

pub(crate) async fn purge_module_version_v2(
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
    st.store.lock().unwrap().purge_module_version(&version_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn purge_module_versions_batch_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(version_ids): Json<Vec<String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    {
        let store = st.store.lock().unwrap();
        for version_id in &version_ids {
            let version = store.get_module_version(version_id).map_err(bad)?.ok_or_else(not_found)?;
            if version.module_id != module_id {
                return Err(bad("批量彻底删除只能包含同一模块的版本"));
            }
        }
    }
    st.store.lock().unwrap()
        .purge_module_versions(&version_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true, "purged_count": version_ids.len() })))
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
    // An explicit `base_languages` query value overrides the persisted
    // global base-language order; without it the unified entry reads
    // the setting (handover §3.3).
    let base_languages = query.get("base_languages").map(|raw| {
        raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>()
    });
    let resolved = st.store.lock().unwrap()
        .resolve_module_language_with_fallback(&version_id, language, base_languages.as_deref())
        .map_err(bad)?.ok_or_else(|| bad("当前版本没有请求语言或任何可用基准语言"))?;
    let pages = st.store.lock().unwrap().list_module_pages(&version_id, &resolved.language).map_err(bad)?;
    Ok(Json(json!({
        "version_id": version_id,
        "requested_language": language,
        "language": resolved.language,
        "fallback": resolved.language != language.trim().to_ascii_lowercase(),
        "pages": pages
    })))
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
    let mut store = st.store.lock().unwrap();
    let page = match req.data_base64.as_deref().filter(|s| !s.is_empty()) {
        Some(encoded) => {
            let bytes = decode_page_content(encoded)?;
            store.append_module_page_content_with_notes(&version_id, &req.language, &bytes, &req.fingerprint, &req.title, &req.description, req.notes_text.as_deref().unwrap_or(""))
                .map_err(bad)?
        }
        None => store
            .append_module_page(&version_id, &req.language, &req.content_hash, &req.title, &req.description)
            .map_err(bad)?,
    };
    Ok(Json(json!({ "page": page })))
}

pub(crate) async fn reference_module_page_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModulePageReferenceReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let target = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &target.module_id, "publish")?;
    let sources = st.store.lock().unwrap().get_module_versions_for_page(&req.page_id).map_err(bad)?;
    if sources.is_empty() { return Err(not_found()); }
    let mut visible_source = false;
    for source in &sources {
        if module_for_access(&st, &user, &source.module_id, "read").is_ok() {
            visible_source = true;
            break;
        }
    }
    if !visible_source { return Err(forbidden()); }
    let page = st.store.lock().unwrap()
        .reference_module_page(&version_id, &req.language, &req.page_id)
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
    let page_versions = {
        let store = st.store.lock().unwrap();
        store.get_module_versions_for_page(&page_id).map_err(bad)?
    };
    if page_versions.is_empty() {
        return Err(not_found());
    }
    // A shared page edit mutates one global entity. The caller must be
    // authorized to publish in every module that currently references it.
    for version in &page_versions {
        module_for_access(&st, &user, &version.module_id, "publish")?;
    }
    let mut store = st.store.lock().unwrap();
    let response = match req.data_base64.as_deref().filter(|s| !s.is_empty()) {
        Some(encoded) => {
            let bytes = decode_page_content(encoded)?;
            let new_hash = store
                .update_module_page_content(&page_id, &bytes, &req.fingerprint, &req.title, &req.description)
                .map_err(bad)?;
            json!({ "ok": true, "content_hash": new_hash })
        }
        None => {
            store
                .update_module_page(&page_id, &req.content_hash, &req.title, &req.description)
                .map_err(bad)?;
            json!({ "ok": true })
        }
    };
    // Speaker notes (讲稿) ride the same edit when the field is
    // sent (line N1); an absent field leaves them untouched.
    if let Some(notes_text) = &req.notes_text {
        store.set_module_page_notes_text(&page_id, notes_text).map_err(bad)?;
    }
    Ok(Json(response))
}

fn decode_page_content(encoded: &str) -> Result<Vec<u8>, (StatusCode, Json<Value>)> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)
        .map_err(|_| bad("data_base64 不是有效的 base64"))
}

/// Read one page entity's content bytes through the canonical
/// content service (line C): canonical-owned content is served from
/// the entity's content record; stock bridge entities resolve through
/// the single legacy read fallback inside the core service. The
/// caller needs read access to at least one module that references
/// the page (the same visibility rule as creating a reference).
pub(crate) async fn get_module_page_content_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let page_versions = {
        let store = st.store.lock().unwrap();
        store.get_module_versions_for_page(&page_id).map_err(bad)?
    };
    if page_versions.is_empty() {
        return Err(not_found());
    }
    let mut visible = false;
    for version in &page_versions {
        if module_for_access(&st, &user, &version.module_id, "read").is_ok() {
            visible = true;
            break;
        }
    }
    if !visible { return Err(forbidden()); }
    let bytes = st.store.lock().unwrap()
        .get_module_page_content(&page_id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    Ok(Json(json!({
        "page_id": page_id,
        "content_base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
        "size": bytes.len()
    })))
}

pub(crate) async fn delete_module_page_reference_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(reference_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version_for_page_reference(&reference_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    // Delete only this placement in its page group. The shared page entity
    // is collected by the core model only after its final reference is gone.
    st.store.lock().unwrap().delete_module_page_reference(&reference_id).map_err(bad)?;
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
        .reorder_module_pages(&version_id, &req.language, &req.ordered_reference_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn reorder_module_versions_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(req): Json<ModuleVersionMoveReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    let version = st.store.lock().unwrap()
        .reorder_module_versions(&module_id, &req.moved_version_id, &req.ordered_version_ids, req.increment)
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
}

pub(crate) async fn copy_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(req): Json<ModuleVersionCopyReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    let source = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&req.source_version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &source.module_id, "read")?;
    let version = st.store.lock().unwrap()
        .copy_module_version(&req.source_version_id, &module_id, VersionKind::Draft, None)
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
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

pub(crate) async fn merge_module_pages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModulePageMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // A manual page merge rewrites references in every module
    // that references either entity. Per ruling 2026-12-05
    // 23:31 (§15.9) and design V2 §2.3, the caller must be
    // authorized to publish in ALL of those modules, and the
    // checks run before any write: one module without publish
    // refuses the whole merge.
    let affected = {
        let store = st.store.lock().unwrap();
        store.page_merge_affected_module_ids(&req.winner_id, &req.loser_id).map_err(bad)?
    };
    if affected.is_empty() {
        return Err(not_found());
    }
    for module_id in &affected {
        module_for_access(&st, &user, module_id, "publish")?;
    }
    let outcome = st.store.lock().unwrap()
        .merge_module_pages(&req.winner_id, &req.loser_id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "outcome": outcome })))
}

pub(crate) async fn unmerge_module_pages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModulePageUnmergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Undoing a merge restores references in the same affected
    // set the merge touched, so it carries the same publish
    // requirement on every one of those modules.
    let record = {
        let store = st.store.lock().unwrap();
        store.get_module_page_merge(&req.merge_id).map_err(bad)?.ok_or_else(not_found)?
    };
    let affected = {
        let store = st.store.lock().unwrap();
        store.page_merge_affected_module_ids(&record.winner_id, &record.loser_id).map_err(bad)?
    };
    for module_id in &affected {
        module_for_access(&st, &user, module_id, "publish")?;
    }
    let outcome = st.store.lock().unwrap()
        .unmerge_module_pages(&req.merge_id)
        .map_err(bad)?;
    Ok(Json(json!({ "outcome": outcome })))
}

pub(crate) async fn merge_modules_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // A module merge dissolves the source module and rewrites the
    // target's version set: publish rights on both modules are
    // required, mirroring the version merge's per-module checks.
    module_for_access(&st, &user, &req.source_module_id, "publish")?;
    module_for_access(&st, &user, &req.target_module_id, "publish")?;
    let outcome = st.store.lock().unwrap()
        .merge_module(&qimu_core::module_model::ModuleMergeRequest {
            source_module_id: req.source_module_id,
            target_module_id: req.target_module_id,
        })
        .map_err(bad)?;
    Ok(Json(json!({ "outcome": outcome })))
}
