//! Server object-storage settings (object-storage design,
//! ~/workspace/qimu-objstorage/DESIGN.md §4, with the user
//! rulings of 2026-12-04 layered on top: the read path is
//! a SETTING — server proxy by default, signed direct
//! links when an admin switches it — and the cloud side
//! is a bucket POOL whose members join and leave freely:
//! while a primary bucket is set it takes every write,
//! with no primary the pool balances writes by content
//! hash, and buckets that leave the pool stay readable as
//! fallback while their objects lazily re-home).
//!
//! Everything here is super-admin only, on the
//! /v1/settings/* face with the AI and stats settings.
//! The whole configuration lives in one settings-table
//! JSON document (`storage_config`). Key discipline is
//! the AI settings' own: access keys are stored in the
//! settings table, GET answers has_access_key /
//! has_secret_key only, and nothing in this module ever
//! logs a key or puts one in a response — backend
//! descriptions (BlobStore::describe) carry no secrets
//! by construction.
//!
//! The effective backend is assembled from the config at
//! startup (main calls assemble_storage_backend) and
//! re-assembled on every save, hot-swapped through
//! Store::replace_blob_backend with no restart. A config
//! that cannot be built, or whose pool buckets cannot
//! pass the connectivity probe, never takes effect: the
//! previous backend keeps serving and the reason is
//! reported — at startup as the boot note carried into
//! AppState, on save as the request's error. An admin may
//! explicitly force a save past the probe gate; the
//! bypass leaves a trace (a settings row + a log line).
//!
//! Environment variables (QIMU_STORAGE_TYPE / _BUCKET /
//! _REGION / _ENDPOINT / _PREFIX / _ACCESS_KEY /
//! _SECRET_KEY) define a one-bucket pool that takes over
//! the bucket side of the config while they are set — a
//! deployment-level override. The settings face then
//! reports env_managed and refuses saves.

use super::*;
use qimu_core::blob::{BlobStore, FallbackReadBlobStore, LocalBlobStore};
use qimu_core::blob_s3::{
    BucketConfig, CachedBlobStore, PoolBlobStore, S3BlobStore, StorageVendor,
};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

const STORAGE_CONFIG_KEY: &str = "storage_config";
const STORAGE_FORCE_KEY: &str = "storage_last_force";
const DEFAULT_PREFIX: &str = "qimu/";
const DEFAULT_CACHE_MAX_MB: u64 = 2048;

// ---------------- configuration model ----------------

fn default_prefix() -> String {
    DEFAULT_PREFIX.to_string()
}

fn default_true() -> bool {
    true
}

fn default_read_mode() -> String {
    "proxy".to_string()
}

fn default_cache_max_mb() -> u64 {
    DEFAULT_CACHE_MAX_MB
}

/// One configured bucket. `vendor` is the settings-face
/// string ("oss" / "cos" / "kodo" / "s3"); the B-line
/// preset table derives endpoint and addressing from it
/// unless `endpoint` is filled in. Keys live here and
/// nowhere else — this struct is never serialized into a
/// response (the GET face builds its own shape with
/// has_* booleans).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct BucketCfg {
    pub id: String,
    #[serde(rename = "type")]
    pub vendor: String,
    pub bucket: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub access_key: String,
    #[serde(default)]
    pub secret_key: String,
    /// In the write pool. A bucket outside the pool is
    /// read-only fallback: its objects stay reachable and
    /// lazily re-home into the pool (user ruling
    /// 2026-12-04).
    #[serde(default = "default_true")]
    pub in_pool: bool,
}

/// The stored storage configuration (one JSON document
/// in the settings table).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct StorageConfig {
    #[serde(default)]
    pub buckets: Vec<BucketCfg>,
    /// The primary bucket's id, or None for hash-balanced
    /// writes across the pool (user ruling 2026-12-04:
    /// primary set → all writes to it; primary cleared →
    /// automatic balancing).
    #[serde(default)]
    pub primary: Option<String>,
    /// Object key prefix for every bucket (default
    /// `qimu/`). One prefix for the whole pool: keys must
    /// mean the same thing in every bucket or the pool's
    /// read fallback cannot find objects (the B pool's
    /// own contract). Changing it is changing warehouses
    /// - existing objects stay behind under the old one.
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// "proxy" (default) or "direct" (signed links) —
    /// the read-path setting of the 2026-12-04 ruling,
    /// consumed through BlobStore::presign_get.
    #[serde(default = "default_read_mode")]
    pub read_mode: String,
    /// Cloud-mode local read-cache ceiling in MiB
    /// (0 = cache off). DESIGN §2.4.
    #[serde(default = "default_cache_max_mb")]
    pub cache_max_mb: u64,
}

impl Default for StorageConfig {
    fn default() -> Self {
        StorageConfig {
            buckets: Vec::new(),
            primary: None,
            prefix: default_prefix(),
            read_mode: default_read_mode(),
            cache_max_mb: DEFAULT_CACHE_MAX_MB,
        }
    }
}

impl StorageConfig {
    fn pool(&self) -> Vec<&BucketCfg> {
        self.buckets.iter().filter(|b| b.in_pool).collect()
    }

    fn bucket(&self, id: &str) -> Option<&BucketCfg> {
        self.buckets.iter().find(|b| b.id == id)
    }
}

