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
    let mut out = Vec::new();
    for p in store.list_products().map_err(bad)? {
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
    if !store.product_access(&user, &p).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(json!({
        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
        "materials": serde_json::to_value(store.list_product_materials(&p.id).map_err(bad)?).unwrap_or(Value::Null),
    })))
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
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let m = product_material_for_access(&store, &user, &id, &mid)?;
    let Some((pkgs, _bindings, binding_scripts)) =
        store.product_material_export(&m, None).map_err(bad)?
    else {
        return Err(bad("该材料不是 canonical 引用"));
    };
    if pkgs.is_empty() {
        return Err(bad("没有可导出的页面"));
    }
    let page_count = pkgs.len();
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
    let mut cursor = 0usize;
    for scripts in &binding_scripts {
        for script in scripts {
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
            }
            cursor += 1;
        }
    }
    let deck = assembled.to_bytes().map_err(bad)?;
    Ok(Json(json!({
        "data_base64": b64e(&deck),
        "page_count": page_count,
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
        Some(v) => Some(v.as_str()),
    };
    let p = store
        .update_product(
            &id,
            req.name.as_deref().map(str::trim),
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
    kind: String, // ppt | pdf | link
    #[serde(default)]
    title: String,
    #[serde(default)]
    ref_kind: String, // ppt: deck | index | module_index | module_version
    #[serde(default)]
    ref_id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    url: String,
}

/// One material's shape rules, shared by the personal face
/// and the phase-2 admin face.
pub(crate) fn validate_product_material(req: &ProductMaterialReq) -> Result<(), (StatusCode, Json<Value>)> {
    match req.kind.as_str() {
        "ppt" => {
            // deck / index are the legacy targets; module_index /
            // module_version are the canonical targets (line
            // SR2-a) — the materials table's open (ref_kind,
            // ref_id) shape carries all four with no schema
            // change, and stock rows keep their legacy forms.
            if !matches!(
                req.ref_kind.as_str(),
                "deck" | "index" | "module_index" | "module_version"
            ) || req.ref_id.trim().is_empty()
            {
                return Err(bad("PPT 材料必须指向一个演示或索引"));
            }
        }
        "pdf" => {
            if req.path.trim().is_empty() {
                return Err(bad("PDF 材料必须带文件路径"));
            }
        }
        "link" => {
            if req.url.trim().is_empty() {
                return Err(bad("链接材料必须带 URL"));
            }
        }
        _ => return Err(bad("材料类型只能是 ppt、pdf 或 link")),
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
    validate_product_material(&req)?;
    let store = st.store.lock().unwrap();
    own_product(&store, &user, &id)?;
    let m = store
        .add_product_material(
            &id,
            &req.kind,
            req.title.trim(),
            &req.ref_kind,
            &req.ref_id,
            &req.path,
            &req.url,
        )
        .map_err(bad)?;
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
        Some(v) => Some(v.as_str()),
    };
    let p = store
        .update_product(
            &id,
            req.name.as_deref().map(str::trim),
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

pub(crate) async fn shelf_admin_product_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ProductShelfReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    require_super(&user)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    let p = store
        .set_product_status(&id, if req.on { "on" } else { "off" })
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
    validate_product_material(&req)?;
    let store = st.store.lock().unwrap();
    admin_product(&store, &id)?;
    let m = store
        .add_product_material(
            &id,
            &req.kind,
            req.title.trim(),
            &req.ref_kind,
            &req.ref_id,
            &req.path,
            &req.url,
        )
        .map_err(bad)?;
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

pub(crate) async fn list_assemblies(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let list = store.list_assemblies(&user.id).map_err(bad)?;
    Ok(Json(json!({ "assemblies": list })))
}

pub(crate) async fn create_assembly(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AssemblyReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // An assembly may only reference content its owner can see
    // (audit H3) — otherwise saving one is the first half of an
    // export bypass.
    validate_entries_visible(&st, &user, &req.entries)?;
    let store = st.store.lock().unwrap();
    let id = store
        .save_assembly(&user.id, &req.name, &req.entries)
        .map_err(bad)?;
    Ok(Json(json!({ "assembly_id": id })))
}

#[derive(Deserialize)]
pub(crate) struct AssemblyExportReq {
    kind: Option<String>,
    include_notes: Option<bool>,
}

pub(crate) async fn export_assembly(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<AssemblyExportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let entries = {
        let store = st.store.lock().unwrap();
        // Ownership first (audit H3): an assembly is personal
        // working state; exporting someone else's by id is not a
        // sharing channel (shares are). Super may export any.
        let owner = store.assembly_owner(&id).map_err(bad)?;
        match owner {
            None => return Err(not_found()),
            Some(o) if o != user.id && user.role != "super" => {
                return Err(not_found());
            }
            _ => {}
        }
        store.assembly_entries(&id).map_err(|_| not_found())?
    };
    // And the entries must still be visible to the exporter —
    // group membership can change after an assembly is saved.
    validate_entries_visible(&st, &user, &entries)?;
    let (deck, manifest, page_count) = build_export(
        &st,
        Some(&user),
        &entries,
        None,
        req.kind.as_deref().unwrap_or("personal"),
        req.include_notes.unwrap_or(false),
    )?;
    Ok(Json(json!({
        "page_count": page_count,
        "manifest": manifest,
        "data_base64": b64e(&deck),
    })))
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

