use super::*;

// ---------------- products (product module phase 1) ----------------
//
// Products are working data in the same Store the local
// library uses; this face serves the organization side: a
// member's own products held here, products a share grants
// them, and the dispatched (admin-origin) catalog behind the
// enterprise gate. Personal CRUD is NOT subscription-gated
// (it is the base the share funnel stands on, like units);
// the DISPATCH sync face is: `products` must be effective in
// the enterprise gates or it fails closed.

pub(crate) fn product_json(store: &Store, p: &ProductRec, with_materials: bool) -> SResult<Value> {
    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
    let materials = store.list_product_materials(&p.id)?;
    if with_materials {
        v["materials"] = serde_json::to_value(&materials).unwrap_or(Value::Null);
        // Line T4: the per-product material file tree
        // rides every whole-product payload (dispatched
        // catalog, admin list, create/patch answers), so
        // a recipient's tree presentation never waits on
        // a second fetch and the admin face manages the
        // same tree members see.
        v["material_folders"] = serde_json::to_value(
            store.list_product_material_folders(&p.id)?,
        )
        .unwrap_or(Value::Null);
    } else {
        v["material_count"] = json!(materials.len());
        let mut kinds = serde_json::Map::new();
        for m in &materials {
            let n = kinds.get(&m.kind).and_then(|x| x.as_i64()).unwrap_or(0);
            kinds.insert(m.kind.clone(), json!(n + 1));
        }
        v["material_kinds"] = Value::Object(kinds);
    }
    Ok(v)
}

/// The caller's own product (owner posture, the assembly
/// rule): someone else's product id reads as not found —
/// sharing, not id-guessing, is the access channel.
pub(crate) fn own_product(
    store: &Store,
    user: &UserRec,
    id: &str,
) -> Result<ProductRec, (StatusCode, Json<Value>)> {
    match store.get_product(id) {
        Ok(p) if p.owner_id == user.id || user.role == "super" => Ok(p),
        _ => Err(not_found()),
    }
}

pub(crate) async fn list_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_subscribed, effective) = enterprise_effective(&store);
    let dispatched_on = effective
        .get("products")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut out = Vec::new();
    for p in store.list_products().map_err(bad)? {
        if p.origin == "admin" && !dispatched_on && user.role != "super" {
            continue;
        }
        if store.product_access(&user, &p).map_err(bad)? {
            out.push(product_json(&store, &p, false).map_err(bad)?);
        }
    }
    Ok(Json(json!({ "products": out })))
}

#[derive(Deserialize)]
pub(crate) struct ProductReq {
    name: String,
    #[serde(default)]
    intro: String,
    folder_id: Option<String>,
}

pub(crate) async fn create_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProductReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("产品名称不能为空"));
    }
    let store = st.store.lock().unwrap();
    let p = store
        .create_product(
            name,
            req.intro.trim(),
            "personal",
            &user.id,
            req.folder_id.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(product_json(&store, &p, true).map_err(bad)?))
}

pub(crate) async fn get_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let p = match store.get_product(&id) {
        Ok(p) => p,
        Err(_) => return Err(not_found()),
    };
    if p.origin == "admin" && user.role != "super" {
        let (_subscribed, effective) = enterprise_effective(&store);
        let dispatched_on = effective
            .get("products")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !dispatched_on {
            return Err(not_found());
        }
    }
    if !store.product_access(&user, &p).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(json!({
        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
        "materials": serde_json::to_value(store.list_product_materials(&p.id).map_err(bad)?).unwrap_or(Value::Null),
        "material_folders": serde_json::to_value(store.list_product_material_folders(&p.id).map_err(bad)?).unwrap_or(Value::Null),
    })))
}

/// A product the caller may read whole (tail line C): the
/// detail read's posture — the dispatched-catalog gate for
/// admin rows, then `product_access` (own, super, admin
/// on-shelf, or a live share); anything else reads as not
/// found. The duplicate route gates its source here: what
/// the caller may open whole, they may deep-copy into a
/// personal product of their own.
fn product_for_read(
    store: &Store,
    user: &UserRec,
    id: &str,
) -> Result<ProductRec, (StatusCode, Json<Value>)> {
    let p = match store.get_product(id) {
        Ok(p) => p,
        Err(_) => return Err(not_found()),
    };
    if p.origin == "admin" && user.role != "super" {
        let (_subscribed, effective) = enterprise_effective(store);
        let dispatched_on = effective
            .get("products")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !dispatched_on {
            return Err(not_found());
        }
    }
    if !store.product_access(user, &p).map_err(bad)? {
        return Err(not_found());
    }
    Ok(p)
}

