use super::*;
use qimu_core::store_media::ExportImageQuality;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

/// The one human sentence every surface uses for a retired or
/// unknown tier (user ruling 2026-12-20: only original / 150 /
/// 220 remain; 96 and custom:<ppi> are refused, never silently
/// mapped to a surviving tier).
pub(crate) fn image_quality_error(shown: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "error": format!(
                "图片品质只能选原始、150 或 220；「{shown}」已取消或不受支持，请改选后重试"
            )
        })),
    )
}

/// Parse a request's raw `image_quality` value. Handlers take the
/// field as untyped JSON and funnel through here so every export
/// door answers a retired tier with the same status code and the
/// same `{error}` shape — typed deserialization would leak a
/// framework 422 with a different body per route.
pub(crate) fn parse_image_quality(
    raw: Option<&Value>,
) -> Result<ExportImageQuality, (StatusCode, Json<Value>)> {
    match raw {
        None | Some(Value::Null) => Ok(ExportImageQuality::Original),
        Some(Value::String(v)) => match v.as_str() {
            "original" => Ok(ExportImageQuality::Original),
            "150" => Ok(ExportImageQuality::Ppi150),
            "220" => Ok(ExportImageQuality::Ppi220),
            other => Err(image_quality_error(&other.chars().take(32).collect::<String>())),
        },
        Some(_) => Err(image_quality_error("非文本值")),
    }
}

/// The wire/manifest/ledger spelling of a tier. The wildcard arm
/// is a refusal, not a mapping: if a retired variant ever reaches
/// here it must fail loudly instead of being recorded as another
/// tier.
pub(crate) fn image_quality_key(
    quality: ExportImageQuality,
) -> Result<&'static str, (StatusCode, Json<Value>)> {
    match quality {
        ExportImageQuality::Original => Ok("original"),
        ExportImageQuality::Ppi150 => Ok("150"),
        ExportImageQuality::Ppi220 => Ok("220"),
        _ => Err(image_quality_error("已取消的档位")),
    }
}

// ---------------- canonical export engine ----------------

/// Assemble the common package for either a real canonical export or a
/// read-only size estimate. Layout pruning, notes and personalization are
/// performed in exactly the same order, with the same manifest carriers.
fn finish_export_package(
    user: Option<&UserRec>,
    pkgs: &[Package],
    bindings: Vec<Binding>,
    binding_scripts: Vec<Vec<String>>,
    company_profile: Vec<(String, String)>,
    user_profile: Vec<(String, String)>,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    keep_layouts: bool,
    image_quality: ExportImageQuality,
) -> Result<(Package, Manifest), (StatusCode, Json<Value>)> {
    let mut assembled = qimu_core::assemble::assemble(pkgs).map_err(bad)?;
    // Layout pruning (user ruling 2026-12-02): only the slide
    // layouts the exported slides actually use stay in the file;
    // the rest of the master family stays in the library.
    if !keep_layouts {
        qimu_core::assemble::prune_unused_layouts(&mut assembled);
    }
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
    // The manifest is NOT embedded here: image-quality
    // replacement happens after assembly, and the embedded
    // fingerprints must describe the delivered file (H2). The
    // real-export tail applies the plan, refreshes
    // `exported_page_fps`, then embeds; the estimate tail embeds
    // a same-length placeholder so its byte count is exact.
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        image_quality: image_quality_key(image_quality)?.to_string(),
        exported_page_fps: Vec::new(),
        bindings,
    };
    Ok((assembled, manifest))
}

type CanonExportPackage = (Package, Manifest, i64, qimu_core::store_media::MediaDerivativePlan);