pub(crate) fn load_storage_config(store: &Store) -> StorageConfig {
    match store.get_setting(STORAGE_CONFIG_KEY) {
        Ok(Some(raw)) if !raw.trim().is_empty() => serde_json::from_str(&raw).unwrap_or_else(|e| {
            eprintln!(
                "[qimu-server] stored storage config unparsable ({e}); \
                     treating as local-only until it is saved again"
            );
            StorageConfig::default()
        }),
        _ => StorageConfig::default(),
    }
}

fn save_storage_config(store: &Store, cfg: &StorageConfig) -> Result<(), String> {
    let raw = serde_json::to_string(cfg).map_err(|e| e.to_string())?;
    store.set_setting(STORAGE_CONFIG_KEY, &raw)
}

// ---------------- environment override ----------------

fn is_vendor(v: &str) -> bool {
    matches!(v, "oss" | "cos" | "kodo" | "s3")
}

/// The env-defined bucket, if QIMU_STORAGE_TYPE names a
/// cloud vendor. Split from env_bucket so tests can feed
/// it a variable source.
fn bucket_from_env(get: impl Fn(&str) -> Option<String>) -> Option<BucketCfg> {
    let vendor = get("QIMU_STORAGE_TYPE")?.trim().to_lowercase();
    if !is_vendor(&vendor) {
        return None;
    }
    let var = |k: &str| get(k).unwrap_or_default().trim().to_string();
    Some(BucketCfg {
        id: "env".to_string(),
        vendor,
        bucket: var("QIMU_STORAGE_BUCKET"),
        region: var("QIMU_STORAGE_REGION"),
        endpoint: var("QIMU_STORAGE_ENDPOINT"),
        access_key: var("QIMU_STORAGE_ACCESS_KEY"),
        secret_key: var("QIMU_STORAGE_SECRET_KEY"),
        in_pool: true,
    })
}

fn env_bucket() -> Option<BucketCfg> {
    bucket_from_env(|k| std::env::var(k).ok())
}

/// The configuration that actually governs this server:
/// the stored one, unless the environment defines a
/// bucket — then that bucket alone forms the pool and
/// takes the primary seat, and the stored read/cache
/// preferences still apply. The bool reports env
/// management for the settings face.
pub(crate) fn effective_config(store: &Store) -> (StorageConfig, bool) {
    let stored = load_storage_config(store);
    match env_bucket() {
        Some(b) => {
            let mut cfg = stored;
            if let Ok(p) = std::env::var("QIMU_STORAGE_PREFIX") {
                if !p.trim().is_empty() {
                    cfg.prefix = normalize_prefix(&p);
                }
            }
            cfg.primary = Some(b.id.clone());
            cfg.buckets = vec![b];
            (cfg, true)
        }
        None => (stored, false),
    }
}

// ---------------- validation & form merge ----------------

