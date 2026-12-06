//! qimu-server — the LAN host service (spec §4). One portable data
//! directory (SQLite + content-hash file store). All authorization is
//! enforced here, server-side: content in groups a user cannot see does
//! not exist in any response (spec §7).

use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, patch, post},
    Json, Router,
};
use base64::Engine;
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::pptx::{self, Package};
use qimu_core::semver::{Increment, SemVer};
use qimu_core::store::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

struct AppState {
    /// The one global store lock, behind the timing wrapper
    /// (lock_timing.rs): every acquisition that waits or
    /// holds past the threshold is logged with its call
    /// site, so long holds are measured, not guessed at.
    store: lock_timing::TimedMutex<Store>,
    /// Background AI-translation jobs by id (long decks: clients start
    /// a job and poll progress instead of blocking on one request).
    translate_jobs: Mutex<HashMap<String, TranslateJobRec>>,
    data_dir: std::path::PathBuf,
    /// Standalone local-server mode (org-model standalone gap):
    /// tokenless loopback requests act as the seed owner. On only
    /// for the bundled single-machine install — the QIMU_STANDALONE
    /// env wins; unset falls back to a standalone.on marker in the
    /// data dir. An organization server never enables it.
    standalone: bool,
    /// Login failure throttle (audit M7): key "ip|username" →
    /// (consecutive failures, last failure ms). In-memory only —
    /// a restart clears it, acceptable for a LAN host.
    login_guard: Mutex<HashMap<String, (u32, i64)>>,
    /// Guest-token issuance throttle (audit L1): key peer ip →
    /// (tokens issued in the window, window start ms).
    guest_guard: Mutex<HashMap<String, (u32, i64)>>,
    /// Controlled shutdown handle (user ruling 2026-11-25: the
    /// server can be closed from inside the software): the admin
    /// shutdown endpoint flips this watch flag; the serve loop's
    /// graceful-shutdown waiter observes it and drains. A watch
    /// channel (not a Notify) so a flip can never be lost between
    /// the endpoint and the waiter.
    shutdown: tokio::sync::watch::Sender<bool>,
    /// Enterprise local-migration relay (phase 2): session
    /// registry + rendezvous windows, all in memory by design —
    /// payload bytes are never written to disk on the server.
    migration: MigHub,
    /// Install-statistics reporter (contract §4.3): the most
    /// recent report outcome, read by the settings face. Memory
    /// only — a restart simply shows "no report yet".
    stats_last: Mutex<Option<LastReport>>,
    /// Object-storage application state (2026-12-04): why
    /// the configured cloud backend is not in effect, when
    /// it isn't — derived at startup assembly, updated on
    /// every storage-settings save, read by the storage
    /// settings face. Memory only; a restart re-derives it
    /// by re-assembling.
    storage_apply_error: Mutex<Option<String>>,
    /// Object-storage full migration (2026-12-04): the
    /// live job's progress, driven by routes_storage's
    /// migration face. None until the first job starts in
    /// this process; the job persists its own snapshots
    /// to the settings table, which is what the status
    /// face falls back to after a restart.
    storage_migration: Mutex<Option<routes_storage::StorageMigrationProgress>>,
    /// The HTTP port this server bound, filled in once main has
    /// it; the reporter names it in the payload's lanHosts.
    http_port: std::sync::atomic::AtomicU16,
}

type St = Arc<AppState>;
type Api<T> = Result<Json<T>, (StatusCode, Json<Value>)>;

// ---------------- protocol compatibility (2026-12-03) ----------------
//
// The wire contract between qimu-client and qimu-server is
// versioned independently of the package version (0.1.0):
//   * `API_VERSION` — this server's protocol integer, declared
//     in /health and in the LAN discovery hello.
//   * `MIN_CLIENT_API` — the lowest client protocol integer
//     whose WRITE requests this server still accepts, declared
//     in /health as `minClientApi` and enforced by
//     `protocol_layer` below. It is a compatibility floor, NOT
//     an authorization check: authorization never gates
//     function in this system, and the floor is kept
//     conservative — it refuses only a client whose protocol
//     is too old to shape requests this server can still
//     parse. Clients predating the mechanism send no header
//     and are never refused by it; reads are never gated.
//   * `caps` in /health — the capability families this build
//     implements (`server_caps`), the generalization of the
//     enterprise/status pattern: the server computes the
//     values, clients cache them fail-closed on the
//     connection record, capability-dependent entries stay
//     visible with an explanation, and the server re-checks
//     per request. Per-organization subscription state stays
//     in the authenticated /v1/enterprise/status — /health is
//     unauthenticated and carries build facts only.
//
// Field discipline (both directions, binding on new code):
//   * Requests: a NEW field on a request struct must be an
//     Option<_> or carry #[serde(default)] with a default
//     that is semantically honest — an absent value must
//     mean something real, never a silent stand-in for the
//     operation's payload. Required fields stay required:
//     defaulting an identity or payload field turns a loud
//     rejection into a silent wrong value.
//   * Responses: fields are only ever ADDED, never removed
//     or renamed — clients parse leniently (serde_json
//     Value), so a removed field degrades silently instead
//     of failing loudly.
pub(crate) const API_VERSION: u32 = 1;
pub(crate) const MIN_CLIENT_API: u32 = 1;
pub(crate) const API_HEADER: &str = "x-qimu-api";

/// The capability families this server build implements,
/// declared in /health as `caps`. A server whose /health
/// carries no `caps` predates the protocol mechanism —
/// clients read that absence as "server too old for
/// capability features", never as "not subscribed".
pub(crate) fn server_caps() -> Value {
    json!({
        "enterprise": true,
        "migration": true,
        "products": true,
        "storage": true,
    })
}

/// Word a raw extractor rejection for the {error} envelope:
/// serde's missing-field text names the field in backticks,
/// and that name survives translation so the failure stays
/// locatable; anything else becomes a generic parse-failure
/// line (the original text is logged server-side by the
/// caller).
fn humanize_rejection(text: &str) -> String {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("missing field `") {
        if let Some(field) = rest.strip_suffix('`') {
            return format!("请求缺少必填字段「{field}」，请更新客户端后重试");
        }
    }
    "请求内容不完整或格式不对，请更新客户端后重试".to_string()
}