/// Materialize the visible version/language snapshot; use the same read chain
/// for estimates, including the check for missing personalization values.
fn build_export_canon_package(
    st: &St,
    user: Option<&UserRec>,
    material: qimu_core::frozen_manifest::ExportMaterial,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    keep_layouts: bool,
    image_quality: qimu_core::store_media::ExportImageQuality,
    estimate_only: bool,
) -> Result<CanonExportPackage, (StatusCode, Json<Value>)> {
    let (pkgs, bindings, binding_scripts, derivative_plan, company_profile, user_profile) = {
        let store = st.store.lock().unwrap();
        // The variant was decided under the lock that
        // resolved the entries (A-D4): assembly
        // materializes it as decided and never
        // re-checks the publish strategy here, so a
        // strategy flip since resolution cannot swap
        // resolved entries for the frozen manifest
        // (or the reverse).
        let (pkgs, bindings, binding_scripts) =
            store.materialize_export_material(material).map_err(bad)?;
        if pkgs.is_empty() {
            return Err(bad("没有可导出的页面"));
        }
        // The derivative registry and the personalization
        // profiles resolve against the snapshot under the
        // same short lock.
        let derivative_plan = export_image_plan(&store, &pkgs, image_quality, estimate_only)?;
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
    let count = pkgs.len() as i64;
    let (package, manifest) = finish_export_package(
        user,
        &pkgs,
        bindings,
        binding_scripts,
        company_profile,
        user_profile,
        source,
        kind,
        include_notes,
        keep_layouts,
        image_quality,
    )?;
    Ok((package, manifest, count, derivative_plan))
}

pub(crate) fn build_export_canon(
    st: &St,
    user: Option<&UserRec>,
    material: qimu_core::frozen_manifest::ExportMaterial,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    keep_layouts: bool,
    image_quality: qimu_core::store_media::ExportImageQuality,
) -> Result<
    (Vec<u8>, Manifest, i64, usize, Vec<(String, usize)>),
    (StatusCode, Json<Value>),
> {
    let (mut package, mut manifest, count, plan) =
        build_export_canon_package(st, user, material, source, kind, include_notes, keep_layouts, image_quality, false)?;
    qimu_core::store_media::apply_media_derivative_plan(&mut package, &plan);
    qimu_core::manifest::refresh_exported_page_fps(&package, &mut manifest).map_err(bad)?;
    qimu_core::manifest::embed_manifest_into_package(&mut package, &manifest).map_err(bad)?;
    let bytes = package.to_delivery_bytes().map_err(bad)?;
    qimu_core::pptx::check_exportable(&bytes).map_err(bad)?;
    Ok((
        bytes,
        manifest,
        count,
        plan.degraded_images(),
        plan.safety_kept_reasons(),
    ))
}

pub(crate) fn estimate_export_canon(
    st: &St,
    user: Option<&UserRec>,
    material: qimu_core::frozen_manifest::ExportMaterial,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    keep_layouts: bool,
    image_quality: qimu_core::store_media::ExportImageQuality,
) -> Api<Value> {
    let (mut package, mut manifest, _, plan) =
        build_export_canon_package(st, user, material, source, kind, include_notes, keep_layouts, image_quality, true)?;
    embed_estimate_manifest(&mut package, &mut manifest)?;
    finish_pptx_estimate(package, &plan, keep_layouts, image_quality)
}

pub(crate) fn export_image_plan(
    store: &Store,
    pkgs: &[Package],
    image_quality: qimu_core::store_media::ExportImageQuality,
    estimate_only: bool,
) -> Result<qimu_core::store_media::MediaDerivativePlan, (StatusCode, Json<Value>)> {
    if estimate_only {
        // Estimates are read-only: no cache generation, no
        // cleanup, no ledger — the plan is marked write_back=false
        // by core and nothing here touches the registry.
        store.media_derivative_plan_for_estimate(pkgs, image_quality)
    } else {
        // Real exports are the cache-maintenance trigger (the
        // estimate path must stay read-only, and there is no
        // periodic job on this server): at most hourly, prune
        // expired / over-quota derivative registrations BEFORE
        // planning, so a stale registration is never reused.
        // Read-only exporters may generate and prune cache rows
        // (user ruling 2026-12-20: server cache accepted, with
        // quota + expiry); content itself is never written.
        maybe_prune_media_cache(store);
        store.media_derivative_plan(pkgs, image_quality)
    }
    .map_err(bad)
}

/// Server derivative-cache budget (user ruling 2026-12-20:
/// cache accepted, with quota and expiry cleanup). One caliber
/// with the core seat default (`MediaCachePolicy::default`):
/// 256 MiB of registered derivative bytes, registrations expire
/// after 90 days, LRU (oldest registration first) beyond that.
/// Operators may override via environment.
const MEDIA_CACHE_QUOTA_BYTES_DEFAULT: i64 = 256 * 1024 * 1024;
const MEDIA_CACHE_TTL_MS_DEFAULT: i64 = 90 * 24 * 60 * 60 * 1000;

fn media_cache_limits() -> (i64, i64) {
    let quota = std::env::var("QIMU_MEDIA_CACHE_QUOTA_BYTES")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(MEDIA_CACHE_QUOTA_BYTES_DEFAULT);
    let ttl_ms = std::env::var("QIMU_MEDIA_CACHE_TTL_DAYS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .map(|days| days * 24 * 60 * 60 * 1000)
        .unwrap_or(MEDIA_CACHE_TTL_MS_DEFAULT);
    (quota, ttl_ms)
}

/// Hourly-throttled cache cleanup, triggered by real exports.
/// Core seat (A line): `Store::prune_media_derivative_cache(
/// MediaCachePolicy)` — deletes expired registrations, then oldest-first until the registered
/// derivative bytes fit the quota; deleting a registration
/// releases its GC pin and blob bytes are reclaimed by the
/// existing GC grace path. A prune failure never blocks export.
fn maybe_prune_media_cache(store: &Store) {
    static LAST_PRUNE_MS: AtomicI64 = AtomicI64::new(0);
    let now = qimu_core::auth::now_ms();
    let last = LAST_PRUNE_MS.load(Ordering::Relaxed);
    if now - last < 60 * 60 * 1000 {
        return;
    }
    if LAST_PRUNE_MS
        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let (quota, ttl_ms) = media_cache_limits();
    let policy = qimu_core::store_media::MediaCachePolicy {
        max_total_bytes: u64::try_from(quota).unwrap_or(u64::MAX),
        ttl_ms,
    };
    match store.prune_media_derivative_cache(policy) {
        Ok(report) if report.removed > 0 => {
            eprintln!(
                "media derivative cache: pruned {} registrations ({} expired, {} lru; quota {quota} bytes, ttl {ttl_ms} ms)",
                report.removed, report.removed_expired, report.removed_lru
            );
        }
        Ok(_) => {}
        Err(e) => eprintln!("media derivative cache prune failed (export continues): {e}"),
    }
}

/// One in-flight estimate slot. Holds the global semaphore
/// permit (concurrency 2, retained) and the per-user in-flight
/// mark; both release on drop, including when the blocking
/// worker outlives a disconnected requester. `cancel` is set by
/// the timeout / disconnect guard in the async caller and
/// checked by the worker between phases (best-effort: a single
/// core encode pass cannot be interrupted mid-image).
pub(crate) struct EstimateGuard {
    _permit: tokio::sync::SemaphorePermit<'static>,
    user_id: String,
    pub(crate) cancel: Arc<AtomicBool>,
}

impl Drop for EstimateGuard {
    fn drop(&mut self) {
        if let Ok(mut users) = estimate_users().lock() {
            if let Some(entry) = users.get_mut(&self.user_id) {
                entry.0 = false;
            }
        }
    }
}

fn estimate_users() -> &'static Mutex<HashMap<String, (bool, VecDeque<Instant>)>> {
    static USERS: std::sync::OnceLock<Mutex<HashMap<String, (bool, VecDeque<Instant>)>>> =
        std::sync::OnceLock::new();
    USERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn estimate_busy(message: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": message })),
    )
}

/// A separate endpoint protects older servers from treating a
/// dry-run as an actual export. Speculative work is bounded
/// three ways: global concurrency 2, one in-flight estimate per
/// user, and at most 30 estimate starts per user per minute.
pub(crate) fn reserve_pptx_estimate(
    estimate_only: bool,
    user_id: &str,
) -> Result<Option<EstimateGuard>, (StatusCode, Json<Value>)> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    if !estimate_only {
        return Ok(None);
    }
    let permit = SLOTS
        .try_acquire()
        .map_err(|_| estimate_busy("体积预估繁忙，请稍后再试或直接导出"))?;
    let now = Instant::now();
    {
        let mut users = estimate_users().lock().unwrap();
        let entry = users.entry(user_id.to_string()).or_insert((false, VecDeque::new()));
        if entry.0 {
            return Err(estimate_busy("你已有一个体积预估正在进行，请等它完成或直接导出"));
        }
        while entry
            .1
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            entry.1.pop_front();
        }
        if entry.1.len() >= 30 {
            return Err(estimate_busy("体积预估太频繁，请稍后再试或直接导出"));
        }
        entry.0 = true;
        entry.1.push_back(now);
    }
    Ok(Some(EstimateGuard {
        _permit: permit,
        user_id: user_id.to_string(),
        cancel: Arc::new(AtomicBool::new(false)),
    }))
}