/// One product material under the caller's access (the
/// detail read's posture: someone else's product reads
/// as not found).
fn product_material_for_access(
    store: &Store,
    user: &UserRec,
    product_id: &str,
    material_id: &str,
) -> Result<qimu_core::store::ProductMaterialRec, (StatusCode, Json<Value>)> {
    let p = match store.get_product(product_id) {
        Ok(p) => p,
        Err(_) => return Err(not_found()),
    };
    if p.origin == "admin" && user.role != "super" {
        let (_subscribed, effective) = enterprise_effective(&store);
        let dispatched_on = effective
            .get("products")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !dispatched_on {
            return Err(not_found());
        }
    }
    if !store.product_access(user, &p).map_err(bad)? {
        return Err(not_found());
    }
    match store.get_product_material(material_id) {
        Ok(m) if m.product_id == product_id => Ok(m),
        _ => Err(not_found()),
    }
}

/// One canonical material's presentation facts at a
/// language (line SR2-b) — the server twin of the local
/// dispatch arm of the same path: the cover version its
/// resolved sequence leads with, whether the whole
/// sequence landed in the requested language, the
/// review mark the cover version carries, and the
/// languages the material can present. Legacy materials
/// answer `canonical: false` and keep their standing
/// presentation paths.
pub(crate) async fn get_product_material_presentation_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let m = product_material_for_access(&store, &user, &id, &mid)?;
    let language = query
        .get("language")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    match store
        .product_material_presentation(&m, language.as_deref())
        .map_err(bad)?
    {
        Some(pres) => Ok(Json(json!({
            "canonical": true,
            "cover_vid": pres.cover_version_id,
            "landed_language": pres.landed_language,
            "page_count": pres.page_count,
            "all_in_language": pres.all_in_language,
            "mark": pres.mark_source,
            "languages": pres.languages,
            "ref_status": pres.ref_status,
            "ref_title": pres.ref_title,
        }))),
        None => Ok(Json(json!({ "canonical": false }))),
    }
}

/// The deck bytes of one canonical product material
/// (line SR2-b): core's `product_material_export` — the
/// canonical export snapshot itself — assembled with the
/// entries' speaker scripts written back, the same
/// intermediate deck the local assembly produces, so a
/// product share takes the material's pages from one
/// source whichever seat assembles them. Legacy
/// materials keep their standing acquisition paths and
/// are refused here.
pub(crate) async fn export_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    body: Option<Json<Value>>,
) -> Api<Value> {
    product_material_pptx_request(st, headers, (id, mid), body, false).await
}

pub(crate) async fn estimate_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    body: Option<Json<Value>>,
) -> Api<Value> {
    product_material_pptx_request(st, headers, (id, mid), body, true).await
}

async fn product_material_pptx_request(
    st: St,
    headers: HeaderMap,
    (id, mid): (String, String),
    body: Option<Json<Value>>,
    estimate_only: bool,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Verify 5619ac56: direct playback presents the
    // language the product face stands in; the standing
    // callers send no language and keep the neutral
    // resolution.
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
            let store = st.store.lock().unwrap();
            let m = product_material_for_access(&store, &user, &id, &mid)?;
            let Some((pkgs, bindings, binding_scripts)) =
                store
                    .product_material_export(&m, language.as_deref())
                    .map_err(bad)?
            else {
                return Err(bad("该材料不是 canonical 引用"));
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

#[derive(Deserialize)]
pub(crate) struct ProductMaterialFileReq {
    file_name: String,
    data_base64: String,
}

/// POST /v1/products/:id/materials/file — upload one
/// file material's bytes into the server blob store
/// (product snapshot line): the answer is the blob
/// form path the material row then carries, so a
/// video / PDF / Word / 3D material on a server-held
/// product (own or admin-dispatched) is portable —
/// recipients open it and the snapshot carries it —
/// instead of naming a path on the uploader's disk.
/// Owner posture, like the material add beside it
/// (a super uploading into a dispatched product
/// passes the same gate).
pub(crate) async fn upload_product_material_file_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductMaterialFileReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let bytes = b64d(&req.data_base64)?;
    if bytes.is_empty() {
        return Err(bad("材料文件为空"));
    }
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    let hash = store.file_put(&bytes).map_err(bad)?;
    Ok(Json(json!({
        "path": qimu_core::store_misc::product_material_blob_path(&hash, &req.file_name),
        "hash": hash,
    })))
}

/// GET /v1/products/:id/materials/:mid/file — one file
/// material's bytes under the detail read's access
/// funnel (product snapshot line): how a recipient
/// opens a shared/dispatched product's video, PDF,
/// Word or 3D material, and how the cache landing
/// pulls it into the local library. A legacy
/// path-form row whose file stands on this server is
/// served from that path; one that names another
/// machine's disk answers honestly.
pub(crate) async fn get_product_material_file_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let m = product_material_for_access(&store, &user, &id, &mid)?;
    if !qimu_core::store_misc::product_material_is_file_kind(&m.kind) {
        return Err(bad("该材料不是文件材料"));
    }
    let (file_name, bytes) =
        match qimu_core::store_misc::product_material_blob_ref(&m.path) {
            Some((hash, name)) => {
                (name, store.file_get(&hash).map_err(bad)?)
            }
            None => {
                // Q1: a legacy path-form row names a path
                // its adder typed — serving it verbatim
                // read any file the server process can
                // read. Only paths inside the store root
                // (canonicalized, so `..` and symlinks
                // cannot walk out) are served; anything
                // else answers as not on this server.
                let confined = legacy_material_path(store.root(), &m.path)
                    .ok_or_else(|| bad("该材料文件不在服务器上"))?;
                let name = confined
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "material.bin".to_string());
                let bytes = std::fs::read(&confined)
                    .map_err(|_| bad("该材料文件不在服务器上"))?;
                (name, bytes)
            }
        };
    Ok(Json(json!({
        "file_name": file_name,
        "data_base64": b64e(&bytes),
    })))
}

