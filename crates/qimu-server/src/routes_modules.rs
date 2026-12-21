use super::*;
use qimu_core::import::{ImportBlockSpec, ModuleImportOpened};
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

/// Republish body (ruling 2026-12-21, 我方新增): the new
/// formal number the historical version's content lands
/// under, chosen in the #31 dialog.
#[derive(Deserialize)]
pub(crate) struct ModuleRepublishReq {
    #[serde(default)]
    number: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionMoveReq {
    moved_version_id: String,
    ordered_version_ids: Vec<String>,
    increment: Option<Increment>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleVersionCopyReq {
    #[serde(default)]
    independent: bool,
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

/// Canonical import open (line P5-8): the same body the local
/// dispatch takes — filename, optional explicit language and
/// the deck bytes. Nothing is committed by the open.
#[derive(Deserialize)]
pub(crate) struct ModuleImportOpenReq {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    language: Option<String>,
    data_base64: String,
}

/// Canonical import into an existing module (line P5-8):
/// the standing one-shot body, plus the planned form — an
/// opened state and a caller-adjusted plan, one formal
/// version per block (line UJ) — when the caller opened
/// the deck first.
#[derive(Deserialize)]
pub(crate) struct ModuleImportPptxReq {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    language: Option<String>,
    data_base64: String,
    #[serde(default)]
    opened: Option<ModuleImportOpened>,
    #[serde(default)]
    plan: Option<Vec<ImportBlockSpec>>,
}

/// Canonical import creating one new module per plan block
/// (line P5-8). `index_folder_id` is the auto-index's filing
/// folder (the import context's index folder); empty files
/// the index unclassified, as locally.
#[derive(Deserialize)]
pub(crate) struct ModuleImportCommitReq {
    #[serde(default)]
    filename: String,
    data_base64: String,
    opened: ModuleImportOpened,
    plan: Vec<ImportBlockSpec>,
    #[serde(default)]
    group_id: String,
    #[serde(default)]
    folder_id: String,
    #[serde(default)]
    index_folder_id: String,
}

/// Canonical lazy import open (line P5-8): with
/// `target_module_id` the blocks land in that module as
/// placeholder drafts, formalized when the split completes
/// (line UJ; and no auto-index is built); without it each
/// block becomes a new module in `group_id`.
#[derive(Deserialize)]
pub(crate) struct ModuleImportOpenLazyReq {
    #[serde(default)]
    filename: String,
    data_base64: String,
    opened: ModuleImportOpened,
    plan: Vec<ImportBlockSpec>,
    #[serde(default)]
    acknowledge_duplicate: bool,
    #[serde(default)]
    target_module_id: Option<String>,
    #[serde(default)]
    group_id: String,
    #[serde(default)]
    folder_id: String,
    #[serde(default)]
    index_folder_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ModuleImportSplitReq {
    #[serde(default)]
    index: Option<usize>,
    /// Batched split budget (perf line P4): land pages in
    /// deck order until it elapses, deck loaded once.
    /// Absent = the standing single step.
    #[serde(default)]
    batch_ms: Option<u64>,
}

#[derive(Deserialize)]
pub(crate) struct ModuleImportDupDecisionReq {
    #[serde(default)]
    proceed: bool,
}

#[derive(Deserialize)]
pub(crate) struct ModuleImportFailReq {
    #[serde(default)]
    error: String,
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

/// Consumption read gate for a canonical module (retire
/// batch 3, derived visibility canonical anchor): the work
/// face (group visibility) OR the derived publication grant
/// (a live canon-anchored presentation whose scope reaches
/// the caller presents a version of this module). Returns
/// whether the grant is the work face — a derived-only
/// caller gets payloads pruned to the presented versions,
/// language groups and pages, exactly the legacy unit
/// payload discipline. Write paths and work-face source
/// reads keep `module_for_access`; a derived grant never
/// becomes a work grant.
fn module_consumption_gate(
    st: &St,
    user: &UserRec,
    module_id: &str,
) -> Result<(qimu_core::module_model::Module, bool), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let module = store
        .get_module_record(module_id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if store.can_see_group(user, &module.group_id).map_err(bad)? {
        return Ok((module, true));
    }
    if store
        .canon_module_access_derived(user, module_id)
        .map_err(bad)?
    {
        return Ok((module, false));
    }
    Err(forbidden())
}

pub(crate) async fn list_modules_v2(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let modules = {
        let store = st.store.lock().unwrap();
        // Work face (group visibility) plus the derived
        // publication grant (batch 3): a module a live
        // canon-anchored presentation shows this caller is
        // listed — before the canonical anchor rebuild it
        // contributed nothing and the module was missing here
        // even though the presentation itself was readable.
        let vis = store.derived_module_vis(&user).map_err(bad)?;
        let mut visible = Vec::new();
        for module in store.list_module_records().map_err(bad)? {
            let work = !module.group_id.is_empty()
                && store.can_see_group(&user, &module.group_id).map_err(bad)?;
            let derived = vis
                .canon_modules
                .get(&module.id)
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            if work || derived {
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
    let (module, work) = module_consumption_gate(&st, &user, &id)?;
    let mut versions = st.store.lock().unwrap().list_module_versions(&id).map_err(bad)?;
    if !work {
        // Derived-only: exactly the presented versions.
        let vis = st.store.lock().unwrap().derived_module_vis(&user).map_err(bad)?;
        let presented = vis.canon_modules.get(&id).cloned().unwrap_or_default();
        versions.retain(|v| presented.contains(&v.id));
    }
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

#[derive(Deserialize)]
pub(crate) struct ModuleFolderReq {
    #[serde(default)]
    folder_id: String,
}

/// Whole-module duplicate body (line E): `folder_id` absent
/// files the copy with its source, present (empty included)
/// files it there — the local dispatch's exact reading.
#[derive(Deserialize)]
pub(crate) struct ModuleDuplicateReq {
    #[serde(default)]
    folder_id: Option<String>,
}

/// Version transfer body (line E): the module the version
/// truly moves into.
#[derive(Deserialize)]
pub(crate) struct ModuleVersionTransferReq {
    #[serde(default)]
    target_module_id: String,
}

/// Module reseat body (line E): the batch and the neighbour
/// it seats in front of (absent/empty = the group end).
#[derive(Deserialize)]
pub(crate) struct ModuleReseatReq {
    #[serde(default)]
    ids: Vec<String>,
    #[serde(default)]
    before_id: Option<String>,
}

/// Re-file a module under another folder (line UF, the local
/// dispatch's POST /v1/modules/:id/folder twin): filing only —
/// identity, versions and index references stay where they are.
pub(crate) async fn set_module_folder_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ModuleFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &id, "publish")?;
    let store = st.store.lock().unwrap();
    store.update_module_folder(&id, &req.folder_id).map_err(bad)?;
    let module = store.get_module_record(&id).map_err(bad)?.ok_or_else(not_found)?;
    Ok(Json(json!({ "module": module })))
}

/// Duplicate a whole module (line E, user ruling 2026-12-15:
/// 复制模块＝整模块副本含全部版本；the local dispatch's
/// POST /v1/modules/:id/duplicate twin): a fresh module
/// identity in the source's group carrying every ACTIVE
/// version — formals keep their numbers, drafts travel,
/// language groups and page references re-mint against the
/// same page entities, the in-use pin re-points at the
/// copied version; recycle-bin and consumed versions stay
/// behind (core `duplicate_module`, one transaction). The
/// copy is born in the source's group with its drafts
/// aboard, so publish on that group gates the write — a
/// derived-visibility read grant never duplicates what it
/// cannot see whole. Seat unseated; the caller reseats the
/// copy at the paste seam.
pub(crate) async fn duplicate_module_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ModuleDuplicateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &id, "publish")?;
    let mut store = st.store.lock().unwrap();
    let module = store
        .duplicate_module(&id, req.folder_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "module": module })))
}

pub(crate) async fn transfer_module_versions_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(target): Path<String>,
    Json(mut body): Json<Value>,
) -> Api<Value> {
    // Audit C5: landing fields default to "no seat" when an
    // older client omits them, instead of a 422.
    if let Some(obj) = body.as_object_mut() {
        for field in ["card", "before", "after"] {
            obj.entry(field).or_insert(Value::Null);
        }
        obj.entry("at_gap").or_insert(json!(false));
    }
    let req: qimu_core::module_model::VersionTransferBatch =
        serde_json::from_value(body).map_err(|e| bad(e.to_string()))?;
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &req.source_module_id, "publish")?;
    module_for_access(&st, &user, &target, "publish")?;
    let merged = st.store.lock().unwrap().transfer_module_versions(&target, &req).map_err(bad)?;
    Ok(Json(json!({ "merged": merged })))
}

pub(crate) async fn transfer_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModuleVersionTransferReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if req.target_module_id.trim().is_empty() {
        return Err(bad("缺少目标模块"));
    }
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    module_for_access(&st, &user, &req.target_module_id, "publish")?;
    let mut store = st.store.lock().unwrap();
    let current = store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?;
    if current.module_id != version.module_id {
        return Err(bad("版本归属已变化，请重新剪切"));
    }
    let version = store
        .transfer_module_version(&version_id, &req.target_module_id)
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
}