/// Sets the worker's cancel flag when the async caller goes away
/// (client disconnect) or finishes; the worker checks it between
/// phases and abandons the dry-run instead of burning the slot.
pub(crate) struct EstimateCancelOnDrop(pub(crate) Arc<AtomicBool>);

impl Drop for EstimateCancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn estimate_cancelled() -> (StatusCode, Json<Value>) {
    (
        StatusCode::REQUEST_TIMEOUT,
        Json(json!({ "error": "体积预估已取消或超时，仍可直接导出" })),
    )
}

pub(crate) fn check_estimate_cancelled(
    guard: &Option<EstimateGuard>,
) -> Result<(), (StatusCode, Json<Value>)> {
    if guard
        .as_ref()
        .is_some_and(|g| g.cancel.load(Ordering::Relaxed))
    {
        return Err(estimate_cancelled());
    }
    Ok(())
}

/// Await a blocking export/estimate worker. Estimates get a
/// 60-second ceiling: on timeout the cancel flag is set (the
/// worker abandons at its next phase check and keeps holding
/// its slot until then, so the concurrency bound stays honest)
/// and the caller gets a human 408 instead of hanging.
pub(crate) async fn await_export_worker<T>(
    estimate_only: bool,
    cancel: Option<Arc<AtomicBool>>,
    handle: tokio::task::JoinHandle<T>,
) -> Result<T, (StatusCode, Json<Value>)> {
    if !estimate_only {
        return handle.await.map_err(|e| bad(e.to_string()));
    }
    match tokio::time::timeout(Duration::from_secs(60), handle).await {
        Ok(joined) => joined.map_err(|e| bad(e.to_string())),
        Err(_) => {
            if let Some(flag) = cancel {
                flag.store(true, Ordering::Relaxed);
            }
            Err(estimate_cancelled())
        }
    }
}