#[derive(Deserialize)]
pub(crate) struct ProductPatchReq {
    name: Option<String>,
    intro: Option<String>,
    cover_ref: Option<String>,
    // Absent = keep, null = clear, string = set.
    folder_id: Option<Value>,
}

pub(crate) async fn patch_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    let folder = match &req.folder_id {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => return Err(bad("folder_id 必须为字符串或 null")),
    };
    let name = req.name.as_deref().map(str::trim);
    if matches!(name, Some("")) {
        return Err(bad("产品名称不能为空"));
    }
    let p = store
        .update_product(
            &id,
            name,
            req.intro.as_deref(),
            req.cover_ref.as_deref(),
            folder,
        )
        .map_err(bad)?;
    Ok(Json(product_json(&store, &p, true).map_err(bad)?))
}

pub(crate) async fn delete_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    store.delete_product(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ProductMaterialReq {
    kind: String, // ppt | pdf | link | video | word | excel | model3d | intro | photo
    #[serde(default)]
    title: String,
    #[serde(default)]
    ref_kind: String, // ppt (new): module_index | module_version; stock rows may still carry deck | index
    #[serde(default)]
    ref_id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    body: String,
    /// Line T4: file the new material under this folder
    /// of the same product's tree ('' / absent = unfiled).
    #[serde(default)]
    folder_id: String,
}

/// One NEW material's shape rules, shared by the personal
/// face and the phase-2 admin face. This is the creation
/// gate only: it runs on the two add handlers and nowhere
/// else. Stock rows are read through paths that never pass
/// this gate, so existing materials keep loading in every
/// form they were stored in.
///
/// Line R7a (D5): for ppt materials the legacy targets
/// deck / index can no longer be created — only the
/// canonical targets module_index / module_version (line
/// SR2-a) pass. The materials table's open (ref_kind,
/// ref_id) shape is unchanged; the legacy stock rows are
/// discarded with their read arms by line R7b.
pub(crate) fn validate_new_product_material(req: &ProductMaterialReq) -> Result<(), (StatusCode, Json<Value>)> {
    match req.kind.as_str() {
        "ppt" => {
            if !matches!(
                req.ref_kind.as_str(),
                "module_index" | "module_version" | "showroom"
            ) || req.ref_id.trim().is_empty()
            {
                return Err(bad("PPT 材料必须指向一个索引、模块版本或已发布演示"));
            }
        }
        "pdf" | "video" | "word" | "excel" | "model3d" | "photo" => {
            if req.path.trim().is_empty() {
                return Err(bad("文件材料必须带文件路径"));
            }
        }
        "link" => {
            if req.url.trim().is_empty() {
                return Err(bad("链接材料必须带 URL"));
            }
        }
        "intro" => {
            if req.body.trim().is_empty() && req.title.trim().is_empty() {
                return Err(bad("产品介绍材料必须带标题或正文"));
            }
        }
        _ => {
            return Err(bad(
                "材料类型只能是 ppt、pdf、link、video、word、excel、model3d、intro 或 photo",
            ))
        }
    }
    Ok(())
}

/// Q1 revalidation for a new PPT material's reference:
/// the adder must actually hold the referenced index /
/// version under the canonical read funnels (group
/// visibility, or a live share for an index). Without
/// this, naming an invisible group's index id in one's
/// own product turned the material export / snapshot
/// seats into a read channel for content the adder
/// never held. Unknown and unheld references both read
/// as not found.
fn validate_material_ref_access(
    store: &Store,
    user: &UserRec,
    req: &ProductMaterialReq,
) -> Result<(), (StatusCode, Json<Value>)> {
    // Q1 fix-forward: a file material added on the server
    // names its bytes by blob form, or by a legacy path
    // inside the store root. An adder-typed path anywhere
    // else on the server filesystem is refused at the
    // door, so no later seat (file endpoint, snapshot
    // assembly) can be turned into a read channel.
    if qimu_core::store_misc::product_material_is_file_kind(&req.kind)
        && qimu_core::store_misc::product_material_blob_ref(&req.path)
            .is_none()
        && legacy_material_path(store.root(), &req.path).is_none()
    {
        return Err(bad(
            "文件材料必须先上传到服务器，不能填写服务器上的文件路径",
        ));
    }
    if req.kind != "ppt" {
        return Ok(());
    }
    match req.ref_kind.as_str() {
        "module_index" => {
            let index = store
                .get_module_index(req.ref_id.trim())
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.module_index_access(user, &index).map_err(bad)? {
                return Err(not_found());
            }
        }
        "module_version" => {
            let version = store
                .get_module_version(req.ref_id.trim())
                .map_err(bad)?
                .ok_or_else(not_found)?;
            let module = store
                .get_module_record(&version.module_id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.can_see_group(user, &module.group_id).map_err(bad)? {
                return Err(not_found());
            }
        }
        // Line C-demo: only a currently published demo
        // may be referenced anew.
        "showroom" => {
            store
                .validate_showroom_material_ref(req.ref_id.trim())
                .map_err(bad)?;
        }
        _ => {}
    }
    Ok(())
}

pub(crate) async fn add_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductMaterialReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    validate_new_product_material(&req)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    validate_material_ref_access(&store, &user, &req)?;
    let m = add_material_filed(&store, &id, &req)?;
    Ok(Json(serde_json::to_value(&m).unwrap_or(Value::Null)))
}

pub(crate) async fn delete_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    let m = store.get_product_material(&mid).map_err(|_| not_found())?;
    if m.product_id != id {
        return Err(not_found());
    }
    store.delete_product_material(&mid).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn list_product_folders_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Shared FolderRec rows under the product domain's
    // standing visibility rule (own folders + the admin
    // catalog — the filter now lives in core's
    // list_product_folder_recs): since the convergence the
    // client feeds these rows to the shared folder tree,
    // which reads the shared record shape.
    let out: Vec<Value> = store
        .list_product_folder_recs(&user.id)
        .map_err(bad)?
        .into_iter()
        .map(|f| serde_json::to_value(&f).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "folders": out })))
}