/// The protocol layer (see the section note above): the
/// minimum-client floor for writes, and the {error}-envelope
/// rewrite for raw extractor rejections. Handler verdicts
/// already travel in the envelope and pass through
/// byte-identical.
pub(crate) async fn protocol_layer(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let is_write = !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    if is_write && req.uri().path().starts_with("/v1/") {
        let client_api = req
            .headers()
            .get(API_HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u32>().ok());
        if let Some(v) = client_api {
            if v < MIN_CLIENT_API {
                return (
                    StatusCode::UPGRADE_REQUIRED,
                    Json(json!({ "error": format!(
                        "客户端版本过低，请更新客户端后再试（本服务器要求客户端协议版本不低于 {MIN_CLIENT_API}）"
                    ) })),
                )
                    .into_response();
            }
        }
    }
    let resp = next.run(req).await;
    let status = resp.status();
    if !matches!(
        status,
        StatusCode::BAD_REQUEST
            | StatusCode::UNPROCESSABLE_ENTITY
            | StatusCode::UNSUPPORTED_MEDIA_TYPE
    ) {
        return resp;
    }
    // Only error paths pay the body read, and only a body
    // that is not already the {error} envelope is rewritten.
    let (parts, body) = resp.into_parts();
    let bytes = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => {
            return axum::response::Response::from_parts(
                parts,
                axum::body::Body::empty(),
            )
        }
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let already_envelope = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .is_some();
    if already_envelope {
        return axum::response::Response::from_parts(
            parts,
            axum::body::Body::from(bytes),
        );
    }
    eprintln!("[qimu-server] request rejected ({status}): {text}");
    (status, Json(json!({ "error": humanize_rejection(&text) }))).into_response()
}

fn err(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": msg.into() })))
}

fn bad(msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    let msg = msg.into();
    // Internal-error hygiene (audit L5): core and OS error text
    // (SQLite strings, filesystem details, subprocess stderr)
    // maps the server's internals for an attacker. Business
    // errors — the deliberate Chinese strings raised across core
    // — pass through untouched; anything that smells internal is
    // logged server-side and answered with a generic line.
    let lower = msg.to_lowercase();
    const INTERNAL_MARKERS: [&str; 10] = [
        "rusqlite",
        "sqlite",
        "no such table",
        "no such column",
        "unique constraint",
        "foreign key",
        "no such file",
        "permission denied",
        "os error",
        "stderr",
    ];
    if INTERNAL_MARKERS.iter().any(|m| lower.contains(m)) {
        eprintln!("[qimu-server] internal error hidden from client: {msg}");
        return err(
            StatusCode::BAD_REQUEST,
            "操作失败，请稍后重试；如反复出现请联系管理员",
        );
    }
    err(StatusCode::BAD_REQUEST, msg)
}

fn forbidden() -> (StatusCode, Json<Value>) {
    err(StatusCode::FORBIDDEN, "没有权限")
}

fn not_found() -> (StatusCode, Json<Value>) {
    err(StatusCode::NOT_FOUND, "不存在")
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string())
}