/// Reseat a batch of modules inside their shared home
/// folder group (line E, the local dispatch's POST
/// /v1/modules/reseat twin): the duplicate/cut paste's
/// landing seam on the organization wall — without it a
/// server-side copy seats at the group end instead of the
/// seam it was pasted at. Filing is never touched; core
/// refuses a cross-folder batch whole. Publish on every
/// named module gates the write (an empty batch is the
/// local face's no-op, answered the same).
pub(crate) async fn reseat_modules_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleReseatReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    for id in &req.ids {
        module_for_access(&st, &user, id, "publish")?;
    }
    let before = req
        .before_id
        .as_deref()
        .filter(|s| !s.is_empty());
    let store = st.store.lock().unwrap();
    store.reseat_modules(&req.ids, before).map_err(bad)?;
    Ok(Json(json!({ "reseated": req.ids.len() })))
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

/// Republish a historical formal version as a new formal
/// version (ruling 2026-12-21, 我方新增; the local
/// dispatch's POST /v1/module-versions/:id/republish
/// twin). The gate is formalize's own — publish on the
/// version's module, never widened: republishing moves
/// every follow-latest reference, so it is a version
/// write, not a read. Core validates the source and the
/// chosen number.
pub(crate) async fn republish_module_version_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    Json(req): Json<ModuleRepublishReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let number = req.number.trim();
    if number.is_empty() {
        return Err(bad("缺少新版本号"));
    }
    let version = {
        let store = st.store.lock().unwrap();
        store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
    };
    module_for_access(&st, &user, &version.module_id, "publish")?;
    let version = st.store.lock().unwrap()
        .republish_module_version(&version_id, number)
        .map_err(bad)?;
    Ok(Json(json!({ "version": version })))
}

/// One module's import ledger plus reference counts
/// (ruling 2026-12-21; the local dispatch's GET
/// /v1/modules/:id/import-stats twin): the #31 detail
/// panel and the republish dialog's impact sizing. A
/// work-face read — group visibility gates it, and a
/// derived publication grant never widens into the
/// module's import history.
pub(crate) async fn module_import_stats_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "read")?;
    let store = st.store.lock().unwrap();
    let stats = store.module_import_stats(&module_id).map_err(bad)?;
    let (latest_index_refs, fixed_index_refs, latest_demo_refs, fixed_demo_refs) =
        store.module_latest_reference_counts(&module_id).map_err(bad)?;
    Ok(Json(json!({
        "batches": stats.batches,
        "occurrences": stats.occurrences,
        "reused": stats.reused,
        "last_created_ms": stats.last_created_ms,
        "latest_index_refs": latest_index_refs,
        "fixed_index_refs": fixed_index_refs,
        "latest_demo_refs": latest_demo_refs,
        "fixed_demo_refs": fixed_demo_refs,
    })))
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
    let (module, work) = module_consumption_gate(&st, &user, &version.module_id)?;
    let mut languages = st.store.lock().unwrap().list_module_languages(&version_id).map_err(bad)?;
    if !work {
        // Derived-only: this version must be presented, and
        // only its presented language groups are named.
        let vis = st.store.lock().unwrap().derived_module_vis(&user).map_err(bad)?;
        let Some(presented) = vis.canon_languages.get(&version_id) else {
            return Err(forbidden());
        };
        languages.retain(|l| presented.contains(&l.language));
    }
    Ok(Json(json!({ "module": module, "version": version, "languages": languages })))
}

/// Server-side quality leg for one organization module version
/// (image-quality ruling 2026-12-20): non-index organization
/// entries (module / version) must not be assembled on the
/// client against the LOCAL derivative registry — the bytes,
/// lineage and cache all live here. The client sends only the
/// version id, language and tier; the response is the same
/// shape as the index/product material legs (`data_base64`,
/// `page_count`, `manifest`, `image_quality_degraded`,
/// `image_quality_applied`), and the estimate twin answers
/// `{estimate, image_quality_applied}` read-only.
pub(crate) async fn export_module_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<Value> {
    module_version_pptx_request(st, headers, version_id, body, false).await
}

pub(crate) async fn estimate_module_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(version_id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<Value> {
    module_version_pptx_request(st, headers, version_id, body, true).await
}

async fn module_version_pptx_request(
    st: St,
    headers: HeaderMap,
    version_id: String,
    body: Option<Json<Value>>,
    estimate_only: bool,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let language = body
        .as_ref()
        .and_then(|Json(v)| v.get("language"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string);
    let image_quality = parse_image_quality(
        body.as_ref().and_then(|Json(v)| v.get("image_quality")),
    )?;
    let estimate_slot = reserve_pptx_estimate(estimate_only, &user.id)?;
    let estimate_cancel = estimate_slot.as_ref().map(|g| g.cancel.clone());
    let _cancel_on_drop = estimate_cancel.clone().map(EstimateCancelOnDrop);
    let handle = tokio::task::spawn_blocking(move || {
        let estimate_slot = estimate_slot;
        let (pkgs, bindings, binding_scripts, derivative_plan) = {
            let version = {
                let store = st.store.lock().unwrap();
                store.get_module_version(&version_id).map_err(bad)?.ok_or_else(not_found)?
            };
            let (_module, work) = module_consumption_gate(&st, &user, &version.module_id)?;
            let language = if work {
                language
            } else {
                // Derived-only callers may export exactly the
                // presented version/language the publication
                // grant names — never a fallback language the
                // grant does not cover.
                let vis = st.store.lock().unwrap().derived_module_vis(&user).map_err(bad)?;
                let Some(presented) = vis.canon_languages.get(&version_id) else {
                    return Err(forbidden());
                };
                match language {
                    Some(requested) if presented.contains(&requested) => Some(requested),
                    Some(_) => return Err(forbidden()),
                    None => presented.iter().min().cloned(),
                }
            };
            let store = st.store.lock().unwrap();
            let material = qimu_core::store::ProductMaterialRec {
                id: String::new(),
                product_id: String::new(),
                kind: "ppt".to_string(),
                title: String::new(),
                ref_kind: "module_version".to_string(),
                ref_id: version_id.clone(),
                path: String::new(),
                url: String::new(),
                body: String::new(),
                folder_id: String::new(),
                sort: 0,
                created_ms: 0,
            };
            let Some((pkgs, bindings, binding_scripts)) =
                store.product_material_export(&material, language.as_deref()).map_err(bad)?
            else {
                return Err(bad("该版本不是 canonical 引用"));
            };
            if pkgs.is_empty() {
                return Err(bad("没有可导出的页面"));
            }
            let derivative_plan = export_image_plan(&store, &pkgs, image_quality, estimate_only)?;
            (pkgs, bindings, binding_scripts, derivative_plan)
        };
        check_estimate_cancelled(&estimate_slot)?;
        finish_material_deck(
            pkgs, bindings, None, binding_scripts, derivative_plan, estimate_only, image_quality,
        )
    });
    await_export_worker(estimate_only, estimate_cancel, handle).await?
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
    let (_module, work) = module_consumption_gate(&st, &user, &version.module_id)?;
    let mut languages = st.store.lock().unwrap().list_module_languages(&version_id).map_err(bad)?;
    if !work {
        let vis = st.store.lock().unwrap().derived_module_vis(&user).map_err(bad)?;
        let Some(presented) = vis.canon_languages.get(&version_id) else {
            return Err(forbidden());
        };
        languages.retain(|l| presented.contains(&l.language));
    }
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
    let (_module, work) = module_consumption_gate(&st, &user, &version.module_id)?;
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
    let mut pages = st.store.lock().unwrap().list_module_pages(&version_id, &resolved.language).map_err(bad)?;
    if !work {
        // Derived-only: the resolved language group must be
        // a presented one, and only presented pages remain.
        let vis = st.store.lock().unwrap().derived_module_vis(&user).map_err(bad)?;
        let presented_langs = vis.canon_languages.get(&version_id);
        if !presented_langs
            .map(|s| s.contains(&resolved.language))
            .unwrap_or(false)
        {
            return Err(forbidden());
        }
        let presented_pages = vis.canon_pages.get(&version_id).cloned().unwrap_or_default();
        pages.retain(|pg| presented_pages.contains(&pg.id));
    }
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
/// content service (line C): content is served from the entity's
/// canonical content record only — the legacy bridge fallback was
/// demolished in phase 6 (line R13, ruling D8), so an entity
/// without a record reads as not found. The caller needs read
/// access to at least one module that references the page (the
/// same visibility rule as creating a reference).
pub(crate) async fn get_module_page_content_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(page_id): Path<String>,
) -> Api<Value> {
    // Named caller only (ruling 2026-12-20 01:38: guests get
    // zero server content — the guest page funnel is closed;
    // auth refuses guest tokens and tokenless requests alike,
    // standalone owner mapping aside). Visibility: work face
    // on any referencing module, or the derived publication
    // grant for exactly this page.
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
    if !visible {
        visible = page_versions.iter().any(|version| {
            st.store
                .lock()
                .unwrap()
                .canon_version_access_derived(&user, &version.id, Some(&page_id))
                .unwrap_or(false)
        });
    }
    if !visible {
        // Anti-enumeration (kept from 527e4f6e, now for every
        // caller): a page outside the caller's audience is
        // indistinguishable from no page.
        return Err(not_found());
    }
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
    let mut store = st.store.lock().unwrap();
    let version = if req.independent {
        store.independent_version_copy(&req.source_version_id, &module_id)
    } else {
        store.copy_module_version(&req.source_version_id, &module_id, VersionKind::Draft, None)
    }.map_err(bad)?;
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

#[derive(Deserialize)]
pub(crate) struct ModulePageMergePreviewReq {
    a_id: String,
    b_id: String,
}

/// POST /v1/module-pages/merge-preview — the canonical
/// page-merge confirmation's data (line VI): both sides
/// resolved through the merge chain, the recommended
/// winner and the published-pin verdict. Read-only, the
/// same posture as the legacy preview: the merge route
/// itself runs the all-affected-modules publish checks
/// before any write.
pub(crate) async fn merge_preview_module_pages_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModulePageMergePreviewReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let preview = st
        .store
        .lock()
        .unwrap()
        .module_page_merge_preview(&req.a_id, &req.b_id)
        .map_err(bad)?;
    // Q1 revalidation: the preview returns both pages'
    // titles, descriptions and container names — each
    // resolved side must be readable by the caller (the
    // page-content read rule: work-face read on a
    // referencing module, or the derived publication
    // grant for exactly that page), or the whole preview
    // refuses. A bare page id is not a grant.
    for side in [&preview.a, &preview.b] {
        let versions = st
            .store
            .lock()
            .unwrap()
            .get_module_versions_for_page(&side.id)
            .map_err(bad)?;
        let mut visible = versions.iter().any(|version| {
            module_for_access(&st, &user, &version.module_id, "read").is_ok()
        });
        if !visible {
            visible = versions.iter().any(|version| {
                st.store
                    .lock()
                    .unwrap()
                    .canon_version_access_derived(&user, &version.id, Some(&side.id))
                    .unwrap_or(false)
            });
        }
        if !visible {
            return Err(forbidden());
        }
    }
    Ok(Json(serde_json::to_value(preview).unwrap_or(Value::Null)))
}

/// GET /v1/module-pages/suspected-pairs — suspected
/// same-page pairs over canonical page entities (line VI):
/// different content fingerprints sharing a loose signal
/// (normalized text or loose content fingerprint). Hint
/// only; nothing merges from this list without the manual
/// merge's own guards.
pub(crate) async fn suspected_module_page_pairs_v2(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let pairs = st
        .store
        .lock()
        .unwrap()
        .suspected_module_page_pairs()
        .map_err(bad)?;
    // Q1 revalidation: a pair names both pages' titles
    // and modules — only pairs whose both sides sit in
    // modules the caller can see are returned. The
    // merge work face is the audience; an invisible
    // group's pages do not surface here.
    let mut visible_pairs = Vec::new();
    for pair in pairs {
        let mut both_visible = true;
        for module_id in [&pair.a.module_id, &pair.b.module_id] {
            let seen = {
                let store = st.store.lock().unwrap();
                match store.get_module_record(module_id).map_err(bad)? {
                    Some(module) => {
                        store.can_see_group(&user, &module.group_id).map_err(bad)?
                    }
                    None => false,
                }
            };
            if !seen {
                both_visible = false;
                break;
            }
        }
        if both_visible {
            visible_pairs.push(pair);
        }
    }
    Ok(Json(
        json!({ "pairs": serde_json::to_value(visible_pairs).unwrap_or(Value::Null) }),
    ))
}

/// GET /v1/module-pages/organize-report — the
/// smart-organize report (line C): four read-only
/// groupings over canonical page entities (exact twins,
/// numbers-only variants, loose-signal similars,
/// same-module candidates), optionally scoped with
/// `?modules=id,id`. Hint only; nothing here merges or
/// builds anything.
pub(crate) async fn organize_report_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let scope: Vec<String> = query
        .get("modules")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let report = st
        .store
        .lock()
        .unwrap()
        .organize_report(&scope)
        .map_err(bad)?;
    Ok(Json(
        json!({ "report": serde_json::to_value(report).unwrap_or(Value::Null) }),
    ))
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

pub(crate) async fn paste_cut_module_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(request): Json<qimu_core::module_model::ModulePasteRequest>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &request.source_module_id, "publish")?;
    module_for_access(&st, &user, &request.target_module_id, "publish")?;
    let outcome = st.store.lock().unwrap().paste_cut_module(&request).map_err(bad)?;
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

/// The file stem an import names its products after — the
/// local dispatch's derivation, kept identical on purpose:
/// the deck's file name without its extension, 未命名 for a
/// name that carries none.
fn module_import_stem(filename: &str) -> String {
    std::path::Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "未命名".to_string())
}