#[derive(Deserialize)]
pub(crate) struct ProductFolderReq {
    name: String,
}

pub(crate) async fn create_product_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProductFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("文件夹名称不能为空"));
    }
    let store = st.store.lock().unwrap();
    let f = store
        .create_product_folder(name, &user.id, "personal")
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&f).unwrap_or(Value::Null)))
}

pub(crate) async fn delete_product_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let f = store.get_product_folder(&id).map_err(|_| not_found())?;
    if f.owner_id != user.id && user.role != "super" {
        return Err(not_found());
    }
    store.delete_product_folder(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// The dispatch sync face (phase 2 pulls this; phase 1 ships
/// the gate and the payload shape): every admin-origin
/// product with its materials. Fail-closed — the enterprise
/// `products` feature must be effective, or the face refuses
/// outright, subscription or not.
pub(crate) async fn dispatched_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_subscribed, effective) = enterprise_effective(&store);
    let on = effective
        .get("products")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !on {
        return Err(err(
            StatusCode::FORBIDDEN,
            "产品下发未开启（需要企业订阅并打开「产品下发」开关）",
        ));
    }
    let mut out = Vec::new();
    for p in store.list_products().map_err(bad)? {
        if p.origin == "admin" && p.status != "off" {
            out.push(product_json(&store, &p, true).map_err(bad)?);
        }
    }
    Ok(Json(json!({ "products": out })))
}

// ---------------- product dispatch admin (phase 2) ----------------
//
// The management face for the dispatched catalog: a server
// administrator (super) creates and maintains admin-origin
// products and their materials here. Every handler is
// super-gated and only ever touches origin='admin' rows — a
// member's personal product id reads as not found, exactly
// like the owner posture on the personal face. Shelf state
// rides the row: withdrawing a product removes it from the
// dispatch payload (see dispatched_products_h) without
// deleting anything, so re-shelving restores the same entry.
// The management UI lives on the client's enterprise
// settings page, next to the `products` feature switch.

pub(crate) fn require_super(user: &UserRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role != "super" {
        return Err(forbidden());
    }
    Ok(())
}

pub(crate) fn admin_product(store: &Store, id: &str) -> Result<ProductRec, (StatusCode, Json<Value>)> {
    match store.get_product(id) {
        Ok(p) if p.origin == "admin" => Ok(p),
        _ => Err(not_found()),
    }
}

pub(crate) async fn list_admin_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    let mut out = Vec::new();
    for p in store.list_products().map_err(bad)? {
        if p.origin == "admin" {
            out.push(product_json(&store, &p, true).map_err(bad)?);
        }
    }
    Ok(Json(json!({ "products": out })))
}

pub(crate) async fn create_admin_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProductReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("产品名称不能为空"));
    }
    let store = st.store.lock().unwrap();
    let p = store
        .create_product(
            name,
            req.intro.trim(),
            "admin",
            "",
            req.folder_id.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(product_json(&store, &p, true).map_err(bad)?))
}