/// JPEG frame dimensions from the SOF segment, without decoding.
fn jpeg_dimensions(bytes: &[u8]) -> Option<(u64, u64)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            return None;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            if len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u64;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u64;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// Estimate budget, checked on the assembled package BEFORE the
/// dry-run: every unique JPEG counts toward the pixel budget
/// whether it would be freshly encoded or served from the
/// derivative cache — a cache hit still pays a full source
/// decode for the photo-safety classification, so budgeting
/// only pending encodes (the old core gate) left the hit path
/// unbounded. Mirrors the core caps; exceeding them refuses the
/// estimate, never the export.
fn check_estimate_budget(package: &Package) -> Result<(), (StatusCode, Json<Value>)> {
    const MAX_PART_BYTES: usize = 128 * 1024 * 1024;
    const MAX_PARTS: usize = 32_768;
    const MAX_IMAGE_PIXELS: u64 = 40_000_000;
    const MAX_PIXELS: u64 = 160_000_000;
    let too_large = || bad("内容超过体积预估上限，仍可直接导出");
    let mut part_bytes = 0usize;
    let mut pixels = 0u64;
    let mut seen = std::collections::HashSet::new();
    if package.parts.len() > MAX_PARTS {
        return Err(too_large());
    }
    for (name, bytes) in &package.parts {
        part_bytes = part_bytes.saturating_add(bytes.len());
        if part_bytes > MAX_PART_BYTES {
            return Err(too_large());
        }
        if !name.starts_with("ppt/media/") {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".jpg") || lower.ends_with(".jpeg")) {
            continue;
        }
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        if !seen.insert(hasher.finish()) {
            continue;
        }
        if let Some((w, h)) = jpeg_dimensions(bytes) {
            let px = w.saturating_mul(h);
            if px > MAX_IMAGE_PIXELS {
                return Err(too_large());
            }
            pixels = pixels.saturating_add(px);
            if pixels > MAX_PIXELS {
                return Err(too_large());
            }
        }
    }
    Ok(())
}