fn cos_bucket_has_appid(bucket: &str) -> bool {
    match bucket.rsplit('-').next() {
        Some(tail) => !tail.is_empty() && tail.bytes().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// Hard errors reject the save; soft problems come back
/// as warnings the settings face shows next to the saved
/// config (the COS -APPID shape is the design's one soft
/// check — Tencent rejects such buckets only later, in
/// less legible ways).
fn validate_config(cfg: &StorageConfig) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for b in &cfg.buckets {
        if b.id.is_empty() {
            return Err("桶配置缺少 id".to_string());
        }
        if !ids.insert(b.id.clone()) {
            return Err(format!("桶配置 id 重复：{}", b.id));
        }
        if !is_vendor(&b.vendor) {
            return Err(format!("不支持的存储类型：{}", b.vendor));
        }
        if b.bucket.trim().is_empty() {
            return Err("桶名不能为空".to_string());
        }
        if b.region.trim().is_empty() {
            return Err(format!(
                "桶 {} 缺少 region（签名需要，填桶所在地域）",
                b.bucket
            ));
        }
        if b.access_key.is_empty() || b.secret_key.is_empty() {
            return Err(format!("桶 {} 缺少 access key / secret key", b.bucket));
        }
        if b.vendor == "cos" && !cos_bucket_has_appid(&b.bucket) {
            warnings.push(format!(
                "COS 桶名「{}」看起来没带 -APPID 后缀（腾讯云桶名形如 名称-1250000000）",
                b.bucket
            ));
        }
    }
    if let Some(p) = &cfg.primary {
        match cfg.bucket(p) {
            Some(b) if b.in_pool => {}
            Some(_) => return Err("主桶必须在桶池中（先把主桶加入池，或取消主桶）".to_string()),
            None => return Err("主桶指向不存在的桶配置".to_string()),
        }
    }
    if cfg.read_mode != "proxy" && cfg.read_mode != "direct" {
        return Err("读取路径只能是 proxy（经服务器）或 direct（签名直链）".to_string());
    }
    Ok(warnings)
}

fn normalize_prefix(p: &str) -> String {
    let p = p.trim();
    if p.is_empty() || p.ends_with('/') {
        p.to_string()
    } else {
        format!("{p}/")
    }
}

#[derive(Deserialize)]
pub(crate) struct BucketReq {
    id: String,
    #[serde(rename = "type")]
    vendor: String,
    bucket: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    endpoint: String,
    /// None = keep the stored key; Some("") = clear it;
    /// Some(v) = replace it. The AI settings' api_key
    /// discipline, per bucket.
    #[serde(default)]
    access_key: Option<String>,
    #[serde(default)]
    secret_key: Option<String>,
    #[serde(default = "default_true")]
    in_pool: bool,
}

#[derive(Deserialize)]
pub(crate) struct StorageSettingsReq {
    /// The bucket list is the full form: a bucket absent
    /// from it is removed from the configuration.
    #[serde(default)]
    buckets: Vec<BucketReq>,
    /// Absent = keep the stored primary; null = clear it
    /// (writes balance across the pool); a string = set
    /// it as primary.
    #[serde(default)]
    primary: Option<Option<String>>,
    /// None = keep the stored prefix; Some = replace it
    /// for the whole pool ("" stores objects at the
    /// bucket roots). Changing the prefix is changing
    /// warehouses: existing objects stay behind under
    /// the old one.
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    read_mode: Option<String>,
    #[serde(default)]
    cache_max_mb: Option<u64>,
    /// Explicitly save past a failing connectivity
    /// probe. The bypass is traced (settings row + log).
    #[serde(default)]
    force: bool,
}

fn merge_config(stored: &StorageConfig, req: StorageSettingsReq) -> StorageConfig {
    let carry = |new: &Option<String>, old: Option<&String>| -> String {
        match new {
            None => old.cloned().unwrap_or_default(),
            Some(v) => v.clone(),
        }
    };
    let mut buckets = Vec::new();
    for rb in req.buckets {
        let prev = stored.bucket(&rb.id);
        buckets.push(BucketCfg {
            id: rb.id,
            vendor: rb.vendor.trim().to_lowercase(),
            bucket: rb.bucket.trim().to_string(),
            region: rb.region.trim().to_string(),
            endpoint: rb.endpoint.trim().to_string(),
            access_key: carry(&rb.access_key, prev.map(|b| &b.access_key)),
            secret_key: carry(&rb.secret_key, prev.map(|b| &b.secret_key)),
            in_pool: rb.in_pool,
        });
    }
    StorageConfig {
        buckets,
        primary: match req.primary {
            None => stored.primary.clone(),
            Some(p) => p,
        },
        prefix: match &req.prefix {
            Some(p) => normalize_prefix(p),
            None => stored.prefix.clone(),
        },
        read_mode: req.read_mode.unwrap_or_else(|| stored.read_mode.clone()),
        cache_max_mb: req.cache_max_mb.unwrap_or(stored.cache_max_mb),
    }
}

// ---------------- backend construction (the B-line seam) ----------------
//
// Everything below this line that names a cloud type
// speaks to the B line's S3 backend and bucket-pool
// router (qimu_core::blob_s3). It
// is the only part of this module that does, so a shape
// difference in those types is absorbed here and
// nowhere else.

fn bucket_config(b: &BucketCfg, prefix: &str) -> Result<BucketConfig, String> {
    let vendor =
        StorageVendor::parse(&b.vendor).ok_or_else(|| format!("不支持的存储类型：{}", b.vendor))?;
    Ok(BucketConfig {
        vendor,
        bucket: b.bucket.clone(),
        region: b.region.clone(),
        endpoint: if b.endpoint.is_empty() {
            None
        } else {
            Some(b.endpoint.clone())
        },
        access_key: b.access_key.clone(),
        secret_key: b.secret_key.clone(),
        prefix: prefix.to_string(),
        force_path_style: false,
    })
}

/// Build the pool router a config describes: members in
/// config order — primary routing while a primary is
/// set, content-hash balancing when it is not — with the
/// out-of-pool buckets attached as read fallback.
fn build_pool(cfg: &StorageConfig) -> Result<PoolBlobStore, String> {
    let mut members = Vec::new();
    let mut primary_idx: Option<usize> = None;
    for (i, b) in cfg.pool().iter().enumerate() {
        if let Some(p) = &cfg.primary {
            if p == &b.id {
                primary_idx = Some(i);
            }
        }
        members.push(bucket_config(b, &cfg.prefix)?);
    }
    let mut retired = Vec::new();
    for b in cfg.buckets.iter().filter(|b| !b.in_pool) {
        retired.push(bucket_config(b, &cfg.prefix)?);
    }
    PoolBlobStore::from_buckets(members, retired, primary_idx)
}

/// The serving backend for a built pool: the §2.4 disk
/// read cache in front of it, and the read-through
/// fallback behind that (migration tool, DESIGN §5.2
/// case A) — a pool miss on read falls back to the
/// pre-switch local store under `data_dir` and lazily
/// backfills the hit into the pool, so legacy objects
/// keep reading after a switch to cloud without a bulk
/// move. The fallback is read-only in the composition:
/// writes, listings and deletions remain the pool's
/// alone (see FallbackReadBlobStore). A zero cache cap
/// is the cache's own pass-through, so both wraps are
/// unconditional.
fn wrap_pool(pool: PoolBlobStore, cfg: &StorageConfig, data_dir: &Path) -> Arc<dyn BlobStore> {
    let max_bytes = cfg.cache_max_mb.saturating_mul(1024 * 1024);
    let cached = Arc::new(CachedBlobStore::new(
        Arc::new(pool),
        data_dir.join("files-cache"),
        max_bytes,
    ));
    Arc::new(FallbackReadBlobStore::new(
        cached,
        Arc::new(LocalBlobStore::new(data_dir)),
    ))
}

/// Build the backend a config describes: the local store
/// for an empty pool, the cached pool router otherwise.
fn build_backend(cfg: &StorageConfig, data_dir: &Path) -> Result<Arc<dyn BlobStore>, String> {
    if cfg.pool().is_empty() {
        return Ok(Arc::new(LocalBlobStore::new(data_dir)));
    }
    Ok(wrap_pool(build_pool(cfg)?, cfg, data_dir))
}

/// One bucket's connectivity probe outcome, shaped for
/// the settings face. The B probe runs the design's
/// whole round trip (PUT a throwaway object, HEAD it,
/// GET it back, DELETE it) and its error names the
/// failing step; error strings come from the vendor and
/// never contain keys.
struct BucketProbe {
    bucket_id: String,
    backend: String,
    ok: bool,
    error: Option<String>,
}

fn probe_bucket(b: &BucketCfg, prefix: &str) -> BucketProbe {
    let fail = |backend: String, e: String| BucketProbe {
        bucket_id: b.id.clone(),
        backend,
        ok: false,
        error: Some(e),
    };
    let cfg = match bucket_config(b, prefix) {
        Ok(c) => c,
        Err(e) => return fail(String::new(), e),
    };
    let store = match S3BlobStore::new(&cfg) {
        Ok(s) => s,
        Err(e) => return fail(String::new(), e),
    };
    let backend = store.describe();
    match store.probe() {
        Ok(()) => BucketProbe {
            bucket_id: b.id.clone(),
            backend,
            ok: true,
            error: None,
        },
        Err(e) => fail(backend, e),
    }
}

/// Probe every member of a built pool; only the failures
/// come back (an empty vec means the whole pool
/// answered). probe_all answers in pool order, so the
/// failures line up with the config's pool members.
fn probe_pool_store(pool: &PoolBlobStore, cfg: &StorageConfig) -> Vec<BucketProbe> {
    let ids: Vec<&str> = cfg.pool().iter().map(|b| b.id.as_str()).collect();
    pool.probe_all()
        .into_iter()
        .enumerate()
        .filter_map(|(i, (desc, res))| {
            res.err().map(|e| BucketProbe {
                bucket_id: ids.get(i).copied().unwrap_or_default().to_string(),
                backend: desc,
                ok: false,
                error: Some(e),
            })
        })
        .collect()
}

fn probe_failures_json(failures: &[BucketProbe]) -> Value {
    json!(failures
        .iter()
        .map(|f| json!({ "bucket": f.bucket_id, "backend": f.backend, "error": f.error }))
        .collect::<Vec<_>>())
}

// ---------------- assembly ----------------

/// Startup assembly (DESIGN §2.3): build the configured
/// backend and swap it in only if every pool bucket
/// answers the probe. Any failure keeps the local
/// backend and returns the reason, which main carries
/// into AppState for the settings face. The server never
/// refuses to start over a cloud configuration.
pub(crate) fn assemble_storage_backend(store: &Store, data_dir: &Path) -> Option<String> {
    let (cfg, _env_managed) = effective_config(store);
    if cfg.pool().is_empty() {
        println!("[qimu-server] 内容存储后端：local");
        return None;
    }
    let pool = match build_pool(&cfg) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[qimu-server] 云存储配置未生效，保持本地存储：{e}");
            return Some(format!("云存储配置未生效：{e}"));
        }
    };
    let failures = probe_pool_store(&pool, &cfg);
    if !failures.is_empty() {
        let names: Vec<&str> = failures.iter().map(|f| f.bucket_id.as_str()).collect();
        let msg = format!("桶连通性探针未通过：{}", names.join("、"));
        eprintln!("[qimu-server] 云存储配置未生效，保持本地存储：{msg}");
        return Some(format!("云存储配置未生效：{msg}"));
    }
    store.replace_blob_backend(wrap_pool(pool, &cfg, data_dir));
    println!("[qimu-server] 内容存储后端：{}", store.blob_backend_desc());
    None
}