pub(crate) async fn patch_admin_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    let folder = match &req.folder_id {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => return Err(bad("folder_id 必须为字符串或 null")),
    };
    let name = req.name.as_deref().map(str::trim);
    if matches!(name, Some("")) {
        return Err(bad("产品名称不能为空"));
    }
    let p = store
        .update_product(
            &id,
            name,
            req.intro.as_deref(),
            req.cover_ref.as_deref(),
            folder,
        )
        .map_err(bad)?;
    Ok(Json(product_json(&store, &p, true).map_err(bad)?))
}

pub(crate) async fn delete_admin_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    store.delete_product(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ProductShelfReq {
    on: bool,
}

/// POST /v1/admin/products/:id/shelf — the admin-product
/// takedown door (user ruling 2026-12-15): an admin
/// delete of a dispatched product is a takedown, shelf
/// off for the whole organization while already-cached
/// copies stand; re-shelving restores the same entry.
/// The gate is core's one takedown resolution
/// (`can_takedown_admin_product` — the dispatching admin
/// level, super, over an origin='admin' row), shared with
/// the client's delete verdict; a member / dept_admin
/// delete never reaches here (their client removes the
/// entry from their own list). Both directions audit.
pub(crate) async fn shelf_admin_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductShelfReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !store.can_takedown_admin_product(&user, &id).map_err(bad)? {
        return Err(forbidden());
    }
    let p = store
        .audited_org_mutation(
            &user,
            if req.on {
                "product.shelf_on"
            } else {
                "product.takedown"
            },
            || {
                let p =
                    store.set_product_status(&id, if req.on { "on" } else { "off" })?;
                Ok((p, id.clone(), String::new()))
            },
        )
        .map_err(bad)?;
    Ok(Json(product_json(&store, &p, true).map_err(bad)?))
}

pub(crate) async fn add_admin_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductMaterialReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    validate_new_product_material(&req)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    validate_material_ref_access(&store, &user, &req)?;
    let m = add_material_filed(&store, &id, &req)?;
    Ok(Json(serde_json::to_value(&m).unwrap_or(Value::Null)))
}

pub(crate) async fn delete_admin_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    let m = store.get_product_material(&mid).map_err(|_| not_found())?;
    if m.product_id != id {
        return Err(not_found());
    }
    store.delete_product_material(&mid).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn create_admin_product_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProductFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("文件夹名称不能为空"));
    }
    let store = st.store.lock().unwrap();
    let f = store
        .create_product_folder(name, "", "admin")
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&f).unwrap_or(Value::Null)))
}

pub(crate) async fn delete_admin_product_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    let f = store.get_product_folder(&id).map_err(|_| not_found())?;
    if f.origin != "admin" {
        return Err(not_found());
    }
    store.delete_product_folder(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Stamp every request with its TCP peer IP (header
/// `x-qimu-peer-ip`) for session records and the standalone
/// loopback mapping. The value is written here, from the socket —
/// a client-sent header of the same name is replaced, never read.
pub(crate) async fn peer_ip_layer(
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Ok(v) = addr.ip().to_string().parse::<axum::http::HeaderValue>() {
        req.headers_mut().insert("x-qimu-peer-ip", v);
    }
    next.run(req).await
}


/// Product duplicate body (tail line C): `folder_id`
/// absent files the copy with its source, null/"" unfiles
/// it, a string files it there — the local dispatch's
/// exact reading.
#[derive(Deserialize)]
pub(crate) struct ProductDuplicateReq {
    #[serde(default)]
    pub(crate) folder_id: Option<Value>,
}

/// Material copy/transfer body (tail line C): the product
/// the row lands in; absent/empty is its own product, the
/// local dispatch's exact reading.
#[derive(Deserialize)]
pub(crate) struct ProductMaterialMoveReq {
    #[serde(default)]
    pub(crate) target_product_id: Option<String>,
}

/// Deep-copy a product (tail line C, user ruling
/// 2026-12-15: 产品复制＝深复制，材料行复制、被引不复制；
/// the local dispatch's POST /v1/products/:id/duplicate
/// twin): header, whole material file tree (folders
/// re-minted, parents remapped) and every material row
/// with all its fields — what the rows reference never
/// copies (core `duplicate_product`). The source gates on
/// read access (own, shared, or the dispatched catalog);
/// the copy is the copier's own personal product, owner
/// the caller, even off an admin or shared source.
pub(crate) async fn duplicate_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductDuplicateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    product_for_read(&store, &user, &id)?;
    let folder_id = match &req.folder_id {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => return Err(bad("folder_id 必须为字符串或 null")),
    };
    let p = store
        .duplicate_product(&id, folder_id, &user.id)
        .map_err(bad)?;
    Ok(Json(json!({
        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
        "materials": serde_json::to_value(
            store.list_product_materials(&p.id).map_err(bad)?,
        )
        .unwrap_or(Value::Null),
    })))
}

/// Copy one material row with all its fields into the
/// target product (tail line C, user ruling 2026-12-15:
/// 材料复制＝材料行全字段；the local dispatch's POST
/// /v1/products/:id/materials/:mid/duplicate twin): kind,
/// title, reference, path, url and body verbatim — what
/// the row references never copies (core
/// `duplicate_product_material`; the file-tree folder
/// carries only within the same product). The source
/// gates on read access, so a row off a shared or
/// dispatched product copies into the caller's own; the
/// target must be the caller's own product.
pub(crate) async fn duplicate_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    Json(req): Json<ProductMaterialMoveReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    product_material_for_access(&store, &user, &id, &mid)?;
    let target = req
        .target_product_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&id);
    own_product(&store, &user, target)?;
    let m = store
        .duplicate_product_material(&mid, target)
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&m).unwrap_or(Value::Null)))
}