/// The no-target gate for the canonical import open (line
/// P5-8): the open only computes — the plan, the per-page
/// reuse facts, the whole-deck duplicate verdict — but it
/// parses a whole package in memory and stores the deck
/// blob, so it takes the same publish standing the legacy
/// propose door takes (audit M8's caliber in
/// routes_library.rs): a member must hold publish/manage
/// in at least one group; broader roles pass as they do
/// there.
fn module_import_open_gate(st: &St, user: &UserRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "member" {
        let store = st.store.lock().unwrap();
        let mut may_publish = false;
        for g in store.list_groups().map_err(bad)? {
            let caps = store.capabilities(user, &g.id).map_err(bad)?;
            if caps.contains("publish") || caps.contains("manage") {
                may_publish = true;
                break;
            }
        }
        if !may_publish {
            return Err(forbidden());
        }
    }
    Ok(())
}

/// Publish check for one pending lazy import (line P5-8):
/// the record's anchor decides whose publish standing its
/// drive takes — the target module for the into-module
/// carrier, the group for the new-modules carrier. Runs
/// before any state step, like every other write door in
/// this file.
fn module_import_pending_gate(
    st: &St,
    user: &UserRec,
    pending_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let anchor = st
        .store
        .lock()
        .unwrap()
        .module_lazy_import_anchor(pending_id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if !anchor.0.is_empty() {
        module_for_access(st, user, &anchor.0, "publish")?;
    } else {
        need_cap(st, user, &anchor.1, "publish")?;
    }
    Ok(())
}

/// Whether a pending lazy import is visible to this user at
/// all (the pending list's filter): the anchor's group must
/// be one the user can see, by the same anchor rule the
/// write gate uses.
fn module_import_pending_visible(
    st: &St,
    user: &UserRec,
    pending_id: &str,
) -> Result<bool, (StatusCode, Json<Value>)> {
    let anchor = st
        .store
        .lock()
        .unwrap()
        .module_lazy_import_anchor(pending_id)
        .map_err(bad)?;
    let Some((target_module_id, group_id)) = anchor else {
        return Ok(false);
    };
    if !target_module_id.is_empty() {
        let module = st
            .store
            .lock()
            .unwrap()
            .get_module_record(&target_module_id)
            .map_err(bad)?;
        return match module {
            Some(module) => st
                .store
                .lock()
                .unwrap()
                .can_see_group(user, &module.group_id)
                .map_err(bad),
            None => Ok(false),
        };
    }
    st.store
        .lock()
        .unwrap()
        .can_see_group(user, &group_id)
        .map_err(bad)
}

/// Open a deck for canonical import without writing
/// anything (line P5-8, design §8.1): the response carries
/// the opened state, the default plan and the whole-deck
/// duplicate verdict — a prompt for the client, never a
/// veto; no commit route consults it. Same shape as the
/// local dispatch route of this path.
pub(crate) async fn open_module_import_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleImportOpenReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_import_open_gate(&st, &user)?;
    let bytes = b64d(&req.data_base64)?;
    // Real filename, not the stem (line A): core
    // derives the stem and the ledger keeps the whole
    // name.
    let filename = if req.filename.trim().is_empty() {
        "未命名".to_string()
    } else {
        req.filename.clone()
    };
    let language = req
        .language
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let st_blk = st.clone();
    let (opened, report) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let mut store = st_blk.store.lock().unwrap();
        let opened = store.open_module_import(&bytes, language.as_deref(), &filename)?;
        let report = store.check_module_import_duplicate(&opened)?;
        Ok((opened, report))
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    let plan = opened.plan.clone();
    Ok(Json(json!({
        "opened": opened,
        "plan": plan,
        "duplicate": report.matched,
        "incomparable_indexes": report.incomparable_indexes
    })))
}

/// The permutation an imported fingerprint sequence
/// takes inside a version's own sequence (ruling
/// 2026-12-21; the local dispatch's twin helper): empty
/// for the identity order and for a sequence the version
/// does not hold whole.
fn import_page_order(imported: &[String], version_pages: &[String]) -> Vec<usize> {
    if imported.len() != version_pages.len() || imported.is_empty() {
        return Vec::new();
    }
    let mut used = vec![false; version_pages.len()];
    let mut order = Vec::with_capacity(imported.len());
    for fingerprint in imported {
        let Some(slot) = version_pages
            .iter()
            .enumerate()
            .find(|(i, fp)| !used[*i] && *fp == fingerprint)
            .map(|(i, _)| i)
        else {
            return Vec::new();
        };
        used[slot] = true;
        order.push(slot);
    }
    if order.iter().copied().eq(0..order.len()) {
        Vec::new()
    } else {
        order
    }
}