// ---------------- settings face ----------------

fn storage_settings_json(st: &St, cfg: &StorageConfig, env_managed: bool) -> Value {
    let active = {
        let store = st.store.lock().unwrap();
        store.blob_backend_desc()
    };
    let apply_error = st.storage_apply_error.lock().unwrap().clone();
    let cloud_state = if cfg.pool().is_empty() {
        "local"
    } else if apply_error.is_some() {
        "degraded"
    } else {
        "active"
    };
    json!({
        "buckets": cfg.buckets.iter().map(|b| json!({
            "id": b.id,
            "type": b.vendor,
            "bucket": b.bucket,
            "region": b.region,
            "endpoint": b.endpoint,
            "in_pool": b.in_pool,
            "has_access_key": !b.access_key.is_empty(),
            "has_secret_key": !b.secret_key.is_empty(),
        })).collect::<Vec<_>>(),
        "primary": cfg.primary,
        "prefix": cfg.prefix,
        "read_mode": cfg.read_mode,
        "cache_max_mb": cfg.cache_max_mb,
        "active_backend": active,
        "cloud_state": cloud_state,
        "apply_error": apply_error,
        "env_managed": env_managed,
    })
}

pub(crate) async fn get_storage_settings(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let (cfg, env_managed) = {
        let store = st.store.lock().unwrap();
        effective_config(&store)
    };
    Ok(Json(storage_settings_json(&st, &cfg, env_managed)))
}