/// Move one material row to another product (tail line C:
/// the material cut's true move — identity survives, all
/// fields verbatim; the local dispatch's POST
/// /v1/products/:id/materials/:mid/transfer twin, core
/// `transfer_product_material`). Both ends must be the
/// caller's own products: a row never moves out of a
/// shared or dispatched product, nor into one.
pub(crate) async fn transfer_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    Json(req): Json<ProductMaterialMoveReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    let m = store.get_product_material(&mid).map_err(|_| not_found())?;
    if m.product_id != id {
        return Err(not_found());
    }
    let target = req
        .target_product_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&id);
    own_product(&store, &user, target)?;
    let m = store
        .transfer_product_material(&mid, target)
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&m).unwrap_or(Value::Null)))
}


// ---------------- server material tree + cover image (line T4) ----------------
//
// The per-product material file tree (user ruling
// 2026-12-13: 每产品自有文件树) existed in core and on
// the local dispatch, but the server face never grew it:
// a product held on the server (own, shared, or the
// admin-dispatched catalog) returned its folders in the
// detail read yet offered no folder create / rename /
// move / delete, no material filing (PATCH), and no
// material reorder — the client's tree gestures fell
// through to routes that did not exist. This section is
// that face, in the local dispatch's exact shapes, under
// the standing permission posture:
//   * personal face — the owner (own_product; a super
//     passes the same gate, as on the material add);
//   * admin face — super only, origin='admin' rows only
//     (发布归管理员: the dispatched tree belongs to the
//     dispatching administrator level; members read it
//     through the detail / dispatched payloads and a
//     takedown stays the shelf door, never a tree edit,
//     so already-cached copies stand untouched);
//   * reads — the detail read's access funnel.
// Folder delete lifts children and filed materials to
// the parent (core's file-manager posture); nothing is
// deleted with a folder. No schema change: the tree
// tables already stand in every store, so migration is
// additive-only by construction (nothing to add).

#[derive(Deserialize)]
pub(crate) struct MaterialFolderReq {
    #[serde(default)]
    name: String,
    #[serde(default)]
    parent_id: String,
}

#[derive(Deserialize)]
pub(crate) struct MaterialFolderPatchReq {
    name: Option<String>,
    parent_id: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct MaterialPatchReq {
    title: Option<String>,
    body: Option<String>,
    folder_id: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct MaterialReorderReq {
    #[serde(default)]
    ids: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct ProductCoverReq {
    /// Absent / empty clears the image cover; otherwise
    /// the image bytes, landed in the server blob store
    /// and named by cover_ref `img:<hash>`.
    #[serde(default)]
    data_base64: String,
}

/// One material folder of this product, or not found —
/// a folder id from another product's tree reads exactly
/// like a missing one.
fn material_folder_of(
    store: &Store,
    product_id: &str,
    folder_id: &str,
) -> Result<qimu_core::store::ProductMaterialFolderRec, (StatusCode, Json<Value>)> {
    match store.get_product_material_folder(folder_id) {
        Ok(f) if f.product_id == product_id => Ok(f),
        _ => Err(not_found()),
    }
}

/// Add one material and file it under the requested
/// folder of the same tree. The folder is validated
/// before the row lands, so a bad folder never leaves
/// an unfiled orphan behind.
fn add_material_filed(
    store: &Store,
    product_id: &str,
    req: &ProductMaterialReq,
) -> Result<qimu_core::store::ProductMaterialRec, (StatusCode, Json<Value>)> {
    if !req.folder_id.is_empty() {
        material_folder_of(store, product_id, &req.folder_id)?;
    }
    let m = store
        .add_product_material_body(
            product_id,
            &req.kind,
            req.title.trim(),
            &req.ref_kind,
            &req.ref_id,
            &req.path,
            &req.url,
            &req.body,
        )
        .map_err(bad)?;
    if req.folder_id.is_empty() {
        Ok(m)
    } else {
        store
            .move_product_material(&m.id, &req.folder_id)
            .map_err(bad)
    }
}

fn material_folders_json(store: &Store, product_id: &str) -> Api<Value> {
    Ok(Json(json!({
        "folders": serde_json::to_value(
            store.list_product_material_folders(product_id).map_err(bad)?,
        )
        .unwrap_or(Value::Null),
    })))
}

fn create_material_folder(
    store: &Store,
    product_id: &str,
    req: &MaterialFolderReq,
) -> Api<Value> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("文件夹名称不能为空"));
    }
    if !req.parent_id.is_empty() {
        material_folder_of(store, product_id, &req.parent_id)?;
    }
    let f = store
        .create_product_material_folder(product_id, &req.parent_id, name)
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&f).unwrap_or(Value::Null)))
}