/// Placement facts for one landed into-existing block
/// (ruling 2026-12-21; the local dispatch's twin):
/// reused, landing language, permutation.
fn import_placement(
    store: &qimu_core::store::Store,
    pre_version_ids: &[String],
    version: &qimu_core::module_model::ModuleVersion,
    imported_fingerprints: &[String],
) -> (bool, String, Vec<usize>) {
    let reused = pre_version_ids.iter().any(|id| id == &version.id);
    let languages = store.list_module_languages(&version.id).unwrap_or_default();
    for group in &languages {
        let pages = store
            .list_module_pages(&version.id, &group.language)
            .unwrap_or_default();
        let fingerprints: Vec<String> =
            pages.iter().map(|p| p.fingerprint.clone()).collect();
        if fingerprints.len() == imported_fingerprints.len() {
            let mut a = fingerprints.clone();
            let mut b = imported_fingerprints.to_vec();
            a.sort();
            b.sort();
            if a == b {
                let order = import_page_order(imported_fingerprints, &fingerprints);
                return (reused, group.language.clone(), order);
            }
        }
    }
    let language = languages
        .first()
        .map(|g| g.language.clone())
        .unwrap_or_default();
    (reused, language, Vec::new())
}

/// Withdraw core's auto permutation index (ruling
/// 2026-12-21; the local dispatch's twin): the custom-
/// order index is built only on the user's confirmation
/// in the client.
fn withdraw_auto_permutation_index(
    store: &mut qimu_core::store::Store,
    pre_index_ids: &[String],
) -> Result<(), String> {
    let now = store.list_module_indexes()?;
    for index in now.iter().filter(|ix| !pre_index_ids.contains(&ix.id)) {
        store.delete_module_index(&index.id)?;
        store.purge_module_index(&index.id)?;
    }
    Ok(())
}

/// Import a deck into an existing module (line P5-8):
/// the planned form when the caller hands back an opened
/// state with a plan (one formal version per block, one
/// transaction), the standing one-shot otherwise. Publish
/// on the module gates both, checked before any write.
/// The response carries each block's placement facts
/// (reused / language / page_order, ruling 2026-12-21)
/// exactly as the local dispatch's twin does.
pub(crate) async fn import_module_pptx_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(module_id): Path<String>,
    Json(req): Json<ModuleImportPptxReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_for_access(&st, &user, &module_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    let st_blk = st.clone();
    let module_id_blk = module_id.clone();
    if let (Some(opened), Some(plan)) = (req.opened, req.plan) {
        let value = tokio::task::spawn_blocking(move || -> Result<Value, String> {
            let mut store = st_blk.store.lock().unwrap();
            let pre_version_ids: Vec<String> = store
                .list_module_versions(&module_id_blk)
                .unwrap_or_default()
                .into_iter()
                .map(|v| v.id)
                .collect();
            let pre_index_ids: Vec<String> = store
                .list_module_indexes()
                .unwrap_or_default()
                .into_iter()
                .map(|ix| ix.id)
                .collect();
            let block_fingerprints: Vec<Vec<String>> = plan
                .iter()
                .map(|block| {
                    block
                        .pages
                        .iter()
                        .filter_map(|i| opened.pages.get(*i))
                        .map(|p| p.fingerprint.clone())
                        .collect()
                })
                .collect();
            let landed =
                store.commit_module_import_planned(&module_id_blk, &opened, &plan, &bytes)?;
            let page_count: usize = landed.iter().map(|(_, n)| *n).sum();
            let mut any_permutation = false;
            let versions: Vec<Value> = landed
                .into_iter()
                .enumerate()
                .map(|(n, (version, count))| {
                    let (reused, lang, order) = import_placement(
                        &store,
                        &pre_version_ids,
                        &version,
                        block_fingerprints.get(n).map(Vec::as_slice).unwrap_or(&[]),
                    );
                    any_permutation |= !order.is_empty();
                    json!({
                        "version": version, "page_count": count,
                        "reused": reused, "language": lang, "page_order": order,
                    })
                })
                .collect();
            let mut warning = String::new();
            if any_permutation {
                if let Err(e) = withdraw_auto_permutation_index(&mut store, &pre_index_ids) {
                    warning = format!("自动排列索引未能撤下：{e}");
                }
            }
            Ok(json!({
                "versions": versions, "page_count": page_count,
                "index_warning": warning,
            }))
        })
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
        return Ok(Json(value));
    }
    let filename = req.filename.clone();
    let language = req
        .language
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let value = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let mut store = st_blk.store.lock().unwrap();
        let pre_version_ids: Vec<String> = store
            .list_module_versions(&module_id_blk)
            .unwrap_or_default()
            .into_iter()
            .map(|v| v.id)
            .collect();
        let pre_index_ids: Vec<String> = store
            .list_module_indexes()
            .unwrap_or_default()
            .into_iter()
            .map(|ix| ix.id)
            .collect();
        if store.get_module_record(&module_id_blk)?.is_none() {
            return Err("模块不存在".into());
        }
        // Real filename (line A): core derives the stem.
        let opened = store.open_module_import(&bytes, language.as_deref(), &filename)?;
        let imported: Vec<String> =
            opened.pages.iter().map(|p| p.fingerprint.clone()).collect();
        let (version, page_count) =
            store.commit_module_import(&module_id_blk, &opened, &bytes)?;
        let (reused, lang, order) =
            import_placement(&store, &pre_version_ids, &version, &imported);
        let mut warning = String::new();
        if !order.is_empty() {
            if let Err(e) = withdraw_auto_permutation_index(&mut store, &pre_index_ids) {
                warning = format!("自动排列索引未能撤下：{e}");
            }
        }
        Ok(json!({
            "version": version, "page_count": page_count,
            "reused": reused, "language": lang, "page_order": order,
            "index_warning": warning,
        }))
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    Ok(Json(value))
}

/// Commit an opened import creating one NEW module per
/// plan block (line P5-8), then run the completion step:
/// the auto-index over the landed blocks, best-effort by
/// design — a failure rides the response and a durable
/// index_failed record, never the import's error. The
/// server has no default group to fall back to (the local
/// dispatch's is its own library's), so the group is
/// required and publish on it gates the write, exactly as
/// create_module_v2 gates module creation.
pub(crate) async fn commit_module_import_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleImportCommitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if req.group_id.trim().is_empty() {
        return Err(bad("group_id 不能为空"));
    }
    need_cap(&st, &user, &req.group_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    let stem = module_import_stem(&req.filename);
    let mut store = st.store.lock().unwrap();
    let landed = store
        .commit_module_import_new_modules(
            &req.opened,
            &req.plan,
            &bytes,
            &stem,
            &req.group_id,
            &req.folder_id,
        )
        .map_err(bad)?;
    let page_count: usize = landed.iter().map(|(_, _, n, _, _)| *n).sum();
    let auto_index = store.build_import_auto_index(
        &landed,
        &req.filename,
        &stem,
        &user.display_name,
        &req.group_id,
        &req.index_folder_id,
    );
    let modules: Vec<Value> = landed
        .into_iter()
        .map(|(module, version, count, _language, placement)| {
            json!({ "module": module, "version": version, "page_count": count, "reused": placement.reused, "page_order": placement.page_order })
        })
        .collect();
    Ok(Json(json!({
        "modules": modules,
        "page_count": page_count,
        "index_id": auto_index.index_id,
        "index_name": auto_index.index_name,
        "index_warning": auto_index.warning,
        "index_failure_id": auto_index.failure_id
    })))
}

/// Open a deck the lazy way (line P5-8): the placeholder
/// modules/drafts and the durable pending record are
/// created in one transaction; the split routes below
/// drive it to completion. Unless the caller already
/// decided the whole-deck duplicate question
/// (`acknowledge_duplicate`), a matching deck is held in
/// state "dup_hold" for the decision route.
pub(crate) async fn open_module_import_lazy_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ModuleImportOpenLazyReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let target_module_id = req
        .target_module_id
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    match target_module_id {
        Some(module_id) => {
            module_for_access(&st, &user, module_id, "publish")?;
        }
        None => {
            if req.group_id.trim().is_empty() {
                return Err(bad("group_id 不能为空"));
            }
            need_cap(&st, &user, &req.group_id, "publish")?;
        }
    }
    let bytes = b64d(&req.data_base64)?;
    let stem = module_import_stem(&req.filename);
    let mut store = st.store.lock().unwrap();
    let opened_lazy = match target_module_id {
        Some(module_id) => store.open_module_import_lazy_into_module(
            module_id,
            &req.opened,
            &req.plan,
            &bytes,
            &req.filename,
            &stem,
            req.acknowledge_duplicate,
        ),
        None => store.open_module_import_lazy_new_modules(
            &req.opened,
            &req.plan,
            &bytes,
            &req.filename,
            &stem,
            &req.group_id,
            &req.folder_id,
            &req.index_folder_id,
            req.acknowledge_duplicate,
        ),
    }
    .map_err(bad)?;
    let state = store
        .get_module_lazy_import(&opened_lazy.pending_id)
        .map_err(bad)?
        .ok_or_else(|| bad("待拆分记录不存在"))?;
    Ok(Json(
        serde_json::to_value(state).map_err(|e| bad(format!("懒拆状态序列化失败：{e}")))?,
    ))
}