pub(crate) async fn put_storage_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<StorageSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let force = req.force;
    // Phase 1 (locked): merge the form over the stored
    // config — secrets carry over per bucket unless the
    // form replaces or clears them.
    let merged = {
        let store = st.store.lock().unwrap();
        let (stored, env_managed) = effective_config(&store);
        if env_managed {
            return Err(bad(
                "存储配置正由环境变量 QIMU_STORAGE_* 接管，设置面保存不生效；\
                 请调整环境变量或清除后重启服务器",
            ));
        }
        merge_config(&stored, req)
    };
    // Phase 2 (unlocked): validate, build the candidate
    // backend, and — unless the admin explicitly forces —
    // gate the switch on the connectivity probe. Nothing
    // is persisted and nothing is swapped before this
    // point, so a rejected save leaves the server exactly
    // as it was.
    let warnings = validate_config(&merged).map_err(bad)?;
    let pool_nonempty = !merged.pool().is_empty();
    // The candidate backend: the local store for an
    // empty pool; otherwise the built pool — probed
    // first, cache-wrapped only once it may go live.
    let backend = if pool_nonempty {
        let pool = build_pool(&merged).map_err(bad)?;
        if !force {
            let failures = probe_pool_store(&pool, &merged);
            if !failures.is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": "云存储连通性探针未通过，已拒绝保存（旧配置与后端均未变）",
                        "probe": probe_failures_json(&failures),
                    })),
                ));
            }
        }
        wrap_pool(pool, &merged, &st.data_dir)
    } else {
        build_backend(&merged, &st.data_dir).map_err(bad)?
    };
    // Phase 3 (locked): persist, then swap. The swap is
    // an Arc write and cannot fail; if the persist fails
    // the candidate backend is dropped and the old one
    // keeps serving.
    {
        let store = st.store.lock().unwrap();
        save_storage_config(&store, &merged).map_err(bad)?;
        if force && pool_nonempty {
            // The force bypass leaves its trace: who
            // skipped the probe gate, and when.
            let note = format!("{}:{}", qimu_core::auth::now_ms(), user.id);
            let _ = store.set_setting(STORAGE_FORCE_KEY, &note);
            eprintln!(
                "[qimu-server] storage settings saved past a failing probe by {} (force)",
                user.id
            );
        }
        store.replace_blob_backend(backend);
    }
    *st.storage_apply_error.lock().unwrap() = None;
    let (cfg, env_managed) = {
        let store = st.store.lock().unwrap();
        effective_config(&store)
    };
    let mut out = storage_settings_json(&st, &cfg, env_managed);
    out["ok"] = json!(true);
    out["warnings"] = json!(warnings);
    out["probe_bypassed"] = json!(force && pool_nonempty);
    Ok(Json(out))
}

#[derive(Deserialize)]
pub(crate) struct StorageTestReq {
    #[serde(default)]
    id: String,
    #[serde(rename = "type")]
    vendor: String,
    bucket: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    endpoint: String,
    /// Blank in the form means "the keys on file for this
    /// bucket id" — the probe must be able to test a saved
    /// bucket without the admin re-typing keys the server
    /// never echoes back.
    #[serde(default)]
    access_key: Option<String>,
    #[serde(default)]
    secret_key: Option<String>,
}

pub(crate) async fn post_storage_test(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<StorageTestReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let (bucket, prefix) = {
        let store = st.store.lock().unwrap();
        let (cfg, _) = effective_config(&store);
        let prev = cfg.bucket(&req.id);
        let carry = |new: &Option<String>, old: Option<&String>| -> String {
            match new {
                Some(v) if !v.is_empty() => v.clone(),
                _ => old.cloned().unwrap_or_default(),
            }
        };
        (
            BucketCfg {
                id: if req.id.is_empty() {
                    "test".to_string()
                } else {
                    req.id.clone()
                },
                vendor: req.vendor.trim().to_lowercase(),
                bucket: req.bucket.trim().to_string(),
                region: req.region.trim().to_string(),
                endpoint: req.endpoint.trim().to_string(),
                access_key: carry(&req.access_key, prev.map(|b| &b.access_key)),
                secret_key: carry(&req.secret_key, prev.map(|b| &b.secret_key)),
                in_pool: true,
            },
            cfg.prefix.clone(),
        )
    };
    if !is_vendor(&bucket.vendor) {
        return Err(bad(format!("不支持的存储类型：{}", bucket.vendor)));
    }
    if bucket.bucket.is_empty() || bucket.region.is_empty() {
        return Err(bad("桶名与 region 必填"));
    }
    if bucket.access_key.is_empty() || bucket.secret_key.is_empty() {
        return Err(bad(
            "缺少 access key / secret key（表单未填且该桶没有已存值）",
        ));
    }
    // The probe runs with the config's pool-wide prefix,
    // so it tests the bucket exactly as it would serve.
    let probe = probe_bucket(&bucket, &prefix);
    Ok(Json(json!({
        "ok": probe.ok,
        "bucket": probe.bucket_id,
        "backend": probe.backend,
        "error": probe.error,
    })))
}

