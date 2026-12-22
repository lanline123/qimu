use super::*;

// ---------------- AI translation (§3.13) ----------------

use qimu_core::translate::{load_glossary, save_glossary, AiSettings, GlossaryPair};

pub(crate) async fn get_glossary(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!({ "pairs": load_glossary(&store) })))
}

#[derive(Deserialize)]
pub(crate) struct GlossaryReq {
    pairs: Vec<GlossaryPair>,
}

pub(crate) async fn put_glossary(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GlossaryReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    save_glossary(&store, &req.pairs).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_ai_settings(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let ai = AiSettings::load(&store);
    Ok(Json(json!({
        "provider": ai.provider,
        "endpoint": ai.endpoint,
        "model": ai.model,
        "has_key": ai.has_key(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct AiSettingsReq {
    provider: String,
    endpoint: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
}

pub(crate) async fn put_ai_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AiSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    AiSettings::save(
        &store,
        &req.provider,
        req.endpoint.as_deref(),
        req.model.as_deref(),
        req.api_key.as_deref(),
    )
    .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Map a `languages` setting entry to the rendition language
/// code: core's one name-to-code table, re-exported under the
/// server's standing name (convergence batch 1, 2026-12-12 —
/// the hand-kept client/server mirrors are deleted).
pub(crate) use qimu_core::store::lang_code_of;

/// The server's configured content languages as rendition codes —
/// the only legal translation targets.
pub(crate) fn load_language_codes(store: &qimu_core::store::Store) -> Vec<String> {
    let raw = store
        .get_setting("languages")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
    let mut codes: Vec<String> = Vec::new();
    for name in &raw {
        let code = lang_code_of(name);
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// Non-privileged AI configuration signal for clients: which provider
/// is effective and whether a real one is fully configured. Never
/// returns the endpoint or the key (those stay behind the super-only
/// settings endpoint).
pub(crate) async fn get_ai_status(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ai = AiSettings::load(&store);
    Ok(Json(json!({
        "provider": ai.provider,
        "configured": ai.configured(),
        "model": ai.model,
    })))
}

pub(crate) async fn get_cache_policy(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // Named-session-readable (named or standalone owner;
    // guests and tokenless requests are refused by auth —
    // ruling 2026-12-20 01:38, zero logged-out access): the
    // value is a
    // device policy (mode / max_mb) the client applies to its
    // local offline cache; it carries no user data. Writing it
    // stays super-only (put_cache_policy below).
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let raw = store.get_setting("cache_policy").map_err(bad)?;
    let policy = parse_stored_cache_policy(raw.as_deref());
    Ok(Json(json!(policy)))
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum CacheMode {
    Allow,
    Manual,
    Forbid,
}

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct CachePolicyReq {
    mode: CacheMode,
    max_mb: i64,
}

fn default_cache_policy() -> CachePolicyReq {
    CachePolicyReq { mode: CacheMode::Allow, max_mb: 500 }
}

/// Tolerant read of the stored `cache_policy` setting. The
/// setting lives in the current server database, so rows
/// written before `mode` existed (`{allowed, max_mb}`), rows
/// missing a field, and outright corrupt JSON must not make
/// every GET fail — the pre-cleanup GET derived `mode` from
/// `allowed` (missing `allowed` meant allow) and fell back
/// to the default policy on unparseable values, and this
/// restores exactly that. Writing stays strict:
/// `put_cache_policy` still requires a valid `mode` +
/// `max_mb` pair, so a tolerant read never lets a bad value
/// be written back. An unknown stored `mode` string fails
/// closed to forbid, matching the client's
/// `cache_policy_mode`; a missing or out-of-range `max_mb`
/// reads as the 500 MB default rather than being served
/// to clients to execute against their disks.
fn parse_stored_cache_policy(raw: Option<&str>) -> CachePolicyReq {
    let Some(raw) = raw else {
        return default_cache_policy();
    };
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return default_cache_policy();
    };
    let Some(obj) = value.as_object() else {
        return default_cache_policy();
    };
    let mode = match obj.get("mode").and_then(|v| v.as_str()) {
        Some("allow") => CacheMode::Allow,
        Some("manual") => CacheMode::Manual,
        Some("forbid") => CacheMode::Forbid,
        Some(_) => CacheMode::Forbid,
        None => {
            if obj.get("allowed").and_then(|v| v.as_bool()).unwrap_or(true) {
                CacheMode::Allow
            } else {
                CacheMode::Forbid
            }
        }
    };
    let max_mb = obj
        .get("max_mb")
        .and_then(|v| v.as_i64())
        .filter(|v| (0..=102_400).contains(v))
        .unwrap_or(500);
    CachePolicyReq { mode, max_mb }
}

pub(crate) async fn put_cache_policy(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CachePolicyReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    // Range check (audit L4): clients execute this policy
    // against their local disks; a negative or absurd cap must
    // not land in the setting.
    if !(0..=102_400).contains(&req.max_mb) {
        return Err(bad("缓存上限超出允许范围（0–102400 MB）"));
    }
    let store = st.store.lock().unwrap();
    store.set_setting("cache_policy", &json!(req).to_string()).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Pending-submission retention (user ruling 2026-11-25, item
/// 11): how many days a staged package waits for review before
/// the sweep expires it, plus global self-maintenance policy
/// switches (`self_maint_enabled`, `default_publish_mode`,
/// `minor_edit_mode`). Super-only on both sides.
pub(crate) async fn get_submission_settings(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let days = store.submission_pending_ttl_days().map_err(bad)?;
    let self_maint_enabled = store
        .get_setting("self_maint_enabled")
        .ok()
        .flatten()
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true);
    let default_publish_mode = store
        .get_setting("default_publish_mode")
        .ok()
        .flatten()
        .filter(|v| v == "auto" || v == "review")
        .unwrap_or_else(|| "review".to_string());
    let minor_edit_mode = store
        .get_setting("minor_edit_mode")
        .ok()
        .flatten()
        .filter(|v| v == "direct" || v == "follow")
        .unwrap_or_else(|| "follow".to_string());
    Ok(Json(json!({
        "pending_ttl_days": days,
        "self_maint_enabled": self_maint_enabled,
        "default_publish_mode": default_publish_mode,
        "minor_edit_mode": minor_edit_mode,
    })))
}

#[derive(Deserialize)]
pub(crate) struct SubmissionSettingsReq {
    pending_ttl_days: i64,
    #[serde(default)]
    self_maint_enabled: Option<bool>,
    #[serde(default)]
    default_publish_mode: Option<String>,
    #[serde(default)]
    minor_edit_mode: Option<String>,
}

pub(crate) async fn put_submission_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SubmissionSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    // Range check (same discipline as cache-policy): 0 is the
    // deliberate "never expire" escape hatch; the ceiling keeps
    // a typo from silently disabling the sweep for a century.
    if !(0..=3650).contains(&req.pending_ttl_days) {
        return Err(bad(
            "待审保留天数超出允许范围（0–3650 天，0 表示永不过期）",
        ));
    }
    if let Some(m) = req.default_publish_mode.as_deref() {
        if !matches!(m, "review" | "auto") {
            return Err(bad(format!("未知公开方式：{m}")));
        }
    }
    if let Some(m) = req.minor_edit_mode.as_deref() {
        if !matches!(m, "follow" | "direct") {
            return Err(bad(format!("未知非实质修改策略：{m}")));
        }
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            Store::SUBMISSION_TTL_KEY,
            &req.pending_ttl_days.to_string(),
        )
        .map_err(bad)?;
    if let Some(enabled) = req.self_maint_enabled {
        store
            .set_setting("self_maint_enabled", if enabled { "true" } else { "false" })
            .map_err(bad)?;
    }
    if let Some(m) = &req.default_publish_mode {
        store.set_setting("default_publish_mode", m).map_err(bad)?;
    }
    if let Some(m) = &req.minor_edit_mode {
        store.set_setting("minor_edit_mode", m).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// Enterprise subscription gates (enterprise phase 1): two
/// gates must both pass for a feature to take effect — the
/// subscription itself (`ent_subscribed`) and the per-feature
/// toggle in the `ent_features` JSON object; the effective value
/// is the AND of the two. The registry below is the single
/// server-side truth for enterprise feature keys: PUT validation
/// and the status signal both follow it, so a new enterprise
/// feature starts by adding one row here.
pub(crate) const ENT_FEATURES: &[(&str, &str)] = &[("migration", "本地迁移"), ("products", "产品下发")];

pub(crate) fn enterprise_gates(store: &Store) -> (bool, serde_json::Map<String, Value>) {
    let subscribed = store
        .get_setting("ent_subscribed")
        .ok()
        .flatten()
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);
    let features = store
        .get_setting("ent_features")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    (subscribed, features)
}

pub(crate) fn enterprise_effective(store: &Store) -> (bool, serde_json::Map<String, Value>) {
    let (subscribed, raw) = enterprise_gates(store);
    let mut effective = serde_json::Map::new();
    for (key, _label) in ENT_FEATURES {
        let on = raw.get(*key).and_then(|v| v.as_bool()).unwrap_or(false);
        effective.insert(key.to_string(), json!(subscribed && on));
    }
    (subscribed, effective)
}

pub(crate) async fn get_enterprise_settings(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let (subscribed, raw) = enterprise_gates(&store);
    let mut features = serde_json::Map::new();
    for (key, _label) in ENT_FEATURES {
        let on = raw.get(*key).and_then(|v| v.as_bool()).unwrap_or(false);
        features.insert(key.to_string(), json!(on));
    }
    let expires_ms = store
        .get_setting("ent_expires_ms")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|v| *v > 0);
    Ok(Json(json!({
        "subscribed": subscribed,
        "features": Value::Object(features),
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
pub(crate) struct EnterpriseSettingsReq {
    subscribed: bool,
    #[serde(default)]
    features: serde_json::Map<String, Value>,
}

pub(crate) async fn put_enterprise_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<EnterpriseSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let mut features = serde_json::Map::new();
    for (key, value) in &req.features {
        if !ENT_FEATURES.iter().any(|(k, _)| k == key) {
            return Err(bad(format!("未知企业功能：{key}")));
        }
        let Some(on) = value.as_bool() else {
            return Err(bad(format!("企业功能开关必须是布尔值：{key}")));
        };
        features.insert(key.clone(), json!(on));
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "ent_subscribed",
            if req.subscribed { "true" } else { "false" },
        )
        .map_err(bad)?;
    store
        .set_setting("ent_features", &Value::Object(features).to_string())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Non-privileged enterprise signal for clients (same shape as
/// get_ai_status): a named session or the standalone owner
/// mapping may read it — guests and tokenless requests are
/// refused (ruling 2026-12-20 01:38, zero logged-out access);
/// it returns only the effective booleans, never the raw
/// settings behind them.
pub(crate) async fn get_enterprise_status(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    if session_user(&st, &headers)?.is_none()
        && standalone_owner(&st, &headers).is_none()
    {
        return Err(err(StatusCode::UNAUTHORIZED, "未登录"));
    }
    let store = st.store.lock().unwrap();
    let (subscribed, effective) = enterprise_effective(&store);
    Ok(Json(json!({
        "subscribed": subscribed,
        "features": Value::Object(effective),
    })))
}

/// ----------------------------------------------------------------
/// Enterprise local migration, phase 2: the relay itself (design
/// §4). The server is a pure in-memory rendezvous — the session
/// registry and a two-chunk window per session live in AppState,
/// payload bytes are never written to disk, and a server restart
/// simply ends every in-flight migration (both sides then re-run
/// with the want-diff skipping what already landed). Every
/// endpoint re-checks, per request: a named session (`auth`), the
/// two enterprise gates, session participation, and expiry. The
/// store lock is only ever taken briefly for the gate read —
/// never on the payload path.
/// ----------------------------------------------------------------

/// Pre-connect link lifetime (design D3): the secret may connect
/// once, within 30 minutes of the link being made.
pub(crate) const MIG_LINK_TTL_MS: i64 = 30 * 60 * 1000;
/// Post-connect transfer grace (design D3): two hours, held open
/// by heartbeats; past it the session expires for both sides.
pub(crate) const MIG_TRANSFER_TTL_MS: i64 = 2 * 60 * 60 * 1000;
/// A side counts as online while its last heartbeat is fresher
/// than this (design §4.4: 20 s heartbeat, 60 s lost threshold).
pub(crate) const MIG_PEER_LOST_MS: i64 = 60 * 1000;
/// Rendezvous window (design §4.5): at most this many delivered-
/// but-not-yet-acked chunks sit in server memory per session —
/// the bound is also the backpressure: the source's PUT waits
/// while the window is full.
pub(crate) const MIG_WINDOW: usize = 2;
/// Chunk payload cap (design §4.5: 4 MiB of raw bytes per chunk).
pub(crate) const MIG_CHUNK_MAX: usize = 4 * 1024 * 1024;
/// Wrong-secret tolerance before a session is voided (§7).
pub(crate) const MIG_SECRET_FAIL_MAX: u32 = 5;
/// Terminal sessions stay readable this long so both sides can
/// learn the outcome; then they are swept lazily.
pub(crate) const MIG_TOMBSTONE_MS: i64 = 10 * 60 * 1000;

pub(crate) struct MigRt {
    /// Only the SHA-256 of the link secret is ever held (§4.2).
    secret_hash: String,
    source_id: String,
    source_name: String,
    target_id: Option<String>,
    target_name: Option<String>,
    /// offered → connected → transferring → done | cancelled |
    /// failed | expired (the last four are terminal).
    state: String,
    created_ms: i64,
    /// Connect-by deadline (created + MIG_LINK_TTL_MS).
    expires_ms: i64,
    /// Transfer deadline (connect + MIG_TRANSFER_TTL_MS); 0
    /// until connected.
    deadline_ms: i64,
    s_seen_ms: i64,
    t_seen_ms: i64,
    secret_fails: u32,
    manifest: Option<Value>,
    want: Option<Vec<String>>,
    want_total_bytes: u64,
    acked_bytes: u64,
    acked_chunks: u64,
    put_chunks: std::collections::HashSet<u64>,
    finished_ms: i64,
    /// The rendezvous window: seq → bytes, at most MIG_WINDOW.
    chunks: HashMap<u64, Vec<u8>>,
}

pub(crate) struct MigHub {
    pub(crate) sessions: Mutex<HashMap<String, MigRt>>,
    /// One shared wakeup for all chunk waiters; a spurious wake
    /// just re-checks state, which is cheap at LAN scale.
    pub(crate) notify: tokio::sync::Notify,
}

pub(crate) fn mig_terminal(rt: &MigRt) -> bool {
    rt.finished_ms > 0
}

/// Lazy expiry (design §4.2/§4.4): an offered session past its
/// link TTL, or a live session past its transfer deadline, flips
/// to expired the next time anyone touches it.
pub(crate) fn mig_touch(rt: &mut MigRt, now: i64) {
    if mig_terminal(rt) {
        return;
    }
    let expired = match rt.state.as_str() {
        "offered" => now > rt.expires_ms,
        "connected" | "transferring" => rt.deadline_ms > 0 && now > rt.deadline_ms,
        _ => false,
    };
    if expired {
        rt.state = "expired".to_string();
        rt.finished_ms = now;
        rt.chunks.clear();
    }
}

/// The two enterprise gates, re-read from settings on every
/// migration request (§2.3/§4.5): an admin closing either gate
/// mid-transfer cuts the session at the very next call.
pub(crate) fn mig_gate(st: &St) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let (_subscribed, effective) = enterprise_effective(&store);
    let on = effective
        .get("migration")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if on {
        Ok(())
    } else {
        Err(err(
            StatusCode::FORBIDDEN,
            "服务器未开启本地迁移功能（需企业订阅与「本地迁移」开关同时开启）",
        ))
    }
}

/// Participation check: Ok(true) for the source, Ok(false) for
/// the target. Non-participants get a plain 404 — the registry
/// does not confirm a session exists to anyone else.
pub(crate) fn mig_require(rt: &MigRt, user_id: &str) -> Result<bool, (StatusCode, Json<Value>)> {
    if rt.source_id == user_id {
        return Ok(true);
    }
    if rt.target_id.as_deref() == Some(user_id) {
        return Ok(false);
    }
    Err(not_found())
}

pub(crate) fn mig_total_chunks(rt: &MigRt) -> u64 {
    let (Some(manifest), Some(want)) = (&rt.manifest, &rt.want) else {
        return 0;
    };
    let Some(blobs) = manifest.get("blobs").and_then(|b| b.as_array()) else {
        return 0;
    };
    let mut total = 0u64;
    for hash in want {
        if let Some(b) = blobs
            .iter()
            .find(|b| b.get("hash").and_then(|v| v.as_str()) == Some(hash.as_str()))
        {
            total = total.saturating_add(b.get("chunks").and_then(|v| v.as_u64()).unwrap_or(0));
        }
    }
    total
}

/// The status payload both participants poll (design §4.3/§4.4):
/// state, peer liveness, the manifest and want list, and ack
/// progress — everything the two panels render from.
pub(crate) fn mig_view(rt: &MigRt, id: &str, user_id: &str, now: i64) -> Value {
    let is_source = rt.source_id == user_id;
    let (peer_seen, peer_name) = if is_source {
        (rt.t_seen_ms, rt.target_name.clone().unwrap_or_default())
    } else {
        (rt.s_seen_ms, rt.source_name.clone())
    };
    json!({
        "session_id": id,
        "state": rt.state,
        "role": if is_source { "source" } else { "target" },
        "peer_online": peer_seen > 0 && now - peer_seen <= MIG_PEER_LOST_MS,
        "peer_name": peer_name,
        "expires_ms": rt.expires_ms,
        "deadline_ms": rt.deadline_ms,
        "manifest": rt.manifest.clone(),
        "want": rt.want.clone(),
        "want_total_bytes": rt.want_total_bytes,
        "acked_bytes": rt.acked_bytes,
        "acked_chunks": rt.acked_chunks,
        "put_chunks": rt.put_chunks.len(),
        "total_chunks": mig_total_chunks(rt),
    })
}

pub(crate) async fn mig_create_session(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    for rt in sessions.values_mut() {
        mig_touch(rt, now);
    }
    sessions.retain(|_, rt| !(mig_terminal(rt) && now - rt.finished_ms > MIG_TOMBSTONE_MS));
    // One live session per account (design §7 abuse bound).
    if sessions
        .values()
        .any(|rt| rt.source_id == user.id && !mig_terminal(rt))
    {
        return Err(bad("已有一个进行中的迁移会话，请先完成或取消它"));
    }
    let id = qimu_core::auth::new_id("mig");
    let secret = qimu_core::auth::new_token();
    let rt = MigRt {
        secret_hash: qimu_core::store::sha256_hex(secret.as_bytes()),
        source_id: user.id.clone(),
        source_name: user.display_name.clone(),
        target_id: None,
        target_name: None,
        state: "offered".to_string(),
        created_ms: now,
        expires_ms: now + MIG_LINK_TTL_MS,
        deadline_ms: 0,
        s_seen_ms: now,
        t_seen_ms: 0,
        secret_fails: 0,
        manifest: None,
        want: None,
        want_total_bytes: 0,
        acked_bytes: 0,
        acked_chunks: 0,
        put_chunks: std::collections::HashSet::new(),
        finished_ms: 0,
        chunks: HashMap::new(),
    };
    let expires_ms = rt.expires_ms;
    sessions.insert(id.clone(), rt);
    eprintln!(
        "[qimu-server] migration session {id} offered by {} ({})",
        user.username, user.id
    );
    Ok(Json(json!({
        "session_id": id,
        "secret": secret,
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
pub(crate) struct MigConnectReq {
    secret: String,
}

pub(crate) async fn mig_connect(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigConnectReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if rt.state == "expired" {
        return Err(bad("迁移链接已过期，请在源机重新生成"));
    }
    if rt.state != "offered" {
        // Idempotent re-connect by the already-bound target (the
        // secret is single-use for *binding*, not for resuming).
        if rt.target_id.as_deref() == Some(user.id.as_str()) {
            return Ok(Json(mig_view(rt, &id, &user.id, now)));
        }
        return Err(bad("该迁移链接已被使用"));
    }
    // Same-account only (design D2): the link alone never suffices
    // — the receiver must be signed in as the source's account.
    // Checked before the secret, so a foreign account learns
    // nothing about the secret and cannot burn its attempts.
    if rt.source_id != user.id {
        return Err(err(
            StatusCode::FORBIDDEN,
            "迁移只能由发起迁移的同一账号接收，请切换到源机使用的账号登录",
        ));
    }
    if qimu_core::store::sha256_hex(req.secret.as_bytes()) != rt.secret_hash {
        rt.secret_fails += 1;
        if rt.secret_fails >= MIG_SECRET_FAIL_MAX {
            rt.state = "failed".to_string();
            rt.finished_ms = now;
            rt.chunks.clear();
            return Err(bad("链接密钥多次错误，会话已作废，请在源机重新生成"));
        }
        return Err(bad("链接密钥不正确，请核对链接是否完整"));
    }
    rt.target_id = Some(user.id.clone());
    rt.target_name = Some(user.display_name.clone());
    rt.state = "connected".to_string();
    rt.deadline_ms = now + MIG_TRANSFER_TTL_MS;
    rt.t_seen_ms = now;
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

pub(crate) async fn mig_status(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    mig_require(rt, &user.id)?;
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

pub(crate) async fn mig_heartbeat(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        rt.s_seen_ms = now;
    } else {
        rt.t_seen_ms = now;
    }
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

#[derive(Deserialize)]
pub(crate) struct MigManifestReq {
    manifest: Value,
}

pub(crate) async fn mig_manifest(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigManifestReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if !mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    if rt.state != "connected" {
        return Err(bad("当前状态不能提交迁移清单"));
    }
    if req.manifest.get("blobs").and_then(|b| b.as_array()).is_none() {
        return Err(bad("迁移清单格式不正确"));
    }
    rt.manifest = Some(req.manifest);
    rt.s_seen_ms = now;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MigWantReq {
    hashes: Vec<String>,
}

pub(crate) async fn mig_want(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigWantReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    if rt.state != "connected" {
        return Err(bad("当前状态不能提交缺失清单"));
    }
    let Some(manifest) = rt.manifest.clone() else {
        return Err(bad("源机尚未提交迁移清单"));
    };
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut total: u64 = 0;
    for hash in &req.hashes {
        let Some(b) = blobs
            .iter()
            .find(|b| b.get("hash").and_then(|v| v.as_str()) == Some(hash.as_str()))
        else {
            return Err(bad(format!("缺失清单含未知内容：{hash}")));
        };
        total = total.saturating_add(b.get("size").and_then(|v| v.as_u64()).unwrap_or(0));
    }
    rt.want = Some(req.hashes);
    rt.want_total_bytes = total;
    rt.state = "transferring".to_string();
    rt.t_seen_ms = now;
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true, "want_total_bytes": total })))
}

pub(crate) async fn mig_put_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u64)>,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    if body.len() > MIG_CHUNK_MAX {
        return Err(bad("分片超过 4 MiB 上限"));
    }
    let want_sha = headers
        .get("x-chunk-sha256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if want_sha.is_empty() || qimu_core::store::sha256_hex(&body) != want_sha {
        return Err(bad("分片校验和不匹配"));
    }
    // Rendezvous: the PUT completes once the chunk sits in the
    // window; while the window is full it waits (backpressure),
    // bounded so a stalled receiver surfaces as a retryable 503
    // instead of a hung request.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(50);
    loop {
        let notified = st.migration.notify.notified();
        tokio::pin!(notified);
        {
            let now = qimu_core::auth::now_ms();
            let mut sessions = st.migration.sessions.lock().unwrap();
            let Some(rt) = sessions.get_mut(&id) else {
                return Err(not_found());
            };
            mig_touch(rt, now);
            if !mig_require(rt, &user.id)? {
                return Err(forbidden());
            }
            if rt.state != "transferring" {
                return Err(bad("会话不在传输状态"));
            }
            rt.s_seen_ms = now;
            if rt.chunks.contains_key(&seq) || rt.put_chunks.contains(&seq) {
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
            if rt.chunks.len() < MIG_WINDOW {
                rt.chunks.insert(seq, body.to_vec());
                rt.put_chunks.insert(seq);
                drop(sessions);
                st.migration.notify.notify_waiters();
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(err(
                StatusCode::SERVICE_UNAVAILABLE,
                "中继窗口忙，请重试该分片",
            ));
        }
        if !notified.as_mut().enable() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), notified).await;
        }
    }
}

pub(crate) async fn mig_get_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u64)>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    // Long poll: hold the request until the chunk lands in the
    // window, the session ends, or the poll budget runs out (204
    // — the receiver simply polls again).
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let notified = st.migration.notify.notified();
        tokio::pin!(notified);
        {
            let now = qimu_core::auth::now_ms();
            let mut sessions = st.migration.sessions.lock().unwrap();
            let Some(rt) = sessions.get_mut(&id) else {
                return Err(not_found());
            };
            mig_touch(rt, now);
            if mig_require(rt, &user.id)? {
                return Err(forbidden());
            }
            if rt.state != "transferring" {
                return Err(bad("会话不在传输状态"));
            }
            rt.t_seen_ms = now;
            if let Some(bytes) = rt.chunks.get(&seq) {
                let bytes = bytes.clone();
                let sha = qimu_core::store::sha256_hex(&bytes);
                return Ok((
                    [
                        (
                            axum::http::header::CONTENT_TYPE,
                            "application/octet-stream".to_string(),
                        ),
                        (
                            axum::http::HeaderName::from_static("x-chunk-sha256"),
                            sha,
                        ),
                    ],
                    bytes,
                )
                    .into_response());
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if !notified.as_mut().enable() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), notified).await;
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct MigAckReq {
    seq: u64,
}

pub(crate) async fn mig_ack(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigAckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    // Idempotent: acking an unknown seq is a no-op, so a retried
    // ack after a dropped response cannot double-count.
    if let Some(bytes) = rt.chunks.remove(&req.seq) {
        rt.acked_bytes += bytes.len() as u64;
        rt.acked_chunks += 1;
    }
    rt.t_seen_ms = now;
    let acked_bytes = rt.acked_bytes;
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true, "acked_bytes": acked_bytes })))
}

#[derive(Deserialize)]
pub(crate) struct MigFinishReq {
    outcome: String,
}

pub(crate) async fn mig_finish(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigFinishReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    mig_require(rt, &user.id)?;
    if !mig_terminal(rt) {
        rt.state = match req.outcome.as_str() {
            "done" => "done".to_string(),
            "cancelled" => "cancelled".to_string(),
            _ => "failed".to_string(),
        };
        rt.finished_ms = now;
        rt.chunks.clear();
        eprintln!(
            "[qimu-server] migration session {id} finished: {} (acked {} bytes)",
            rt.state, rt.acked_bytes
        );
    }
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let last_at_ms = store
        .get_setting("last_backup_ms")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let last_path = store
        .get_setting("last_backup_path")
        .ok()
        .flatten()
        .unwrap_or_default();
    let last_files = store
        .get_setting("last_backup_files")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    Ok(Json(json!({
        "host_name": machine_name(),
        "data_dir": st.data_dir.display().to_string(),
        "last_at_ms": last_at_ms,
        "last_path": last_path,
        "last_files": last_files,
    })))
}

pub(crate) async fn post_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let ts = qimu_core::auth::now_ms();
    let base = crate::release::backup_root(&st.data_dir).map_err(bad)?;
    let dest = base.join(format!("backup-{ts}-{}", qimu_core::auth::new_id("manual")));
    let path_str = dest.display().to_string();
    let st_blk = st.clone();
    let dest_blk = dest;
    let path_blk = path_str.clone();
    let files = tokio::task::spawn_blocking(move || -> Result<usize, (StatusCode, Json<Value>)> {
        let staging = std::path::PathBuf::from(format!("{}.partial", dest_blk.display()));
        std::fs::create_dir_all(staging.parent().unwrap()).map_err(|e| bad(e.to_string()))?;
        std::fs::create_dir(&staging).map_err(|e| bad(e.to_string()))?;
        let job = st_blk.store.lock().unwrap().prepare_backup(&staging);
        let attempt = job.and_then(|j| j.finish(|_| Ok(()))).map_err(bad)
            .and_then(|files| std::fs::rename(&staging, &dest_blk)
                .map(|()| files).map_err(|e| bad(e.to_string())));
        let files = match attempt {
            Ok(files) => files,
            Err(e) => {
                // Never leave a (possibly full-size) .partial behind.
                if let Err(clean) = std::fs::remove_dir_all(&staging) {
                    eprintln!("清理失败备份 {} 失败：{clean}", staging.display());
                }
                return Err(e);
            }
        };
        let store = st_blk.store.lock().unwrap();
        let _ = store.set_setting("last_backup_ms", &ts.to_string());
        let _ = store.set_setting("last_backup_path", &path_blk);
        let _ = store.set_setting("last_backup_files", &files.to_string());
        Ok(files)
    })
    .await
    .map_err(|e| bad(e.to_string()))??;
    Ok(Json(json!({
        "ok": true,
        "host_name": machine_name(),
        "at_ms": ts,
        "path": path_str,
        "files": files,
    })))
}

#[cfg(test)]
mod cache_policy_tests {
    use super::*;

    fn check(raw: Option<&str>, mode: &str, max_mb: i64) {
        let policy = parse_stored_cache_policy(raw);
        let got = match policy.mode {
            CacheMode::Allow => "allow",
            CacheMode::Manual => "manual",
            CacheMode::Forbid => "forbid",
        };
        assert_eq!((got, policy.max_mb), (mode, max_mb), "raw={raw:?}");
    }

    #[test]
    fn stored_cache_policy_reads_current_and_legacy_shapes() {
        // Nothing stored yet, and the current shape.
        check(None, "allow", 500);
        check(Some(r#"{"mode":"manual","max_mb":123}"#), "manual", 123);
        // Pre-mode shape: derive from allowed, both ways.
        check(Some(r#"{"allowed":true,"max_mb":200}"#), "allow", 200);
        check(Some(r#"{"allowed":false,"max_mb":200}"#), "forbid", 200);
        // Transitional shape carrying both: explicit mode wins.
        check(
            Some(r#"{"allowed":false,"mode":"allow","max_mb":64}"#),
            "allow",
            64,
        );
        // A non-string mode counts as missing and derives.
        check(
            Some(r#"{"allowed":false,"mode":1,"max_mb":64}"#),
            "forbid",
            64,
        );
    }

    #[test]
    fn stored_cache_policy_fills_missing_fields() {
        check(Some(r#"{"mode":"manual"}"#), "manual", 500);
        check(Some(r#"{"allowed":false}"#), "forbid", 500);
        check(Some(r#"{"max_mb":42}"#), "allow", 42);
        check(Some("{}"), "allow", 500);
    }

    #[test]
    fn stored_cache_policy_corruption_falls_back_to_default() {
        check(Some("not json"), "allow", 500);
        check(Some(""), "allow", 500);
        check(Some("[1,2]"), "allow", 500);
        check(Some(r#""allow""#), "allow", 500);
        check(Some("null"), "allow", 500);
        check(Some("42"), "allow", 500);
    }

    #[test]
    fn stored_cache_policy_bad_values_fail_closed_or_default() {
        // Unknown mode string: forbid, keep the stored cap.
        check(Some(r#"{"mode":"sometimes","max_mb":64}"#), "forbid", 64);
        check(
            Some(r#"{"allowed":true,"mode":"sometimes","max_mb":64}"#),
            "forbid",
            64,
        );
        // Boundary caps are valid stored values, not defaults.
        check(Some(r#"{"mode":"allow","max_mb":0}"#), "allow", 0);
        // Out-of-range or non-numeric cap: default, keep mode.
        check(Some(r#"{"mode":"allow","max_mb":-5}"#), "allow", 500);
        check(Some(r#"{"mode":"allow","max_mb":999999}"#), "allow", 500);
        check(Some(r#"{"mode":"manual","max_mb":"big"}"#), "manual", 500);
    }
}