/// Embed a manifest into an estimate's in-memory package so the
/// measured size includes it exactly. `exported_page_fps` is
/// refreshed from the package itself — the same
/// `refresh_exported_page_fps` the real-export tail runs after
/// quality replacement (H2), here run before replacement: the
/// values differ on replaced pages, but every fingerprint is a
/// 64-hex SHA-256 either way, so the embedded manifest (two
/// carriers: custom property + mirror part) is byte-length
/// identical, and the stored-uncompressed ZIP makes the whole
/// estimate byte-exact. Copying the bindings' source
/// fingerprints instead (the old placeholder) broke that
/// identity whenever a stored source fingerprint was not
/// 64 chars — empty while pending recompute, or a short legacy
/// spelling — undercounting by (64 - len) x pages x 2 carriers.
/// Refreshing also fails the estimate on the same
/// slide-count-vs-bindings mismatch that blocks the real
/// export, instead of quoting a size for an unexportable deck.
fn embed_estimate_manifest(
    package: &mut Package,
    manifest: &mut Manifest,
) -> Result<(), (StatusCode, Json<Value>)> {
    qimu_core::manifest::refresh_exported_page_fps(package, manifest).map_err(bad)?;
    qimu_core::manifest::embed_manifest_into_package(package, manifest).map_err(bad)
}

fn finish_pptx_estimate(
    mut package: Package,
    plan: &qimu_core::store_media::MediaDerivativePlan,
    keep_layouts: bool,
    image_quality: ExportImageQuality,
) -> Api<Value> {
    check_estimate_budget(&package)?;
    let estimate = qimu_core::store_media::estimate_pptx_size(&mut package, plan).map_err(bad)?;
    Ok(Json(json!({
        "estimate": estimate,
        // Echoed so a newer client can tell an applied layout
        // option from an older server silently ignoring it
        // (the image_quality_applied discipline).
        "keep_layouts_applied": keep_layouts,
        "image_quality_applied": image_quality_key(image_quality)?,
    })))
}