// ---------------- full migration (DESIGN §5.2) ----------------
//
// The manual companion to the read-through fallback:
// the fallback moves legacy objects one read at a time;
// this job moves the whole referenced set in one pass —
// every object the live cloud backend lacks is uploaded
// from the pre-switch local store, through the backend's
// own write path (pool routing applies). Already-present
// objects are skipped, so a re-run resumes where the
// last one stopped; a per-object failure is recorded and
// never aborts the batch. The local store is only ever
// read here — migration does not delete legacy files
// (reclamation is the F9 sweep's and the admin's call).
//
// The job runs on a background thread: it snapshots the
// reference set under a brief store lock, then works
// through the live backend handle with the lock
// released, so a long migration never freezes the
// server behind its own store mutex. Progress lives in
// AppState while the job runs and is persisted to the
// settings table at start, periodically and at finish;
// the settings face polls the GET face for the real
// counters.

const STORAGE_MIGRATION_KEY: &str = "storage_migration";
/// How many failure entries the status carries. The
/// failed COUNT is never capped — only the summary the
/// face can show.
const MIGRATION_FAILURE_CAP: usize = 50;
/// Persist the progress snapshot every this many
/// processed objects (plus at start and finish).
const MIGRATION_PERSIST_EVERY: usize = 50;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MigrationFailure {
    pub hash: String,
    pub error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct StorageMigrationProgress {
    /// "running" / "done" / "failed". A persisted
    /// "running" with no live job reads back as
    /// "interrupted" (see migration_status_value).
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub started_ms: i64,
    #[serde(default)]
    pub finished_ms: i64,
    /// Referenced objects the job set out to place.
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub migrated: usize,
    /// Already held by the cloud backend — nothing moved.
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub failed: usize,
    #[serde(default)]
    pub failures: Vec<MigrationFailure>,
    /// describe() of the backend the job uploads into,
    /// captured at start: a later settings save swaps the
    /// serving backend but never retargets a running job.
    #[serde(default)]
    pub backend: String,
    /// Job-level failure (reference set unreadable, the
    /// cloud listing failed) — the job ended outside the
    /// per-object loop.
    #[serde(default)]
    pub error: Option<String>,
}

fn migration_progress_json(p: &StorageMigrationProgress) -> Value {
    json!({
        "state": p.state,
        "started_ms": p.started_ms,
        "finished_ms": p.finished_ms,
        "total": p.total,
        "migrated": p.migrated,
        "skipped": p.skipped,
        "failed": p.failed,
        "failures": p.failures.iter()
            .map(|f| json!({ "hash": f.hash, "error": f.error }))
            .collect::<Vec<_>>(),
        "backend": p.backend,
        "error": p.error,
    })
}

/// The status the GET face answers, composed from the
/// live job (authoritative while it exists) and the
/// persisted snapshot (all that survives a restart).
fn migration_status_value(
    live: Option<&StorageMigrationProgress>,
    persisted: Option<StorageMigrationProgress>,
) -> Value {
    if let Some(p) = live {
        return migration_progress_json(p);
    }
    match persisted {
        Some(mut p) => {
            if p.state == "running" {
                // The process restarted mid-job: no job
                // is running now, and the snapshot must
                // not claim one is.
                p.state = "interrupted".to_string();
            }
            migration_progress_json(&p)
        }
        None => json!({
            "state": "idle",
            "started_ms": 0,
            "finished_ms": 0,
            "total": 0,
            "migrated": 0,
            "skipped": 0,
            "failed": 0,
            "failures": [],
            "backend": "",
            "error": null,
        }),
    }
}

fn save_migration_progress(store: &Store, p: &StorageMigrationProgress) {
    match serde_json::to_string(p) {
        Ok(raw) => {
            let _ = store.set_setting(STORAGE_MIGRATION_KEY, &raw);
        }
        Err(e) => eprintln!("[qimu-server] storage migration progress unserializable: {e}"),
    }
}

fn load_migration_progress(store: &Store) -> Option<StorageMigrationProgress> {
    let raw = store.get_setting(STORAGE_MIGRATION_KEY).ok()??;
    serde_json::from_str(&raw).ok()
}

fn record_migration_failure(p: &mut StorageMigrationProgress, hash: &str, error: String) {
    p.failed += 1;
    if p.failures.len() < MIGRATION_FAILURE_CAP {
        p.failures.push(MigrationFailure {
            hash: hash.to_string(),
            error,
        });
    }
}

/// Apply one mutation to the live job; persist the
/// snapshot too when asked (start, every
/// MIGRATION_PERSIST_EVERY processed objects, finish) —
/// a long migration must not become a settings write
/// per object.
fn bump_migration(st: &St, persist: bool, f: impl FnOnce(&mut StorageMigrationProgress)) {
    let snapshot = {
        let mut slot = st.storage_migration.lock().unwrap();
        match slot.as_mut() {
            Some(p) => {
                f(p);
                p.clone()
            }
            None => return,
        }
    };
    if persist {
        let store = st.store.lock().unwrap();
        save_migration_progress(&store, &snapshot);
    }
}

fn finish_migration(st: &St, state: &str, error: Option<String>) {
    bump_migration(st, true, |p| {
        p.state = state.to_string();
        p.finished_ms = qimu_core::auth::now_ms();
        p.error = error;
    });
    let slot = st.storage_migration.lock().unwrap();
    if let Some(p) = slot.as_ref() {
        eprintln!(
            "[qimu-server] storage migration {}: total={} migrated={} skipped={} failed={}",
            p.state, p.total, p.migrated, p.skipped, p.failed
        );
    }
}

fn run_storage_migration(st: St) {
    // Snapshot phase (brief store lock): the reference
    // set — the F9 sweep's own mark set, so "what must
    // exist in the cloud" means exactly what the sweep
    // would refuse to reclaim — and a handle on the
    // backend that is live right now.
    let (refs, backend) = {
        let store = st.store.lock().unwrap();
        match store.referenced_file_hashes() {
            Ok(refs) => (refs, store.blob_backend()),
            Err(e) => {
                finish_migration(&st, "failed", Some(format!("读取引用集失败：{e}")));
                return;
            }
        }
    };
    bump_migration(&st, true, |p| {
        p.total = refs.len();
    });
    // What the cloud already holds — the pool's own
    // listing, retired buckets included: an object in a
    // retired bucket is reachable and counts as present.
    let cloud: std::collections::HashSet<String> = match backend.list() {
        Ok(list) => list.into_iter().collect(),
        Err(e) => {
            finish_migration(&st, "failed", Some(format!("枚举云端对象失败：{e}")));
            return;
        }
    };
    let local = LocalBlobStore::new(&st.data_dir);
    let mut hashes: Vec<&String> = refs.iter().collect();
    hashes.sort();
    let mut processed = 0usize;
    for hash in hashes {
        if cloud.contains(hash) {
            bump_migration(&st, false, |p| p.skipped += 1);
        } else {
            match local.get(hash) {
                Ok(bytes) => match backend.put(hash, &bytes) {
                    Ok(()) => bump_migration(&st, false, |p| p.migrated += 1),
                    Err(e) => bump_migration(&st, false, |p| {
                        record_migration_failure(p, hash, format!("上传失败：{e}"))
                    }),
                },
                // Referenced but in neither store: the
                // admin hears about it as a failure, the
                // batch carries on.
                Err(_) => bump_migration(&st, false, |p| {
                    record_migration_failure(p, hash, "本地旧仓读不到此对象".to_string())
                }),
            }
        }
        processed += 1;
        if processed % MIGRATION_PERSIST_EVERY == 0 {
            bump_migration(&st, true, |_| {});
        }
    }
    finish_migration(&st, "done", None);
}

pub(crate) async fn post_storage_migration(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    if let Some(p) = st.storage_migration.lock().unwrap().as_ref() {
        if p.state == "running" {
            // One job at a time: a second start answers
            // with the running job's own status.
            return Ok(Json(migration_progress_json(p)));
        }
    }
    let backend_desc = {
        let store = st.store.lock().unwrap();
        store.blob_backend_desc()
    };
    if backend_desc == "local" {
        return Err(bad(
            "当前生效后端是本地存储，没有可迁移的云端目标；请先启用云存储并确认已生效",
        ));
    }
    let progress = StorageMigrationProgress {
        state: "running".to_string(),
        started_ms: qimu_core::auth::now_ms(),
        backend: backend_desc,
        ..Default::default()
    };
    *st.storage_migration.lock().unwrap() = Some(progress.clone());
    {
        let store = st.store.lock().unwrap();
        save_migration_progress(&store, &progress);
    }
    let job_st = st.clone();
    std::thread::spawn(move || run_storage_migration(job_st));
    Ok(Json(migration_progress_json(&progress)))
}

pub(crate) async fn get_storage_migration(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let live = st.storage_migration.lock().unwrap().clone();
    if live.is_some() {
        return Ok(Json(migration_status_value(live.as_ref(), None)));
    }
    let persisted = {
        let store = st.store.lock().unwrap();
        load_migration_progress(&store)
    };
    Ok(Json(migration_status_value(None, persisted)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_cfg() -> StorageConfig {
        StorageConfig {
            buckets: vec![BucketCfg {
                id: "b1".to_string(),
                vendor: "oss".to_string(),
                bucket: "qimu-a".to_string(),
                region: "cn-hangzhou".to_string(),
                endpoint: String::new(),
                access_key: "AK-OLD".to_string(),
                secret_key: "SK-OLD".to_string(),
                in_pool: true,
            }],
            primary: Some("b1".to_string()),
            prefix: "qimu/".to_string(),
            read_mode: "proxy".to_string(),
            cache_max_mb: 2048,
        }
    }

    fn bucket_req(access_key: Option<String>, secret_key: Option<String>) -> BucketReq {
        BucketReq {
            id: "b1".to_string(),
            vendor: "oss".to_string(),
            bucket: "qimu-a".to_string(),
            region: "cn-hangzhou".to_string(),
            endpoint: String::new(),
            access_key,
            secret_key,
            in_pool: true,
        }
    }

    fn settings_req(buckets: Vec<BucketReq>) -> StorageSettingsReq {
        StorageSettingsReq {
            buckets,
            primary: None,
            prefix: None,
            read_mode: None,
            cache_max_mb: None,
            force: false,
        }
    }

    #[test]
    fn merge_keeps_clears_and_sets_secrets() {
        let stored = stored_cfg();
        // Absent keys keep the stored values.
        let merged = merge_config(&stored, settings_req(vec![bucket_req(None, None)]));
        assert_eq!(merged.buckets[0].access_key, "AK-OLD");
        assert_eq!(merged.buckets[0].secret_key, "SK-OLD");
        // Empty strings clear.
        let merged = merge_config(
            &stored,
            settings_req(vec![bucket_req(Some(String::new()), Some(String::new()))]),
        );
        assert_eq!(merged.buckets[0].access_key, "");
        assert_eq!(merged.buckets[0].secret_key, "");
        // Values replace.
        let merged = merge_config(
            &stored,
            settings_req(vec![bucket_req(
                Some("AK-NEW".to_string()),
                Some("SK-NEW".to_string()),
            )]),
        );
        assert_eq!(merged.buckets[0].access_key, "AK-NEW");
        assert_eq!(merged.buckets[0].secret_key, "SK-NEW");
        // Untouched scalars carry over too.
        assert_eq!(merged.primary.as_deref(), Some("b1"));
        assert_eq!(merged.read_mode, "proxy");
        assert_eq!(merged.cache_max_mb, 2048);
    }

    #[test]
    fn merge_primary_clear_and_set() {
        let stored = stored_cfg();
        let mut req = settings_req(vec![bucket_req(None, None)]);
        req.primary = Some(None);
        let merged = merge_config(&stored, req);
        assert_eq!(merged.primary, None);
        let mut req = settings_req(vec![bucket_req(None, None)]);
        req.primary = Some(Some("b1".to_string()));
        let merged = merge_config(&stored, req);
        assert_eq!(merged.primary.as_deref(), Some("b1"));
    }

    #[test]
    fn validate_rejects_primary_outside_pool() {
        let mut cfg = stored_cfg();
        cfg.buckets[0].in_pool = false;
        assert!(validate_config(&cfg).is_err());
        let mut cfg = stored_cfg();
        cfg.primary = Some("nope".to_string());
        assert!(validate_config(&cfg).is_err());
        let mut cfg = stored_cfg();
        cfg.buckets[0].vendor = "gcs".to_string();
        assert!(validate_config(&cfg).is_err());
        assert!(validate_config(&stored_cfg()).is_ok());
    }

    #[test]
    fn validate_warns_on_cos_bucket_without_appid() {
        let mut cfg = stored_cfg();
        cfg.buckets[0].vendor = "cos".to_string();
        cfg.buckets[0].bucket = "qimu-a".to_string();
        let warnings = validate_config(&cfg).unwrap();
        assert_eq!(warnings.len(), 1);
        cfg.buckets[0].bucket = "qimu-a-1250000000".to_string();
        let warnings = validate_config(&cfg).unwrap();
        assert!(warnings.is_empty());
    }

    #[test]
    fn env_bucket_only_for_cloud_vendors() {
        let get = |want: &'static str| {
            move |k: &str| -> Option<String> {
                match k {
                    "QIMU_STORAGE_TYPE" => Some(want.to_string()),
                    "QIMU_STORAGE_BUCKET" => Some("b".to_string()),
                    "QIMU_STORAGE_REGION" => Some("r".to_string()),
                    "QIMU_STORAGE_ACCESS_KEY" => Some("ak".to_string()),
                    "QIMU_STORAGE_SECRET_KEY" => Some("sk".to_string()),
                    _ => None,
                }
            }
        };
        assert!(bucket_from_env(get("local")).is_none());
        assert!(bucket_from_env(get("")).is_none());
        let b = bucket_from_env(get("OSS")).expect("cloud vendor takes over");
        assert_eq!(b.vendor, "oss");
        assert!(b.in_pool);
    }

    #[test]
    fn migration_status_composition() {
        // Nothing live, nothing persisted: idle.
        let v = migration_status_value(None, None);
        assert_eq!(v["state"].as_str(), Some("idle"));
        // A persisted finished job reads back as itself.
        let done = StorageMigrationProgress {
            state: "done".to_string(),
            total: 10,
            migrated: 7,
            skipped: 3,
            ..Default::default()
        };
        let v = migration_status_value(None, Some(done));
        assert_eq!(v["state"].as_str(), Some("done"));
        assert_eq!(v["migrated"].as_i64(), Some(7));
        // A persisted "running" with no live job is a
        // restart's leavings, not a running job.
        let stale = StorageMigrationProgress {
            state: "running".to_string(),
            ..Default::default()
        };
        let v = migration_status_value(None, Some(stale));
        assert_eq!(v["state"].as_str(), Some("interrupted"));
        // The live job wins over any snapshot.
        let live = StorageMigrationProgress {
            state: "running".to_string(),
            total: 4,
            ..Default::default()
        };
        let v = migration_status_value(Some(&live), None);
        assert_eq!(v["state"].as_str(), Some("running"));
        assert_eq!(v["total"].as_i64(), Some(4));
    }

    #[test]
    fn migration_failures_count_all_but_list_is_capped() {
        let mut p = StorageMigrationProgress::default();
        for i in 0..(MIGRATION_FAILURE_CAP + 5) {
            record_migration_failure(&mut p, &format!("h{i}"), "boom".to_string());
        }
        assert_eq!(p.failed, MIGRATION_FAILURE_CAP + 5);
        assert_eq!(p.failures.len(), MIGRATION_FAILURE_CAP);
        assert_eq!(p.failures[0].hash, "h0");
    }
}