fn patch_material_folder(
    store: &Store,
    product_id: &str,
    folder_id: &str,
    req: &MaterialFolderPatchReq,
) -> Api<Value> {
    material_folder_of(store, product_id, folder_id)?;
    if let Some(name) = &req.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(bad("文件夹名称不能为空"));
        }
        store
            .rename_product_material_folder(folder_id, name)
            .map_err(bad)?;
    }
    if let Some(parent_id) = &req.parent_id {
        if !parent_id.is_empty() {
            material_folder_of(store, product_id, parent_id)?;
        }
        store
            .move_product_material_folder(folder_id, parent_id)
            .map_err(bad)?;
    }
    let f = material_folder_of(store, product_id, folder_id)?;
    Ok(Json(serde_json::to_value(&f).unwrap_or(Value::Null)))
}

fn delete_material_folder(
    store: &Store,
    product_id: &str,
    folder_id: &str,
) -> Api<Value> {
    material_folder_of(store, product_id, folder_id)?;
    store
        .delete_product_material_folder(folder_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

fn patch_material(
    store: &Store,
    product_id: &str,
    material_id: &str,
    req: &MaterialPatchReq,
) -> Api<Value> {
    let m = store.get_product_material(material_id).map_err(|_| not_found())?;
    if m.product_id != product_id {
        return Err(not_found());
    }
    if let Some(folder_id) = &req.folder_id {
        if !folder_id.is_empty() {
            material_folder_of(store, product_id, folder_id)?;
        }
    }
    let mut m = store
        .update_product_material(
            material_id,
            req.title.as_deref(),
            req.body.as_deref(),
        )
        .map_err(bad)?;
    if let Some(folder_id) = &req.folder_id {
        m = store
            .move_product_material(material_id, folder_id)
            .map_err(bad)?;
    }
    Ok(Json(serde_json::to_value(&m).unwrap_or(Value::Null)))
}

/// Land (or clear) a product's image cover on the
/// server: bytes into the blob store, cover_ref naming
/// the content hash — the same `img:<hash>` form the
/// local pick writes, so the snapshot assembly and the
/// client's cover landing need no second shape. The
/// magic-byte gate keeps a non-image out of the cover
/// seat; full decode stays the client's pick-time check
/// and the thumbnail decode.
fn set_product_cover_image(
    store: &Store,
    product_id: &str,
    req: &ProductCoverReq,
) -> Api<Value> {
    if req.data_base64.trim().is_empty() {
        let p = store
            .update_product(product_id, None, None, Some(""), None)
            .map_err(bad)?;
        return Ok(Json(product_json(store, &p, true).map_err(bad)?));
    }
    let bytes = b64d(&req.data_base64)?;
    let is_image = bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF8")
        || (bytes.len() > 12
            && &bytes[0..4] == b"RIFF"
            && &bytes[8..12] == b"WEBP");
    if !is_image {
        return Err(bad("所选文件不是可用的图片"));
    }
    let hash = store.file_put(&bytes).map_err(bad)?;
    let cover_ref = format!("img:{hash}");
    let p = store
        .update_product(product_id, None, None, Some(&cover_ref), None)
        .map_err(bad)?;
    Ok(Json(product_json(store, &p, true).map_err(bad)?))
}

// ---- personal face (owner posture) ----

pub(crate) async fn list_material_folders_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    product_for_read(&store, &user, &id)?;
    material_folders_json(&store, &id)
}

pub(crate) async fn create_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MaterialFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    create_material_folder(&store, &id, &req)
}

pub(crate) async fn patch_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, fid)): Path<(String, String)>,
    Json(req): Json<MaterialFolderPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    patch_material_folder(&store, &id, &fid, &req)
}

pub(crate) async fn delete_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, fid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    delete_material_folder(&store, &id, &fid)
}

pub(crate) async fn patch_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    Json(req): Json<MaterialPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    patch_material(&store, &id, &mid, &req)
}

pub(crate) async fn reorder_product_materials_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MaterialReorderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    store
        .reorder_product_materials(&id, &req.ids)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn set_product_cover_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductCoverReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    set_product_cover_image(&store, &id, &req)
}

/// GET /v1/products/:id/cover — the image cover's bytes
/// under the detail read's access funnel: how a member
/// opening a dispatched (or shared) product lands the
/// admin-dispatched image into their local blob store,
/// where the standing thumbnail seat paints it. A
/// version-form or absent cover answers honestly.
pub(crate) async fn get_product_cover_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let p = product_for_read(&store, &user, &id)?;
    let Some(hash) =
        qimu_core::store_misc::product_cover_image_hash(&p.cover_ref)
    else {
        return Err(not_found());
    };
    let bytes = store.file_get(hash).map_err(bad)?;
    Ok(Json(json!({
        "hash": hash,
        "data_base64": b64e(&bytes),
    })))
}