/// Shared tail for direct index, product material and module
/// version exports; callers run it on the blocking pool, outside
/// the Store mutex. The deck carries the same managed-file
/// manifest as the canonical legs: quality replacement first,
/// fingerprint refresh second, embed last.
pub(crate) fn finish_material_deck(
    pkgs: Vec<Package>,
    bindings: Vec<Binding>,
    source: Option<SourceRef>,
    binding_scripts: Vec<Vec<String>>,
    derivative_plan: qimu_core::store_media::MediaDerivativePlan,
    estimate_only: bool,
    keep_layouts: bool,
    image_quality: ExportImageQuality,
) -> Api<Value> {
    let page_count = pkgs.len();
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
    if !keep_layouts {
        qimu_core::assemble::prune_unused_layouts(&mut assembled);
    }
    let mut cursor = 0;
    for scripts in &binding_scripts {
        for script in scripts {
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
            }
            cursor += 1;
        }
    }
    let mut manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: "personal".to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        image_quality: image_quality_key(image_quality)?.to_string(),
        exported_page_fps: Vec::new(),
        bindings,
    };
    if estimate_only {
        embed_estimate_manifest(&mut assembled, &mut manifest)?;
        return finish_pptx_estimate(assembled, &derivative_plan, keep_layouts, image_quality);
    }
    qimu_core::store_media::apply_media_derivative_plan(&mut assembled, &derivative_plan);
    qimu_core::manifest::refresh_exported_page_fps(&assembled, &mut manifest).map_err(bad)?;
    qimu_core::manifest::embed_manifest_into_package(&mut assembled, &manifest).map_err(bad)?;
    let deck = assembled.to_delivery_bytes().map_err(bad)?;
    qimu_core::pptx::check_exportable(&deck).map_err(bad)?;
    Ok(Json(json!({
        "data_base64": b64e(&deck),
        "page_count": page_count,
        "manifest": manifest,
        "image_quality_degraded": derivative_plan.degraded_images(),
        "safety_kept_reasons": derivative_plan.safety_kept_reasons(),
        "keep_layouts_applied": keep_layouts,
        "image_quality_applied": image_quality_key(image_quality)?,
    })))
}

/// The showroom export request shape: edition kind and
/// whether speaker scripts ride back into the deck's notes
/// pages. (The legacy index export's branch/tag/commit
/// fields retired with its route, retire batch 4; unknown
/// fields from older clients are ignored by serde.)
#[derive(Deserialize)]
pub(crate) struct ExportReq {
    #[serde(default)]
    pub(crate) keep_layouts: bool,
    pub(crate) language: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) include_notes: Option<bool>,
    /// Untyped on purpose: `parse_image_quality` owns the
    /// refusal shape for retired tiers on every door.
    #[serde(default)]
    pub(crate) image_quality: Option<Value>,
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


#[cfg(test)]
mod image_quality_route_tests {
    use super::*;

    #[test]
    fn parse_image_quality_accepts_only_surviving_tiers() {
        assert!(matches!(parse_image_quality(None), Ok(ExportImageQuality::Original)));
        assert!(matches!(
            parse_image_quality(Some(&json!("original"))),
            Ok(ExportImageQuality::Original)
        ));
        assert!(matches!(
            parse_image_quality(Some(&json!("150"))),
            Ok(ExportImageQuality::Ppi150)
        ));
        assert!(matches!(
            parse_image_quality(Some(&json!("220"))),
            Ok(ExportImageQuality::Ppi220)
        ));
        for retired in [json!("96"), json!("custom:150"), json!("custom:72"), json!(150), json!("")] {
            let (status, Json(body)) = parse_image_quality(Some(&retired)).unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{retired}");
            let message = body["error"].as_str().unwrap();
            assert!(message.contains("原始、150 或 220"), "{message}");
        }
    }

    #[test]
    fn estimate_guard_is_one_per_user_and_releases() {
        let first = reserve_pptx_estimate(true, "user-guard-test").unwrap();
        assert!(first.is_some());
        match reserve_pptx_estimate(true, "user-guard-test") {
            Err((status, _)) => assert_eq!(status, StatusCode::TOO_MANY_REQUESTS),
            Ok(_) => panic!("second concurrent estimate for one user must be refused"),
        }
        drop(first);
        assert!(reserve_pptx_estimate(true, "user-guard-test").unwrap().is_some());
        // Real exports never take an estimate slot.
        assert!(reserve_pptx_estimate(false, "user-guard-test").unwrap().is_none());
    }

    #[test]
    fn jpeg_dimensions_reads_sof() {
        // SOI + SOF0 segment: len 17, precision 8, h=300, w=400.
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x2C, 0x01, 0x90];
        bytes.extend_from_slice(&[0u8; 10]);
        assert_eq!(jpeg_dimensions(&bytes), Some((400, 300)));
        assert_eq!(jpeg_dimensions(b"not a jpeg"), None);
    }
}
