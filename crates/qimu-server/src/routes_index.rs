use super::*;

// ---------------- canonical export engine ----------------

/// The assembly segment the canonical export snapshot feeds:
/// assemble the page packages, swap in registered media
/// derivatives, prune
/// unused layouts, write speaker scripts back when asked,
/// resolve personalization, embed the manifest and run the
/// structural export gate. Runs with no store lock held (the
/// snapshot segments materialize everything it needs).
fn finish_export(
    user: Option<&UserRec>,
    pkgs: Vec<Package>,
    bindings: Vec<Binding>,
    binding_scripts: Vec<Vec<String>>,
    derivative_plan: qimu_core::store_media::MediaDerivativePlan,
    company_profile: Vec<(String, String)>,
    user_profile: Vec<(String, String)>,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
    // Media compression (derivative line): registered
    // derivatives replace their originals in the assembled
    // copy only; the library is untouched, and the export
    // gate below still runs on the result.
    qimu_core::store_media::apply_media_derivative_plan(&mut assembled, &derivative_plan);
    // Layout pruning (user ruling 2026-12-02): only the slide
    // layouts the exported slides actually use stay in the file;
    // the rest of the master family stays in the library.
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    // Speaker scripts (§3.16): optionally write each version's per-page
    // 讲稿 back into the deck's notes pages.
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    // Personal binding (§3.14): resolve {{placeholders}} per recipient.
    // 个人版 = exporter's own profile + company data; 公用版 = company
    // data only, personal placeholders scrubbed blank. A placeholder with
    // no value blocks the export — never fill with someone else's data.
    {
        use qimu_core::personalize;
        use std::collections::BTreeMap;
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in company_profile {
            let token = match k.as_str() {
                "phone" => "company_phone",
                "website" => "company_website",
                "address" => "company_address",
                "gongzhonghao" => "company_gongzhonghao",
                _ => continue,
            };
            if !v.is_empty() {
                values.insert(token.to_string(), v);
            }
        }
        // No named exporter (defense-in-depth: the export
        // doors are named-only since guest browsing was
        // revoked, ruling 2026-12-20 01:38) takes the
        // company path: personal placeholders are scrubbed,
        // never filled from anyone's profile.
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else if let Some(user) = user {
            values.insert("name".to_string(), user.display_name.clone());
            for (k, v) in user_profile {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            &[]
        } else {
            personalize::PERSONAL_FIELDS
        };
        let missing = personalize::substitute(&mut assembled, &values, scrub);
        if !missing.is_empty() {
            return Err(bad(format!(
                "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                missing.join("、")
            )));
        }
    }
    let deck = assembled.to_bytes().map_err(bad)?;
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        bindings,
    };
    // The managed-file manifest rides inside the product (line
    // ZD rebuilt the family on the canonical model); the gate
    // below runs on the final, embedded bytes.
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest).map_err(bad)?;
    // Export gate: a structurally broken package is refused here —
    // never registered as an export, never handed to the caller —
    // with the problem list as the error.
    qimu_core::pptx::check_exportable(&deck).map_err(bad)?;
    Ok((deck, manifest, page_count))
}