/// Run one audited admin-product mutation and its audit
/// row in a single transaction (line A3c, closing the
/// bare best-effort audit write the T4 material
/// endpoints landed with). The material/cover helpers
/// shared with the personal face answer `Api<Value>`,
/// whose error carries its HTTP status — a folder or
/// material of another product reads 404 — so flattening
/// that error to the string `audited_org_mutation`'s
/// closure returns would turn those 404s into 400s. The
/// helper's own error is therefore carried around the
/// transaction untouched: the closure only signals
/// failure, rolling the mutation back with it, while an
/// audit-row failure (the string path) answers `bad`,
/// exactly as the audited routes in routes_auth.rs do.
/// Action/target/detail and the success body are the
/// caller's, unchanged.
fn audited_admin_product_mutation(
    store: &Store,
    user: &UserRec,
    action: &str,
    target_id: &str,
    detail: &str,
    attempt: impl FnOnce() -> Api<Value>,
) -> Api<Value> {
    let mut api_err = None;
    let out = store.audited_org_mutation(user, action, || match attempt() {
        Ok(out) => Ok((out, target_id.to_string(), detail.to_string())),
        Err(e) => {
            api_err = Some(e);
            Err(String::new())
        }
    });
    match out {
        Ok(out) => Ok(out),
        Err(msg) => Err(api_err.unwrap_or_else(|| bad(msg))),
    }
}

// ---- admin face (super, origin='admin' only; audited) ----

pub(crate) async fn list_admin_material_folders_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    material_folders_json(&store, &id)
}

pub(crate) async fn create_admin_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MaterialFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    audited_admin_product_mutation(
        &store,
        &user,
        "product.material_folder_create",
        &id,
        "",
        || create_material_folder(&store, &id, &req),
    )
}

pub(crate) async fn patch_admin_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, fid)): Path<(String, String)>,
    Json(req): Json<MaterialFolderPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    audited_admin_product_mutation(
        &store,
        &user,
        "product.material_folder_patch",
        &id,
        &fid,
        || patch_material_folder(&store, &id, &fid, &req),
    )
}

pub(crate) async fn delete_admin_material_folder_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, fid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    audited_admin_product_mutation(
        &store,
        &user,
        "product.material_folder_delete",
        &id,
        &fid,
        || delete_material_folder(&store, &id, &fid),
    )
}

pub(crate) async fn patch_admin_product_material_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, mid)): Path<(String, String)>,
    Json(req): Json<MaterialPatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    audited_admin_product_mutation(
        &store,
        &user,
        "product.material_patch",
        &id,
        &mid,
        || patch_material(&store, &id, &mid, &req),
    )
}

pub(crate) async fn reorder_admin_product_materials_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MaterialReorderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    store
        .audited_org_mutation(&user, "product.material_reorder", || {
            store.reorder_product_materials(&id, &req.ids)?;
            Ok(((), id.clone(), String::new()))
        })
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/admin/products/:id/cover — admin 下发产品图片
/// (line T4): the dispatching administrator sets (or
/// clears) the dispatched product's image; members land
/// the bytes through GET /v1/products/:id/cover and the
/// cache snapshot carries the same blob.
pub(crate) async fn set_admin_product_cover_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductCoverReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    audited_admin_product_mutation(&store, &user, "product.cover_set", &id, "", || {
        set_product_cover_image(&store, &id, &req)
    })
}

/// The confined form of a legacy path-form material
/// path (Q1): core's one seat, shared with the snapshot
/// assembly so the two can never drift apart.
fn legacy_material_path(
    root: &std::path::Path,
    path: &str,
) -> Option<std::path::PathBuf> {
    qimu_core::store_misc::confined_legacy_material_path(root, path)
}

#[cfg(test)]
mod q1_material_path_tests {
    use super::*;

    #[test]
    fn legacy_paths_are_confined_to_the_store_root() {
        let base = std::env::temp_dir().join(format!(
            "qimu-q1-path-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = base.join("store");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("inside.bin"), b"in").unwrap();
        std::fs::write(base.join("outside.bin"), b"out").unwrap();
        assert!(legacy_material_path(
            &root,
            root.join("inside.bin").to_str().unwrap()
        )
        .is_some());
        // A sibling of the root, and a `..` walk out of
        // it, are both refused.
        assert!(legacy_material_path(
            &root,
            base.join("outside.bin").to_str().unwrap()
        )
        .is_none());
        assert!(legacy_material_path(
            &root,
            root.join("../outside.bin").to_str().unwrap()
        )
        .is_none());
        assert!(legacy_material_path(&root, "/etc/hostname").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
}