/// Every lazy import still in flight that the caller may
/// see (line P5-8): the resume path's work list, filtered
/// by the anchor-visibility rule — an import anchored in a
/// group the user cannot see is not theirs to resume.
pub(crate) async fn list_module_import_pending_v2(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let states = {
        let store = st.store.lock().unwrap();
        store.list_module_lazy_imports().map_err(bad)?
    };
    let mut visible = Vec::new();
    for state in states {
        if module_import_pending_visible(&st, &user, &state.pending_id)? {
            visible.push(state);
        }
    }
    Ok(Json(json!({ "states": visible })))
}

/// Land one page of a lazy import (or re-drive its
/// completion jump): with `index`, that page; without, the
/// first page still pending. The completing step builds
/// the auto-index and deletes the record.
pub(crate) async fn split_module_import_page_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(pending_id): Path<String>,
    Json(req): Json<ModuleImportSplitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_import_pending_gate(&st, &user, &pending_id)?;
    let mut store = st.store.lock().unwrap();
    // The budget is clamped so one call can never hold the
    // store lock unboundedly (the local dispatch's rule).
    let outcome = match (req.index, req.batch_ms) {
        (None, Some(ms)) => store.split_module_import_batch(
            &pending_id,
            &user.display_name,
            std::time::Duration::from_millis(ms.min(5_000)),
        ),
        _ => store.split_module_import_page(&pending_id, req.index, &user.display_name),
    }
    .map_err(bad)?;
    Ok(Json(
        serde_json::to_value(outcome).map_err(|e| bad(format!("懒拆结果序列化失败：{e}")))?,
    ))
}

/// The whole-deck duplicate decision for a held lazy
/// import: proceed releases it to splitting; abandon
/// deletes the record and its still-empty placeholders.
pub(crate) async fn resolve_module_lazy_duplicate_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(pending_id): Path<String>,
    Json(req): Json<ModuleImportDupDecisionReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_import_pending_gate(&st, &user, &pending_id)?;
    let mut store = st.store.lock().unwrap();
    let state = store
        .resolve_module_lazy_duplicate(&pending_id, req.proceed)
        .map_err(bad)?;
    Ok(Json(
        serde_json::to_value(state).map_err(|e| bad(format!("懒拆状态序列化失败：{e}")))?,
    ))
}

/// Mark a lazy import failed (a split worker whose step
/// errored past its retry cap reports here instead of
/// spinning); the record and everything landed stay for
/// the user.
pub(crate) async fn fail_module_lazy_import_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(pending_id): Path<String>,
    Json(req): Json<ModuleImportFailReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_import_pending_gate(&st, &user, &pending_id)?;
    let mut store = st.store.lock().unwrap();
    let state = store
        .fail_module_lazy_import(&pending_id, &req.error)
        .map_err(bad)?;
    Ok(Json(
        serde_json::to_value(state).map_err(|e| bad(format!("懒拆状态序列化失败：{e}")))?,
    ))
}