/// The canonical export funnel (line SR1-c): the snapshot
/// materializes from resolved canonical entries
/// (`Store::canon_export_material` — each entry's resolved
/// version, its landed language's page sequence in reference
/// order, bytes from the canonical content channel), and the
/// assembly segment is the shared `finish_export`, so media
/// derivatives, layout pruning, speaker scripts,
/// personalization and the export gate all apply.
pub(crate) fn build_export_canon(
    st: &St,
    user: Option<&UserRec>,
    entries: &[qimu_core::module_model::ModuleIndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    image_quality: qimu_core::store_media::ExportImageQuality,
) -> Result<(Vec<u8>, Manifest, i64, usize), (StatusCode, Json<Value>)> {
    let (pkgs, bindings, binding_scripts, derivative_plan, company_profile, user_profile) = {
        let store = st.store.lock().unwrap();
        let (pkgs, bindings, binding_scripts) =
            store.canon_export_material(entries).map_err(bad)?;
        if pkgs.is_empty() {
            return Err(bad("没有可导出的页面"));
        }
        // The derivative registry and the personalization
        // profiles resolve against the snapshot under the
        // same short lock.
        let derivative_plan = store.media_derivative_plan(&pkgs, image_quality).map_err(bad)?;
        let company_profile = store.company_profile().map_err(bad)?;
        let user_profile = match user {
            Some(u) if kind != "company" => store.profile(&u.id).map_err(bad)?,
            _ => Vec::new(),
        };
        (
            pkgs,
            bindings,
            binding_scripts,
            derivative_plan,
            company_profile,
            user_profile,
        )
    };
    let degraded = derivative_plan.degraded_images();
    let (deck, manifest, count) = finish_export(
        user,
        pkgs,
        bindings,
        binding_scripts,
        derivative_plan,
        company_profile,
        user_profile,
        source,
        kind,
        include_notes,
    )?;
    Ok((deck, manifest, count, degraded))
}

/// Shared tail for direct index and product material exports; callers run
/// it on the blocking pool, outside the Store mutex.
pub(crate) fn finish_material_deck(
    pkgs: Vec<Package>,
    binding_scripts: Vec<Vec<String>>,
    derivative_plan: qimu_core::store_media::MediaDerivativePlan,
) -> Api<Value> {
    let page_count = pkgs.len();
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
    qimu_core::store_media::apply_media_derivative_plan(&mut assembled, &derivative_plan);
    let mut cursor = 0;
    for scripts in &binding_scripts {
        for script in scripts {
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
            }
            cursor += 1;
        }
    }
    let deck = assembled.to_bytes().map_err(bad)?;
    qimu_core::pptx::check_exportable(&deck).map_err(bad)?;
    Ok(Json(json!({
        "data_base64": b64e(&deck),
        "page_count": page_count,
        "image_quality_degraded": derivative_plan.degraded_images(),
    })))
}

/// The showroom export request shape: edition kind and
/// whether speaker scripts ride back into the deck's notes
/// pages. (The legacy index export's branch/tag/commit
/// fields retired with its route, retire batch 4; unknown
/// fields from older clients are ignored by serde.)
#[derive(Deserialize)]
pub(crate) struct ExportReq {
    pub(crate) kind: Option<String>,
    pub(crate) include_notes: Option<bool>,
    #[serde(default)]
    pub(crate) image_quality: qimu_core::store_media::ExportImageQuality,
}

// ---------------- LAN update mirror (craft-update local-mirror) ----------------
// The server host doubles as the LAN update mirror: drop release files
// under <data>/update-mirror/ — a releases.json in the GitHub /releases
// list shape, plus one folder per tag holding that release's assets.
// Clients poll it with craft-update's protocol layer and only *prompt*
// (no silent download/install). Read-only and unauthenticated, like a
// static file host; the JSON is inert metadata and assets are installers
// the user still runs manually.

pub(crate) async fn update_releases(State(st): State<St>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = st.data_dir.join("update-mirror").join("releases.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|_| b"[]".to_vec());
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        bytes,
    )
        .into_response()
}

pub(crate) async fn update_asset(
    State(st): State<St>,
    Path((tag, name)): Path<(String, String)>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // Path safety (audit H2): axum percent-decodes captured
    // segments, so a single segment CAN carry '/' after decoding
    // ("%2Fetc%2Fpasswd"), and PathBuf::join with an absolute
    // component silently discards the mirror root. Both segments
    // are therefore required to be plain file names — no
    // separators of either flavor, no traversal spellings, no
    // NUL — and the joined path is verified to stay under the
    // mirror root before anything is read.
    fn plain_segment(s: &str) -> bool {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s.contains('/')
            && !s.contains('\\')
            && !s.contains('\0')
            && !std::path::Path::new(s).is_absolute()
    }
    if !plain_segment(&tag) || !plain_segment(&name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mirror = st.data_dir.join("update-mirror");
    let path = mirror.join(&tag).join(&name);
    if !path.starts_with(&mirror) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match std::fs::read(&path) {
        Ok(bytes) => (
            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