/// Peer IP as stamped by the peer_ip_layer middleware (the value
/// is written by the server itself from the TCP peer; a
/// client-sent header of the same name is overwritten in transit,
/// never read).
fn peer_ip_str(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-qimu-peer-ip")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

fn peer_is_loopback(headers: &HeaderMap) -> bool {
    peer_ip_str(headers)
        .and_then(|s| s.parse::<std::net::IpAddr>().ok())
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// Resolve the session behind the Authorization header:
/// Ok(Some(user)) for a named session; Ok(None) when there is no
/// header, or the header carries a valid *guest* session
/// (org-model G1); Err(401) when a header is present but the
/// session is unknown or expired — a stale token surfaces as 401
/// instead of silently downgrading (entry-fix ruling, kept).
fn session_user(
    st: &St,
    headers: &HeaderMap,
) -> Result<Option<UserRec>, (StatusCode, Json<Value>)> {
    let Some(token) = bearer_token(headers) else {
        return Ok(None);
    };
    let store = st.store.lock().unwrap();
    match store.session_by_token(&token) {
        Ok(Some(s)) => match s.user_id {
            Some(uid) => store
                .user_by_id(&uid)
                .map(Some)
                .map_err(|e| err(StatusCode::UNAUTHORIZED, e)),
            None => Ok(None),
        },
        _ => Err(err(
            StatusCode::UNAUTHORIZED,
            "会话无效或已过期，请重新登录",
        )),
    }
}

/// The standalone local-server mapping (standalone-fix §4 option
/// 1, org-model G1 phase): with standalone mode on, a *tokenless*
/// request from the loopback peer is the machine's owner — the
/// bundled server is the user's own data plane, so "installed and
/// usable with zero accounts" holds. Any presented token, and any
/// non-loopback peer, bypasses the mapping entirely; an
/// organization server runs with the mode off.
fn standalone_owner(st: &St, headers: &HeaderMap) -> Option<UserRec> {
    if !st.standalone || bearer_token(headers).is_some() || !peer_is_loopback(headers) {
        return None;
    }
    let store = st.store.lock().unwrap();
    store
        .standalone_owner_session(peer_ip_str(headers).as_deref())
        .ok()
}

/// The gated door every named handler uses: a session carrying
/// the first-login forced-change flag (audit H6) is refused here,
/// at the one choke point all handlers share. The only doors open
/// to such a session are `me` (so the client can see the flag),
/// password change and logout — those use auth_allow_pending.
fn auth(st: &St, headers: &HeaderMap) -> Result<UserRec, (StatusCode, Json<Value>)> {
    let user = auth_allow_pending(st, headers)?;
    if user.must_change_password {
        return Err(err(
            StatusCode::FORBIDDEN,
            "首次登录必须先修改口令",
        ));
    }
    Ok(user)
}

fn auth_allow_pending(st: &St, headers: &HeaderMap) -> Result<UserRec, (StatusCode, Json<Value>)> {
    if let Some(user) = session_user(st, headers)? {
        return Ok(user);
    }
    if bearer_token(headers).is_none() {
        if let Some(owner) = standalone_owner(st, headers) {
            return Ok(owner);
        }
        return Err(err(StatusCode::UNAUTHORIZED, "未登录"));
    }
    // A valid guest session was presented at a named-identity door:
    // guests read public content, they do not act under a name.
    Err(err(StatusCode::UNAUTHORIZED, "该操作需要实名登录"))
}

/// Optional auth for the anonymous guest read surface (user ruling
/// 2026-11-23: the client opens without login). Returns the user
/// when a valid named session is present, None for guests (no
/// header, or a valid guest session) — and rejects a *present but
/// invalid* token, so a stale session still surfaces as 401
/// instead of silently downgrading. In standalone mode a tokenless
/// loopback request resolves to the owner, as in auth().
fn auth_opt(st: &St, headers: &HeaderMap) -> Result<Option<UserRec>, (StatusCode, Json<Value>)> {
    match session_user(st, headers)? {
        Some(user) => Ok(Some(user)),
        None => Ok(standalone_owner(st, headers)),
    }
}

/// Whether the request carries a valid guest session (org-model
/// G1/G2): the key that opens the entry-funneled guest reads.
fn has_guest_session(st: &St, headers: &HeaderMap) -> bool {
    let Some(token) = bearer_token(headers) else {
        return false;
    };
    let store = st.store.lock().unwrap();
    matches!(store.session_by_token(&token), Ok(Some(s)) if s.kind == "guest")
}

/// Read access for the version resource endpoints (org-model G2):
/// a named user passes the group ACL as before; failing that, a
/// guest session passes only when a live org_public showroom item
/// publishes this version — the entry funnel (DESIGN §2.3), never
/// the bare version id.
fn version_read_allowed(
    st: &St,
    headers: &HeaderMap,
    auth_res: &Result<UserRec, (StatusCode, Json<Value>)>,
    version_id: &str,
    group_id: &str,
    unit_id: &str,
    page: Option<&str>,
) -> Result<bool, (StatusCode, Json<Value>)> {
    match auth_res {
        Ok(user) => {
            let store = st.store.lock().unwrap();
            // The owning unit's group gate, or a live share of
            // the unit reaching this user — the share is the
            // access grant (share extension, user ruling
            // 2026-11-30), exactly as in `Store::unit_access`.
            // Or the derived publication grant (relay-model
            // convergence G3): a version a live deck, a tagged
            // index or a module publication makes visible to
            // this user at exactly the requested granularity —
            // `page: None` asks for the whole version, so an
            // excerpt-only grant does not cover it.
            Ok(store.can_see_group(user, group_id).map_err(bad)?
                || store
                    .share_reaches_user(user, "unit", unit_id)
                    .map_err(bad)?
                || store
                    .version_access_derived(user, version_id, page)
                    .map_err(bad)?)
        }
        Err(_) => {
            if !has_guest_session(st, headers) {
                return Ok(false);
            }
            let store = st.store.lock().unwrap();
            store.guest_published_version(version_id).map_err(bad)
        }
    }
}

fn need_cap(
    st: &St,
    user: &UserRec,
    group_id: &str,
    cap: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let caps = store.capabilities(user, group_id).map_err(bad)?;
    if caps.contains(cap) || caps.contains("manage") {
        Ok(())
    } else {
        Err(forbidden())
    }
}

/// Entry-reference validation (audit H3/H4): an index commit or
/// a personal assembly may only reference content the caller can
/// see. Every entry's unit must sit in a group visible to the
/// caller, the rendition must belong to that unit, and a locked
/// policy must name a version of that rendition. Without this,
/// knowing an id would be enough to embed — and then export —
/// another group's private content.
fn validate_entries_visible(
    st: &St,
    user: &UserRec,
    entries: &[IndexEntry],
) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    for e in entries {
        let unit = store
            .get_unit(&e.unit_id.0)
            .map_err(|_| bad("条目引用的内容块不存在"))?;
        if !store.can_see_group(user, &unit.group_id).map_err(bad)? {
            return Err(forbidden());
        }
        let rend = store
            .get_rendition(&e.rendition_id.0)
            .map_err(|_| bad("条目引用的版本形态不存在"))?;
        if rend.unit_id != unit.id {
            return Err(bad("条目的版本形态不属于该内容块"));
        }
        if let EntryPolicy::Locked { version_id } = &e.policy {
            let v = store
                .get_version(&version_id.0)
                .map_err(|_| bad("条目锁定的版本不存在"))?;
            if v.rendition_id != rend.id {
                return Err(bad("条目锁定的版本不属于该形态"));
            }
        }
    }
    Ok(())
}

/// Source-index visibility for the update-check doors (audit
/// H5): a client-presented manifest only earns a diff — and the
/// fragment bytes that follow it — when the caller can see the
/// source index's group. A manifest whose source index is gone
/// passes here and earns only diff_updates' empty "source_gone"
/// answer, which carries no content.
fn check_manifest_source_visible(
    st: &St,
    user: &UserRec,
    manifest: &Manifest,
) -> Result<(), (StatusCode, Json<Value>)> {
    let Some(src) = &manifest.source else {
        return Ok(());
    };
    let store = st.store.lock().unwrap();
    if let Ok(index) = store.get_index(&src.index_id) {
        if !store.can_see_group(user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
    }
    Ok(())
}

fn b64e(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64d(s: &str) -> Result<Vec<u8>, (StatusCode, Json<Value>)> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| bad(format!("base64 解码失败: {e}")))
}

fn visible_set(
    st: &St,
    user: &UserRec,
) -> Result<Option<std::collections::HashSet<String>>, (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    store.visible_groups(user).map_err(bad)
}

mod lock_timing;
mod routes_ai;
mod routes_auth;
mod routes_discovery;
mod routes_index;
mod routes_library;
mod routes_modules;
mod routes_module_indexes;
mod routes_products;
mod routes_showroom;
mod routes_social;
mod routes_stats;
mod routes_storage;

pub(crate) use routes_ai::*;
pub(crate) use routes_auth::*;
pub(crate) use routes_discovery::*;
pub(crate) use routes_index::*;
pub(crate) use routes_library::*;
pub(crate) use routes_modules::*;
pub(crate) use routes_module_indexes::*;
pub(crate) use routes_products::*;
pub(crate) use routes_showroom::*;
pub(crate) use routes_social::*;
pub(crate) use routes_stats::*;
pub(crate) use routes_storage::*;

// ---------------- main ----------------

fn dir_writable(p: &std::path::Path) -> bool {
    if std::fs::create_dir_all(p).is_err() {
        return false;
    }
    let probe = p.join(".qimu-write-probe");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Data directory resolution: $QIMU_SERVER_DATA_DIR wins (the
/// legacy $QIMU_DATA_DIR is still honored as a fallback — audit2
/// F-N2: one variable used to name BOTH this server's data root and
/// the client's local-library root, so a machine-wide setting could
/// collide the two onto one directory); otherwise a `qimu-data`
/// folder beside the executable **that already holds a database**
/// (installed layouts, e.g. D:\Program Files\启幕); otherwise a
/// per-user/system fallback so a read-only install dir (C:\Program
/// Files) still works.
fn resolve_data_dir() -> std::path::PathBuf {
    for var in ["QIMU_SERVER_DATA_DIR", "QIMU_DATA_DIR"] {
        if let Ok(d) = std::env::var(var) {
            if !d.trim().is_empty() {
                return std::path::PathBuf::from(d);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join("qimu-data");
            // Audit2 X1: "writable" alone is not enough — the NSI
            // pre-creates this directory in every fresh install, so
            // an upgrade redirected to a new install dir used to
            // adopt the empty folder and seed a brand-new database
            // (with the default admin password) while the real data
            // sat untouched in the old directory. Only a folder
            // that already carries a `qimu.db` is an existing data
            // root; anything else falls through to the per-user
            // fallback below.
            if cand.join("qimu.db").is_file() && dir_writable(&cand) {
                return cand;
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(pd) = std::env::var("ProgramData") {
            let cand = std::path::PathBuf::from(pd).join("启幕").join("data");
            if dir_writable(&cand) {
                return cand;
            }
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    std::path::PathBuf::from(home)
        .join(".qimu")
        .join("server-data")
}

/// Startup failures of a double-clicked console app vanish together
/// with the console window ("闪一下就没"), leaving the user nothing to
/// report. Print the reason and wait for Enter so it can be read, then
/// exit non-zero.
fn fatal_startup(msg: &str) -> ! {
    eprintln!("启幕服务器启动失败：{msg}");
    eprintln!("按回车键关闭此窗口。");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    std::process::exit(1)
}

/// Advisory single-instance lock for the server data directory
/// (audit2 X2): the same pid-file discipline as the client's local
/// library lock. The server used to have no lock at all, and
/// `Store::open` ran before the port bind — a double-clicked second
/// instance re-ran the whole migration set against the live database
/// before dying on the bind, and a second instance on a different
/// QIMU_PORT ran fully concurrent against the same store. Now the
/// lock is taken first: a live holder stops the second instance
/// before it touches the database; a dead holder's lock is stale
/// and is taken over.
struct ServerLock {
    path: std::path::PathBuf,
}

impl Drop for ServerLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(target_os = "windows")]
fn server_pid_alive(pid: u32) -> bool {
    // Same tasklist probe as the client's pid_alive: a live holder
    // yields one CSV row carrying `,"{pid}",`; a dead one yields
    // only the localized INFO line. Conservative true when the
    // probe itself cannot run.
    let mut cmd = std::process::Command::new("cmd");
    cmd.args([
        "/C",
        "tasklist",
        "/FI",
        &format!("PID eq {pid}"),
        "/FO",
        "CSV",
        "/NH",
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            text.lines().any(|l| l.contains(&format!(",\"{pid}\",")))
        }
        Err(_) => true,
    }
}

#[cfg(not(target_os = "windows"))]
fn server_pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(true)
}

fn acquire_server_lock(data_dir: &std::path::Path) -> Result<ServerLock, String> {
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let lock_path = data_dir.join("qimu-server.lock");
    for _ in 0..3 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                use std::io::Write;
                let started = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let _ = writeln!(f, "{}\n{started}", std::process::id());
                return Ok(ServerLock { path: lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let holder: Option<u32> = std::fs::read_to_string(&lock_path)
                    .ok()
                    .and_then(|t| t.lines().next()?.trim().parse().ok());
                match holder {
                    Some(pid) if pid != std::process::id() && server_pid_alive(pid) => {
                        return Err(format!(
                            "数据目录 {} 已被另一个启幕服务器占用（进程 {pid} 仍在运行）；\
                             若要重启，先关掉已运行的实例。",
                            data_dir.display()
                        ));
                    }
                    _ => {
                        // Stale lock (dead holder, our own pid, or
                        // unreadable): remove and retry.
                        let _ = std::fs::remove_file(&lock_path);
                    }
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!(
        "无法取得数据目录 {} 的实例锁（{}）",
        data_dir.display(),
        lock_path.display()
    ))
}

/// POST /v1/admin/shutdown — controlled server shutdown (user
/// ruling 2026-11-25: the server can be closed from inside the
/// software). A named-admin door: `auth` refuses guests and
/// anonymous callers outright, and the role gate below refuses
/// everyone but super — only the super admin may close the
/// server (user ruling 2026-11-25: narrowed from super +
/// dept_admin to super only). The
/// success response returns FIRST; the shutdown flag flips
/// ~300 ms later on a spawned task, so this request (and anything
/// else in flight) completes before axum's graceful shutdown
/// stops accepting new connections and drains. Recovery happens
/// on the server machine: the start-menu shortcut, or the HKCU
/// Run autostart at the next logon (the installer also relaunches
/// the server after an upgrade install).
async fn admin_shutdown(
    State(st): State<St>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(err(
            StatusCode::FORBIDDEN,
            "关闭服务器需要超级管理员权限",
        ));
    }
    println!(
        "服务器关机：管理员 {}（{}，角色 {}）通过 POST /v1/admin/shutdown 请求关闭服务器",
        user.display_name, user.username, user.role
    );
    let tx = st.shutdown.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let _ = tx.send(true);
    });
    Ok(Json(json!({
        "ok": true,
        "message": "服务器正在关闭",
    })))
}

#[tokio::main]
async fn main() {
    let data_dir = resolve_data_dir();
    // Audit2 X2 ordering: instance lock BEFORE Store::open, so a
    // second instance never re-runs migrations against the live
    // database (and never gets as far as the port bind either).
    // Held for the whole process lifetime; Drop removes the file on
    // a graceful exit, and the stale-takeover above covers a kill.
    let _server_lock = match acquire_server_lock(&data_dir) {
        Ok(l) => l,
        Err(e) => fatal_startup(&e),
    };
    let store = match Store::open(&data_dir) {
        Ok(s) => s,
        Err(e) => fatal_startup(&format!(
            "无法打开数据目录 {}：{e}（数据库可能被占用，或目录不可写）",
            data_dir.display()
        )),
    };
    let standalone = match std::env::var("QIMU_STANDALONE").as_deref() {
        Ok("1") | Ok("true") => true,
        Ok("0") | Ok("false") => false,
        _ => data_dir.join("standalone.on").exists(),
    };
    if store.user_count().map(|c| c == 0).unwrap_or(false) {
        let env_pw = std::env::var("QIMU_ADMIN_PASSWORD").ok();
        let pw = env_pw.clone().unwrap_or_else(|| "admin12345".to_string());
        if let Err(e) = store.ensure_seed(&pw) {
            fatal_startup(&format!("初始化管理员账号失败：{e}"));
        }
        // Default-password containment (audit H6): when the seed
        // password is the built-in default, the account carries
        // the must-change flag — its first login can do nothing
        // but change the password (see the auth gate). The
        // password itself is no longer printed to stdout.
        // Standalone installs are exempt: the loopback owner
        // mapping never passes a login screen, and single-machine
        // use must stay zero-account (standalone ruling); the
        // default-password exposure there is the machine owner's
        // own console, not the LAN.
        if env_pw.is_none() && !standalone {
            if let Ok(admin) = store.user_by_username("admin") {
                let _ = store.set_must_change_password(&admin.id, true);
            }
            println!("首次启动：已创建超级管理员 admin（初始口令为内置默认值，首次登录必须修改；可用环境变量 QIMU_ADMIN_PASSWORD 指定初始口令）");
        } else {
            println!("首次启动：已创建超级管理员 admin（可用环境变量 QIMU_ADMIN_PASSWORD 指定初始口令）");
        }
    }
    if standalone {
        println!("单机模式：回环来源的免登录请求按本机所有者处理（设 QIMU_STANDALONE=0 可禁用）");
    }
    // Object-storage assembly (DESIGN §2.3): the store
    // opened with the local backend; if the saved storage
    // settings name a cloud pool, build it, probe it, and
    // swap it in. Any failure keeps the local backend and
    // is carried into the settings face — a bad cloud
    // config must never stop the server from starting.
    let storage_apply_error = routes_storage::assemble_storage_backend(&store, &data_dir);
    // Orphan file sweep against the assembled backend
    // (F9, object-storage E line): Store::open's tail
    // pass ran while the local backend was still
    // installed, so without this second trigger a cloud
    // pool would never be swept at all. The sweep is
    // throttled per backend kind (24h) inside core and
    // best-effort in the same posture as the open tail —
    // a pool that cannot be enumerated logs here and the
    // server starts regardless; when assembly fell back
    // to the local backend the open tail has just
    // consumed that slot, so this is a no-op.
    if let Err(e) = store.maybe_sweep_orphan_files() {
        eprintln!("file gc (assembled backend) skipped: {e}");
    }
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let state: St = Arc::new(AppState {
        store: lock_timing::TimedMutex::new(store, "store"),
        translate_jobs: Mutex::new(HashMap::new()),
        data_dir: data_dir.clone(),
        standalone,
        login_guard: Mutex::new(HashMap::new()),
        guest_guard: Mutex::new(HashMap::new()),
        shutdown: shutdown_tx,
        migration: MigHub {
            sessions: Mutex::new(HashMap::new()),
            notify: tokio::sync::Notify::new(),
        },
        stats_last: Mutex::new(None),
        storage_apply_error: Mutex::new(storage_apply_error),
        storage_migration: Mutex::new(None),
        http_port: std::sync::atomic::AtomicU16::new(8730),
    });
    let app = Router::new()
        .route(
            "/health",
            get(|| async {
                Json(json!({
                    "status": "ok",
                    "service": "qimu-server",
                    "name": machine_name(),
                    "version": env!("CARGO_PKG_VERSION"),
                    "apiVersion": API_VERSION,
                    "caps": server_caps(),
                    "minClientApi": MIN_CLIENT_API,
                }))
            }),
        )
        .route("/update/releases.json", get(update_releases))
        .route("/update/:tag/:name", get(update_asset))
        .route("/v1/auth/login", post(login))
        .route("/v1/client/hello", post(client_hello))
        .route("/v1/auth/guest", post(guest_auth))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/me", get(me))
        .route("/v1/me/password", post(change_password))
        .route("/v1/admin/shutdown", post(admin_shutdown))
        .route(
            "/v1/admin/backup",
            get(get_admin_backup).post(post_admin_backup),
        )
        .route("/v1/me/profile", axum::routing::put(put_profile))
        .route("/v1/org", get(org))
        .route("/v1/org/audit", get(org_audit))
        .route("/v1/org/contacts", get(org_contacts))
        .route("/v1/org/departments", post(create_dept))
        .route("/v1/org/departments/:id/rename", post(rename_dept))
        .route("/v1/org/users", post(create_user))
        .route("/v1/org/users/:id/disable", post(disable_user))
        .route("/v1/org/users/:id/update", post(update_user_org))
        .route("/v1/groups", get(groups).post(create_group))
        .route("/v1/grants", get(grants).post(add_grant))
        .route(
            "/v1/company-profile",
            get(company_profile).put(put_company_profile),
        )
        .route("/v1/settings/languages", get(languages).put(put_languages))
        .route(
            "/v1/settings/content-language",
            get(content_language).put(put_content_language),
        )
        .route(
            "/v1/settings/base-languages",
            get(base_languages).put(put_base_languages),
        )
        .route("/v1/settings/glossary", get(get_glossary).put(put_glossary))
        .route(
            "/v1/settings/cache-policy",
            get(get_cache_policy).put(put_cache_policy),
        )
        .route("/v1/settings/ai", get(get_ai_settings).put(put_ai_settings))
        .route(
            "/v1/settings/submissions",
            get(get_submission_settings).put(put_submission_settings),
        )
        .route(
            "/v1/settings/enterprise",
            get(get_enterprise_settings).put(put_enterprise_settings),
        )
        .route(
            "/v1/settings/stats",
            get(get_stats_settings).put(put_stats_settings),
        )
        .route("/v1/settings/stats/report-now", post(stats_report_now))
        .route(
            "/v1/settings/stats/reset-instance",
            post(stats_reset_instance),
        )
        .route(
            "/v1/settings/stats/clients/:install_id/ips",
            get(stats_client_ips),
        )
        .route(
            "/v1/settings/storage",
            get(get_storage_settings).put(put_storage_settings),
        )
        .route("/v1/settings/storage/test", post(post_storage_test))
        .route(
            "/v1/settings/storage/migration",
            get(get_storage_migration).post(post_storage_migration),
        )
        .route("/v1/module-indexes", get(list_module_indexes_v2).post(create_module_index_v2))
        .route("/v1/module-indexes/:index_id", get(get_module_index_v2).put(update_module_index_v2).delete(delete_module_index_v2))
        .route("/v1/module-indexes/:index_id/branches", get(list_module_index_branches_v2).post(create_module_index_branch_v2))
        .route("/v1/module-indexes/:index_id/branches/:branch", get(get_module_index_branch_v2))
        .route("/v1/module-indexes/:index_id/branches/:branch/commits", get(list_module_index_commits_v2).post(commit_module_index_branch_v2))
        .route("/v1/module-indexes/:index_id/commits/:commit_id", get(get_module_index_commit_v2))
        .route("/v1/module-indexes/:index_id/pins", get(get_module_index_pins_v2).post(set_module_index_pins_v2).delete(clear_module_index_pins_v2))
        .route("/v1/module-indexes/:index_id/export", post(export_module_index_h))
        .route("/v1/modules", get(list_modules_v2).post(create_module_v2))
        .route("/v1/modules/:id", get(get_module_v2).put(update_module_v2))
        .route("/v1/modules/:module_id/versions", post(create_module_version_v2))
        .route("/v1/modules/:module_id/versions/reorder", post(reorder_module_versions_v2))
        .route("/v1/modules/:module_id/versions/delete-batch", post(delete_module_versions_batch_v2))
        .route("/v1/modules/:module_id/versions/purge-batch", post(purge_module_versions_batch_v2))
        .route("/v1/modules/:module_id/trashed-versions", get(list_trashed_module_versions_v2))
        .route("/v1/modules/:module_id/versions/copy", post(copy_module_version_v2))
        .route("/v1/module-versions/:version_id/formalize", post(formalize_module_version_v2))
        .route("/v1/module-versions/:version_id", get(get_module_version_v2).delete(delete_module_version_v2))
        .route("/v1/module-versions/:version_id/restore", post(restore_module_version_v2))
        .route("/v1/module-versions/:version_id/purge", post(purge_module_version_v2))
        .route("/v1/module-versions/:version_id/languages", get(list_module_languages_v2).post(ensure_module_language_v2))
        .route("/v1/module-versions/:version_id/languages/:language", delete(delete_module_language_v2))
        .route("/v1/module-versions/:version_id/pages", get(list_module_pages_v2).post(append_module_page_v2))
        .route("/v1/module-versions/:version_id/page-references", post(reference_module_page_v2))
        .route("/v1/module-versions/:version_id/pages/reorder", post(reorder_module_pages_v2))
        .route("/v1/module-pages/:page_id", axum::routing::put(update_module_page_v2))
        .route("/v1/module-pages/:page_id/content", get(get_module_page_content_v2))
        .route("/v1/module-page-references/:reference_id", axum::routing::delete(delete_module_page_reference_v2))
        .route("/v1/module-versions/merge", post(merge_module_versions_v2))
        .route("/v1/modules/merge", post(merge_modules_v2))
        .route("/v1/module-pages/merge", post(merge_module_pages_v2))
        .route("/v1/module-pages/unmerge", post(unmerge_module_pages_v2))
        .route("/v1/modules/:module_id/import-pptx", post(import_module_pptx_v2))
        .route("/v1/module-imports/open", post(open_module_import_v2))
        .route("/v1/module-imports/commit", post(commit_module_import_v2))
        .route("/v1/module-imports/open-lazy", post(open_module_import_lazy_v2))
        .route("/v1/module-imports/pending", get(list_module_import_pending_v2))
        .route("/v1/module-imports/index-failures", get(list_module_import_index_failures_v2))
        .route("/v1/module-imports/index-failures/:failure_id/retry", post(retry_module_import_index_failure_v2))
        .route("/v1/module-imports/index-failures/:failure_id/dismiss", post(dismiss_module_import_index_failure_v2))
        .route("/v1/module-imports/:pending_id/split", post(split_module_import_page_v2))
        .route("/v1/module-imports/:pending_id/dup-decision", post(resolve_module_lazy_duplicate_v2))
        .route("/v1/module-imports/:pending_id/fail", post(fail_module_lazy_import_v2))
        .route("/v1/module-imports/:pending_id/dismiss", post(dismiss_module_lazy_import_v2))
        .route("/v1/module-imports/:pending_id", axum::routing::delete(dismiss_module_lazy_import_v2))
        .route("/v1/units/:id/translate", post(translate_unit))
        .route("/v1/units/:id/translate-jobs", post(start_translate_job))
        .route("/v1/translate-jobs/:job_id", get(get_translate_job))
        .route("/v1/ai/status", get(get_ai_status))
        .route("/v1/enterprise/status", get(get_enterprise_status))
        .route("/v1/migration/sessions", post(mig_create_session))
        .route("/v1/migration/sessions/:id/connect", post(mig_connect))
        .route("/v1/migration/sessions/:id", get(mig_status))
        .route("/v1/migration/sessions/:id/heartbeat", post(mig_heartbeat))
        .route("/v1/migration/sessions/:id/manifest", post(mig_manifest))
        .route("/v1/migration/sessions/:id/want", post(mig_want))
        .route(
            "/v1/migration/sessions/:id/chunks/:seq",
            axum::routing::put(mig_put_chunk).get(mig_get_chunk),
        )
        .route("/v1/migration/sessions/:id/ack", post(mig_ack))
        .route("/v1/migration/sessions/:id/finish", post(mig_finish))
        .route("/v1/folders", get(folders).post(create_folder))
        .route("/v1/folders/:id/rename", post(rename_folder))
        .route("/v1/folders/:id/note", post(set_folder_note))
        .route("/v1/folders/:id/move", post(move_folder))
        .route("/v1/folders/:id", delete(delete_folder))
        .route("/v1/folders/:id/delete", post(delete_folder_mode))
        .route("/v1/folders/:id/color", post(set_folder_color))
        .route("/v1/folders/:id/main-index", post(set_folder_main_index))
        .route("/v1/units", get(list_units).post(create_unit))
        .route("/v1/units/move", post(move_units))
        .route("/v1/units/:id", get(get_unit).patch(patch_unit))
        .route(
            "/v1/units/:id/bump-revision",
            post(
                |State(st): State<St>, headers: HeaderMap, Path(id): Path<String>| async move {
                    let user = auth(&st, &headers)?;
                    let store = st.store.lock().unwrap();
                    let unit = store.get_unit(&id).map_err(|_| not_found())?;
                    drop(store);
                    need_cap(&st, &user, &unit.group_id, "publish")?;
                    let store = st.store.lock().unwrap();
                    let r = store.bump_unit_revision(&id).map_err(bad)?;
                    Ok::<_, (StatusCode, Json<Value>)>(Json(json!({ "current_revision": r })))
                },
            ),
        )
        .route("/v1/import", post(import_deck))
        .route("/v1/import/propose", post(import_propose))
        .route("/v1/units/:id/publish", post(publish))
        .route("/v1/units/:id/merge-page", post(merge_unit_page))
        .route("/v1/pages/merge-preview", post(page_merge_preview))
        .route("/v1/pages/merge", post(page_merge))
        .route("/v1/pages/unmerge", post(page_unmerge))
        .route("/v1/pages/suspected-pairs", get(page_suspected_pairs))
        .route("/v1/pages/thumb-phash", post(page_thumb_phash))
        .route("/v1/pages/:id/variants", get(page_variants))
        .route("/v1/versions/:id/recall", post(recall_version))
        .route(
            "/v1/versions/:id/publish-draft",
            post(publish_draft_version),
        )
        .route(
            "/v1/versions/:id/publish-working",
            post(publish_working),
        )
        .route("/v1/versions/:id/insert-at", post(insert_working_at))
        .route("/v1/versions/:id/renumber", post(renumber_version_h))
        .route("/v1/versions/:id/reject", post(reject_version_h))
        .route("/v1/versions/:id/restore", post(restore_version_h))
        .route(
            "/v1/renditions/:id/seed-working",
            post(seed_working),
        )
        .route(
            "/v1/renditions/:id/insert-version-at",
            post(insert_version_at),
        )
        .route("/v1/units/:id/use-sel", post(set_use_sel))
        .route(
            "/v1/versions/:id/language",
            post(set_version_language),
        )
        .route(
            "/v1/units/:id/move-pages-to-language",
            post(move_pages_to_language),
        )
        .route("/v1/units/:id/lang-mount", post(set_lang_mount))
        .route("/v1/units/:id/line-order", post(set_line_order))
        .route(
            "/v1/versions/:id/reorder-pages",
            post(reorder_version_pages),
        )
        .route(
            "/v1/versions/:id/insert-pages",
            post(insert_version_pages),
        )
        .route(
            "/v1/versions/:id/remove-pages",
            post(remove_version_pages),
        )
        .route("/v1/versions/:id/delete", post(delete_version))
        .route("/v1/versions/:id/fragment", get(version_fragment))
        .route("/v1/versions/:id/thumb/:page", get(version_thumb))
        .route(
            "/v1/versions/:id/tags",
            get(list_version_tags).post(add_version_tag),
        )
        .route("/v1/versions/:id", get(get_version))
        .route(
            "/v1/versions/:id/scripts",
            axum::routing::put(put_version_scripts),
        )
        .route(
            "/v1/units/:id/page-bindings",
            get(list_page_bindings).post(add_page_binding),
        )
        .route(
            "/v1/units/:id/page-bindings/:bid/delete",
            post(delete_page_binding),
        )
        .route(
            "/v1/units/:id/page-bindings/:bid/meta",
            post(update_page_binding_meta),
        )
        .route(
            "/v1/units/:id/versions/:vid/bind",
            post(bind_version_into_set),
        )
        .route(
            "/v1/units/:id/versions/:vid/unbind",
            post(unbind_version_from_set),
        )
        .route(
            "/v1/versions/:id/reorder-member-pages",
            post(reorder_member_pages),
        )
        .route("/v1/search", get(search))
        .route("/v1/indexes", get(list_indexes).post(create_index))
        .route("/v1/index-graphs", get(index_graphs))
        .route("/v1/indexes/:id/rename", post(rename_index))
        .route("/v1/indexes/:id/note", post(set_index_note))
        .route("/v1/indexes/:id/folder", post(move_index_to_folder))
        .route("/v1/indexes/:id", get(get_index))
        .route("/v1/indexes/:id/push-preview", get(index_push_preview))
        .route(
            "/v1/indexes/:id/commits",
            get(list_commits).post(post_commit),
        )
        .route("/v1/indexes/:id/snapshot", get(index_snapshot))
        .route("/v1/indexes/:id/branches", post(create_branch))
        .route("/v1/indexes/:id/merge/preview", post(merge_preview))
        .route("/v1/indexes/:id/merge", post(merge_execute))
        .route("/v1/indexes/:id/merge/batch/preview", post(merge_batch_preview))
        .route("/v1/indexes/:id/merge/batch", post(merge_batch_execute))
        .route("/v1/indexes/:id/tags", post(create_tag))
        .route("/v1/indexes/:id/lifecycle", post(set_lifecycle))
        .route("/v1/indexes/:id/export", post(export_index))
        .route("/v1/decks/:deck_id/manifest", get(deck_manifest_by_id))
        .route("/v1/exports", get(list_exports))
        .route("/v1/check-updates", post(check_updates))
        .route("/v1/deck/update-package", post(update_package))
        .route(
            "/v1/attachments",
            get(list_attachments).post(add_attachment),
        )
        .route("/v1/attachments/:id/download", get(download_attachment))
        .route("/v1/showroom", get(list_showroom).post(submit_showroom))
        .route("/v1/showroom/:id/rename", post(rename_showroom))
        .route("/v1/showroom/:id/folder", post(set_showroom_folder))
        .route("/v1/showroom/:id/review", post(review_showroom))
        .route("/v1/notifications", get(list_notifications))
        .route("/v1/submissions", get(list_submissions).post(create_submission))
        .route("/v1/submissions/:id/review", post(review_submission))
        .route("/v1/submissions/:id/manifest", get(submission_manifest_view))
        .route("/v1/submissions/:id/files/:hash", get(submission_staged_file))
        .route("/v1/submissions/:id", delete(delete_submission))
        .route("/v1/trash", get(list_trash).post(add_trash))
        .route("/v1/trash/purge-all", post(purge_all_trash))
        .route("/v1/trash/:id/restore", post(restore_trash))
        .route("/v1/trash/:id/purge", post(purge_trash))
        .route("/v1/versions/:id/page-text", get(version_page_text))
        .route("/v1/versions/:id/edit-pages", post(edit_version_pages))
        .route("/v1/versions/:id/replace-content", post(replace_version_content))
        .route("/v1/showroom/:id/export", post(export_showroom))
        .route("/v1/showroom/:id/export-pdf", post(export_showroom_pdf))
        .route(
            "/v1/custom-groups",
            get(list_custom_groups).post(create_custom_group),
        )
        .route(
            "/v1/custom-groups/:id/members",
            post(add_custom_group_member),
        )
        .route(
            "/v1/custom-groups/:id/members/remove",
            post(remove_custom_group_member),
        )
        .route("/v1/shares", post(create_share))
        .route("/v1/shares/inbox", get(list_inbox))
        .route("/v1/shares/resolve", post(resolve_share))
        .route("/v1/link-shares", post(create_link_share))
        .route("/v1/link-shares/resolve", post(resolve_link_share))
        .route("/v1/link-shares/claim", post(claim_link_share))
        .route("/v1/shares/:id/accept", post(accept_share))
        .route("/v1/group-space", get(group_space))
        .route("/v1/library", get(list_library).post(save_to_library))
        .route("/v1/library/:id/delete", post(remove_library_entry))
        .route("/v1/products", get(list_products_h).post(create_product_h))
        .route("/v1/products/dispatched", get(dispatched_products_h))
        .route(
            "/v1/products/:id",
            get(get_product_h).patch(patch_product_h),
        )
        .route("/v1/products/:id/delete", post(delete_product_h))
        .route("/v1/products/:id/materials", post(add_product_material_h))
        .route(
            "/v1/products/:id/materials/:mid/delete",
            post(delete_product_material_h),
        )
        .route(
            "/v1/products/:id/materials/:mid/presentation",
            get(get_product_material_presentation_h),
        )
        .route(
            "/v1/products/:id/materials/:mid/export",
            post(export_product_material_h),
        )
        .route(
            "/v1/product-folders",
            get(list_product_folders_h).post(create_product_folder_h),
        )
        .route(
            "/v1/product-folders/:id/delete",
            post(delete_product_folder_h),
        )
        .route(
            "/v1/admin/products",
            get(list_admin_products_h).post(create_admin_product_h),
        )
        .route("/v1/admin/products/:id", patch(patch_admin_product_h))
        .route(
            "/v1/admin/products/:id/delete",
            post(delete_admin_product_h),
        )
        .route("/v1/admin/products/:id/shelf", post(shelf_admin_product_h))
        .route(
            "/v1/admin/products/:id/materials",
            post(add_admin_product_material_h),
        )
        .route(
            "/v1/admin/products/:id/materials/:mid/delete",
            post(delete_admin_product_material_h),
        )
        .route(
            "/v1/admin/product-folders",
            post(create_admin_product_folder_h),
        )
        .route(
            "/v1/admin/product-folders/:id/delete",
            post(delete_admin_product_folder_h),
        )
        .route("/v1/assemblies", get(list_assemblies).post(create_assembly))
        .route("/v1/assemblies/:id/export", post(export_assembly))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024))
        .layer(axum::middleware::from_fn(peer_ip_layer))
        .layer(axum::middleware::from_fn(protocol_layer))
        .with_state(state.clone());
    let port: u16 = std::env::var("QIMU_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8730);
    state
        .http_port
        .store(port, std::sync::atomic::Ordering::Relaxed);
    let addr = format!("0.0.0.0:{port}");
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            // Most common cause: another qimu-server is already
            // running (the installer registers a logon autostart
            // entry), so a double-clicked second instance has nothing
            // to do. Say so instead of dying on an expect() panic.
            let probe = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            if std::net::TcpStream::connect(probe).is_ok() {
                fatal_startup(&format!(
                    "端口 {port} 上已有一个启幕服务器在运行，无需重复启动。\
                     直接打开客户端连接它即可；若要重启，先关掉已运行的实例。"
                ));
            }
            fatal_startup(&format!("无法监听 {addr}：{e}"))
        }
    };
    println!(
        "qimu-server listening on http://{addr} (data dir: {})",
        data_dir.display()
    );
    // Pending-submission retention sweep (user ruling
    // 2026-11-25, item 11): once at startup, then hourly. The
    // sweep itself lives in core; this task only supplies the
    // beat and the store lock (the same Mutex every handler
    // takes, so a sweep can never interleave with a landing).
    {
        let store = state.store.lock().unwrap();
        match store.sweep_expired_submissions(qimu_core::auth::now_ms()) {
            Ok(ids) if !ids.is_empty() => {
                println!(
                    "投稿过期清扫（启动）：{} 份待审投稿已过期，暂存已清理",
                    ids.len()
                );
            }
            Ok(_) => {}
            Err(e) => eprintln!("投稿过期清扫（启动）失败：{e}"),
        }
    }
    tokio::spawn(submission_ttl_task(state.clone()));
    tokio::spawn(stats_report_task(state.clone()));
    tokio::spawn(discovery_task(port));
    // Graceful shutdown has two triggers: the controlled admin
    // shutdown endpoint (watch flag in AppState) and Ctrl-C on the
    // console. Either one stops accepting new connections and lets
    // in-flight requests finish before the process exits.
    let shutdown_wait = {
        let mut rx = shutdown_rx;
        async move {
            loop {
                if *rx.borrow() {
                    break;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }
    };
    let serve = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        tokio::select! {
            _ = shutdown_wait => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    });
    if let Err(e) = serve.await {
        fatal_startup(&format!("服务器运行中断：{e}"));
    }
    println!("qimu-server 已关闭");
}

#[cfg(test)]
mod derived_funnel_tests {
    use super::*;

    /// Build a server state over a fresh store: departments
    /// A and B, alice in A, bob in B, one module in a group
    /// neither holds any grant in, and a live org_public deck
    /// submitted by alice pinning version 1.0.0 of the module.
    /// Returns (state, bob, group_id, unit_id, v1_id, v2_id).
    fn fixture(tag: &str) -> (St, UserRec, String, String, String, String) {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-funnel-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        let dept_a = store.create_department("A部", None).unwrap();
        let dept_b = store.create_department("B部", None).unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", Some(&dept_a.id), "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", Some(&dept_b.id), "member")
            .unwrap();
        let group = store.create_group("工作组").unwrap();
        let unit = store
            .create_unit("模块", None, &group.id, &alice.id, "zh", "")
            .unwrap();
        let rend = store
            .get_or_create_rendition(&unit.id, "标准", "zh")
            .unwrap();
        let pages = vec![
            PageInfo {
                id: "pg_a".to_string(),
                fp: "fp-a".to_string(),
                title: "A".to_string(),
                desc: String::new(),
            },
            PageInfo {
                id: "pg_b".to_string(),
                fp: "fp-b".to_string(),
                title: "B".to_string(),
                desc: String::new(),
            },
        ];
        let texts = vec![String::new(), String::new()];
        let scripts = vec![String::new(), String::new()];
        let v1 = store
            .insert_version_from_pages(
                &rend.id,
                SemVer::parse("1.0.0").unwrap(),
                1,
                "alice",
                "",
                "normal",
                &pages,
                &texts,
                &scripts,
                Some(b"frag-1"),
            )
            .unwrap();
        let v2 = store
            .insert_version_from_pages(
                &rend.id,
                SemVer::parse("2.0.0").unwrap(),
                1,
                "alice",
                "",
                "normal",
                &pages,
                &texts,
                &scripts,
                Some(b"frag-2"),
            )
            .unwrap();
        let entry = IndexEntry {
            unit_id: Id(unit.id.clone()),
            rendition_id: Id(rend.id.clone()),
            lang: String::new(),
            policy: EntryPolicy::Locked {
                version_id: Id(v1.id.clone()),
            },
            locked_semver: Some("1.0.0".to_string()),
            excerpt_slots: None,
            provisional: None,
        };
        let idx = store
            .create_index("源索引", None, &group.id, &alice.id, "company", vec![entry])
            .unwrap();
        let head = store.branch_head(&idx.id, "main").unwrap().unwrap();
        let item = store
            .insert_showroom(
                "演示",
                "",
                Some(&idx.id),
                Some(&head),
                &alice.id,
                "live",
                None,
                "org_public",
            )
            .unwrap();
        store
            .set_showroom_pins(&item.id, &head, &[v1.id.clone()])
            .unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = Arc::new(AppState {
            store: lock_timing::TimedMutex::new(store, "store"),
            translate_jobs: Mutex::new(HashMap::new()),
            data_dir: root,
            standalone: false,
            login_guard: Mutex::new(HashMap::new()),
            guest_guard: Mutex::new(HashMap::new()),
            shutdown: shutdown_tx,
            migration: MigHub {
                sessions: Mutex::new(HashMap::new()),
                notify: tokio::sync::Notify::new(),
            },
            stats_last: Mutex::new(None),
            storage_apply_error: Mutex::new(None),
            storage_migration: Mutex::new(None),
            http_port: std::sync::atomic::AtomicU16::new(8730),
        });
        (st, bob, group.id, unit.id, v1.id, v2.id)
    }

    fn allowed(
        st: &St,
        user: &UserRec,
        version_id: &str,
        group_id: &str,
        unit_id: &str,
        page: Option<&str>,
    ) -> bool {
        let auth_res: Result<UserRec, (StatusCode, Json<Value>)> = Ok(user.clone());
        version_read_allowed(
            st,
            &HeaderMap::new(),
            &auth_res,
            version_id,
            group_id,
            unit_id,
            page,
        )
        .unwrap()
    }

    /// The version-read funnel (G3): a member of another
    /// department with no group grant reaches exactly the
    /// version a live org deck pins — and no other version of
    /// the same module.
    #[test]
    fn funnel_admits_derived_version_only() {
        let (st, bob, group_id, unit_id, v1, v2) = fixture("deck");
        assert!(allowed(&st, &bob, &v1, &group_id, &unit_id, None));
        assert!(!allowed(&st, &bob, &v2, &group_id, &unit_id, None));
    }
}