/// Dismiss a lazy import: only its pending record is
/// deleted — placeholders and landed pages are the user's
/// content by then.
pub(crate) async fn dismiss_module_lazy_import_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(pending_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    module_import_pending_gate(&st, &user, &pending_id)?;
    let mut store = st.store.lock().unwrap();
    store.dismiss_module_lazy_import(&pending_id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// The recorded auto-index failures (index_failed state,
/// line P5-8): imports whose content landed but whose
/// auto-index build failed, kept for retry or dismissal —
/// the list shows only records anchored in groups the
/// caller can see.
pub(crate) async fn list_module_import_index_failures_v2(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let failures = {
        let store = st.store.lock().unwrap();
        store.list_import_index_failures().map_err(bad)?
    };
    let mut visible = Vec::new();
    for failure in failures {
        let seen = st
            .store
            .lock()
            .unwrap()
            .can_see_group(&user, &failure.group_id)
            .map_err(bad)?;
        if seen {
            visible.push(failure);
        }
    }
    Ok(Json(json!({ "failures": visible })))
}

/// One recorded failure, fetched for its write gates
/// (line P5-8): the record's group anchors the publish
/// check, as the module routes anchor on their module.
fn module_import_failure(
    st: &St,
    failure_id: &str,
) -> Result<qimu_core::module_model::ModuleImportIndexFailure, (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    store
        .list_import_index_failures()
        .map_err(bad)?
        .into_iter()
        .find(|f| f.id == failure_id)
        .ok_or_else(not_found)
}

/// Rebuild one recorded auto-index from its stored
/// payload; success clears the record.
pub(crate) async fn retry_module_import_index_failure_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(failure_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let failure = module_import_failure(&st, &failure_id)?;
    need_cap(&st, &user, &failure.group_id, "publish")?;
    let mut store = st.store.lock().unwrap();
    let index_id = store
        .retry_import_index_failure(&failure_id, &user.display_name)
        .map_err(bad)?;
    let index_name = store
        .get_module_index(&index_id)
        .map_err(bad)?
        .map(|index| index.name);
    Ok(Json(
        json!({ "index_id": index_id, "index_name": index_name }),
    ))
}

/// Give up on one recorded auto-index; the imported
/// content is not touched.
pub(crate) async fn dismiss_module_import_index_failure_v2(
    State(st): State<St>,
    headers: HeaderMap,
    Path(failure_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let failure = module_import_failure(&st, &failure_id)?;
    need_cap(&st, &user, &failure.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .dismiss_import_index_failure(&failure_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod import_route_tests {
    use super::*;
    use qimu_core::store::Store;

    /// Server fixture for the canonical import routes (line
    /// P5-8): a fresh store, one group, a super user (every
    /// capability everywhere) and a member with no grants at
    /// all, both logged in. Returns (state, group_id, super
    /// token, member token).
    fn fixture(tag: &str) -> (St, String, String, String) {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-import-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        let group = store.create_group("工作组").unwrap();
        store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        store
            .create_user("member", "Member", "test-password", None, "member")
            .unwrap();
        let (super_token, _) = store.login("root", "test-password").unwrap();
        let (member_token, _) = store.login("member", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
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
        (st, group.id, super_token, member_token)
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    async fn open_deck(st: &St, token: &str, filename: &str, deck: &[u8]) -> Value {
        let Json(value) = open_module_import_v2(
            State(st.clone()),
            headers(token),
            Json(ModuleImportOpenReq {
                filename: filename.to_string(),
                language: None,
                data_base64: b64e(deck),
            }),
        )
        .await
        .unwrap();
        value
    }

    #[tokio::test]
    async fn server_import_open_and_commit_new_modules_match_the_local_shape() {
        let (st, group_id, super_token, member_token) = fixture("commit");
        let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);

        // Open: nothing written, the default plan covers the
        // deck in one block, no duplicate yet — the local
        // route's exact response shape.
        let opened = open_deck(&st, &super_token, "计划.pptx", &deck).await;
        assert_eq!(opened["opened"]["pages"].as_array().unwrap().len(), 3);
        assert_eq!(opened["plan"].as_array().unwrap().len(), 1);
        assert_eq!(opened["duplicate"], Value::Null);
        {
            let store = st.store.lock().unwrap();
            assert!(store.list_module_records().unwrap().is_empty());
        }

        // Commit into the group with an index folder: one
        // module, the auto-index built and filed there.
        let Json(landed) = commit_module_import_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleImportCommitReq {
                filename: "计划.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: "idx-folder-1".to_string(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(landed["page_count"], 3);
        assert_eq!(landed["modules"].as_array().unwrap().len(), 1);
        assert_eq!(landed["modules"][0]["version"]["kind"], "formal");
        assert_eq!(landed["modules"][0]["version"]["number"], "1.0.0");
        assert_eq!(landed["index_name"], "计划");
        assert_eq!(landed["index_warning"], Value::Null);
        let index_id = landed["index_id"].as_str().unwrap().to_string();
        {
            let store = st.store.lock().unwrap();
            let index = store.get_module_index(&index_id).unwrap().unwrap();
            assert_eq!(index.folder_id, "idx-folder-1");
        }

        // Reopening the same deck now reports the duplicate
        // (the soft prompt rides the open; nothing is vetoed).
        let reopened = open_deck(&st, &super_token, "计划.pptx", &deck).await;
        assert_eq!(reopened["duplicate"]["index_id"], index_id);

        // A member with no grants is refused at both doors:
        // the open's publish-anywhere gate and the commit's
        // group publish check run before any write.
        let refused = open_module_import_v2(
            State(st.clone()),
            headers(&member_token),
            Json(ModuleImportOpenReq {
                filename: "计划.pptx".to_string(),
                language: None,
                data_base64: b64e(&deck),
            }),
        )
        .await;
        assert!(refused.is_err());
        let refused = commit_module_import_v2(
            State(st.clone()),
            headers(&member_token),
            Json(ModuleImportCommitReq {
                filename: "计划.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: String::new(),
            }),
        )
        .await;
        assert!(refused.is_err());
        let store = st.store.lock().unwrap();
        assert_eq!(store.list_module_records().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn server_import_into_existing_module_plain_and_planned() {
        let (st, group_id, super_token, member_token) = fixture("existing");
        let module_id = {
            let store = st.store.lock().unwrap();
            store
                .create_module_in_group("目标模块", "", &group_id, "")
                .unwrap()
                .id
        };
        let deck = deck_bytes_multi(&["甲页", "乙页"]);

        // The standing one-shot: one fresh formal version,
        // page count reported — the local route's shape.
        let Json(imported) = import_module_pptx_v2(
            State(st.clone()),
            headers(&super_token),
            Path(module_id.clone()),
            Json(ModuleImportPptxReq {
                filename: "目标.pptx".to_string(),
                language: None,
                data_base64: b64e(&deck),
                opened: None,
                plan: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(imported["page_count"], 2);
        assert_eq!(imported["version"]["kind"], "formal");
        assert_eq!(imported["version"]["number"], "1.0.0");

        // The planned form: a caller-split plan lands one
        // formal version per block in the same module, each
        // taking the module's next formal number (line UJ).
        let deck3 = deck_bytes_multi(&["一", "二", "三"]);
        let opened = open_deck(&st, &super_token, "计划.pptx", &deck3).await;
        let plan = json!([
            {"name":"上半","pages":[0,1],"form":null,"lang":null},
            {"name":"下半","pages":[2],"form":null,"lang":null}
        ]);
        let Json(landed) = import_module_pptx_v2(
            State(st.clone()),
            headers(&super_token),
            Path(module_id.clone()),
            Json(ModuleImportPptxReq {
                filename: "计划.pptx".to_string(),
                language: None,
                data_base64: b64e(&deck3),
                opened: Some(serde_json::from_value(opened["opened"].clone()).unwrap()),
                plan: Some(serde_json::from_value(plan).unwrap()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(landed["page_count"], 3);
        assert_eq!(landed["versions"].as_array().unwrap().len(), 2);
        assert_eq!(landed["versions"][0]["version"]["kind"], "formal");
        assert_eq!(landed["versions"][0]["version"]["number"], "1.1.0");
        assert_eq!(landed["versions"][1]["version"]["kind"], "formal");
        assert_eq!(landed["versions"][1]["version"]["number"], "1.2.0");
        {
            let store = st.store.lock().unwrap();
            assert_eq!(store.list_module_versions(&module_id).unwrap().len(), 3);
            // Into an existing module builds no auto-index
            // (design §5.2's stated divergence).
            assert!(store.list_module_indexes().unwrap().is_empty());
        }

        // A member without publish on the module is refused
        // before any write.
        let refused = import_module_pptx_v2(
            State(st.clone()),
            headers(&member_token),
            Path(module_id.clone()),
            Json(ModuleImportPptxReq {
                filename: "目标.pptx".to_string(),
                language: None,
                data_base64: b64e(&deck),
                opened: None,
                plan: None,
            }),
        )
        .await;
        assert!(refused.is_err());
    }

    #[tokio::test]
    async fn server_import_lazy_splits_to_completion() {
        let (st, group_id, super_token, member_token) = fixture("lazy");
        let deck = deck_bytes_multi(&["懒一", "懒二"]);
        let opened = open_deck(&st, &super_token, "懒拆.pptx", &deck).await;
        let Json(state) = open_module_import_lazy_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleImportOpenLazyReq {
                filename: "懒拆.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                acknowledge_duplicate: true,
                target_module_id: None,
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: String::new(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(state["state"], "splitting");
        let pending_id = state["pending_id"].as_str().unwrap().to_string();

        // The pending list shows it to the super user and
        // hides it from the member (anchor visibility).
        let Json(list) = list_module_import_pending_v2(State(st.clone()), headers(&super_token))
            .await
            .unwrap();
        assert_eq!(list["states"].as_array().unwrap().len(), 1);
        let Json(list) = list_module_import_pending_v2(State(st.clone()), headers(&member_token))
            .await
            .unwrap();
        assert_eq!(list["states"].as_array().unwrap().len(), 0);

        // Split steps land the pages; the completing step
        // reports done and the auto-index it built.
        let mut done = Value::Null;
        for _ in 0..8 {
            let Json(outcome) = split_module_import_page_v2(
                State(st.clone()),
                headers(&super_token),
                Path(pending_id.clone()),
                Json(ModuleImportSplitReq { index: None, batch_ms: None }),
            )
            .await
            .unwrap();
            if outcome["done"].as_bool().unwrap_or(false) {
                done = outcome;
                break;
            }
        }
        assert_eq!(done["done"], true);
        assert!(done["index_id"].is_string());
        let Json(list) = list_module_import_pending_v2(State(st.clone()), headers(&super_token))
            .await
            .unwrap();
        assert_eq!(list["states"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn server_import_lazy_duplicate_hold_decision_and_gates() {
        let (st, group_id, super_token, member_token) = fixture("hold");
        let deck = deck_bytes_multi(&["重一", "重二"]);
        // Land the deck once (one-shot) so its sequence
        // exists as an index.
        let opened = open_deck(&st, &super_token, "重导.pptx", &deck).await;
        let Json(_) = commit_module_import_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleImportCommitReq {
                filename: "重导.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: String::new(),
            }),
        )
        .await
        .unwrap();
        let modules_before = {
            let store = st.store.lock().unwrap();
            store.list_module_records().unwrap().len()
        };

        // The same deck opened lazy without acknowledging
        // the duplicate is held.
        let opened = open_deck(&st, &super_token, "重导.pptx", &deck).await;
        let Json(state) = open_module_import_lazy_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleImportOpenLazyReq {
                filename: "重导.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                acknowledge_duplicate: false,
                target_module_id: None,
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: String::new(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(state["state"], "dup_hold");
        assert!(state["duplicate"].is_object());
        let pending_id = state["pending_id"].as_str().unwrap().to_string();

        // A member may not drive someone else's record: the
        // anchor gate refuses the split before any step.
        let refused = split_module_import_page_v2(
            State(st.clone()),
            headers(&member_token),
            Path(pending_id.clone()),
            Json(ModuleImportSplitReq { index: None, batch_ms: None }),
        )
        .await;
        assert!(refused.is_err());

        // Abandon: the record and its placeholders go away.
        let Json(decided) = resolve_module_lazy_duplicate_v2(
            State(st.clone()),
            headers(&super_token),
            Path(pending_id.clone()),
            Json(ModuleImportDupDecisionReq { proceed: false }),
        )
        .await
        .unwrap();
        assert_eq!(decided["state"], "discarded");
        let Json(list) = list_module_import_pending_v2(State(st.clone()), headers(&super_token))
            .await
            .unwrap();
        assert_eq!(list["states"].as_array().unwrap().len(), 0);
        let store = st.store.lock().unwrap();
        assert_eq!(store.list_module_records().unwrap().len(), modules_before);
    }

    #[tokio::test]
    async fn server_import_lazy_fail_and_dismiss() {
        let (st, group_id, super_token, _member_token) = fixture("fail");
        let deck = deck_bytes_multi(&["败一", "败二"]);
        let opened = open_deck(&st, &super_token, "失败.pptx", &deck).await;
        let Json(state) = open_module_import_lazy_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleImportOpenLazyReq {
                filename: "失败.pptx".to_string(),
                data_base64: b64e(&deck),
                opened: serde_json::from_value(opened["opened"].clone()).unwrap(),
                plan: serde_json::from_value(opened["plan"].clone()).unwrap(),
                acknowledge_duplicate: true,
                target_module_id: None,
                group_id: group_id.clone(),
                folder_id: String::new(),
                index_folder_id: String::new(),
            }),
        )
        .await
        .unwrap();
        let pending_id = state["pending_id"].as_str().unwrap().to_string();
        let Json(failed) = fail_module_lazy_import_v2(
            State(st.clone()),
            headers(&super_token),
            Path(pending_id.clone()),
            Json(ModuleImportFailReq {
                error: "worker gave up".to_string(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(failed["state"], "failed");
        let Json(dismissed) = dismiss_module_lazy_import_v2(
            State(st.clone()),
            headers(&super_token),
            Path(pending_id.clone()),
        )
        .await
        .unwrap();
        assert_eq!(dismissed["ok"], true);
        let Json(list) = list_module_import_pending_v2(State(st.clone()), headers(&super_token))
            .await
            .unwrap();
        assert_eq!(list["states"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn server_import_index_failures_list_retry_and_dismiss() {
        let (st, group_id, super_token, member_token) = fixture("failures");
        // Manufacture a record through the real failure path
        // (line P5-5's own sabotage): a build whose entry
        // language the anchor version does not carry fails
        // the commit validation and is recorded.
        let (failure_id, version_id) = {
            let mut store = st.store.lock().unwrap();
            let deck = deck_bytes_multi(&["失手一", "失手二"]);
            let opened = store
                .open_module_import(&deck, Some("zh"), "失手稿.pptx")
                .unwrap();
            let landed = store
                .commit_module_import_new_modules(
                    &opened,
                    &opened.plan.clone(),
                    &deck,
                    "失手稿",
                    &group_id,
                    "",
                )
                .unwrap();
            let version_id = landed[0].1.id.clone();
            let mut wrong_language = landed.clone();
            wrong_language[0].3 = "en".to_string();
            let outcome = store.build_import_auto_index(
                &wrong_language,
                "失手稿.pptx",
                "失手稿",
                "tester",
                &group_id,
                "",
            );
            (
                outcome.failure_id.expect("the failure is recorded"),
                version_id,
            )
        };

        // The list shows it to the super user, hides it from
        // the member (group visibility), and the member may
        // not retry it (group publish).
        let Json(list) =
            list_module_import_index_failures_v2(State(st.clone()), headers(&super_token))
                .await
                .unwrap();
        assert_eq!(list["failures"].as_array().unwrap().len(), 1);
        assert_eq!(list["failures"][0]["id"], failure_id);
        let Json(list) =
            list_module_import_index_failures_v2(State(st.clone()), headers(&member_token))
                .await
                .unwrap();
        assert_eq!(list["failures"].as_array().unwrap().len(), 0);
        let refused = retry_module_import_index_failure_v2(
            State(st.clone()),
            headers(&member_token),
            Path(failure_id.clone()),
        )
        .await;
        assert!(refused.is_err());

        // A retry while the cause stands fails and keeps the
        // record; once the version gains the language, the
        // same record builds its index and clears.
        let still_failing = retry_module_import_index_failure_v2(
            State(st.clone()),
            headers(&super_token),
            Path(failure_id.clone()),
        )
        .await;
        assert!(still_failing.is_err());
        {
            let store = st.store.lock().unwrap();
            store.ensure_module_language(&version_id, "en").unwrap();
        }
        let Json(retried) = retry_module_import_index_failure_v2(
            State(st.clone()),
            headers(&super_token),
            Path(failure_id.clone()),
        )
        .await
        .unwrap();
        assert!(retried["index_id"].is_string());
        let Json(list) =
            list_module_import_index_failures_v2(State(st.clone()), headers(&super_token))
                .await
                .unwrap();
        assert_eq!(list["failures"].as_array().unwrap().len(), 0);

        // A second record, dismissed this time.
        let failure_id = {
            let mut store = st.store.lock().unwrap();
            let deck = deck_bytes_multi(&["弃一"]);
            let opened = store.open_module_import(&deck, Some("zh"), "弃稿.pptx").unwrap();
            let landed = store
                .commit_module_import_new_modules(
                    &opened,
                    &opened.plan.clone(),
                    &deck,
                    "弃稿",
                    &group_id,
                    "",
                )
                .unwrap();
            let version_id = landed[0].1.id.clone();
            // Line UJ: the imported version is the module's
            // formal version, and a module's last formal
            // version cannot be deleted — land a second
            // import into the module first, so the anchor
            // version can be purged at all.
            let keep = deck_bytes_multi(&["留一"]);
            store
                .import_module_pptx(&landed[0].0.id, "留稿.pptx", &keep, Some("zh"))
                .unwrap();
            store.delete_module_version(&version_id).unwrap();
            store.purge_module_version(&version_id).unwrap();
            let outcome = store.build_import_auto_index(
                &landed,
                "弃稿.pptx",
                "弃稿",
                "tester",
                &group_id,
                "",
            );
            outcome.failure_id.expect("the failure is recorded")
        };
        let Json(dismissed) = dismiss_module_import_index_failure_v2(
            State(st.clone()),
            headers(&super_token),
            Path(failure_id.clone()),
        )
        .await
        .unwrap();
        assert_eq!(dismissed["ok"], true);
        let Json(list) =
            list_module_import_index_failures_v2(State(st.clone()), headers(&super_token))
                .await
                .unwrap();
        assert_eq!(list["failures"].as_array().unwrap().len(), 0);
    }

    // The deck scaffold, copied from the local dispatch
    // tests (the same minimal in-memory PPTX the core import
    // suites build): stored (uncompressed) zip entries with
    // real CRCs.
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

    /// Line E: the server duplicate / transfer / reseat
    /// routes — whole-module copy with every active version,
    /// true version transfer demoting a formal and keeping
    /// the source's last formal, the paste-seam reseat, and
    /// the publish gates on all three.
    #[tokio::test]
    async fn server_module_duplicate_transfer_and_reseat_routes() {
        let (st, group_id, super_token, member_token) = fixture("dup-transfer");
        let (source_id, target_id, formal_id) = {
            let mut store = st.store.lock().unwrap();
            let source = store
                .create_module_in_group("源模块", "", &group_id, "folder-a")
                .unwrap();
            let target = store
                .create_module_in_group("目标模块", "", &group_id, "folder-a")
                .unwrap();
            let draft = store
                .create_module_version(&source.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page(&draft.id, "zh", "hash-a", "P1", "")
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Minor)
                .unwrap();
            store
                .create_module_version(&source.id, VersionKind::Draft, None)
                .unwrap();
            (source.id, target.id, formal.id)
        };

        // A member with no grants duplicates nothing.
        let denied = duplicate_module_v2(
            State(st.clone()),
            headers(&member_token),
            Path(source_id.clone()),
            Json(ModuleDuplicateReq { folder_id: None }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::FORBIDDEN);

        // Duplicate: fresh identity, source group, named
        // folder, formal + draft both aboard, formal number
        // kept, source untouched.
        let Json(copied) = duplicate_module_v2(
            State(st.clone()),
            headers(&super_token),
            Path(source_id.clone()),
            Json(ModuleDuplicateReq {
                folder_id: Some("folder-b".to_string()),
            }),
        )
        .await
        .unwrap();
        let copy_id = copied["module"]["id"].as_str().unwrap().to_string();
        let copy_formal_id;
        assert_ne!(copy_id, source_id);
        assert_eq!(copied["module"]["group_id"], group_id.as_str());
        assert_eq!(copied["module"]["folder_id"], "folder-b");
        {
            let store = st.store.lock().unwrap();
            let versions = store.list_module_versions(&copy_id).unwrap();
            assert_eq!(versions.len(), 2, "formal + draft both travel");
            let copied_formal = versions
                .iter()
                .find(|v| v.kind == VersionKind::Formal)
                .expect("formal travels");
            assert!(copied_formal.number.is_some());
            assert_ne!(copied_formal.id, formal_id);
            copy_formal_id = copied_formal.id.clone();
            assert_eq!(store.list_module_versions(&source_id).unwrap().len(), 2);
        }

        // Transfer: a member with no grants transfers
        // nothing. (Transferring the source's last formal
        // is the merge case, exercised at the end.)
        let denied = transfer_module_version_v2(
            State(st.clone()),
            headers(&member_token),
            Path(formal_id.clone()),
            Json(ModuleVersionTransferReq {
                target_module_id: target_id.clone(),
            }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::FORBIDDEN);
        // With a second formal standing, the first truly
        // transfers: same identity, arrives a numberless
        // draft in the target.
        {
            let mut store = st.store.lock().unwrap();
            let draft = store
                .create_module_version(&source_id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page(&draft.id, "zh", "hash-b", "P2", "")
                .unwrap();
            store
                .formalize_module_version(&draft.id, Increment::Minor)
                .unwrap();
        }
        let Json(moved) = transfer_module_version_v2(
            State(st.clone()),
            headers(&super_token),
            Path(formal_id.clone()),
            Json(ModuleVersionTransferReq {
                target_module_id: target_id.clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(moved["version"]["id"], formal_id.as_str());
        assert_eq!(moved["version"]["module_id"], target_id.as_str());
        assert_eq!(moved["version"]["kind"], "draft");
        assert_eq!(moved["version"]["number"], Value::Null);
        {
            let store = st.store.lock().unwrap();
            let remaining = store.list_module_versions(&source_id).unwrap();
            assert_eq!(
                remaining
                    .iter()
                    .filter(|v| v.kind == VersionKind::Formal)
                    .count(),
                1,
                "source keeps one formal"
            );
        }

        // Reseat: the target seats in front of the source in
        // their shared folder group; a member reseats
        // nothing.
        let denied = reseat_modules_v2(
            State(st.clone()),
            headers(&member_token),
            Json(ModuleReseatReq {
                ids: vec![target_id.clone()],
                before_id: Some(source_id.clone()),
            }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::FORBIDDEN);
        let Json(reseated) = reseat_modules_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleReseatReq {
                ids: vec![target_id.clone()],
                before_id: Some(source_id.clone()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(reseated["reseated"], 1);
        {
            let store = st.store.lock().unwrap();
            let target = store.get_module_record(&target_id).unwrap().unwrap();
            let source = store.get_module_record(&source_id).unwrap().unwrap();
            assert!(target.seat >= 1 && target.seat < source.seat);
        }

        // Last-formal transfer is a whole-module merge
        // (448ebcd5, user ruling 2026-12-20: the merge
        // path is exempt from the merge-confirmation
        // dialog): transferring the copy's only formal
        // dissolves the copy into the target -- the
        // formal keeps its identity and number, the
        // remaining draft travels with it, and the
        // source module is gone rather than left with
        // no formal version.
        let Json(merged) = transfer_module_version_v2(
            State(st.clone()),
            headers(&super_token),
            Path(copy_formal_id.clone()),
            Json(ModuleVersionTransferReq {
                target_module_id: target_id.clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(merged["version"]["id"], copy_formal_id.as_str());
        assert_eq!(merged["version"]["module_id"], target_id.as_str());
        assert_eq!(merged["version"]["kind"], "formal");
        assert!(merged["version"]["number"].is_string());
        {
            let store = st.store.lock().unwrap();
            assert!(
                store.get_module_record(&copy_id).unwrap().is_none(),
                "last-formal merge dissolves the source module"
            );
            let target_versions = store.list_module_versions(&target_id).unwrap();
            assert!(
                target_versions.iter().any(|v| v.id == copy_formal_id),
                "merged formal lands in the target"
            );
        }
    }

    /// Tail line C: the server index / product / material
    /// duplicate+transfer routes — index structure copy by
    /// reference with the paste-seam reorder, product deep
    /// copy into the copier's ownership, material row copy
    /// with all fields and true transfer, and the gates on
    /// every arm (publish for indexes, read for duplicate
    /// sources, own for write targets).
    #[tokio::test]
    async fn server_index_product_material_duplicate_transfer_routes() {
        let (st, group_id, super_token, member_token) = fixture("tail-c");
        let (member_id, index_id, other_index_id, admin_product_id, own_product_id, material_id) = {
            let mut store = st.store.lock().unwrap();
            let member_id = store.user_by_username("member").unwrap().id;
            // One module + formal so the index head carries a
            // real entry; the copy must reference, not clone.
            let module = store
                .create_module_in_group("被引模块", "", &group_id, "")
                .unwrap();
            let draft = store
                .create_module_version(&module.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page(&draft.id, "zh", "hash-a", "P1", "")
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Minor)
                .unwrap();
            let index = store
                .create_module_index_in_group("源索引", &group_id, "folder-a")
                .unwrap();
            let entry = qimu_core::module_model::ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: "zh".into(),
                policy_json: "{\"mode\":\"latest\"}".into(),
                entry_json: format!(
                    "{{\"module_id\":\"{}\",\"version_id\":\"{}\"}}",
                    module.id, formal.id
                ),
            };
            store
                .commit_module_index_entries(&index.id, "main", "me", "seed", &[entry])
                .unwrap();
            let other = store
                .create_module_index_in_group("邻索引", &group_id, "folder-a")
                .unwrap();
            // A dispatched (admin) product with a filed intro
            // row, and the member's own product as the write
            // target.
            let admin = store
                .create_product("下发产品", "介绍", "admin", "", None)
                .unwrap();
            let folder = store
                .create_product_material_folder(&admin.id, "", "资料")
                .unwrap();
            let material = store
                .add_product_material_body(
                    &admin.id, "intro", "介绍", "", "", "", "", "正文",
                )
                .unwrap();
            store.move_product_material(&material.id, &folder.id).unwrap();
            let own = store
                .create_product("我的产品", "", "personal", &member_id, None)
                .unwrap();
            (member_id, index.id, other.id, admin.id, own.id, material.id)
        };

        // Index duplicate: a member with no grants copies
        // nothing; the super copy is a fresh identity in the
        // source group and named folder, head entries
        // verbatim by reference.
        let denied = duplicate_module_index_v2(
            State(st.clone()),
            headers(&member_token),
            Path(index_id.clone()),
            Json(ModuleIndexDuplicateReq { folder_id: None }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::FORBIDDEN);
        let Json(copied) = duplicate_module_index_v2(
            State(st.clone()),
            headers(&super_token),
            Path(index_id.clone()),
            Json(ModuleIndexDuplicateReq {
                folder_id: Some("folder-a".to_string()),
            }),
        )
        .await
        .unwrap();
        let copy_index_id = copied["index"]["id"].as_str().unwrap().to_string();
        assert_ne!(copy_index_id, index_id);
        assert_eq!(copied["index"]["group_id"], group_id.as_str());
        assert_eq!(copied["index"]["name"], "源索引 副本");
        {
            let store = st.store.lock().unwrap();
            let head = store
                .get_module_index_branch_head(&copy_index_id, "main")
                .unwrap()
                .expect("copy head");
            let entries = store.read_module_index_entries(&head).unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].policy_json, "{\"mode\":\"latest\"}");
        }
        // Reorder: the copy seats first in its group; a
        // member reorders nothing; an empty order refuses
        // in the local words.
        let denied = reorder_module_indexes_v2(
            State(st.clone()),
            headers(&member_token),
            Json(ModuleIndexReorderReq {
                index_ids: vec![copy_index_id.clone()],
            }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::FORBIDDEN);
        let empty = reorder_module_indexes_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleIndexReorderReq { index_ids: vec![] }),
        )
        .await;
        assert!(empty.is_err());
        let Json(_) = reorder_module_indexes_v2(
            State(st.clone()),
            headers(&super_token),
            Json(ModuleIndexReorderReq {
                index_ids: vec![
                    copy_index_id.clone(),
                    index_id.clone(),
                    other_index_id.clone(),
                ],
            }),
        )
        .await
        .unwrap();
        {
            let store = st.store.lock().unwrap();
            let seat = |id: &str| store.get_module_index(id).unwrap().unwrap().seat;
            assert!(seat(&copy_index_id) < seat(&index_id));
            assert!(seat(&index_id) < seat(&other_index_id));
        }

        // Product duplicate: deep copy with material rows
        // aboard into the copier's ownership. (The
        // dispatched gate is enterprise-off here, so the
        // member's read of the admin product refuses below;
        // the super copy proves the admin source, and the
        // member's own product proves the member path.)
        let Json(copied) = duplicate_product_h(
            State(st.clone()),
            headers(&super_token),
            Path(admin_product_id.clone()),
            Json(ProductDuplicateReq { folder_id: None }),
        )
        .await
        .unwrap();
        assert_eq!(copied["product"]["origin"], "personal");
        assert_eq!(copied["materials"].as_array().unwrap().len(), 1);
        assert_eq!(copied["materials"][0]["body"], "正文");
        let Json(copied) = duplicate_product_h(
            State(st.clone()),
            headers(&member_token),
            Path(own_product_id.clone()),
            Json(ProductDuplicateReq {
                folder_id: Some(Value::Null),
            }),
        )
        .await
        .unwrap();
        assert_eq!(copied["product"]["owner_id"], member_id.as_str());
        assert_eq!(copied["product"]["folder_id"], Value::Null);
        // Someone else's personal product reads as not found.
        let denied = duplicate_product_h(
            State(st.clone()),
            headers(&member_token),
            Path(admin_product_id.clone()),
            Json(ProductDuplicateReq { folder_id: None }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::NOT_FOUND);

        // Material duplicate: all fields into the member's
        // own product (super reads the admin source); a
        // target the caller does not own refuses.
        let Json(row) = duplicate_product_material_h(
            State(st.clone()),
            headers(&super_token),
            Path((admin_product_id.clone(), material_id.clone())),
            Json(ProductMaterialMoveReq {
                target_product_id: Some(own_product_id.clone()),
            }),
        )
        .await
        .unwrap();
        assert_ne!(row["id"].as_str().unwrap(), material_id);
        assert_eq!(row["product_id"], own_product_id.as_str());
        assert_eq!(row["body"], "正文");
        assert_eq!(row["folder_id"], "", "cross-product copy lands unfiled");
        let denied = duplicate_product_material_h(
            State(st.clone()),
            headers(&member_token),
            Path((own_product_id.clone(), row["id"].as_str().unwrap().to_string())),
            Json(ProductMaterialMoveReq {
                target_product_id: Some(admin_product_id.clone()),
            }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::NOT_FOUND);

        // Material transfer: identity survives between the
        // member's own products; moving a row out of the
        // admin product refuses (not own).
        let own_copy_id = copied["product"]["id"].as_str().unwrap().to_string();
        let row_id = row["id"].as_str().unwrap().to_string();
        let Json(moved) = transfer_product_material_h(
            State(st.clone()),
            headers(&member_token),
            Path((own_product_id.clone(), row_id.clone())),
            Json(ProductMaterialMoveReq {
                target_product_id: Some(own_copy_id.clone()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(moved["id"], row_id.as_str());
        assert_eq!(moved["product_id"], own_copy_id.as_str());
        let denied = transfer_product_material_h(
            State(st.clone()),
            headers(&member_token),
            Path((admin_product_id.clone(), material_id.clone())),
            Json(ProductMaterialMoveReq {
                target_product_id: Some(own_product_id.clone()),
            }),
        )
        .await;
        assert_eq!(denied.unwrap_err().0, StatusCode::NOT_FOUND);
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
            "<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, i + 1));
            pres_rels.push((format!("rId{}", i + 1), "slide".into(), format!("slides/slide{i}.xml")));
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
            ("_rels/.rels".into(), rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes()),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            ("ppt/_rels/presentation.xml.rels".into(), rels_xml(&pres_rels_refs).into_bytes()),
        ];
        for (i, text) in texts.iter().enumerate() {
            let slide = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"                  xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>                 </p:spTree></p:cSld></p:sld>"
            );
            parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
            parts.push((
                format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
                rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into_bytes(),
            ));
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>".as_bytes().to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>".as_bytes().to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>".as_bytes().to_vec(),
        ));
        build_zip(&parts)
    }
}
