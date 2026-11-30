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
    store: Mutex<Store>,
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
}

type St = Arc<AppState>;
type Api<T> = Result<Json<T>, (StatusCode, Json<Value>)>;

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
) -> Result<bool, (StatusCode, Json<Value>)> {
    match auth_res {
        Ok(user) => {
            let store = st.store.lock().unwrap();
            // The owning unit's group gate, or a live share of
            // the unit reaching this user — the share is the
            // access grant (share extension, user ruling
            // 2026-11-30), exactly as in `Store::unit_access`.
            Ok(store.can_see_group(user, group_id).map_err(bad)?
                || store
                    .share_reaches_user(user, "unit", unit_id)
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

// ---------------- auth & profile ----------------

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

async fn login(State(st): State<St>, headers: HeaderMap, Json(req): Json<LoginReq>) -> Api<Value> {
    let ip = peer_ip_str(&headers).unwrap_or_default();
    let guard_key = format!("{ip}|{}", req.username);
    // Failure throttle (audit M7): 10 consecutive failures lock
    // the (ip, username) pair for 5 minutes — online brute force
    // against a LAN host stops being free.
    {
        let now = qimu_core::auth::now_ms();
        let mut guard = st.login_guard.lock().unwrap();
        if guard.len() > 4096 {
            guard.retain(|_, (_, last_ms)| now - *last_ms < 3600 * 1000);
        }
        if let Some((fails, last_ms)) = guard.get(&guard_key) {
            if *fails >= 10 && now - last_ms < 5 * 60 * 1000 {
                return Err(err(
                    StatusCode::TOO_MANY_REQUESTS,
                    "登录失败次数过多，请 5 分钟后再试",
                ));
            }
        }
    }
    let result = {
        let store = st.store.lock().unwrap();
        store.login_with_ip(
            &req.username,
            &req.password,
            peer_ip_str(&headers).as_deref(),
        )
    };
    match result {
        Ok((token, user)) => {
            st.login_guard.lock().unwrap().remove(&guard_key);
            // must_change_password rides both at the top level
            // and inside the user record (audit H6 contract):
            // while true, the client must force the change
            // dialog before anything else.
            Ok(Json(json!({
                "token": token,
                "must_change_password": user.must_change_password,
                "user": user,
            })))
        }
        Err(e) => {
            let mut guard = st.login_guard.lock().unwrap();
            let entry = guard.entry(guard_key).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = qimu_core::auth::now_ms();
            Err(bad(e))
        }
    }
}

/// Anonymous guest session issuance (org-model G1): the client
/// presents nothing but the server address it is connecting to;
/// the server returns an opaque guest token (24h, revocable,
/// IP-stamped — the row doubles as the minimal audit record for
/// anonymous reads, G4). A guest session reads org_public content
/// through the entry funnel only; auth() rejects it at every
/// named-identity door.
async fn guest_auth(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // Issuance throttle (audit L1): at most 60 guest tokens per
    // peer IP per hour — plenty for reconnecting clients, useless
    // for flooding the session table.
    {
        let now = qimu_core::auth::now_ms();
        let ip = peer_ip_str(&headers).unwrap_or_default();
        let mut guard = st.guest_guard.lock().unwrap();
        let entry = guard.entry(ip).or_insert((0, now));
        if now - entry.1 > 3600 * 1000 {
            *entry = (0, now);
        }
        entry.0 += 1;
        if entry.0 > 60 {
            return Err(err(
                StatusCode::TOO_MANY_REQUESTS,
                "游客会话签发过于频繁，请稍后再试",
            ));
        }
    }
    let store = st.store.lock().unwrap();
    let token = store
        .create_guest_session(peer_ip_str(&headers).as_deref())
        .map_err(bad)?;
    Ok(Json(json!({
        "token": token,
        "kind": "guest",
        "ttl_ms": GUEST_TTL_MS,
    })))
}

async fn logout(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // Any live session may end itself — named or guest (dropping
    // its guest session is how an anonymous client disconnects
    // cleanly).
    let token = bearer_token(&headers).ok_or_else(|| err(StatusCode::UNAUTHORIZED, "未登录"))?;
    let store = st.store.lock().unwrap();
    match store.session_by_token(&token) {
        Ok(Some(_)) => {}
        _ => return Err(err(StatusCode::UNAUTHORIZED, "未登录")),
    }
    store.logout(&token).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn me(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // `me` stays open to a must-change session (audit H6): the
    // client reads the flag from here to raise the forced-change
    // dialog.
    let user = auth_allow_pending(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let profile: HashMap<String, String> =
        store.profile(&user.id).map_err(bad)?.into_iter().collect();
    Ok(Json(json!({ "user": user, "profile": profile })))
}

#[derive(Deserialize)]
struct ChangePasswordReq {
    current_password: String,
    new_password: String,
}

/// POST /v1/me/password — the one write door open to a
/// must-change-password session (audit H6 contract): the client
/// forces this dialog on login while the flag is set. Success
/// clears the flag, keeps the calling session, and revokes the
/// user's other sessions.
async fn change_password(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordReq>,
) -> Api<Value> {
    let user = auth_allow_pending(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store
        .change_password(&user.id, &req.current_password, &req.new_password)
        .map_err(bad)?;
    if let Some(token) = bearer_token(&headers) {
        store
            .delete_other_sessions(&user.id, &token)
            .map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ProfileReq {
    fields: HashMap<String, String>,
}

async fn put_profile(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProfileReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Personal fields may not impersonate company placeholders
    // (audit L3): build_export fills company tokens from the
    // company profile first and personal fields second, so a
    // personal key named like a company token would overwrite
    // the company's value in the exporter's own decks. Company
    // keys are reserved; key/value sizes are capped.
    for (k, v) in &req.fields {
        if k.starts_with("company_")
            || qimu_core::personalize::COMPANY_FIELDS.contains(&k.as_str())
        {
            return Err(bad(format!("「{k}」是公司资料字段，不能写入个人资料")));
        }
        if k.chars().count() > 64 || v.chars().count() > 2000 {
            return Err(bad("资料字段过长"));
        }
    }
    let store = st.store.lock().unwrap();
    for (k, v) in &req.fields {
        store.set_profile_field(&user.id, k, v).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------- org / groups / settings ----------------

async fn org(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let departments = store.list_departments().map_err(bad)?;
    let users = if user.role == "member" {
        Value::Array(vec![])
    } else {
        json!(store.list_users().map_err(bad)?)
    };
    Ok(Json(json!({ "departments": departments, "users": users })))
}

fn contact_rows(
    role: &str,
    departments: &[DeptRec],
    mut users: Vec<UserRec>,
    query: &str,
) -> Vec<Value> {
    if role == "member" {
        return Vec::new();
    }
    users.retain(|user| {
        !user.disabled
            && (query.is_empty()
                || user.display_name.to_lowercase().contains(query)
                || user.username.to_lowercase().contains(query))
    });
    users.truncate(50);
    users
        .into_iter()
        .map(|user| {
            let dept_name = user
                .dept_id
                .as_deref()
                .and_then(|id| departments.iter().find(|dept| dept.id == id))
                .map(|dept| dept.name.clone())
                .unwrap_or_default();
            json!({
                "id": user.id,
                "display_name": user.display_name,
                "username": user.username,
                "dept_id": user.dept_id,
                "dept_name": dept_name,
            })
        })
        .collect()
}

async fn org_contacts(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let departments = store.list_departments().map_err(bad)?;
    let query = q
        .get("q")
        .map(|q| q.trim().to_lowercase())
        .unwrap_or_default();
    let users = contact_rows(
        &user.role,
        &departments,
        store.list_users().map_err(bad)?,
        &query,
    );
    Ok(Json(json!({ "users": users })))
}

#[derive(Deserialize)]
struct DeptReq {
    name: String,
    parent_id: Option<String>,
}

async fn create_dept(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<DeptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "member" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if let Some(pid) = req.parent_id.as_deref() {
        if !store.list_departments().map_err(bad)?.iter().any(|d| d.id == pid) {
            return Err(bad("父部门不存在"));
        }
        // Department scope (audit H1, same root as create_user):
        // a dept_admin grows the tree only inside their own
        // subtree — never at the root, never under another
        // department.
        if user.role == "dept_admin" {
            let own = user.dept_id.as_deref().ok_or_else(forbidden)?;
            if !store.dept_within(pid, own).map_err(bad)? {
                return Err(forbidden());
            }
        }
    } else if user.role == "dept_admin" {
        return Err(forbidden());
    }
    let d = store
        .create_department(&req.name, req.parent_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!(d)))
}

#[derive(Deserialize)]
struct CreateUserReq {
    username: String,
    display_name: String,
    password: String,
    dept_id: Option<String>,
    role: Option<String>,
}

async fn create_user(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateUserReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "member" {
        return Err(forbidden());
    }
    // Role ceiling (audit H1): the requested role is validated
    // as an enum and clamped by the caller's own role — only a
    // super may mint another super or a dept_admin; a dept_admin
    // mints members only, and only into their own department
    // subtree. (Core create_user re-validates the enum as the
    // last line.)
    let role = req.role.as_deref().unwrap_or("member");
    if !matches!(role, "member" | "dept_admin" | "super") {
        return Err(bad(format!("未知角色：{role}")));
    }
    if role != "member" && user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if user.role == "dept_admin" {
        match (req.dept_id.as_deref(), user.dept_id.as_deref()) {
            (Some(d), Some(own)) => {
                if !store.dept_within(d, own).map_err(bad)? {
                    return Err(forbidden());
                }
            }
            (Some(_), None) => return Err(forbidden()),
            _ => {}
        }
    }
    let u = store
        .create_user(
            &req.username,
            &req.display_name,
            &req.password,
            req.dept_id.as_deref(),
            role,
        )
        .map_err(bad)?;
    Ok(Json(json!(u)))
}

#[derive(Deserialize)]
struct DisableReq {
    disabled: bool,
}

async fn disable_user(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<DisableReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    if id == user.id && req.disabled {
        return Err(bad("不能停用当前登录的超级管理员账号"));
    }
    let store = st.store.lock().unwrap();
    store.set_user_disabled(&id, req.disabled).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RenameDeptReq {
    name: String,
}

async fn rename_dept(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameDeptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "member" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if user.role == "dept_admin" {
        let own = user.dept_id.as_deref().ok_or_else(forbidden)?;
        if !store.dept_within(&id, own).map_err(bad)? {
            return Err(forbidden());
        }
    }
    store.rename_department(&id, &req.name).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct UpdateUserOrgReq {
    dept_id: Option<String>,
    role: String,
}

async fn update_user_org(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserOrgReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    if id == user.id && req.role != "super" {
        return Err(bad("不能降级当前正在操作的超级管理员自身角色"));
    }
    let dept_opt = req
        .dept_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let store = st.store.lock().unwrap();
    let updated = store
        .update_user_org(&id, dept_opt, &req.role)
        .map_err(bad)?;
    Ok(Json(json!(updated)))
}

async fn groups(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let visible = store.visible_groups(&user).map_err(bad)?;
    let all = store.list_groups().map_err(bad)?;
    let list: Vec<GroupRec> = match visible {
        None => all,
        Some(set) => all.into_iter().filter(|g| set.contains(&g.id)).collect(),
    };
    Ok(Json(json!({ "groups": list })))
}

#[derive(Deserialize)]
struct GroupReq {
    name: String,
}

async fn create_group(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GroupReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    Ok(Json(json!(store.create_group(&req.name).map_err(bad)?)))
}

async fn grants(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "member" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    Ok(Json(json!({ "grants": store.list_grants().map_err(bad)? })))
}

#[derive(Deserialize)]
struct GrantReq {
    group_id: String,
    subject_type: String,
    subject_id: String,
    capability: String,
}

async fn add_grant(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GrantReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let g = store
        .add_grant(
            &req.group_id,
            &req.subject_type,
            &req.subject_id,
            &req.capability,
        )
        .map_err(bad)?;
    Ok(Json(json!(g)))
}

async fn company_profile(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let fields: HashMap<String, String> =
        store.company_profile().map_err(bad)?.into_iter().collect();
    Ok(Json(json!({ "fields": fields })))
}

async fn put_company_profile(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProfileReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    for (k, v) in &req.fields {
        store.set_company_field(k, v).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn languages(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let raw = store.get_setting("languages").map_err(bad)?;
    let langs: Value = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!(["中文", "英语", "日语"]));
    Ok(Json(json!({
        "languages": langs,
        "codes": load_language_codes(&store),
    })))
}

#[derive(Deserialize)]
struct LanguagesReq {
    languages: Vec<String>,
}

async fn put_languages(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LanguagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting("languages", &json!(req.languages).to_string())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- AI translation (§3.13) ----------------

use qimu_core::translate::{GlossaryPair, Translator};

fn load_glossary(store: &qimu_core::store::Store) -> Vec<GlossaryPair> {
    store
        .get_setting("glossary")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

async fn get_glossary(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!({ "pairs": load_glossary(&store) })))
}

#[derive(Deserialize)]
struct GlossaryReq {
    pairs: Vec<GlossaryPair>,
}

async fn put_glossary(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GlossaryReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "glossary",
            &serde_json::to_string(&req.pairs).unwrap_or_default(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_ai_settings(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
    let p = get("ai_provider");
    Ok(Json(json!({
        "provider": if p.is_empty() { "stub".to_string() } else { p },
        "endpoint": get("ai_endpoint"),
        "model": get("ai_model"),
        "has_key": !get("ai_api_key").is_empty(),
    })))
}

#[derive(Deserialize)]
struct AiSettingsReq {
    provider: String,
    endpoint: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
}

async fn put_ai_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AiSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting("ai_provider", &req.provider)
        .map_err(bad)?;
    if let Some(e) = &req.endpoint {
        store.set_setting("ai_endpoint", e).map_err(bad)?;
    }
    if let Some(m) = &req.model {
        store.set_setting("ai_model", m).map_err(bad)?;
    }
    if let Some(k) = &req.api_key {
        store.set_setting("ai_api_key", k).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// OpenAI-compatible chat-completions provider, driven through the
/// craft-ai-integrations adapter layer (storytold/craft-ai-integrations
/// @db30646, MIT OR Apache-2.0; step 4 of design/组件接入台账.md): the
/// provider owns the HTTP call, request shaping and job lifecycle; this
/// struct only maps qimu's settings + translation prompt contract onto
/// its `text.complete` capability. The settings keys and the prompt /
/// JSON-array contract are unchanged from the previous hand-rolled ureq
/// implementation. (The ecosystem's AiClient/ToolDesk orchestration is
/// a desktop-launcher layer — shared store + OS keychain + consent —
/// and does not fit a server process; the adapter layer is the part
/// that replaces our provider code.)
struct OpenAiCompat {
    endpoint: String, // base URL, e.g. https://api.openai.com
    api_key: String,
    model: String,
}

impl OpenAiCompat {
    fn complete(&self, system: &str, user: &str) -> Result<String, String> {
        use craft_ai_core::{
            CapabilityId, CapabilitySpec, Features, InputRole, JobState, ModelId, ModelInfo,
            Payload, Provider, Request, SecretString,
        };
        // The configured model may be any OpenAI-compatible id, known to
        // the adapter's catalog or not: declare it as a chat model with
        // the same text.complete spec the catalog builds for known ids.
        let cap = CapabilityId::parse("text.complete").map_err(|e| e.to_string())?;
        let spec = CapabilitySpec::new(cap.clone())
            .accepting(InputRole::Prompt, 64)
            .requiring(InputRole::Prompt)
            .accepting(InputRole::Context, 64)
            .accepting(InputRole::System, 1)
            .with_features(Features {
                streaming: true,
                tools: true,
                structured_output: true,
            });
        let model_id =
            ModelId::new(self.model.clone()).map_err(|e| format!("模型名不合法：{e}"))?;
        let mut info = ModelInfo::new(model_id.clone(), self.model.clone());
        info.capabilities = vec![spec];
        // The settings field holds the service base (e.g.
        // https://api.openai.com); tolerate an admin pasting the
        // /v1-suffixed form instead of failing with /v1/v1 requests.
        let base = self.endpoint.trim().trim_end_matches('/');
        let base = base.strip_suffix("/v1").unwrap_or(base);
        let config = craft_ai_openai::OpenAiConfig::new(format!("{base}/v1"))
            .with_key(SecretString::new(self.api_key.clone()))
            .with_models(vec![info]);
        let provider = craft_ai_openai::OpenAiProvider::new(config)
            .map_err(|e| format!("翻译服务配置不合法：{e}"))?;
        let request = Request::new(cap)
            .with_input(InputRole::System, Payload::text(system))
            .with_input(InputRole::Prompt, Payload::text(user))
            .with_param("temperature", json!(0.2));
        let job = provider
            .submit(&model_id, &request)
            .map_err(|e| format!("翻译服务请求失败：{e}"))?;
        // The adapter runs the request on its own worker; poll to a
        // terminal state (its request timeout bounds the wait). Poll
        // events are incremental: a plain chat reply arrives as
        // TextDelta events (a structured one as a JSON output), so the
        // text is accumulated across polls.
        let mut text = String::new();
        for _ in 0..6000 {
            let snap = provider
                .poll(&job)
                .map_err(|e| format!("翻译服务请求失败：{e}"))?;
            for ev in &snap.events {
                match ev {
                    craft_ai_core::Event::TextDelta { text: delta } => text.push_str(delta),
                    craft_ai_core::Event::Output(o) => match &o.payload {
                        Payload::Text { text: t } => text.push_str(t),
                        Payload::Inline { data, .. } => {
                            if let Ok(s) = std::str::from_utf8(data) {
                                text.push_str(s);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            match snap.state {
                JobState::Succeeded => {
                    if text.is_empty() {
                        return Err("翻译服务返回格式异常".into());
                    }
                    return Ok(text);
                }
                JobState::Failed { error } => {
                    return Err(format!("翻译服务请求失败：{error}"));
                }
                JobState::Cancelled => {
                    return Err("翻译服务请求失败：任务被取消".into());
                }
                _ => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
        Err("翻译服务请求失败：等待结果超时".into())
    }
}

impl Translator for OpenAiCompat {
    fn translate(
        &self,
        texts: &[String],
        target_lang: &str,
        glossary: &[GlossaryPair],
    ) -> Result<Vec<String>, String> {
        let gloss = glossary
            .iter()
            .map(|g| format!("{} -> {}", g.src, g.dst))
            .collect::<Vec<_>>()
            .join("; ");
        let system = format!(
            "You translate presentation slide text into {target_lang}. \
             Return ONLY a JSON array of strings with exactly the same length and order as the input array. \
             Preserve {{{{placeholders}}}}, numbers, units and line breaks. \
             Never translate these terms differently: {gloss}. \
             If a string is empty or whitespace, return it unchanged."
        );
        let user = serde_json::to_string(texts).unwrap_or_default();
        let content = self.complete(&system, &user)?;
        let content = content
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        let out: Vec<String> =
            serde_json::from_str(content).map_err(|e| format!("翻译服务未返回 JSON 数组：{e}"))?;
        Ok(out)
    }
}

#[derive(Deserialize)]
struct TranslateReq {
    version_id: String,
    target_lang: String,
}

/// Map a `languages` setting entry to the rendition language code.
/// The setting is edited as display names （中文 / 英语 / 日语）; entries
/// that already are codes pass through unchanged.
fn lang_code_of(raw: &str) -> String {
    match raw.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        other => other.to_string(),
    }
}

/// The server's configured content languages as rendition codes —
/// the only legal translation targets.
fn load_language_codes(store: &qimu_core::store::Store) -> Vec<String> {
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

/// Everything a translation run needs, loaded and validated up front
/// (capability, language whitelist, provider construction), so the
/// synchronous endpoint and the background job endpoint share one
/// pipeline.
struct TranslatePrep {
    unit_id: String,
    src_version: qimu_core::store::VersionRec,
    src_rendition: qimu_core::store::RenditionRec,
    frag_bytes: Vec<u8>,
    glossary: Vec<GlossaryPair>,
    translator: Box<dyn Translator + Send>,
    provider_name: String,
    target_lang: String,
    author: String,
}

fn prepare_translate(
    st: &St,
    user: &UserRec,
    unit_id: &str,
    req: &TranslateReq,
) -> Result<TranslatePrep, (StatusCode, Json<Value>)> {
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(unit_id).map_err(|_| not_found())?
    };
    need_cap(st, user, &unit.group_id, "publish")?;
    let (src_version, src_rendition, frag_bytes, glossary, provider_cfg, codes) = {
        let store = st.store.lock().unwrap();
        let v = store
            .get_version(&req.version_id)
            .map_err(|_| not_found())?;
        let r = store.get_rendition(&v.rendition_id).map_err(bad)?;
        if r.unit_id != unit_id {
            return Err(bad("版本不属于该内容块"));
        }
        let bytes = store.version_fragment_bytes(&v).map_err(bad)?;
        let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
        (
            v,
            r,
            bytes,
            load_glossary(&store),
            (
                get("ai_provider"),
                get("ai_endpoint"),
                get("ai_model"),
                get("ai_api_key"),
            ),
            load_language_codes(&store),
        )
    };
    let target_lang = lang_code_of(&req.target_lang);
    if !codes.contains(&target_lang) {
        return Err(bad(format!(
            "目标语言「{}」不在内容语言清单中（当前清单：{}），请先在设置中维护内容语言",
            req.target_lang,
            codes.join("、")
        )));
    }
    let (provider_raw, endpoint, model, api_key) = provider_cfg;
    let translator: Box<dyn Translator + Send> = match provider_raw.as_str() {
        "openai-compat" => {
            if endpoint.is_empty() || api_key.is_empty() || model.is_empty() {
                return Err(bad("AI 翻译未配置完整（endpoint / model / api_key），请先在设置中配置，或使用 stub 提供方"));
            }
            Box::new(OpenAiCompat {
                endpoint,
                api_key,
                model,
            })
        }
        "" | "stub" => Box::new(qimu_core::translate::StubTranslator),
        other => {
            return Err(bad(format!(
                "未知的 AI 提供方「{other}」，请在设置中选择 stub 或 openai-compat"
            )))
        }
    };
    Ok(TranslatePrep {
        unit_id: unit_id.to_string(),
        src_version,
        src_rendition,
        frag_bytes,
        glossary,
        translator,
        provider_name: if provider_raw.is_empty() {
            "stub".to_string()
        } else {
            provider_raw
        },
        target_lang,
        author: user.display_name.clone(),
    })
}

/// Run a prepared translation: chunked slide-run translation with
/// glossary enforcement, speaker scripts alongside, then the target
/// rendition + DRAFT 1.0.0 + `ai` page bindings. Progress is reported
/// as (done, total) over slide runs + non-empty scripts combined.
fn run_translate(
    st: &St,
    prep: TranslatePrep,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Value, (StatusCode, Json<Value>)> {
    let pkg = Package::load(&prep.frag_bytes).map_err(bad)?;
    let src_scripts: Vec<String> = prep.src_version.scripts.clone();
    let non_empty: Vec<String> = src_scripts
        .iter()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .collect();
    let pkg_total = qimu_core::translate::count_translatable_runs(&pkg).map_err(bad)?;
    let grand_total = pkg_total + non_empty.len();
    let (mut new_pkg, run_count, mut gloss) = {
        let mut cb = |d: usize, _t: usize| on_progress(d, grand_total);
        qimu_core::translate::translate_package_chunked(
            &pkg,
            prep.translator.as_ref(),
            &prep.target_lang,
            &prep.glossary,
            &mut cb,
        )
        .map_err(bad)?
    };
    // translate the speaker scripts too, and write them into the notes
    let mut translated_scripts = src_scripts.clone();
    if !non_empty.is_empty() {
        let (out, rep) = {
            let mut cb = |d: usize, _t: usize| on_progress(pkg_total + d, grand_total);
            qimu_core::translate::translate_texts_chunked(
                prep.translator.as_ref(),
                &non_empty,
                &prep.target_lang,
                &prep.glossary,
                &mut cb,
            )
            .map_err(bad)?
        };
        gloss.merge(rep);
        let mut it = out.into_iter();
        for s in translated_scripts.iter_mut() {
            if !s.trim().is_empty() {
                *s = it.next().unwrap_or_default();
            }
        }
        for (i, s) in translated_scripts.iter().enumerate() {
            if !s.is_empty() {
                qimu_core::pptx::set_notes_text(&mut new_pkg, i, s);
            }
        }
    }
    let new_bytes = new_pkg.to_bytes().map_err(bad)?;
    let store = st.store.lock().unwrap();
    let rend = store
        .get_or_create_rendition(&prep.unit_id, &prep.src_rendition.form, &prep.target_lang)
        .map_err(bad)?;
    let version = store
        .insert_version(
            &rend.id,
            SemVer::new(1, 0, 0),
            prep.src_version.basis_revision,
            &prep.author,
            &format!(
                "AI 翻译草稿（待校对）· 源 {} v{} · {} 个文本run",
                prep.src_rendition.lang, prep.src_version.semver, run_count
            ),
            &new_bytes,
            "draft",
        )
        .map_err(bad)?;
    for i in 0..prep.src_version.page_count {
        let _ = store.add_page_binding(
            &prep.unit_id,
            &prep.src_version.id,
            i,
            &version.id,
            i,
            "ai",
            &prep.author,
        );
    }
    Ok(json!({
        "version": version,
        "rendition_id": rend.id,
        "provider": prep.provider_name,
        "translated_runs": run_count,
        "glossary": {
            "checked": gloss.checked,
            "repaired": gloss.repaired,
            "unresolved": gloss.unresolved,
        },
    }))
}

/// Translate one version into a target language: creates (or reuses)
/// the target rendition and publishes a DRAFT 1.0.0 whose provenance
/// is recorded in the note and in `ai` page bindings (§3.13/§3.15).
async fn translate_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TranslateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let prep = prepare_translate(&st, &user, &id, &req)?;
    let result = run_translate(&st, prep, &mut |_, _| {})?;
    Ok(Json(result))
}

/// One background translation job, polled by the client for progress.
struct TranslateJobRec {
    owner: String,
    state: String, // running | succeeded | failed
    done: usize,
    total: usize,
    error: Option<String>,
    result: Option<Value>,
}

async fn start_translate_job(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TranslateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let prep = prepare_translate(&st, &user, &id, &req)?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let job_id = format!("tj-{millis}-{seq}");
    {
        let mut jobs = st.translate_jobs.lock().unwrap();
        // Concurrency gate (audit M8): a translation job polls a
        // provider for up to ~20 minutes; unbounded fan-out from
        // one client could occupy the host. At most 4 run at
        // once across the whole server.
        let running = jobs.values().filter(|j| j.state == "running").count();
        if running >= 4 {
            return Err(err(
                StatusCode::TOO_MANY_REQUESTS,
                "翻译任务繁忙，请稍后再试",
            ));
        }
        // Keep only a bounded tail of finished jobs for polling clients.
        if jobs.len() > 50 {
            jobs.retain(|_, j| j.state == "running");
        }
        jobs.insert(
            job_id.clone(),
            TranslateJobRec {
                owner: user.id.clone(),
                state: "running".into(),
                done: 0,
                total: 0,
                error: None,
                result: None,
            },
        );
    }
    let st2 = st.clone();
    let jid = job_id.clone();
    tokio::task::spawn_blocking(move || {
        let st3 = st2.clone();
        let jid2 = jid.clone();
        let mut cb = move |done: usize, total: usize| {
            if let Ok(mut jobs) = st3.translate_jobs.lock() {
                if let Some(j) = jobs.get_mut(&jid2) {
                    j.done = done;
                    j.total = total;
                }
            }
        };
        let outcome = run_translate(&st2, prep, &mut cb);
        if let Ok(mut jobs) = st2.translate_jobs.lock() {
            if let Some(j) = jobs.get_mut(&jid) {
                match outcome {
                    Ok(v) => {
                        j.state = "succeeded".into();
                        j.done = j.total;
                        j.result = Some(v);
                    }
                    Err((_, body)) => {
                        j.state = "failed".into();
                        j.error = Some(
                            body.0
                                .get("error")
                                .and_then(|e| e.as_str())
                                .unwrap_or("翻译失败")
                                .to_string(),
                        );
                    }
                }
            }
        }
    });
    Ok(Json(json!({ "job_id": job_id, "state": "running" })))
}

async fn get_translate_job(
    State(st): State<St>,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let jobs = st.translate_jobs.lock().unwrap();
    let j = jobs.get(&job_id).ok_or_else(not_found)?;
    if j.owner != user.id && user.role != "super" {
        return Err(forbidden());
    }
    Ok(Json(json!({
        "job_id": job_id,
        "state": j.state,
        "done": j.done,
        "total": j.total,
        "error": j.error,
        "result": j.result,
    })))
}

/// Non-privileged AI configuration signal for clients: which provider
/// is effective and whether a real one is fully configured. Never
/// returns the endpoint or the key (those stay behind the super-only
/// settings endpoint).
async fn get_ai_status(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
    let p = get("ai_provider");
    let provider = if p.is_empty() { "stub".to_string() } else { p };
    let configured = provider == "openai-compat"
        && !get("ai_endpoint").is_empty()
        && !get("ai_model").is_empty()
        && !get("ai_api_key").is_empty();
    Ok(Json(json!({
        "provider": provider,
        "configured": configured,
        "model": get("ai_model"),
    })))
}

async fn get_cache_policy(State(st): State<St>) -> Api<Value> {
    // Anonymous-readable (user ruling 2026-11-23): the value is a
    // device policy (allowed / mode / max_mb) the client applies to its
    // local offline cache; it carries no user data. Writing it
    // stays super-only (put_cache_policy below).
    let store = st.store.lock().unwrap();
    let raw = store.get_setting("cache_policy").map_err(bad)?;
    let mut policy: Value = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({ "allowed": true, "mode": "allow", "max_mb": 500 }));
    if policy.get("mode").and_then(|v| v.as_str()).is_none() {
        let allowed = policy
            .get("allowed")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        policy["mode"] = json!(if allowed { "allow" } else { "forbid" });
    }
    Ok(Json(policy))
}

#[derive(Deserialize)]
struct CachePolicyReq {
    allowed: bool,
    #[serde(default)]
    mode: Option<String>,
    max_mb: i64,
}

async fn put_cache_policy(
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
    let mode = match req.mode.as_deref() {
        Some("allow" | "manual" | "forbid") => req.mode.clone().unwrap(),
        Some(other) => return Err(bad(format!("未知缓存模式：{other}"))),
        None => {
            if req.allowed {
                "allow".to_string()
            } else {
                "forbid".to_string()
            }
        }
    };
    let effective_allowed = req.allowed && mode != "forbid";
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "cache_policy",
            &json!({
                "allowed": effective_allowed,
                "mode": mode,
                "max_mb": req.max_mb
            })
            .to_string(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Pending-submission retention (user ruling 2026-11-25, item
/// 11): how many days a staged package waits for review before
/// the sweep expires it, plus global self-maintenance policy
/// switches (`self_maint_enabled`, `default_publish_mode`,
/// `minor_edit_mode`). Super-only on both sides.
async fn get_submission_settings(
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
struct SubmissionSettingsReq {
    pending_ttl_days: i64,
    #[serde(default)]
    self_maint_enabled: Option<bool>,
    #[serde(default)]
    default_publish_mode: Option<String>,
    #[serde(default)]
    minor_edit_mode: Option<String>,
}

async fn put_submission_settings(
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
const ENT_FEATURES: &[(&str, &str)] = &[("migration", "本地迁移"), ("products", "产品下发")];

fn enterprise_gates(store: &Store) -> (bool, serde_json::Map<String, Value>) {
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

fn enterprise_effective(store: &Store) -> (bool, serde_json::Map<String, Value>) {
    let (subscribed, raw) = enterprise_gates(store);
    let mut effective = serde_json::Map::new();
    for (key, _label) in ENT_FEATURES {
        let on = raw.get(*key).and_then(|v| v.as_bool()).unwrap_or(false);
        effective.insert(key.to_string(), json!(subscribed && on));
    }
    (subscribed, effective)
}

async fn get_enterprise_settings(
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
struct EnterpriseSettingsReq {
    subscribed: bool,
    #[serde(default)]
    features: serde_json::Map<String, Value>,
}

async fn put_enterprise_settings(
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
/// get_ai_status): any valid session — named, guest, or the
/// standalone owner mapping — may read it; it returns only the
/// effective booleans, never the raw settings behind them.
async fn get_enterprise_status(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    if session_user(&st, &headers)?.is_none()
        && !has_guest_session(&st, &headers)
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
const MIG_LINK_TTL_MS: i64 = 30 * 60 * 1000;
/// Post-connect transfer grace (design D3): two hours, held open
/// by heartbeats; past it the session expires for both sides.
const MIG_TRANSFER_TTL_MS: i64 = 2 * 60 * 60 * 1000;
/// A side counts as online while its last heartbeat is fresher
/// than this (design §4.4: 20 s heartbeat, 60 s lost threshold).
const MIG_PEER_LOST_MS: i64 = 60 * 1000;
/// Rendezvous window (design §4.5): at most this many delivered-
/// but-not-yet-acked chunks sit in server memory per session —
/// the bound is also the backpressure: the source's PUT waits
/// while the window is full.
const MIG_WINDOW: usize = 2;
/// Chunk payload cap (design §4.5: 4 MiB of raw bytes per chunk).
const MIG_CHUNK_MAX: usize = 4 * 1024 * 1024;
/// Wrong-secret tolerance before a session is voided (§7).
const MIG_SECRET_FAIL_MAX: u32 = 5;
/// Terminal sessions stay readable this long so both sides can
/// learn the outcome; then they are swept lazily.
const MIG_TOMBSTONE_MS: i64 = 10 * 60 * 1000;

struct MigRt {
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

struct MigHub {
    sessions: Mutex<HashMap<String, MigRt>>,
    /// One shared wakeup for all chunk waiters; a spurious wake
    /// just re-checks state, which is cheap at LAN scale.
    notify: tokio::sync::Notify,
}

fn mig_terminal(rt: &MigRt) -> bool {
    rt.finished_ms > 0
}

/// Lazy expiry (design §4.2/§4.4): an offered session past its
/// link TTL, or a live session past its transfer deadline, flips
/// to expired the next time anyone touches it.
fn mig_touch(rt: &mut MigRt, now: i64) {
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
fn mig_gate(st: &St) -> Result<(), (StatusCode, Json<Value>)> {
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
fn mig_require(rt: &MigRt, user_id: &str) -> Result<bool, (StatusCode, Json<Value>)> {
    if rt.source_id == user_id {
        return Ok(true);
    }
    if rt.target_id.as_deref() == Some(user_id) {
        return Ok(false);
    }
    Err(not_found())
}

fn mig_total_chunks(rt: &MigRt) -> u64 {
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
            total += b.get("chunks").and_then(|v| v.as_u64()).unwrap_or(0);
        }
    }
    total
}

/// The status payload both participants poll (design §4.3/§4.4):
/// state, peer liveness, the manifest and want list, and ack
/// progress — everything the two panels render from.
fn mig_view(rt: &MigRt, id: &str, user_id: &str, now: i64) -> Value {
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

async fn mig_create_session(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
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
struct MigConnectReq {
    secret: String,
}

async fn mig_connect(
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

async fn mig_status(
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

async fn mig_heartbeat(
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
struct MigManifestReq {
    manifest: Value,
}

async fn mig_manifest(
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
struct MigWantReq {
    hashes: Vec<String>,
}

async fn mig_want(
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
        total += b.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    }
    rt.want = Some(req.hashes);
    rt.want_total_bytes = total;
    rt.state = "transferring".to_string();
    rt.t_seen_ms = now;
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true, "want_total_bytes": total })))
}

async fn mig_put_chunk(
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

async fn mig_get_chunk(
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
struct MigAckReq {
    seq: u64,
}

async fn mig_ack(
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
struct MigFinishReq {
    outcome: String,
}

async fn mig_finish(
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

async fn get_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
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

async fn post_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let ts = qimu_core::auth::now_ms();
    let dest = st.data_dir.join("backups").join(format!("backup-{ts}"));
    let store = st.store.lock().unwrap();
    let files = store.backup_to(&dest).map_err(bad)?;
    let path_str = dest.display().to_string();
    let _ = store.set_setting("last_backup_ms", &ts.to_string());
    let _ = store.set_setting("last_backup_path", &path_str);
    let _ = store.set_setting("last_backup_files", &files.to_string());
    Ok(Json(json!({
        "ok": true,
        "host_name": machine_name(),
        "at_ms": ts,
        "path": path_str,
        "files": files,
    })))
}

// ---------------- folders ----------------

async fn folders(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // ?scope= limits the list to one sidebar tree (sidebar
    // isolation, user ruling 2026-11-24); without it the full
    // list is served and every row carries its scope.
    let list = match q.get("scope") {
        Some(scope) => store.list_folders_in(scope),
        None => store.list_folders(),
    };
    Ok(Json(json!({ "folders": list.map_err(bad)? })))
}

#[derive(Deserialize)]
struct FolderReq {
    name: String,
    parent_id: Option<String>,
    scope: Option<String>,
}

async fn create_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<FolderReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!(store
        .create_folder(
            &req.name,
            req.parent_id.as_deref(),
            req.scope.as_deref().unwrap_or("showroom"),
        )
        .map_err(bad)?)))
}

#[derive(Deserialize)]
struct RenameReq {
    name: String,
}

async fn rename_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.rename_folder(&id, &req.name).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct NoteReq {
    note: String,
}

async fn rename_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.rename_index(&id, &req.name).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/showroom/:id/rename — retitle a showroom row in
/// place (the std_title's double-click rename on the deck
/// pages). Mirrors rename_index: any signed-in user; the
/// row's own title field changes, nothing else follows.
async fn rename_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.rename_showroom(&id, &req.name).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/indexes/:id/note — set the index's note （备注）,
/// edited in place in the index detail page's backbar.
async fn set_index_note(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<NoteReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.set_index_note(&id, &req.note).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/folders/:id/note — set the folder's note （备注）,
/// edited in place on the content page's folder-flow header.
async fn set_folder_note(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<NoteReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.set_folder_note(&id, &req.note).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MoveFolderReq {
    parent_id: Option<String>,
    before_id: Option<String>,
}

/// POST /v1/folders/:id/move — sidebar drag-and-drop: reparent
/// the folder and/or insert it in front of `before_id` among its
/// new siblings (before_id null = last). The store refuses moves
/// into the folder's own subtree.
async fn move_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MoveFolderReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store
        .move_folder(&id, req.parent_id.as_deref(), req.before_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MoveUnitsReq {
    ids: Vec<String>,
    folder_id: Option<String>,
    before_id: Option<String>,
}

/// POST /v1/units/move — content-wall card drag-and-drop:
/// rehome a batch of units into `folder_id` (null = the
/// folder-less tail group) and seat it in front of `before_id`
/// there (null = last). Order persists in the store's
/// units.sort renumber (the folders' caliber).
async fn move_units(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<MoveUnitsReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store
        .move_units(&req.ids, req.folder_id.as_deref(), req.before_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MergePageReq {
    source_id: String,
}

/// POST /v1/units/:id/merge-page — card drag onto a card:
/// append the source single-page unit's page to this unit's
/// draft (born as a new draft when the working version is
/// published) and dissolve the source unit. The store runs
/// every guard (single split page, entity-backed target,
/// publish-pin) before any write.
async fn merge_unit_page(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergePageReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .merge_unit_page_into(&id, &req.source_id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

#[derive(Deserialize)]
struct PageMergePreviewReq {
    a_id: String,
    b_id: String,
}

#[derive(Deserialize)]
struct PageMergeReq {
    winner_id: String,
    loser_id: String,
}

#[derive(Deserialize)]
struct PageUnmergeReq {
    loser_id: String,
}

/// POST /v1/pages/merge-preview — the page-entity merge
/// confirmation's data (fingerprint dedup phase 2, design
/// §5.5): both sides, the recommended winner and the
/// live-pin guard's verdict. Read-only.
async fn page_merge_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageMergePreviewReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let preview = store
        .page_merge_preview(&req.a_id, &req.b_id)
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&preview).unwrap_or(Value::Null)))
}

/// POST /v1/pages/merge — merge two page entities into one
/// (design §5): the winner stays canonical, the loser
/// becomes its historical variant behind an alias, and all
/// stored references resolve to the winner without any
/// version row being rewritten. Capability posture mirrors
/// merge-page: "publish" on the group of every unit
/// containing either page. The store runs the remaining
/// guards (same page, live showroom pin) before any write.
async fn page_merge(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    {
        let store = st.store.lock().unwrap();
        let mut groups: Vec<String> = Vec::new();
        for pid in [&req.winner_id, &req.loser_id] {
            for g in store.page_container_groups(pid).map_err(bad)? {
                if !groups.contains(&g) {
                    groups.push(g);
                }
            }
        }
        for g in &groups {
            need_cap(&st, &user, g, "publish")?;
        }
    }
    let store = st.store.lock().unwrap();
    let rec = store
        .merge_pages(&req.winner_id, &req.loser_id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "page": rec })))
}

/// POST /v1/pages/unmerge — restore a merged-away page as
/// an independent entity (design §5.6, the merge's formal
/// inverse). Same capability posture as the merge.
async fn page_unmerge(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageUnmergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    {
        let store = st.store.lock().unwrap();
        let mut groups: Vec<String> = Vec::new();
        for g in store.page_container_groups(&req.loser_id).map_err(bad)? {
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        for g in &groups {
            need_cap(&st, &user, g, "publish")?;
        }
    }
    let store = st.store.lock().unwrap();
    let rec = store.undo_page_merge(&req.loser_id).map_err(bad)?;
    Ok(Json(json!({ "page": rec })))
}

/// GET /v1/pages/suspected-pairs — phase-3 suspected
/// near-duplicates (design §6). Hint only; nothing merges
/// from this list without the manual merge's own guards.
async fn page_suspected_pairs(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let pairs = store.suspected_duplicate_pairs().map_err(bad)?;
    Ok(Json(
        json!({ "pairs": serde_json::to_value(&pairs).unwrap_or(Value::Null) }),
    ))
}

/// GET /v1/pages/:id/variants — a page's historical
/// variants (design §5.5): pages merged into it, each
/// restorable via POST /v1/pages/unmerge.
async fn page_variants(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let winner = store
        .page_alias_target(&id)
        .map_err(bad)?
        .unwrap_or_else(|| id.clone());
    let variants = store.list_page_variants(&id).map_err(bad)?;
    Ok(Json(json!({
        "page_id": winner,
        "variants": serde_json::to_value(&variants).unwrap_or(Value::Null),
    })))
}

/// DELETE /v1/folders/:id — kept for compatibility; equivalent
/// to POST /v1/folders/:id/delete with mode "lift" (only the
/// folder goes away, its contents are lifted to the parent).
async fn delete_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Deleting a folder through the server removes the ORIGINAL
    // (user ruling 2026-11-25): admins only. Copies already
    // synced into a client's local library are not affected —
    // they live and die by the local face, which has no gate.
    if user.role != "super" && user.role != "dept_admin" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .delete_folder(&id, FolderDeleteMode::Lift, &user.id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct DeleteFolderReq {
    mode: String,
}

/// POST /v1/folders/:id/delete — the client's delete dialog
/// (user ruling 2026-11-24) always offers both shapes:
/// mode "lift" deletes only the folder (child folders, units
/// and indexes move up to the folder's parent); mode "trash"
/// deletes the folder subtree and moves every unit, index and
/// showroom item homed in it to the trash.
async fn delete_folder_mode(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<DeleteFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Same original-deletion gate as DELETE /v1/folders/:id
    // (user ruling 2026-11-25): removing a folder on the server
    // is an admin act in both modes; the per-object capability
    // checks below still apply on top for "trash".
    if user.role != "super" && user.role != "dept_admin" {
        return Err(forbidden());
    }
    let mode = match req.mode.as_str() {
        "lift" => FolderDeleteMode::Lift,
        "trash" => FolderDeleteMode::Trash,
        other => return Err(bad(format!("unknown delete mode: {other}"))),
    };
    if mode == FolderDeleteMode::Trash {
        // Whole-subtree trash is not a folder operation, it is a
        // bulk delete (audit round-2 N1): the caller must hold,
        // for every object in the subtree, the same right that
        // deleting it one by one would take — `manage` on the
        // object's group for units and indexes (the trash door's
        // own rule), and ownership-or-super for the showroom
        // items homed by those indexes.
        let (groups, item_owners) = {
            let store = st.store.lock().unwrap();
            let all = store.list_folders().map_err(bad)?;
            let mut subtree: Vec<String> = vec![id.clone()];
            let mut grew = true;
            while grew {
                grew = false;
                for f in &all {
                    if let Some(p) = f.parent_id.as_deref() {
                        if subtree.iter().any(|x| x.as_str() == p) && !subtree.contains(&f.id) {
                            subtree.push(f.id.clone());
                            grew = true;
                        }
                    }
                }
            }
            let in_subtree = |fid: &Option<String>| {
                fid.as_deref()
                    .map(|f| subtree.iter().any(|x| x.as_str() == f))
                    .unwrap_or(false)
            };
            let mut groups: Vec<String> = Vec::new();
            let mut index_ids: Vec<String> = Vec::new();
            for u in store.list_units(None).map_err(bad)? {
                if in_subtree(&u.folder_id) && !groups.contains(&u.group_id) {
                    groups.push(u.group_id.clone());
                }
            }
            for x in store.list_indexes(None).map_err(bad)? {
                if in_subtree(&x.folder_id) {
                    index_ids.push(x.id.clone());
                    if !groups.contains(&x.group_id) {
                        groups.push(x.group_id.clone());
                    }
                }
            }
            let mut owners: Vec<String> = Vec::new();
            for item in store.list_showroom(None).map_err(bad)? {
                if item
                    .source_index_id
                    .as_deref()
                    .map(|sid| index_ids.iter().any(|x| x.as_str() == sid))
                    .unwrap_or(false)
                {
                    owners.push(item.submitted_by.clone());
                }
            }
            (groups, owners)
        };
        for gid in &groups {
            need_cap(&st, &user, gid, "manage")?;
        }
        if user.role != "super" && item_owners.iter().any(|o| o != &user.id) {
            return Err(forbidden());
        }
    }
    let store = st.store.lock().unwrap();
    store.delete_folder(&id, mode, &user.id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct FolderColorReq {
    color: Option<String>,
}

/// POST /v1/folders/:id/color — set or clear (color: null) the
/// folder's sidebar color from the client's preset palette.
async fn set_folder_color(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<FolderColorReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store
        .set_folder_color(&id, req.color.as_deref())
        .map_err(bad)?;
    let folder = store
        .list_folders()
        .map_err(bad)?
        .into_iter()
        .find(|f| f.id == id);
    Ok(Json(json!(folder)))
}

#[derive(Deserialize)]
struct MainIndexReq {
    index_id: Option<String>,
}

/// Designate the folder's main index (主索引, spec §3.10). The index
/// must live in this folder; pass index_id=null to clear.
async fn set_folder_main_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MainIndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if let Some(xid) = req.index_id.as_deref() {
        let idx = store.get_index(xid).map_err(bad)?;
        if idx.folder_id.as_deref() != Some(id.as_str()) {
            return Err(bad("主索引必须属于该文件夹".to_string()));
        }
        // The caller must be able to see the index they are
        // designating (audit M2): without this the endpoint is an
        // existence oracle for indexes in invisible groups.
        if !store.can_see_group(&user, &idx.group_id).map_err(bad)? {
            return Err(not_found());
        }
    }
    store
        .set_folder_main_index(&id, req.index_id.as_deref())
        .map_err(bad)?;
    let folder = store
        .list_folders()
        .map_err(bad)?
        .into_iter()
        .find(|f| f.id == id);
    Ok(Json(json!(folder)))
}

// ---------------- content library ----------------

fn unit_json(st: &St, unit: &UnitRec, with_versions: bool) -> Value {
    let store = st.store.lock().unwrap();
    let mut rends = Vec::new();
    if let Ok(list) = store.list_renditions(&unit.id) {
        for r in list {
            let (working, versions, line_order) = if with_versions {
                let all = store.list_versions(&r.id).unwrap_or_default();
                // The unnumbered working draft leaves the
                // version list and rides its own field: the
                // history line is numbered versions only.
                let working = all.iter().find(|v| v.status == "working").cloned();
                let line_order: Vec<String> = store
                    .version_line_order(&r.id)
                    .unwrap_or_default()
                    .iter()
                    .map(|v| v.id.clone())
                    .collect();
                let versions: Vec<_> =
                    all.into_iter().filter(|v| v.status != "working").collect();
                (working, versions, line_order)
            } else {
                (None, vec![], vec![])
            };
            let latest = store.latest_version(&r.id).ok().flatten();
            let use_sel = store.get_use_sel(&unit.id, &r.id).ok().flatten();
            rends.push(json!({
                "rendition": r,
                "latest": latest,
                "versions": versions,
                "working": working,
                "line_order": line_order,
                "use_sel": use_sel,
            }));
        }
    }
    // Badges and mounts are detail-page data: computing them
    // per row would tax every list surface, so list rows
    // (with_versions = false) carry empty arrays.
    let status_badges: Vec<Value> = if with_versions {
        store
            .unit_status_badges(&unit.id)
            .unwrap_or_default()
            .into_iter()
            .map(|(kind, text)| json!({ "kind": kind, "text": text }))
            .collect()
    } else {
        vec![]
    };
    let lang_mounts = if with_versions {
        store.list_lang_mounts(&unit.id).unwrap_or_default()
    } else {
        vec![]
    };
    json!({
        "unit": unit,
        "renditions": rends,
        "status_badges": status_badges,
        "lang_mounts": lang_mounts,
    })
}

async fn list_units(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let units = {
        let store = st.store.lock().unwrap();
        store.list_units(visible.as_ref()).map_err(bad)?
    };
    let out: Vec<Value> = units.iter().map(|u| unit_json(&st, u, false)).collect();
    Ok(Json(json!({ "units": out })))
}

/// Cap on the #101 「内嵌内容块」 child list (D4): a block whose
/// latest version embeds more blocks than this is pathological;
/// the zone is a card grid, not a listing surface.
const EMBEDDED_CHILDREN_LIMIT: usize = 100;

/// Attach the `children` array to a unit detail payload (D4): the
/// units embedded in this one, shaped exactly like list rows
/// (`unit_json` without versions) so the client's kids zone can
/// render them as standard cards; each child in turn carries its
/// own embedded units as minimal `{unit}` rows — the zone only
/// counts those for its 「内含 N 个子块」 badge. No embedding →
/// empty array (the client renders no zone), never an error: a
/// failure to compute containment must not take the detail down.
fn attach_children(st: &St, payload: &mut Value, unit: &UnitRec, visible: Option<&std::collections::HashSet<String>>) {
    let kids = {
        let store = st.store.lock().unwrap();
        store
            .embedded_children(&unit.id, visible, EMBEDDED_CHILDREN_LIMIT)
            .unwrap_or_default()
    };
    let rows: Vec<Value> = kids
        .iter()
        .map(|kid| {
            let mut row = unit_json(st, &kid.unit, false);
            if let Some(obj) = row.as_object_mut() {
                obj.insert(
                    "children".into(),
                    Value::Array(
                        kid.grandchildren
                            .iter()
                            .map(|g| json!({ "unit": g }))
                            .collect(),
                    ),
                );
            }
            row
        })
        .collect();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("children".into(), Value::Array(rows));
    }
}

async fn get_unit(State(st): State<St>, headers: HeaderMap, Path(id): Path<String>) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    if !{
        let store = st.store.lock().unwrap();
        store.unit_access(&user, &unit).map_err(bad)?
    } {
        return Err(not_found());
    }
    let visible = visible_set(&st, &user)?;
    let mut payload = unit_json(&st, &unit, true);
    attach_children(&st, &mut payload, &unit, visible.as_ref());
    Ok(Json(payload))
}

#[derive(Deserialize)]
struct UnitReq {
    name: String,
    folder_id: Option<String>,
    group_id: String,
    maintainer: Option<String>,
    lead_lang: Option<String>,
    description: Option<String>,
}

async fn create_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<UnitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let u = store
        .create_unit(
            &req.name,
            req.folder_id.as_deref(),
            &req.group_id,
            req.maintainer.as_deref().unwrap_or(&user.display_name),
            req.lead_lang.as_deref().unwrap_or("zh"),
            req.description.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    Ok(Json(json!(u)))
}

#[derive(Deserialize)]
struct PatchUnitReq {
    name: Option<String>,
    folder_id: Option<Option<String>>,
    maintainer: Option<String>,
    description: Option<String>,
}

async fn patch_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PatchUnitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let u = store
        .update_unit(
            &id,
            req.name.as_deref(),
            req.folder_id.as_ref().map(|o| o.as_deref()),
            req.maintainer.as_deref(),
            req.description.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(json!(u)))
}

#[derive(Deserialize)]
struct ImportBlock {
    name: String,
    pages: Vec<usize>,
    form: Option<String>,
    lang: Option<String>,
}

#[derive(Deserialize)]
struct ImportReq {
    filename: String,
    data_base64: String,
    folder_id: Option<String>,
    group_id: String,
    blocks: Option<Vec<ImportBlock>>,
}

#[derive(Deserialize)]
struct ProposeReq {
    data_base64: String,
}

/// Propose content blocks for an import (§5.8 step 1). Nothing is
/// stored; the importer confirms or adjusts the proposal.
async fn import_propose(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProposeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Capability gate (audit M8): proposing parses a whole
    // package in memory, so it takes the same publish standing
    // the import itself will — any group the caller may publish
    // to (or an admin role) is enough at this no-target stage.
    if user.role == "member" {
        let store = st.store.lock().unwrap();
        let mut may_publish = false;
        for g in store.list_groups().map_err(bad)? {
            let caps = store.capabilities(&user, &g.id).map_err(bad)?;
            if caps.contains("publish") || caps.contains("manage") {
                may_publish = true;
                break;
            }
        }
        if !may_publish {
            return Err(forbidden());
        }
    }
    let bytes = b64d(&req.data_base64)?;
    let pkg = Package::load(&bytes).map_err(bad)?;
    let report = qimu_core::propose::propose_blocks(&pkg).map_err(bad)?;
    Ok(Json(serde_json::to_value(&report).unwrap_or_default()))
}

/// Import (§5.8 + §3.1): the deck is split, reassembled and verified
/// page-by-page BEFORE anything is committed; a failed check imports
/// nothing. Each block becomes one content unit with one rendition and
/// version 1.0.0; the original whole file is never archived.
async fn import_deck(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ImportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    // The orchestration lives in core (Store::import_blocks) since
    // local-first P1: the desktop client's in-process local library
    // runs the identical split / verify / commit sequence, so it
    // exists exactly once. This handler keeps the auth, capability
    // and transport shape it always had.
    let blocks = req.blocks.map(|bs| {
        bs.into_iter()
            .map(|b| qimu_core::import::ImportBlockSpec {
                name: b.name,
                pages: b.pages,
                form: b.form,
                lang: b.lang,
            })
            .collect()
    });
    let store = st.store.lock().unwrap();
    let outcome = store
        .import_blocks(
            &req.filename,
            &bytes,
            req.folder_id.as_deref(),
            &req.group_id,
            &user.display_name,
            blocks,
        )
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "slide_count": outcome.slide_count,
        "fingerprints_match": outcome.fingerprints_match,
        "units": outcome.units,
    })))
}

#[derive(Deserialize)]
struct PublishReq {
    form: Option<String>,
    lang: Option<String>,
    data_base64: String,
    bump: Option<String>, // major | minor | patch
    note: Option<String>,
    status: Option<String>, // normal | draft
    new_revision: Option<bool>,
}

/// Publish a new version of a unit's rendition (clipboard publish and the
/// external-editor loop both land here). The version number is a
/// three-way click increment (§3.5); the new version becomes the latest
/// automatically — there is no manual "set as latest".
async fn publish(
    State(st): State<St>,
    headers: HeaderMap,
    Path(unit_id): Path<String>,
    Json(req): Json<PublishReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&unit_id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let frag = b64d(&req.data_base64)?;
    // sanity: it must be a valid PPTX fragment
    Package::load(&frag).map_err(bad)?;
    let store = st.store.lock().unwrap();
    let basis = if req.new_revision.unwrap_or(false) {
        store.bump_unit_revision(&unit_id).map_err(bad)?
    } else {
        unit.current_revision
    };
    let rend = store
        .get_or_create_rendition(
            &unit_id,
            req.form.as_deref().unwrap_or("标准"),
            req.lang.as_deref().unwrap_or("zh"),
        )
        .map_err(bad)?;
    let latest = store.latest_version(&rend.id).map_err(bad)?;
    let inc = match req.bump.as_deref() {
        Some("major") => Increment::Major,
        Some("patch") => Increment::Patch,
        _ => Increment::Minor,
    };
    let next = match latest {
        Some(v) => SemVer::parse(&v.semver).map_err(bad)?.bumped(inc),
        None => SemVer::new(1, 0, 0),
    };
    // Version status is a closed vocabulary (audit L2).
    let status = req.status.as_deref().unwrap_or("normal");
    if !matches!(status, "normal" | "draft") {
        return Err(bad(format!("未知的版本状态：{status}")));
    }
    let ver = store
        .insert_version(
            &rend.id,
            next,
            basis,
            &user.display_name,
            req.note.as_deref().unwrap_or(""),
            &frag,
            status,
        )
        .map_err(bad)?;
    Ok(Json(json!(ver)))
}

async fn recall_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.set_version_status(&id, "recalled").map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PublishDraftReq {
    note: Option<String>,
    bump: Option<String>,
}

/// POST /v1/versions/:id/publish-draft — publish a numbered
/// draft above the current normal head using the selected segment.
async fn publish_draft_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<PublishDraftReq>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    if ver.status != "draft" {
        return Err(bad("只有草稿版本可以发布".to_string()));
    }
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let (note, bump) = body
        .map(|Json(req)| (req.note, req.bump))
        .unwrap_or((None, None));
    let note = note.filter(|n| !n.trim().is_empty());
    let store = st.store.lock().unwrap();
    let ver = store
        .publish_draft(&id, note.as_deref(), &user.display_name, bump.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

/// Resolve a version's owning unit (for capability checks).
fn version_unit(
    store: &qimu_core::store::Store,
    version_id: &str,
) -> Result<qimu_core::store::UnitRec, (StatusCode, Json<Value>)> {
    let ver = store.get_version(version_id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    store.get_unit(&rend.unit_id).map_err(bad)
}

#[derive(Deserialize)]
struct PublishNoteReq {
    note: Option<String>,
    bump: Option<String>,
}

/// POST /v1/renditions/:id/seed-working — birth (or fetch) the
/// rendition's unnumbered working draft (publish governance).
async fn seed_working(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let rend = store.get_rendition(&id).map_err(|_| not_found())?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .seed_working_draft(&id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

/// POST /v1/versions/:id/publish-working — publish the
/// unnumbered working draft with the selected version segment.
async fn publish_working(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<PublishNoteReq>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let (note, bump) = body
        .map(|Json(req)| (req.note, req.bump))
        .unwrap_or((None, None));
    let note = note.unwrap_or_default();
    let store = st.store.lock().unwrap();
    let ver = store
        .publish_working_draft(&id, &note, &user.display_name, bump.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

#[derive(Deserialize)]
struct InsertAtReq {
    base_version_id: String,
}

/// POST /v1/versions/:id/insert-at — 定号插入： number the
/// working draft into the line right after the base version,
/// cascade-shifting newer numbers (each shift is ledgered).
async fn insert_working_at(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<InsertAtReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let (ver, shifts) = store
        .insert_working_at(&id, &req.base_version_id, &user.display_name)
        .map_err(bad)?;
    let shifts: Vec<Value> = shifts
        .iter()
        .map(|(from, to)| json!({ "from": from, "to": to }))
        .collect();
    Ok(Json(json!({ "version": ver, "shifts": shifts })))
}

#[derive(Deserialize)]
struct RenumberReq {
    semver: String,
}

/// POST /v1/versions/:id/renumber — super-admin manual
/// renumber, ledgered （版本身份不变，编号变更留痕）.
async fn renumber_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenumberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let semver = SemVer::parse(&req.semver).map_err(bad)?;
    let store = st.store.lock().unwrap();
    store
        .renumber_version_recorded(&id, semver, &user.display_name, "超级管理员手动改号")
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RejectReq {
    reason: String,
}

/// POST /v1/versions/:id/reject — mark a version not-passed
/// （未通过） with its reason. The state is written by the
/// review flow; #101 only renders it.
async fn reject_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RejectReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .reject_version(&id, &req.reason, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/versions/:id/restore — undo a not-passed mark.
async fn restore_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.restore_version(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct UseSelReq {
    rendition_id: String,
    version_id: Option<String>,
}

/// POST /v1/units/:id/use-sel — set (or clear, with no
/// version_id) the rendition line's version-use marker.
async fn set_use_sel(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UseSelReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .set_use_sel(&id, &req.rendition_id, req.version_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct LangMountReq {
    version_id: String,
    lang: String,
    state: String,
}

/// POST /v1/units/:id/lang-mount — record an explicit history
/// language mount state for one version.
async fn set_lang_mount(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LangMountReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .set_lang_mount(&id, &req.version_id, &req.lang, &req.state)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct LineOrderReq {
    rendition_id: String,
    version_ids: Vec<String>,
}

/// POST /v1/units/:id/line-order — reorder the rendition line and
/// reassign its version numbers to match the new positions.
async fn set_line_order(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LineOrderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let rendition = store.get_rendition(&req.rendition_id).map_err(bad)?;
    if rendition.unit_id != id {
        return Err(bad("版本线不属于当前内容块"));
    }
    let shifts = store
        .reorder_versions_recorded(&req.rendition_id, &req.version_ids, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "shifts": shifts
            .into_iter()
            .map(|(id, from, to)| json!({ "id": id, "from": from, "to": to }))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct ReorderPagesReq {
    page_ids: Vec<String>,
}

/// POST /v1/versions/:id/reorder-pages — the #101 wall's drag
/// reorder, governed (core `Store::reorder_version_pages`):
/// drafts and the unnumbered working draft reorder in place;
/// a PUBLISHED version's drag seeds the working draft and
/// lands the order there — published history is never
/// rewritten, the drag's result is a new (unnumbered) version.
/// The response's version is the one that now holds the order.
/// Same capability shape as publish-draft / scripts.
async fn reorder_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReorderPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .reorder_version_pages(&id, &req.page_ids, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

async fn delete_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "manage")?;
    let store = st.store.lock().unwrap();
    store.delete_version(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn version_fragment(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (ver, group_id, unit_id) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        (ver, unit.group_id, unit.id)
    };
    if !version_read_allowed(&st, &headers, &auth_res, &id, &group_id, &unit_id)? {
        return Err(match auth_res {
            Ok(_) => not_found(),
            Err(e) => e,
        });
    }
    let store = st.store.lock().unwrap();
    let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
    Ok(Json(json!({ "version": ver, "data_base64": b64e(&bytes) })))
}

/// Resolve the deckcraft-cli binary: $QIMU_DECKCRAFT_CLI, then a
/// deckcraft-cli sitting next to this server executable, then PATH.
/// Shared by the thumbnail renderer and the PDF exporter (Q21).
fn deckcraft_cli_bin() -> String {
    std::env::var("QIMU_DECKCRAFT_CLI")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let name = format!("deckcraft-cli{}", std::env::consts::EXE_SUFFIX);
            std::env::current_exe()
                .ok()
                .map(|exe| exe.with_file_name(name))
                .filter(|p| p.exists())
                .map(|p| p.display().to_string())
        })
        .unwrap_or_else(|| "deckcraft-cli".to_string())
}

/// Render a fragment PPTX with DeckCraft. Each request gets its own work
/// directory on the cache filesystem, and only complete PNGs are published.
fn render_thumbs_deckcraft(cache_dir: &std::path::Path, frag: &[u8]) -> Result<(), String> {
    let bin = deckcraft_cli_bin();
    std::fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    let work = tempfile::tempdir_in(cache_dir).map_err(|e| e.to_string())?;
    let pptx = work.path().join("frag.pptx");
    std::fs::write(&pptx, frag).map_err(|e| e.to_string())?;
    let outdir = work.path().join("rendered");
    let out = std::process::Command::new(&bin)
        .arg("render")
        .arg(&pptx)
        .arg("--all")
        .arg(&outdir)
        .args(["--scale", "0.75"])
        .output()
        .map_err(|e| format!("启动 deckcraft-cli 失败（{bin}）: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "deckcraft-cli 渲染失败: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }

    let mut pages = Vec::new();
    for entry in
        std::fs::read_dir(&outdir).map_err(|e| format!("读取 DeckCraft 渲染结果失败: {e}"))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if let Some(number) = name
            .to_str()
            .and_then(|s| s.strip_prefix("slide-"))
            .and_then(|s| s.strip_suffix(".png"))
            .and_then(|s| s.parse::<u32>().ok())
        {
            pages.push((number, entry.path()));
        }
    }
    if pages.is_empty() {
        return Err("DeckCraft 渲染未产出任何页面".into());
    }

    pages.sort_by_key(|(number, _)| *number);
    for (page, (_, rendered)) in pages.into_iter().enumerate() {
        let cached = cache_dir.join(format!("{page}.png"));
        if !cached.exists() {
            if let Err(error) = std::fs::rename(rendered, &cached) {
                // Another render may have published this page already.
                if !cached.exists() {
                    return Err(error.to_string());
                }
            }
        }
    }
    Ok(())
}

/// GET /v1/versions/:id/thumb/:page — DeckCraft PNG, returned as base64.
/// Use a fresh cache namespace because older DeckCraft caches can contain
/// thumbnails produced by the legacy LibreOffice fallback.
async fn version_thumb(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, page)): Path<(String, usize)>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (root, ver) = {
        let (ver, group_id, unit_id) = {
            let store = st.store.lock().unwrap();
            let ver = store.get_version(&id).map_err(|_| not_found())?;
            let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
            let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
            (ver, unit.group_id, unit.id)
        };
        if !version_read_allowed(&st, &headers, &auth_res, &id, &group_id, &unit_id)? {
            return Err(match auth_res {
                Ok(_) => not_found(),
                Err(e) => e,
            });
        }
        let store = st.store.lock().unwrap();
        (store.root().to_path_buf(), ver)
    };
    // Thumbnail cache key (line ⑤, matching the client's
    // local_render): the PAGE ENTITY id, not the version id — one
    // render per page per library, shared by every version that
    // references the page. A page entity is a single-page package,
    // so its cache holds exactly one image (`0.png`) and a miss
    // renders just that page's package. Versions whose pages
    // carry no entity id keep the version-keyed whole-fragment
    // render below.
    let page_id = ver
        .pages
        .get(page)
        .map(|p| p.id.clone())
        .filter(|s| !s.is_empty());
    let (cache_dir, cache_file, render_bytes) = match page_id {
        Some(pid) => {
            let cache_dir = root.join("thumbs").join("deckcraft-v2").join(&pid);
            let cache_file = cache_dir.join("0.png");
            let render_bytes = if cache_file.exists() {
                Vec::new()
            } else {
                let store = st.store.lock().unwrap();
                store
                    .version_page_package(&ver, page)
                    .and_then(|p| p.to_bytes().map_err(|e| e.to_string()))
                    .map_err(|_| not_found())?
            };
            (cache_dir, cache_file, render_bytes)
        }
        None => {
            let cache_dir = root.join("thumbs").join("deckcraft-v2").join(&id);
            let cache_file = cache_dir.join(format!("{page}.png"));
            let render_bytes = if cache_file.exists() {
                Vec::new()
            } else {
                let store = st.store.lock().unwrap();
                store.version_fragment_bytes(&ver).map_err(bad)?
            };
            (cache_dir, cache_file, render_bytes)
        }
    };
    if !cache_file.exists() {
        tokio::task::spawn_blocking(move || render_thumbs_deckcraft(&cache_dir, &render_bytes))
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?;
    }
    let bytes = std::fs::read(&cache_file).map_err(|_| not_found())?;
    Ok(Json(json!({ "page": page, "image_base64": b64e(&bytes) })))
}

#[derive(Deserialize)]
struct VerTagReq {
    dim: String,
    value: String,
    strength: Option<String>,
}

#[derive(Deserialize)]
struct PageBindingReq {
    from_version_id: String,
    from_slot: i64,
    to_version_id: String,
    to_slot: i64,
    kind: Option<String>,
}

async fn list_page_bindings(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let unit = store.get_unit(&id).map_err(|_| not_found())?;
    if !store.unit_access(&user, &unit).map_err(bad)? {
        return Err(not_found());
    }
    let bindings = store.list_page_bindings(&id).map_err(bad)?;
    Ok(Json(json!({ "bindings": bindings })))
}

async fn add_page_binding(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PageBindingReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let b = store
        .add_page_binding(
            &id,
            &req.from_version_id,
            req.from_slot,
            &req.to_version_id,
            req.to_slot,
            req.kind.as_deref().unwrap_or("manual"),
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!(b)))
}

async fn delete_page_binding(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, bid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.delete_page_binding(&id, &bid).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (v, group_id, unit_id) = {
        let store = st.store.lock().unwrap();
        let v = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&v.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        (v, unit.group_id, unit.id)
    };
    if !version_read_allowed(&st, &headers, &auth_res, &id, &group_id, &unit_id)? {
        return Err(match auth_res {
            Ok(_) => not_found(),
            Err(e) => e,
        });
    }
    Ok(Json(json!({ "version": v })))
}

#[derive(Deserialize)]
struct ScriptsReq {
    scripts: Vec<String>,
}

/// Edit a version's per-page speaker scripts. Never bumps the version
/// (§3.16); requires publish capability on the unit's group.
async fn put_version_scripts(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ScriptsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let v = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&v.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.set_version_scripts(&id, &req.scripts).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn add_version_tag(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<VerTagReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Tag writes take publish standing on the version's group
    // (audit M6) — tags steer search and recommendation, they
    // are not free graffiti on other groups' versions.
    let unit = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let t = store
        .add_version_tag(
            &id,
            &req.dim,
            &req.value,
            req.strength.as_deref().unwrap_or("fits"),
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!(t)))
}

async fn list_version_tags(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Tag reads take visibility of the version's group (audit
    // M6), the same bar as reading the version itself.
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    if !store.can_see_group(&user, &unit.group_id).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(
        json!({ "tags": store.list_version_tags(&id).map_err(bad)? }),
    ))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(st): State<St>,
    headers: HeaderMap,
    Query(qp): Query<SearchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    let hits = store.search(&qp.q, visible.as_ref()).map_err(bad)?;
    let out: Vec<Value> = hits
        .iter()
        .map(|(u, v)| json!({ "unit": u, "version": v }))
        .collect();
    Ok(Json(json!({ "hits": out })))
}

// ---------------- indexes ----------------

async fn list_indexes(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!({
        "indexes": store.list_indexes(visible.as_ref()).map_err(bad)?
    })))
}

#[derive(Deserialize)]
struct EntryReq {
    unit_id: String,
    rendition_id: String,
}

#[derive(Deserialize)]
struct IndexReq {
    name: String,
    folder_id: Option<String>,
    group_id: String,
    scope: Option<String>,
    entries: Vec<EntryReq>,
}

fn entry_req_to_entry(e: &EntryReq) -> IndexEntry {
    IndexEntry {
        unit_id: Id(e.unit_id.clone()),
        rendition_id: Id(e.rendition_id.clone()),
        policy: EntryPolicy::FollowLatest,
        locked_semver: None,
        excerpt_slots: None,
    }
}

async fn create_index(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<IndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let entries: Vec<IndexEntry> = req.entries.iter().map(entry_req_to_entry).collect();
    // Referenced content must be visible to the caller (audit
    // H4): publish standing on the target group does not license
    // embedding another group's private blocks.
    validate_entries_visible(&st, &user, &entries)?;
    let store = st.store.lock().unwrap();
    let idx = store
        .create_index(
            &req.name,
            req.folder_id.as_deref(),
            &req.group_id,
            &user.display_name,
            req.scope.as_deref().unwrap_or("company"),
            entries,
        )
        .map_err(bad)?;
    Ok(Json(json!(idx)))
}

#[derive(Deserialize)]
struct BranchQuery {
    branch: Option<String>,
}

fn resolved_entries(st: &St, commit: &CommitRec) -> Vec<Value> {
    resolved_entries_for(st, &commit.entries)
}

fn resolved_entries_for(st: &St, entries: &[IndexEntry]) -> Vec<Value> {
    resolved_entries_impl(st, entries, None)
}

/// The showroom face of a commit's entries: the item's publish
/// pins win over follow-latest, so what displays is the formal
/// version the push confirmed — never a later drift of the
/// source index's blocks. The index-layer faces keep using
/// `resolved_entries` / `resolved_entries_for` and follow as
/// before.
fn resolved_entries_showroom(st: &St, item: &ShowroomRec, commit: &CommitRec) -> Vec<Value> {
    let pins = {
        let store = st.store.lock().unwrap();
        store.showroom_pins(&item.id).unwrap_or_default()
    };
    resolved_entries_impl(st, &commit.entries, Some(&pins))
}

fn resolved_entries_impl(st: &St, entries: &[IndexEntry], pins: Option<&[String]>) -> Vec<Value> {
    let store = st.store.lock().unwrap();
    entries
        .iter()
        .enumerate()
        .map(|(pos, e)| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = match pins {
                Some(p) => store
                    .resolve_showroom_entry(e, p.get(pos).map(|s| s.as_str()))
                    .ok()
                    .flatten(),
                None => store.resolve_entry_version(e).ok().flatten(),
            };
            let locked_id = match &e.policy {
                EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            json!({
                "entry": e,
                "unit_name": unit.map(|u| u.name),
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

fn showroom_commit(st: &St, item: &ShowroomRec) -> Option<CommitRec> {
    let store = st.store.lock().unwrap();
    let commit_id = match &item.commit_id {
        Some(id) => Some(id.clone()),
        None => item
            .source_index_id
            .as_ref()
            .and_then(|id| store.branch_head(id, "main").ok().flatten()),
    }?;
    store.get_commit(&commit_id).ok()
}

fn latest_published_tag(
    store: &Store,
    index_id: &str,
    branch: &str,
) -> SResult<Option<IndexTagRec>> {
    let mut tags = store
        .list_tags(index_id)?
        .into_iter()
        .filter(|tag| tag.branch == branch)
        .collect::<Vec<_>>();
    tags.sort_by(|a, b| {
        SemVer::parse(&b.name)
            .ok()
            .cmp(&SemVer::parse(&a.name).ok())
    });
    Ok(tags.into_iter().next())
}

async fn get_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    let (index, branches, tags, head, guest_item) = match auth(&st, &headers) {
        Ok(user) => {
            let store = st.store.lock().unwrap();
            let index = store.get_index(&id).map_err(|_| not_found())?;
            if !store.index_access(&user, &index).map_err(bad)? {
                return Err(not_found());
            }
            let branches = store.list_branches(&id).map_err(bad)?;
            let tags = store.list_tags(&id).map_err(bad)?;
            let head = match store.branch_head(&id, &branch).map_err(bad)? {
                Some(cid) => Some(store.get_commit(&cid).map_err(bad)?),
                None => None,
            };
            (index, branches, tags, head, None)
        }
        Err(e) => {
            // Guest entry funnel (org-model G2): a guest session
            // may resolve an index only as the source chain of a
            // live org_public showroom item, and only at the item's
            // pinned commit — branches, tags and the moving head
            // stay named-session territory. This is what lets
            // anonymous plaza cards resolve covers and pages.
            if !has_guest_session(&st, &headers) {
                return Err(e);
            }
            let store = st.store.lock().unwrap();
            let item = store
                .guest_source_item(&id)
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            let index = store.get_index(&id).map_err(|_| not_found())?;
            let head = store.guest_item_commit(&item).map_err(bad)?;
            (index, Vec::new(), Vec::new(), head, Some(item))
        }
    };
    // A guest resolves the index only as a showroom item's
    // source chain, so the guest face resolves with the item's
    // publish pins; named sessions keep the index-layer face.
    let entries = match (&head, &guest_item) {
        (Some(c), Some(item)) => Some(resolved_entries_showroom(&st, item, c)),
        (Some(c), None) => Some(resolved_entries(&st, c)),
        _ => None,
    };
    Ok(Json(json!({
        "index": index,
        "branches": branches,
        "tags": tags,
        "head": head,
        "resolved_entries": entries,
    })))
}

async fn index_push_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    if branch != "main" {
        return Err(bad("只能推送主分支的发布版本"));
    }
    let store = st.store.lock().unwrap();
    let index = store.get_index(&id).map_err(|_| not_found())?;
    if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
        return Err(not_found());
    }
    let published = latest_published_tag(&store, &id, &branch).map_err(bad)?;
    let current = published
        .as_ref()
        .and_then(|tag| store.get_commit(&tag.commit_id).ok());
    let previous = store
        .list_showroom(Some("live"))
        .map_err(bad)?
        .into_iter()
        .find(|item| item.source_index_id.as_deref() == Some(id.as_str()));
    drop(store);
    let current_entries = current
        .as_ref()
        .map(|commit| resolved_entries(&st, commit))
        .unwrap_or_default();
    let previous_entries = previous
        .as_ref()
        .and_then(|item| {
            showroom_commit(&st, item).map(|commit| resolved_entries_showroom(&st, item, &commit))
        })
        .unwrap_or_default();
    Ok(Json(json!({
        "published_version": published.as_ref().map(|tag| tag.name.clone()),
        "published_tag_id": published.as_ref().map(|tag| tag.id.clone()),
        "current_entries": current_entries,
        "previous_entries": previous_entries,
    })))
}

async fn list_commits(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    let store = st.store.lock().unwrap();
    // Commit history takes the same visibility bar as the index
    // itself (audit M5) — entries, authors and messages of an
    // invisible group's index do not leak through this door.
    let index = store.get_index(&id).map_err(|_| not_found())?;
    if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(json!({
        "commits": store.list_commits(&id, &branch).map_err(bad)?
    })))
}

#[derive(Deserialize)]
struct CommitReq {
    branch: Option<String>,
    message: String,
    entries: Vec<IndexEntry>,
}

async fn post_commit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<CommitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    // Same reference rule as create_index (audit H4).
    validate_entries_visible(&st, &user, &req.entries)?;
    let store = st.store.lock().unwrap();
    let c = store
        .create_commit(
            &id,
            req.branch.as_deref().unwrap_or("main"),
            &user.display_name,
            &req.message,
            req.entries,
        )
        .map_err(bad)?;
    Ok(Json(json!(c)))
}

#[derive(Deserialize)]
struct BranchReq {
    name: String,
    from: Option<String>,
}

async fn create_branch(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<BranchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .create_branch(&id, &req.name, req.from.as_deref().unwrap_or("main"))
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MergeReq {
    from: String,
    into: Option<String>,
    resolutions: Option<std::collections::HashMap<String, String>>,
}

async fn merge_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let p = store
        .preview_merge(&id, &req.from, req.into.as_deref().unwrap_or("main"))
        .map_err(bad)?;
    Ok(Json(json!(p)))
}

async fn merge_execute(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let resolutions = req.resolutions.unwrap_or_default();
    let c = store
        .execute_merge(
            &id,
            &req.from,
            req.into.as_deref().unwrap_or("main"),
            &user.display_name,
            &resolutions,
        )
        .map_err(bad)?;
    Ok(Json(json!({ "commit": c })))
}

#[derive(Deserialize)]
struct TagReq {
    branch: Option<String>,
    name: String,
}

async fn create_tag(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TagReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let t = store
        .create_tag(&id, req.branch.as_deref().unwrap_or("main"), &req.name)
        .map_err(bad)?;
    Ok(Json(json!(t)))
}

#[derive(Deserialize)]
struct LifecycleReq {
    lifecycle: String,
}

async fn set_lifecycle(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LifecycleReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "manage")?;
    let store = st.store.lock().unwrap();
    store
        .set_index_lifecycle(&id, &req.lifecycle)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct IndexGraphQuery {
    index_id: Option<String>,
}

async fn index_graphs(
    State(st): State<St>,
    headers: HeaderMap,
    Query(query): Query<IndexGraphQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    let mut graphs = std::collections::BTreeMap::new();
    if let Some(id) = query.index_id {
        let index = store.get_index(&id).map_err(|_| not_found())?;
        if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
        graphs.insert(id.clone(), store.index_graph(&id).map_err(bad)?);
    } else {
        for index in store.list_indexes(visible.as_ref()).map_err(bad)? {
            let graph = store.index_graph(&index.id).map_err(bad)?;
            graphs.insert(index.id, graph);
        }
    }
    Ok(Json(json!({ "graphs": graphs })))
}

#[derive(Deserialize)]
struct MoveIndexReq {
    folder_id: Option<String>,
}

async fn move_index_to_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MoveIndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = st
        .store
        .lock()
        .unwrap()
        .get_index(&id)
        .map_err(|_| not_found())?;
    need_cap(&st, &user, &index.group_id, "manage")?;
    st.store
        .lock()
        .unwrap()
        .move_index_to_folder(&id, req.folder_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct EnglishIndexReq {
    branch: String,
    name: String,
}

async fn create_english_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<EnglishIndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = st
        .store
        .lock()
        .unwrap()
        .get_index(&id)
        .map_err(|_| not_found())?;
    need_cap(&st, &user, &index.group_id, "publish")?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(bad("请输入英文版索引名称"));
    }
    // The derivation lives in core (Store::derive_english_index)
    // since local-first P1: the desktop client's in-process local
    // library runs the identical English-version selection, so it
    // exists exactly once. This handler keeps the auth, capability
    // and name validation it always had.
    let store = st.store.lock().unwrap();
    let derived = store
        .derive_english_index(&user, &index, &req.branch, name)
        .map_err(bad)?;
    Ok(Json(json!(derived)))
}

// ---------------- export engine ----------------

/// Resolve entries to pages and assemble a deck with an embedded
/// manifest. Returns (deck bytes, manifest, page count).
fn build_export(
    st: &St,
    user: Option<&UserRec>,
    entries: &[IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let mut pkgs: Vec<Package> = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut binding_scripts: Vec<Vec<String>> = Vec::new();
    for e in entries {
        let version = store
            .resolve_entry_version(e)
            .map_err(bad)?
            .ok_or_else(|| bad("有条目无法解析到版本（内容块尚无已发布版本）"))?;
        let singles = store.version_page_packages(&version).map_err(bad)?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..singles.len()).collect(),
        };
        let mut fps = Vec::new();
        let mut scripts = Vec::new();
        for i in &chosen {
            if let Some(p) = version.pages.get(*i) {
                fps.push(p.fp.clone());
            }
            scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
            pkgs.push(singles[*i].clone());
        }
        binding_scripts.push(scripts);
        bindings.push(Binding {
            unit_id: e.unit_id.0.clone(),
            rendition_id: e.rendition_id.0.clone(),
            version_id: version.id.clone(),
            version_semver: version.semver.clone(),
            page_fps: fps,
        });
    }
    if pkgs.is_empty() {
        return Err(bad("没有可导出的页面"));
    }
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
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
        for (k, v) in store.company_profile().map_err(bad)? {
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
        // No named exporter (a guest export through the showroom
        // funnel) takes the company path: personal placeholders
        // are scrubbed, never filled from anyone's profile.
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else if let Some(user) = user {
            values.insert("name".to_string(), user.display_name.clone());
            for (k, v) in store.profile(&user.id).map_err(bad)? {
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
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest).map_err(bad)?;
    Ok((deck, manifest, page_count))
}

#[derive(Deserialize)]
struct ExportReq {
    branch: Option<String>,
    tag: Option<String>,
    kind: Option<String>,
    include_notes: Option<bool>,
}

async fn export_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = req.branch.clone().unwrap_or_else(|| "main".to_string());
    let (index, commit) = {
        let store = st.store.lock().unwrap();
        let index = store.get_index(&id).map_err(|_| not_found())?;
        if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
        let commit = if let Some(tag_name) = &req.tag {
            let tags = store.list_tags(&id).map_err(bad)?;
            let tag = tags
                .iter()
                .find(|t| &t.name == tag_name && t.branch == branch)
                .ok_or_else(|| bad("标签不存在"))?;
            store.get_commit(&tag.commit_id).map_err(bad)?
        } else {
            let head = store
                .branch_head(&id, &branch)
                .map_err(bad)?
                .ok_or_else(|| bad("分支尚无提交"))?;
            store.get_commit(&head).map_err(bad)?
        };
        (index, commit)
    };
    let kind = req.kind.as_deref().unwrap_or("personal");
    let source = SourceRef {
        index_id: id.clone(),
        branch: branch.clone(),
        commit_id: commit.id.clone(),
        tag: req.tag.clone(),
    };
    let (deck, manifest, page_count) = build_export(
        &st,
        Some(&user),
        &commit.entries,
        Some(source),
        kind,
        req.include_notes.unwrap_or(false),
    )?;
    let export_id = qimu_core::auth::new_id("exp");
    {
        let store = st.store.lock().unwrap();
        let deck_hash = store.file_put(&deck).map_err(bad)?;
        store
            .insert_export(&ExportRec {
                id: export_id.clone(),
                index_id: id.clone(),
                branch: branch.clone(),
                commit_id: commit.id.clone(),
                tag: req.tag.clone(),
                user_id: user.id.clone(),
                created_ms: qimu_core::auth::now_ms(),
                deck_hash,
                page_count,
                kind: kind.to_string(),
                deck_id: manifest.deck_id.clone(),
                manifest_json: serde_json::to_string(&manifest).unwrap_or_default(),
            })
            .map_err(bad)?;
    }
    let _ = index;
    Ok(Json(json!({
        "export_id": export_id,
        "page_count": page_count,
        "manifest": manifest,
        "data_base64": b64e(&deck),
    })))
}

/// Recover a deck's manifest from the export registry when an editor
/// stripped the embedded copies; the caller presents only the deck_id
/// that survived in the file's core keywords. Access: the exporter, or
/// anyone who can see the source index's group.
async fn deck_manifest_by_id(
    State(st): State<St>,
    headers: HeaderMap,
    Path(deck_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .export_by_deck_id(&deck_id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    let allowed = rec.user_id == user.id
        || store
            .get_index(&rec.index_id)
            .map(|idx| store.can_see_group(&user, &idx.group_id).unwrap_or(false))
            .unwrap_or(false);
    if !allowed {
        return Err(not_found());
    }
    let manifest: Value =
        serde_json::from_str(&rec.manifest_json).map_err(|e| bad(e.to_string()))?;
    Ok(Json(json!({ "manifest": manifest })))
}

async fn list_exports(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // The export registry is not a public bulletin (audit M4):
    // a caller sees their own exports plus exports of indexes
    // whose group they can see — the same bar deck_manifest_by_id
    // already applies to a single manifest. Super sees all.
    let mut rows = store
        .list_exports(q.get("index_id").map(|s| s.as_str()))
        .map_err(bad)?;
    if user.role != "super" {
        let visible = store.visible_groups(&user).map_err(bad)?;
        rows.retain(|e| {
            e.user_id == user.id
                || visible
                    .as_ref()
                    .map(|set| {
                        store
                            .get_index(&e.index_id)
                            .map(|idx| set.contains(&idx.group_id))
                            .unwrap_or(false)
                    })
                    .unwrap_or(true)
        });
    }
    Ok(Json(json!({ "exports": rows })))
}

// ---------------- update check (the colleague flow) ----------------

#[derive(Deserialize)]
struct CheckReq {
    manifest: Manifest,
}

fn diff_updates(st: &St, manifest: &Manifest) -> Result<Value, (StatusCode, Json<Value>)> {
    let src = manifest
        .source
        .clone()
        .ok_or_else(|| bad("该文件不是由索引导出的受管文件"))?;
    let store = st.store.lock().unwrap();
    let index = match store.get_index(&src.index_id) {
        Ok(i) => i,
        Err(_) => {
            return Ok(json!({
                "deck_id": manifest.deck_id, "status": "source_gone", "updates": []
            }))
        }
    };
    if index.lifecycle == "void" {
        return Ok(json!({
            "deck_id": manifest.deck_id, "status": "void", "updates": []
        }));
    }
    let head_id = store
        .branch_head(&src.index_id, &src.branch)
        .map_err(bad)?
        .ok_or_else(|| bad("来源分支不存在"))?;
    let head = store.get_commit(&head_id).map_err(bad)?;
    let mut updates: Vec<Value> = Vec::new();

    // recalls are a strong, separate category (§5.3)
    for b in &manifest.bindings {
        if let Ok(v) = store.get_version(&b.version_id) {
            if v.status == "recalled" {
                updates.push(json!({
                    "type": "recalled",
                    "unit_id": b.unit_id,
                    "rendition_id": b.rendition_id,
                    "version": b.version_semver,
                }));
            }
        }
    }

    let binding_by_rend: HashMap<&str, &Binding> = manifest
        .bindings
        .iter()
        .map(|b| (b.rendition_id.as_str(), b))
        .collect();

    for e in &head.entries {
        if matches!(e.policy, EntryPolicy::Locked { .. }) {
            continue; // locked entries are silently skipped (§5.3)
        }
        let resolved = store.resolve_entry_version(e).map_err(bad)?;
        let unit_name = store
            .get_unit(&e.unit_id.0)
            .map(|u| u.name)
            .unwrap_or_default();
        match binding_by_rend.get(e.rendition_id.0.as_str()) {
            None => updates.push(json!({
                "type": "added",
                "unit_id": e.unit_id.0,
                "unit_name": unit_name,
                "rendition_id": e.rendition_id.0,
                "to_version": resolved.as_ref().map(|v| v.semver.clone()),
                "to_version_id": resolved.as_ref().map(|v| v.id.clone()),
            })),
            Some(b) => {
                if let Some(v) = &resolved {
                    if v.id != b.version_id {
                        // per-page diff when the shape allows it
                        let slots: Vec<usize> = match &e.excerpt_slots {
                            Some(s) => qimu_core::store::excerpt_positions(&v, s),
                            None => (0..v.pages.len()).collect(),
                        };
                        let mut changed: Vec<usize> = Vec::new();
                        if slots.len() == b.page_fps.len() {
                            for (pos, slot) in slots.iter().enumerate() {
                                let new_fp = v.pages.get(*slot).map(|p| p.fp.as_str());
                                if new_fp != Some(b.page_fps[pos].as_str()) {
                                    changed.push(*slot);
                                }
                            }
                        }
                        updates.push(json!({
                            "type": "content_update",
                            "unit_id": e.unit_id.0,
                            "unit_name": unit_name,
                            "rendition_id": e.rendition_id.0,
                            "from_version": b.version_semver,
                            "to_version": v.semver,
                            "to_version_id": v.id,
                            "changed_pages": changed,
                            "page_count_from": b.page_fps.len(),
                            "page_count_to": slots.len(),
                        }));
                    }
                }
            }
        }
    }
    let head_rends: std::collections::HashSet<&str> = head
        .entries
        .iter()
        .map(|e| e.rendition_id.0.as_str())
        .collect();
    for b in &manifest.bindings {
        if !head_rends.contains(b.rendition_id.as_str()) {
            updates.push(json!({
                "type": "removed",
                "unit_id": b.unit_id,
                "rendition_id": b.rendition_id,
                "version": b.version_semver,
            }));
        }
    }

    Ok(json!({
        "deck_id": manifest.deck_id,
        "status": "ok",
        "index_id": src.index_id,
        "branch": src.branch,
        "exported_commit": src.commit_id,
        "head_commit": head_id,
        "up_to_date": updates.is_empty(),
        "updates": updates,
    }))
}

async fn check_updates(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CheckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    check_manifest_source_visible(&st, &user, &req.manifest)?;
    Ok(Json(diff_updates(&st, &req.manifest)?))
}

/// The server half of in-place acceptance: for a manifest, return the new
/// version fragments for every content update / addition. The client (or
/// the PowerPoint COM bridge) performs the surgical in-place replacement
/// with these fragments.
async fn update_package(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CheckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    check_manifest_source_visible(&st, &user, &req.manifest)?;
    let diff = diff_updates(&st, &req.manifest)?;
    let store = st.store.lock().unwrap();
    let mut pages: Vec<Value> = Vec::new();
    if let Some(list) = diff.get("updates").and_then(|u| u.as_array()) {
        for u in list {
            let t = u.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if t != "content_update" && t != "added" {
                continue;
            }
            if let Some(vid) = u.get("to_version_id").and_then(|v| v.as_str()) {
                if let Ok(v) = store.get_version(vid) {
                    if let Ok(bytes) = store.version_fragment_bytes(&v) {
                        pages.push(json!({
                            "type": t,
                            "rendition_id": u.get("rendition_id"),
                            "version_id": v.id,
                            "semver": v.semver,
                            "fragment_base64": b64e(&bytes),
                        }));
                    }
                }
            }
        }
    }
    Ok(Json(json!({ "diff": diff, "pages": pages })))
}

// ---------------- LAN update mirror (craft-update local-mirror) ----------------
// The server host doubles as the LAN update mirror: drop release files
// under <data>/update-mirror/ — a releases.json in the GitHub /releases
// list shape, plus one folder per tag holding that release's assets.
// Clients poll it with craft-update's protocol layer and only *prompt*
// (no silent download/install). Read-only and unauthenticated, like a
// static file host; the JSON is inert metadata and assets are installers
// the user still runs manually.

async fn update_releases(State(st): State<St>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = st.data_dir.join("update-mirror").join("releases.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|_| b"[]".to_vec());
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        bytes,
    )
        .into_response()
}

async fn update_asset(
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

// ---------------- attachments / showroom / assemblies ----------------

#[derive(Deserialize)]
struct AttachmentReq {
    parent_type: String,
    parent_id: String,
    filename: String,
    data_base64: String,
}

/// Attachment parent ACL (audit M3): an attachment inherits its
/// parent object's visibility. unit/index parents resolve to
/// their group; a showroom parent resolves through the item
/// access rule. Unknown parent types and invisible parents both
/// answer 404 — attachments never widen access to their parent.
fn attachment_parent_check(
    st: &St,
    user: &UserRec,
    parent_type: &str,
    parent_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    match parent_type {
        "unit" => {
            let unit = store.get_unit(parent_id).map_err(|_| not_found())?;
            if !store.unit_access(user, &unit).map_err(bad)? {
                return Err(not_found());
            }
        }
        "index" => {
            let index = store.get_index(parent_id).map_err(|_| not_found())?;
            if !store.index_access(user, &index).map_err(bad)? {
                return Err(not_found());
            }
        }
        "showroom" => {
            let item = store
                .get_showroom(parent_id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.showroom_item_access(user, &item).map_err(bad)? {
                return Err(not_found());
            }
        }
        _ => return Err(bad(format!("未知附件父对象类型：{parent_type}"))),
    }
    Ok(())
}

async fn add_attachment(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AttachmentReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    attachment_parent_check(&st, &user, &req.parent_type, &req.parent_id)?;
    let bytes = b64d(&req.data_base64)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .insert_attachment(
            &req.parent_type,
            &req.parent_id,
            &req.filename,
            &bytes,
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!(rec)))
}

async fn list_attachments(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let parent = q.get("parent_id").cloned().unwrap_or_default();
    let rows = {
        let store = st.store.lock().unwrap();
        store.list_attachments(&parent).map_err(bad)?
    };
    // The list door names only a parent id; the parent type
    // rides on the rows themselves. An empty list leaks nothing
    // and needs no check; a non-empty one must pass the parent
    // ACL before any row is served (audit M3).
    if let Some(first) = rows.first() {
        attachment_parent_check(&st, &user, &first.parent_type, &first.parent_id)?;
    }
    Ok(Json(json!({ "attachments": rows })))
}

async fn download_attachment(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let rec = {
        let store = st.store.lock().unwrap();
        store.get_attachment(&id).map_err(|_| not_found())?
    };
    attachment_parent_check(&st, &user, &rec.parent_type, &rec.parent_id)?;
    let store = st.store.lock().unwrap();
    let bytes = store.file_get(&rec.hash).map_err(bad)?;
    Ok(Json(json!({
        "filename": rec.filename,
        "data_base64": b64e(&bytes),
    })))
}

#[derive(Deserialize)]
struct ShowroomReq {
    title: String,
    intro: Option<String>,
    source_index_id: Option<String>,
    published_tag_id: Option<String>,
    /// The push summary's confirmed resolution: one version id
    /// per entry of the published tag's commit, in entry order —
    /// exactly the set the submitter saw and confirmed. The item
    /// is pinned to these versions (publish pins), so the formal
    /// version never drifts from the confirmed set. Absent from
    /// older clients: the server then captures the resolution at
    /// submit time instead.
    pinned_versions: Option<Vec<String>>,
}

fn showroom_source_commit(
    store: &Store,
    index_id: &str,
    published_tag_id: Option<&str>,
) -> SResult<String> {
    let tag = match published_tag_id {
        Some(tag_id) => store
            .list_tags(index_id)?
            .into_iter()
            .find(|tag| tag.id == tag_id)
            .ok_or("发布版本不存在或不属于该索引")?,
        None => latest_published_tag(store, index_id, "main")?
            .ok_or("请先发布索引版本，再推送到演示厅")?,
    };
    if tag.branch != "main" {
        return Err("只能推送主分支的发布版本".into());
    }
    Ok(store.get_commit(&tag.commit_id)?.id)
}

async fn submit_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ShowroomReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let source_group = match &req.source_index_id {
        Some(id) => {
            let store = st.store.lock().unwrap();
            Some(store.get_index(id).map_err(|_| not_found())?.group_id)
        }
        None => None,
    };
    if let Some(group_id) = &source_group {
        need_cap(&st, &user, group_id, "publish")?;
    }
    let store = st.store.lock().unwrap();
    let commit_id = match &req.source_index_id {
        Some(iid) => {
            showroom_source_commit(&store, iid, req.published_tag_id.as_deref()).map_err(bad)?
        }
        None => String::new(),
    };
    // Publish pins for the new item (unified content model F):
    // the confirmed version set of the push summary. Supplied
    // pins are validated against the tag commit exactly the way
    // the submission-package builder validates them — count,
    // rendition ownership, formally published status — plus
    // equality with the resolution the summary displayed (pin
    // audit N2: the shape checks alone cannot catch a same-shape
    // swap), and a mismatch rejects the push as a stale summary
    // rather than pinning something the submitter never saw.
    // Absent pins (older clients) are captured at submit time
    // under the same published-status caliber: a resolution
    // landing on a draft is never pinned.
    let pins: Vec<String> = if commit_id.is_empty() {
        Vec::new()
    } else {
        let commit = store.get_commit(&commit_id).map_err(bad)?;
        match &req.pinned_versions {
            Some(supplied) => {
                if supplied.len() != commit.entries.len() {
                    return Err(bad("推送摘要已过期，请重新读取后再提交"));
                }
                for (e, vid) in commit.entries.iter().zip(supplied.iter()) {
                    let v = store.get_version(vid).map_err(bad)?;
                    if v.rendition_id != e.rendition_id.0 {
                        return Err(bad("推送摘要与发布版本不匹配，请重新读取后再提交"));
                    }
                    if v.status != "normal" {
                        return Err(bad("推送摘要中的内容块版本已失效，请重新发布后再提交"));
                    }
                    // Equality with the resolution the summary
                    // displayed: a locked entry pins its locked
                    // version, a follow-latest entry pins the
                    // version it resolves to at this moment — the
                    // mirror of the landing transaction's
                    // follow-latest equality check. Anything else
                    // is a summary the submitter never confirmed.
                    let expected = match &e.policy {
                        EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                        EntryPolicy::FollowLatest => store
                            .resolve_entry_version(e)
                            .map_err(bad)?
                            .map(|rv| rv.id),
                    };
                    if expected.as_deref() != Some(vid.as_str()) {
                        return Err(bad("推送摘要已过期，请重新读取后再提交"));
                    }
                }
                supplied.clone()
            }
            None => commit
                .entries
                .iter()
                .map(|e| {
                    // Same caliber as the supplied path: the
                    // submit-time capture pins only formally
                    // published (normal) versions. The bare
                    // resolution can land on a draft (a
                    // follow-latest entry whose newest version is
                    // still a draft); pinning it would make an
                    // unreviewed draft the item's formal version.
                    let v = store
                        .resolve_entry_version(e)
                        .map_err(bad)?
                        .ok_or_else(|| bad("内容块尚无已发布版本，请先发布后再推送"))?;
                    if v.status != "normal" {
                        return Err(bad("内容块的最新版本仍是草稿，请先发布后再推送"));
                    }
                    Ok(v.id)
                })
                .collect::<Result<Vec<String>, _>>()?,
        }
    };
    let rec = store
        .insert_showroom(
            &req.title,
            req.intro.as_deref().unwrap_or(""),
            req.source_index_id.as_deref(),
            (!commit_id.is_empty()).then_some(commit_id.as_str()),
            &user.id,
            "pending",
        )
        .map_err(bad)?;
    if !pins.is_empty() {
        store.set_showroom_pins(&rec.id, &commit_id, &pins).map_err(bad)?;
    }
    // Message center: a reference-style submission also enters
    // the approval queue — notify the reviewer set. Best-effort.
    store.notify_supers(
        "pending_review",
        "新的演示待审批",
        &format!("{} 提交了《{}》，等待审批。", user.display_name, req.title),
        "showroom",
        &rec.id,
    );
    let mut value = serde_json::to_value(&rec).unwrap_or(Value::Null);
    value["submitted_by"] = json!(user.display_name);
    value["submitted_by_id"] = json!(user.id);
    Ok(Json(value))
}

async fn list_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    // Anonymous-readable (user ruling 2026-11-23): guests only
    // ever see published (live) items; the own-submissions widening
    // for non-super users applies to authenticated users only.
    let user = auth_opt(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let state = q.get("state").map(|s| s.as_str());
    let mut items = store.list_showroom(state).map_err(bad)?;
    match &user {
        None => items.retain(|item| store.guest_item_visible(item)),
        Some(u) if u.role != "super" => {
            items.retain(|item| store.showroom_item_access(u, item).unwrap_or(false));
        }
        _ => {}
    }
    // Wire presentation of the submitter: rows store the stable
    // user id in submitted_by (ownership checks compare ids);
    // clients keep seeing the display name, with the id alongside
    // as submitted_by_id. Legacy rows stamped with a display name
    // resolve to no id and pass through unchanged.
    let submitter_names: std::collections::HashMap<String, String> = store
        .list_users()
        .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
        .unwrap_or_default();
    drop(store);
    let items = items
        .into_iter()
        .map(|item| {
            let entries = showroom_commit(&st, &item)
                .map(|commit| resolved_entries_showroom(&st, &item, &commit))
                .unwrap_or_default();
            let mut value = serde_json::to_value(&item).unwrap_or(Value::Null);
            value["submitted_by_id"] = json!(item.submitted_by.clone());
            if let Some(name) = submitter_names.get(&item.submitted_by) {
                value["submitted_by"] = json!(name);
            }
            value["resolved_entries"] = json!(entries);
            value
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
struct ReviewReq {
    state: String, // live | rejected
    /// Rejection reason (required when rejecting — the prototype
    /// sends it back to the submitter verbatim). Approvals may
    /// carry an optional note too.
    note: Option<String>,
}

async fn review_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReviewReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let note = req.note.as_deref().unwrap_or("");
    // The review door speaks exactly two states (audit L2).
    if !matches!(req.state.as_str(), "live" | "rejected") {
        return Err(bad(format!("未知的审核状态：{}", req.state)));
    }
    if req.state == "rejected" && note.trim().is_empty() {
        return Err(bad("驳回必须填写理由（会原样回到提交人）"));
    }
    let store = st.store.lock().unwrap();
    // The prior state decides what the decision MEANS for the
    // owner (message center): pending → live is an approval,
    // pending → rejected a rejection, live → rejected a
    // takedown （下线）.
    let prior = store.get_showroom_any(&id).map_err(bad)?;
    store
        .review_showroom(&id, &req.state, note, &user.display_name)
        .map_err(bad)?;
    if let Some(item) = prior {
        // Best-effort: the decision already committed. The
        // row's submitted_by is the owner's user id (the submit
        // face stores it; only its JSON rendering swaps in the
        // display name).
        match (item.state.as_str(), req.state.as_str()) {
            (_, "live") => {
                let _ = store.notify_user(
                    &item.submitted_by,
                    "approved",
                    "演示已通过并发布",
                    &format!("《{}》已通过审批并发布。", item.title),
                    "showroom",
                    &id,
                );
            }
            ("live", "rejected") => {
                let _ = store.notify_user(
                    &item.submitted_by,
                    "offline",
                    "演示已被下线",
                    &format!("《{}》已被下线。下线理由：{note}", item.title),
                    "showroom",
                    &id,
                );
            }
            (_, "rejected") => {
                let _ = store.notify_user(
                    &item.submitted_by,
                    "rejected",
                    "演示申请被驳回",
                    &format!("《{}》未通过审批。驳回理由：{note}", item.title),
                    "showroom",
                    &id,
                );
            }
            _ => {}
        }
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------- submissions (local-first P3, design §6.3) ----------------
// The real-byte submission chain, replacing reference-style
// showroom submission for content that lives in a submitter's
// local library: the client uploads the content package itself
// (manifest + fragment bytes), the package waits in the isolated
// staging zone (submissions table + `<data root>/staging/<id>/` —
// never the landed store's tables or its CAS), and only a super's
// approval runs the landing transaction that rebuilds it as
// organization content with a live showroom entry. The
// reference-style POST /v1/showroom above stays for one cycle for
// content that already lives on this server (design §8.3); the
// approval face distinguishes the two sources.

#[derive(Deserialize)]
struct SubmissionReq {
    title: String,
    intro: Option<String>,
    /// The submitter's note riding with the package.
    note: Option<String>,
    /// A rejected submission of the caller's that this one
    /// replaces (resubmission link).
    supersedes: Option<String>,
    /// The submitter-side local index id (provenance for the
    /// submitter's own client; never resolved server-side).
    source_index_id: Option<String>,
    manifest: SubmissionManifest,
    /// Fragment bytes by SHA-256 hash, base64 — the manifest's
    /// versions name the hashes they need.
    files: HashMap<String, String>,
}

/// F5 quotas: the staging zone is bounded per submitter, so one
/// account cannot fill the server's disk with pending packages.
/// The package cap sits well under the global 512 MiB body limit
/// (base64 inflates bytes by ~4/3 on the wire). Staged bytes of
/// decided submissions are removed at decision time (review
/// handler), so the byte quota only ever counts pending work.
const MAX_PENDING_SUBMISSIONS_PER_USER: usize = 20;
const MAX_STAGED_BYTES_PER_USER: u64 = 1 << 30; // 1 GiB
const MAX_SUBMISSION_PACKAGE_BYTES: u64 = 256 << 20; // 256 MiB

/// Decoded size of a base64 string (exact for well-formed input;
/// malformed input fails later at decode time in the staging
/// loop, so an approximation there is harmless for quota math).
fn b64_decoded_len(s: &str) -> u64 {
    let n = s.len() as u64;
    let pad = if s.ends_with("==") {
        2
    } else if s.ends_with('=') {
        1
    } else {
        0
    };
    (n / 4 * 3).saturating_sub(pad)
}

async fn create_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SubmissionReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let manifest = &req.manifest;
    if manifest.format != 1 {
        return Err(bad("提交包格式版本不受支持"));
    }
    if manifest.commit.entries.is_empty() {
        return Err(bad("提交包没有任何条目"));
    }
    // The file set must cover exactly the fragments the manifest's
    // versions name — no missing pages, no undeclared bytes.
    let mut want: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for v in &manifest.versions {
        want.insert(v.fragment_hash.as_str());
    }
    for h in req.files.keys() {
        if !want.contains(h.as_str()) {
            return Err(bad("提交包包含清单外文件"));
        }
    }
    for h in &want {
        if !req.files.contains_key(*h) {
            return Err(bad("提交包缺少片段文件"));
        }
    }
    let store = st.store.lock().unwrap();
    // Per-user pending quota (audit M8): staged packages occupy
    // real disk until reviewed; one account may hold at most 20
    // awaiting review at a time.
    let pending = store
        .list_submissions_by_submitter(&user.id)
        .map_err(bad)?
        .into_iter()
        .filter(|s| s.state == "pending")
        .count();
    if pending >= 20 {
        return Err(bad("待审核的提交已达上限（20），请等审核完成后再提交"));
    }
    if let Some(prev_id) = &req.supersedes {
        let prev = store
            .get_submission(prev_id)
            .map_err(bad)?
            .ok_or_else(|| bad("重提指向的原提交不存在"))?;
        if prev.submitter_id != user.id {
            return Err(bad("重提必须指向自己的提交"));
        }
        if prev.state != "rejected" && prev.state != "expired" {
            return Err(bad("只有被驳回或已过期的提交可以被重提取代"));
        }
    }
    // F9: at most one pending package per (submitter, source
    // index). Two pendings for the same source fork the review
    // state — whichever approval lands second silently replaces
    // the first one's formal version. A resubmission that
    // supersedes a REJECTED row is unaffected (that row is not
    // pending); replacing a pending package goes through
    // withdraw (DELETE) first, deliberately, so a failed
    // replacement can never take the standing package down
    // with it.
    if let Some(src) = req.source_index_id.as_deref().filter(|s| !s.is_empty()) {
        let clash = store
            .list_submissions_by_submitter(&user.id)
            .map_err(bad)?
            .into_iter()
            .any(|s| {
                s.state == "pending"
                    && s.source_index_id.as_deref() == Some(src)
            });
        if clash {
            return Err(bad(
                "该索引已有一份待审提交，请先撤回或等待审批完成",
            ));
        }
    }
    // F5 quota (see the constants above): package size first
    // (cheap), then the caller's pending count / staged bytes.
    let package_bytes: u64 = req.files.values().map(|b| b64_decoded_len(b)).sum();
    if package_bytes > MAX_SUBMISSION_PACKAGE_BYTES {
        return Err(bad(format!(
            "提交包过大（{} MiB，上限 {} MiB）",
            package_bytes >> 20,
            MAX_SUBMISSION_PACKAGE_BYTES >> 20
        )));
    }
    let (pending_count, staged_bytes) =
        store.pending_submission_usage(&user.id).map_err(bad)?;
    if pending_count >= MAX_PENDING_SUBMISSIONS_PER_USER {
        return Err(bad(format!(
            "待审提交已达上限（{MAX_PENDING_SUBMISSIONS_PER_USER} 份），请先撤回或等待审批"
        )));
    }
    if staged_bytes + package_bytes > MAX_STAGED_BYTES_PER_USER {
        return Err(bad(format!(
            "待审提交暂存总量已达上限（{} GiB），请先撤回部分待审提交",
            MAX_STAGED_BYTES_PER_USER >> 30
        )));
    }
    let id = qimu_core::auth::new_id("sub");
    let page_count: i64 = manifest.versions.iter().map(|v| v.page_count).sum();
    let rec = SubmissionRec {
        id: id.clone(),
        title: req.title.clone(),
        intro: req.intro.clone().unwrap_or_default(),
        submitter_id: user.id.clone(),
        submitter_name: user.display_name.clone(),
        state: "pending".into(),
        note: req.note.clone().unwrap_or_default(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: qimu_core::auth::now_ms(),
        supersedes: req.supersedes.clone(),
        source_index_id: req.source_index_id.clone(),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: manifest.commit.entries.len() as i64,
        page_count,
        land_error: String::new(),
    };
    let manifest_json =
        serde_json::to_string(manifest).map_err(|e| bad(e.to_string()))?;
    // Stage the bytes first (hash-verified inside core); the row
    // insert is the commit point — a failure before it leaves no
    // submission behind, and the error path removes the staging
    // directory again.
    let staged = (|| -> Result<(), (StatusCode, Json<Value>)> {
        for (hash, b64) in &req.files {
            let bytes = b64d(b64)?;
            store.stage_submission_file(&id, hash, &bytes).map_err(bad)?;
        }
        store.insert_submission(&rec, &manifest_json).map_err(bad)?;
        Ok(())
    })();
    if let Err(e) = staged {
        store.clear_submission_staging(&id);
        return Err(e);
    }
    // Message center: every super admin (the reviewer set) gets
    // a "有新待审批" notification. Best-effort — the submission
    // itself already committed.
    store.notify_supers(
        "pending_review",
        "新的投稿待审批",
        &format!("{} 提交了《{}》，等待审批。", user.display_name, req.title),
        "submission",
        &id,
    );
    Ok(Json(json!(rec)))
}

/// Message center pull face (full version, 2026-11-25): the
/// caller's own notification rows, newest first. `since` is an
/// incremental created_ms cursor; clients merge by id into
/// their local mirror, so overlaps are harmless. There is
/// deliberately NO delete face here: deletion is a local-copy
/// right (ruling C2) and the server row stays as the record.
/// Guests never reach this handler — `auth` requires a named
/// identity, and guests hold no user id to notify.
async fn list_notifications(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let since: i64 = q
        .get("since")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let store = st.store.lock().unwrap();
    let items = store.list_notifications(&user.id, since).map_err(bad)?;
    Ok(Json(json!({ "items": items })))
}

async fn list_submissions(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let items = if q.get("mine").map(|v| v == "1").unwrap_or(false) {
        store
            .list_submissions_by_submitter(&user.id)
            .map_err(bad)?
    } else {
        // The review queue face: supers only, mirroring the
        // showroom review gate.
        if user.role != "super" {
            return Err(forbidden());
        }
        store
            .list_submissions(q.get("state").map(|s| s.as_str()))
            .map_err(bad)?
    };
    Ok(Json(json!({ "items": items })))
}

async fn review_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReviewReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let note = req.note.as_deref().unwrap_or("");
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if sub.state == "expired" {
        return Err(bad(
            "该提交已过期（待审超过保留天数，暂存已清理），请让提交人重新提交",
        ));
    }
    if sub.state != "pending" {
        return Err(bad("该提交已处理"));
    }
    match req.state.as_str() {
        "live" => {
            let manifest_json = store.submission_manifest(&id).map_err(bad)?;
            let manifest: SubmissionManifest = serde_json::from_str(&manifest_json)
                .map_err(|e| bad(format!("提交包清单无法解析：{e}")))?;
            match store.land_submission(&id, &manifest, &user.display_name) {
                Ok((index_id, showroom_id)) => {
                    // F5: the package's bytes now live in the
                    // landed CAS and content tables; the staging
                    // copy is a pure duplicate — remove it.
                    // (Before this fix, landed staging was kept
                    // forever.)
                    store.clear_submission_staging(&id);
                    // Message center: the submitter is notified
                    // of the approval + landing. Best-effort —
                    // the landing already committed.
                    let _ = store.notify_user(
                        &sub.submitter_id,
                        "approved",
                        "投稿已通过并落地",
                        &format!("《{}》已通过审批并落地发布。", sub.title),
                        "submission",
                        &id,
                    );
                    Ok(Json(json!({
                        "ok": true,
                        "landed_index_id": index_id,
                        "landed_showroom_id": showroom_id
                    })))
                }
                Err(e) => {
                    // The landing rolled back: the submission
                    // stays pending with the reason recorded.
                    let _ = store.set_submission_land_error(&id, &e);
                    Err(bad(format!("落地失败（提交仍在待审区）：{e}")))
                }
            }
        }
        "rejected" => {
            if note.trim().is_empty() {
                return Err(bad("驳回必须填写理由（会原样回到提交人）"));
            }
            store
                .set_submission_rejected(&id, note, &user.display_name)
                .map_err(bad)?;
            // F5: a rejected package never lands, so its staged
            // bytes have no further reader — remove them. The
            // manifest stays on the submission row for the
            // record (and for the review preview's structure).
            store.clear_submission_staging(&id);
            // Message center: the rejection reason travels back
            // to the submitter as a notification, verbatim like
            // the review_note itself. Best-effort.
            let _ = store.notify_user(
                &sub.submitter_id,
                "rejected",
                "投稿被驳回",
                &format!("《{}》未通过审批。驳回理由：{note}", sub.title),
                "submission",
                &id,
            );
            Ok(Json(json!({ "ok": true })))
        }
        _ => Err(bad("未知审批结果")),
    }
}

/// F1 (blind review): the review face's read side — one
/// submission's row plus its stored package manifest, so a
/// reviewer can see exactly what an approval would land
/// （所见即所审）. The data comes from the staged package itself,
/// never from the submitter's source library, whose current
/// state may already have moved on. Supers (the reviewer role)
/// and the submitter may read it; nobody else.
async fn submission_manifest_view(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if user.role != "super" && sub.submitter_id != user.id {
        return Err(forbidden());
    }
    let manifest_json = store.submission_manifest(&id).map_err(bad)?;
    let manifest: Value = serde_json::from_str(&manifest_json)
        .map_err(|e| bad(format!("提交包清单无法解析：{e}")))?;
    Ok(Json(json!({ "submission": sub, "manifest": manifest })))
}

/// F1: one staged package file by hash — the review preview
/// renders pages from these bytes. The hash must be one the
/// package's own manifest declares, so the staging zone is
/// never browsable beyond the package under review (this also
/// keeps unvalidated hashes away from the staging read path).
/// Staged bytes exist only while the submission is pending:
/// a decision clears the staging zone (F5), after which the
/// manifest above stays readable but fragments are gone.
async fn submission_staged_file(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, hash)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if user.role != "super" && sub.submitter_id != user.id {
        return Err(forbidden());
    }
    let manifest_json = store.submission_manifest(&id).map_err(bad)?;
    let manifest: SubmissionManifest = serde_json::from_str(&manifest_json)
        .map_err(|e| bad(format!("提交包清单无法解析：{e}")))?;
    if !manifest.versions.iter().any(|v| v.fragment_hash == hash) {
        return Err(not_found());
    }
    let bytes = store.staged_file_get(&id, &hash).map_err(bad)?;
    Ok(Json(json!({ "hash": hash, "data_base64": b64e(&bytes) })))
}

async fn delete_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // Withdraw (pending) and cleanup (rejected) belong to the
    // submitter, with a super able to remove those too. A landed
    // submission's record is NOT removable by anyone (F2): the
    // row itself is the lineage mapping the landing chain reads
    // (landed_source_target), so deleting one breaks the mapping
    // — and deleting only the newest landed row silently
    // re-points it at an older landed index, forking the
    // source's lineage. The landed content is a separate object
    // and is never touched here either way.
    if sub.state == "landed" {
        return Err(bad("已落地的提交记录是落地谱系凭证，不能删除"));
    }
    let allowed = user.role == "super" || sub.submitter_id == user.id;
    if !allowed {
        return Err(forbidden());
    }
    store.delete_submission(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- trash (soft delete, prototype #trashView) ----------------
// Deleting moves an object behind the store's trash overlay: it
// disappears from the normal lists but keeps every version and
// binding, so restore is lossless. Purge is the only destructive
// step. Indexes and units are gated on `manage` for their content
// group (the lifecycle endpoint's bar); showroom items belong to
// their submitter, with super acting for anyone.

#[derive(Deserialize)]
struct TrashAddReq {
    kind: String, // index | unit | showroom
    object_id: String,
}

fn trash_origin(store: &Store, folder_id: Option<&str>, fallback: &str) -> String {
    match folder_id {
        Some(fid) => store
            .list_folders()
            .ok()
            .and_then(|fs| fs.into_iter().find(|f| f.id == fid))
            .map(|f| f.name)
            .unwrap_or_else(|| fallback.to_string()),
        None => fallback.to_string(),
    }
}

/// Resolve (title, origin) for a move-to-trash, enforcing the
/// caller's right to delete the object.
fn trash_check_cap(
    st: &St,
    user: &UserRec,
    kind: &str,
    object_id: &str,
) -> Result<(String, String), (StatusCode, Json<Value>)> {
    let (title, origin, gid) = {
        let store = st.store.lock().unwrap();
        match kind {
            "index" => {
                let idx = store.get_index(object_id).map_err(|_| not_found())?;
                (
                    idx.name.clone(),
                    trash_origin(&store, idx.folder_id.as_deref(), "索引页"),
                    Some(idx.group_id.clone()),
                )
            }
            "unit" => {
                let unit = store.get_unit(object_id).map_err(|_| not_found())?;
                (
                    unit.name.clone(),
                    trash_origin(&store, unit.folder_id.as_deref(), "内容页"),
                    Some(unit.group_id.clone()),
                )
            }
            "version" => {
                // A history version files under its owning block
                // (title names block + version; rights follow the
                // block's group). The pin guard rides along inside
                // Store::trash_add.
                let ver = store.get_version(object_id).map_err(|_| not_found())?;
                let rend = store
                    .get_rendition(&ver.rendition_id)
                    .map_err(|_| not_found())?;
                let unit = store.get_unit(&rend.unit_id).map_err(|_| not_found())?;
                (
                    format!("{} · v{}", unit.name, ver.semver),
                    trash_origin(&store, unit.folder_id.as_deref(), "内容页"),
                    Some(unit.group_id.clone()),
                )
            }
            "showroom" => {
                let item = store
                    .get_showroom(object_id)
                    .map_err(bad)?
                    .ok_or_else(not_found)?;
                if user.role != "super" && item.submitted_by != user.id {
                    return Err(forbidden());
                }
                (item.title.clone(), "演示厅".to_string(), None)
            }
            _ => return Err(bad("unknown trash kind")),
        }
    };
    if let Some(gid) = gid {
        need_cap(st, user, &gid, "manage")?;
    }
    Ok((title, origin))
}

/// Restore / purge gate on an existing trash row: super, the person
/// who deleted it, or a `manage` holder on the object's group.
fn trash_row_cap(st: &St, user: &UserRec, row: &TrashRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "super" || row.deleted_by == user.id {
        return Ok(());
    }
    let gid = {
        let store = st.store.lock().unwrap();
        match row.kind.as_str() {
            "unit" => store
                .get_unit(&row.object_id)
                .map(|u| u.group_id)
                .map_err(|_| not_found())?,
            "index" => store
                .get_index(&row.object_id)
                .map(|x| x.group_id)
                .map_err(|_| not_found())?,
            "version" => {
                let ver = store
                    .get_version(&row.object_id)
                    .map_err(|_| not_found())?;
                let rend = store
                    .get_rendition(&ver.rendition_id)
                    .map_err(|_| not_found())?;
                store
                    .get_unit(&rend.unit_id)
                    .map(|u| u.group_id)
                    .map_err(|_| not_found())?
            }
            _ => return Err(forbidden()),
        }
    };
    need_cap(st, user, &gid, "manage")
}

/// Cover for a trash row: the version whose first page represents
/// the object (unit → latest version of its first rendition; index
/// → first resolved entry of the main branch head), plus its page
/// count for the preview frame.
fn trash_cover(store: &Store, row: &TrashRec) -> (Option<String>, i64) {
    let ver = match row.kind.as_str() {
        "unit" => store
            .list_renditions(&row.object_id)
            .ok()
            .and_then(|rs| rs.into_iter().next())
            .and_then(|r| store.latest_version(&r.id).ok().flatten()),
        // A version row's cover is the version itself (read
        // directly — list_versions hides trashed versions, which
        // is exactly what this row is).
        "version" => store.get_version(&row.object_id).ok(),
        "index" => store
            .branch_head(&row.object_id, "main")
            .ok()
            .flatten()
            .and_then(|cid| store.get_commit(&cid).ok())
            .and_then(|c| c.entries.into_iter().next())
            .and_then(|e| store.resolve_entry_version(&e).ok().flatten()),
        _ => None,
    };
    match ver {
        Some(v) => (Some(v.id), v.page_count),
        None => (None, 0),
    }
}

async fn list_trash(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    let rows = store.trash_list().map_err(bad)?;
    let mut items = Vec::new();
    for row in rows {
        let see = if user.role == "super" || row.deleted_by == user.id {
            true
        } else {
            let in_groups = |gid: &str| {
                visible
                    .as_ref()
                    .map(|set| set.contains(gid))
                    .unwrap_or(true)
            };
            match row.kind.as_str() {
                "unit" => store
                    .get_unit(&row.object_id)
                    .map(|u| in_groups(&u.group_id))
                    .unwrap_or(false),
                "index" => store
                    .get_index(&row.object_id)
                    .map(|x| in_groups(&x.group_id))
                    .unwrap_or(false),
                "version" => store
                    .get_version(&row.object_id)
                    .and_then(|v| store.get_rendition(&v.rendition_id))
                    .and_then(|r| store.get_unit(&r.unit_id))
                    .map(|u| in_groups(&u.group_id))
                    .unwrap_or(false),
                _ => false,
            }
        };
        if !see {
            continue;
        }
        let (cover, pages) = trash_cover(&store, &row);
        let deleter_name = store
            .user_by_id(&row.deleted_by)
            .ok()
            .map(|u| u.display_name);
        let mut v = json!(row);
        if let Some(name) = deleter_name {
            v["deleted_by"] = json!(name);
        }
        v["cover_version_id"] = json!(cover);
        v["page_count"] = json!(pages);
        items.push(v);
    }
    Ok(Json(json!({ "items": items })))
}

async fn add_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<TrashAddReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (title, origin) = trash_check_cap(&st, &user, &req.kind, &req.object_id)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .trash_add(
            &req.kind,
            &req.object_id,
            &title,
            &origin,
            &user.id,
        )
        .map_err(bad)?;
    Ok(Json(json!(rec)))
}

async fn restore_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let row = {
        let store = st.store.lock().unwrap();
        store.trash_get(&id).map_err(|_| not_found())?
    };
    trash_row_cap(&st, &user, &row)?;
    let store = st.store.lock().unwrap();
    let rec = store.trash_restore(&id).map_err(bad)?;
    Ok(Json(json!(rec)))
}

async fn purge_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let row = {
        let store = st.store.lock().unwrap();
        store.trash_get(&id).map_err(|_| not_found())?
    };
    trash_row_cap(&st, &user, &row)?;
    let store = st.store.lock().unwrap();
    let rec = store.trash_purge(&id).map_err(bad)?;
    Ok(Json(json!(rec)))
}

async fn purge_all_trash(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let rows = {
        let store = st.store.lock().unwrap();
        store.trash_list().map_err(bad)?
    };
    let mut purged = 0usize;
    for row in rows {
        if trash_row_cap(&st, &user, &row).is_ok() {
            let store = st.store.lock().unwrap();
            if store.trash_purge(&row.id).is_ok() {
                purged += 1;
            }
        }
    }
    Ok(Json(json!({ "purged": purged })))
}

// ---------------- page-level visual editing ----------------

/// The editable text runs of one page of a version (visual editor
/// read side). Same visibility bar as `get_version`.
async fn version_page_text(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (ver, bytes) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        if !store.unit_access(&user, &unit).map_err(bad)? {
            return Err(not_found());
        }
        let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
        (ver, bytes)
    };
    let _ = ver;
    let page: usize = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(0);
    let pkg = Package::load(&bytes).map_err(bad)?;
    let runs = pptx::slide_text_runs(&pkg, page).map_err(bad)?;
    // v2 editor read side: the slide's element model. A parse failure
    // degrades to an empty element list (the flat run list above keeps
    // the v1 editing path alive), never to an error.
    let (slide_cx, slide_cy) = pptx::slide_size(&pkg);
    let elements = pptx::slide_elements(&pkg, page).unwrap_or_default();
    Ok(Json(json!({
        "page": page,
        "runs": runs,
        "slide_cx": slide_cx,
        "slide_cy": slide_cy,
        "elements": serde_json::to_value(&elements).unwrap_or(json!([])),
    })))
}

#[derive(Deserialize)]
struct PageRunEdit {
    page: usize,
    run: usize,
    text: String,
}

#[derive(Deserialize)]
struct EditPagesReq {
    #[serde(default)]
    edits: Vec<PageRunEdit>,
    #[serde(default)]
    added_pages: usize,
    preview_page: Option<usize>,
    scripts: Option<Vec<String>>,
    /// v2 element operations (visual editor): text/style per run,
    /// paragraph & run insertion/deletion, element move/resize and
    /// picture replacement. Applied after the legacy run edits.
    #[serde(default)]
    ops: Vec<PageOpReq>,
    bump: Option<String>, // major | minor | patch (default minor)
    note: Option<String>,
    new_revision: Option<bool>,
}

/// One v2 element operation. `kind` selects the operation; the rest
/// are its parameters (see pptx::SlideOp for semantics). Picture
/// replacement carries the new image as base64 — the same upload
/// shape as fragment publishing — and the server stores it through
/// the content-addressed file layer before it enters the package.
#[derive(Deserialize)]
struct PageOpReq {
    kind: String,
    page: usize,
    el: usize,
    #[serde(default)]
    parents: Vec<usize>,
    preset: Option<String>,
    element_kind: Option<String>,
    para: Option<usize>,
    run: Option<usize>,
    text: Option<String>,
    sz: Option<f32>,
    b: Option<bool>,
    color: Option<String>,
    x: Option<i64>,
    y: Option<i64>,
    cx: Option<i64>,
    cy: Option<i64>,
    data_base64: Option<String>,
    ext: Option<String>,
}

/// Sniff an image format from magic bytes (None = unrecognized).
fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

/// Save page-level text edits as a NEW version of the same rendition
/// (the §8 rule: saving an edit follows the existing bump dialog —
/// the client sends the chosen bump level). The fragment base is the
/// opened version; the new version becomes the rendition's latest.
async fn edit_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<EditPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (ver, rend, unit, bytes) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
        (ver, rend, unit, bytes)
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    if req.ops.len() > 20_000 || req.edits.len() > 20_000 {
        return Err(bad("编辑操作过多"));
    }
    let mut pic_bytes: std::collections::HashMap<usize, (Vec<u8>, String)> =
        std::collections::HashMap::new();
    for (i, op) in req.ops.iter().enumerate() {
        let needs_picture = op.kind == "replace_pic"
            || (op.kind == "add_element" && op.element_kind.as_deref() == Some("picture"));
        if !needs_picture {
            continue;
        }
        let b64 = op
            .data_base64
            .as_deref()
            .ok_or_else(|| bad("替换图片缺少图片数据"))?;
        let bytes = b64d(b64)?;
        let sniffed =
            sniff_image_ext(&bytes).ok_or_else(|| bad("只支持 PNG / JPEG / GIF / BMP 图片"))?;
        let ext = match op.ext.as_deref().map(|e| e.to_ascii_lowercase()) {
            Some(e) if e == sniffed || (e == "jpeg" && sniffed == "jpg") => sniffed.to_string(),
            Some(_) => return Err(bad("图片扩展名与实际格式不一致")),
            None => sniffed.to_string(),
        };
        pic_bytes.insert(i, (bytes, ext));
    }
    let mut pkg = Package::load(&bytes).map_err(bad)?;
    pptx::append_blank_slides(&mut pkg, req.added_pages).map_err(bad)?;
    // Group the flat edit list by page and apply run replacements.
    let mut by_page: std::collections::BTreeMap<usize, Vec<(usize, String)>> =
        std::collections::BTreeMap::new();
    for e in &req.edits {
        by_page
            .entry(e.page)
            .or_default()
            .push((e.run, e.text.clone()));
    }
    let mut applied = req.added_pages;
    for (page, edits) in &by_page {
        applied += pptx::replace_slide_text_runs(&mut pkg, *page, edits).map_err(bad)?;
    }
    // v2 element operations, grouped by page, in request order (the
    // client emits them in an index-safe order per element).
    let mut ops_by_page: std::collections::BTreeMap<usize, Vec<pptx::SlideOp>> =
        std::collections::BTreeMap::new();
    for (i, op) in req.ops.iter().enumerate() {
        let sop = match op.kind.as_str() {
            "set_text" => pptx::SlideOp::SetText {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
                text: op.text.clone().unwrap_or_default(),
            },
            "set_style" => pptx::SlideOp::SetStyle {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
                sz: op.sz,
                b: op.b,
                color: op.color.clone(),
            },
            "add_para" => pptx::SlideOp::AddPara {
                el: op.el,
                after: op.para,
                text: op.text.clone().unwrap_or_default(),
            },
            "del_para" => pptx::SlideOp::DeletePara {
                el: op.el,
                para: op.para.unwrap_or(0),
            },
            "add_run" => pptx::SlideOp::AddRun {
                el: op.el,
                para: op.para.unwrap_or(0),
                text: op.text.clone().unwrap_or_default(),
            },
            "del_run" => pptx::SlideOp::DeleteRun {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
            },
            "move" => pptx::SlideOp::Move {
                el: op.el,
                x: op.x.unwrap_or(0),
                y: op.y.unwrap_or(0),
            },
            "resize" => pptx::SlideOp::Resize {
                el: op.el,
                cx: op.cx.unwrap_or(0),
                cy: op.cy.unwrap_or(0),
            },
            "reset_style" => pptx::SlideOp::ResetStyle {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
            },
            "line_color" => pptx::SlideOp::LineColor {
                el: op.el,
                color: op.color.clone().ok_or_else(|| bad("缺少线条颜色"))?,
            },
            "preset" => {
                let preset = op
                    .preset
                    .clone()
                    .filter(|preset| pptx::editor_preset_allowed(preset))
                    .ok_or_else(|| bad("未知的形状预设"))?;
                pptx::SlideOp::Preset { el: op.el, preset }
            }
            "add_element" => pptx::SlideOp::AddElement(pptx::NewSlideElement {
                kind: op.element_kind.clone().ok_or_else(|| bad("缺少元素类型"))?,
                preset: op.preset.clone(),
                text: op.text.clone().unwrap_or_default(),
                x: op.x.unwrap_or(0),
                y: op.y.unwrap_or(0),
                cx: op.cx.unwrap_or(0),
                cy: op.cy.unwrap_or(0),
                picture: pic_bytes.remove(&i),
            }),
            "replace_pic" => {
                let (bytes, ext) = pic_bytes
                    .get(&i)
                    .ok_or_else(|| bad("替换图片数据丢失"))?
                    .clone();
                pptx::SlideOp::ReplacePic {
                    el: op.el,
                    bytes,
                    ext,
                }
            }
            other => return Err(bad(format!("未知编辑操作 {other}"))),
        };
        if op.parents.len() > 32 {
            return Err(bad("组合层级过深"));
        }
        let sop = if op.parents.is_empty() {
            sop
        } else {
            pptx::SlideOp::InGroup {
                parents: op.parents.clone(),
                op: Box::new(sop),
            }
        };
        ops_by_page.entry(op.page).or_default().push(sop);
    }
    for (page, ops) in &ops_by_page {
        applied += pptx::apply_slide_ops(&mut pkg, *page, ops).map_err(bad)?;
    }
    if let Some(page) = req.preview_page {
        if page >= pptx::slides(&pkg).map_err(bad)?.len() {
            return Err(bad("预览页超出范围"));
        }
        let rendered = tokio::task::spawn_blocking(move || render_page_edit_preview(&pkg, page))
            .await
            .map_err(|error| bad(error.to_string()))?
            .map_err(bad)?;
        return Ok(Json(json!({ "data_base64": b64e(&rendered) })));
    }
    if applied == 0 {
        return Err(bad("没有可应用的修改"));
    }
    let pages = pptx::slides(&pkg).map_err(bad)?.len();
    let scripts = match req.scripts {
        Some(scripts) if scripts.len() != pages => return Err(bad("讲稿数量与页面数量不匹配")),
        Some(scripts) => scripts,
        None => {
            let mut scripts = ver.scripts;
            scripts.resize(pages, String::new());
            scripts
        }
    };
    let frag = pkg.to_bytes().map_err(bad)?;
    let store = st.store.lock().unwrap();
    let basis = if req.new_revision.unwrap_or(false) {
        store.bump_unit_revision(&unit.id).map_err(bad)?
    } else {
        unit.current_revision
    };
    let latest = store.latest_version(&rend.id).map_err(bad)?;
    let inc = match req.bump.as_deref() {
        Some("major") => Increment::Major,
        Some("patch") => Increment::Patch,
        _ => Increment::Minor,
    };
    let next = match latest {
        Some(v) => SemVer::parse(&v.semver).map_err(bad)?.bumped(inc),
        None => SemVer::new(1, 0, 0),
    };
    let new_ver = store
        .insert_version_with_scripts(
            &rend.id,
            next,
            basis,
            &user.display_name,
            req.note.as_deref().unwrap_or(""),
            &frag,
            "normal",
            Some(&scripts),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "version": new_ver })))
}

#[derive(Deserialize)]
struct ReplaceContentReq {
    data_base64: String,
}

/// The normal view's overwrite save (publish governance): replace
/// a draft / working version's whole content with the edited
/// fragment, in place — the row keeps its identity, number and
/// status. The store refuses closed versions (published /
/// recalled / rejected), so a published version can never be
/// rewritten through here; the client lands those edits on the
/// working draft instead (seed-working, then this route).
async fn replace_version_content(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReplaceContentReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let frag = b64d(&req.data_base64)?;
    // sanity: it must be a valid PPTX fragment
    Package::load(&frag).map_err(bad)?;
    let store = st.store.lock().unwrap();
    let ver = store.replace_draft_content(&id, &frag).map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

fn render_page_edit_preview(pkg: &Package, page: usize) -> Result<Vec<u8>, String> {
    let work = tempfile::tempdir().map_err(|error| error.to_string())?;
    let input = work.path().join("edit.pptx");
    let image = work.path().join("stage.png");
    std::fs::write(&input, pkg.to_bytes()?).map_err(|error| error.to_string())?;
    let output = std::process::Command::new(deckcraft_cli_bin())
        .arg("render")
        .arg(&input)
        .args(["--slide", &page.to_string(), "--scale", "1", "--edit"])
        .arg(&image)
        .output()
        .map_err(|error| format!("启动 DeckCraft 预览失败：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "DeckCraft 预览失败：{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    std::fs::read(image).map_err(|error| error.to_string())
}

// ---------------- custom groups / shares / library (§3.17, §7.7) ----------------

#[derive(Deserialize)]
struct CGroupReq {
    name: String,
}

async fn create_custom_group(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CGroupReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let id = store
        .create_custom_group(&user.id, &req.name)
        .map_err(bad)?;
    Ok(Json(json!({ "id": id })))
}

async fn list_custom_groups(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let groups = store.list_custom_groups_for(&user.id).map_err(bad)?;
    Ok(Json(json!({ "groups": groups })))
}

#[derive(Deserialize)]
struct MemberReq {
    user_id: String,
}

async fn add_custom_group_member(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MemberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_, owner) = store
        .custom_group(&id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if owner != user.id && user.role != "super" {
        return Err(forbidden());
    }
    store
        .add_custom_group_member(&id, &req.user_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_custom_group_member(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MemberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_, owner) = store
        .custom_group(&id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if owner != user.id && user.id != req.user_id && user.role != "super" {
        return Err(forbidden());
    }
    store
        .remove_custom_group_member(&id, &req.user_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ShareReq {
    item_kind: String, // showroom | assembly | unit | index | product
    item_id: String,
    target_kind: String, // user | dept | group
    target_id: String,
    note: Option<String>,
    // Group-share lifetime in days (share-code ruling
    // 2026-11-30): absent or non-positive = never expires.
    // Only group shares carry an expiry in this phase.
    valid_days: Option<i64>,
}

fn validate_share_target(
    store: &Store,
    user: &UserRec,
    target_kind: &str,
    target_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    match target_kind {
        "user" => {
            if !store
                .list_users()
                .map_err(bad)?
                .iter()
                .any(|u| u.id == target_id)
            {
                return Err(bad("目标用户不存在"));
            }
        }
        "dept" => {
            if !store
                .list_departments()
                .map_err(bad)?
                .iter()
                .any(|d| d.id == target_id)
            {
                return Err(bad("目标部门不存在"));
            }
        }
        "group" => {
            let members = store.custom_group_members(target_id).map_err(bad)?;
            if !members.iter().any(|m| m == &user.id) {
                return Err(forbidden());
            }
        }
        _ => return Err(bad("target_kind 只能是 user、dept 或 group")),
    }
    Ok(())
}

async fn create_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // the sharer must actually hold the item
    let title = match req.item_kind.as_str() {
        "showroom" => {
            let item = store
                .get_showroom(&req.item_id)
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            if !store.showroom_item_access(&user, &item).map_err(bad)? {
                return Err(forbidden());
            }
            item.title.clone()
        }
        "assembly" => {
            let mine = store.list_assemblies(&user.id).map_err(bad)?;
            let a = mine
                .iter()
                .find(|a| a["id"] == req.item_id)
                .ok_or_else(|| not_found())?;
            a["name"].as_str().unwrap_or("组装").to_string()
        }
        "unit" => {
            let unit = store
                .list_units(None)
                .map_err(bad)?
                .into_iter()
                .find(|u| u.id == req.item_id)
                .ok_or_else(|| not_found())?;
            if !store.unit_access(&user, &unit).map_err(bad)? {
                return Err(forbidden());
            }
            unit.name.clone()
        }
        "index" => {
            let index = store
                .list_indexes(None)
                .map_err(bad)?
                .into_iter()
                .find(|x| x.id == req.item_id)
                .ok_or_else(|| not_found())?;
            if !store.index_access(&user, &index).map_err(bad)? {
                return Err(forbidden());
            }
            index.name.clone()
        }
        "product" => {
            // Product module phase 1: the sharer must hold the
            // product under the same funnel its reads use
            // (owner / dispatched / a share reaching them).
            let p = match store.get_product(&req.item_id) {
                Ok(p) => p,
                Err(_) => return Err(not_found()),
            };
            if !store.product_access(&user, &p).map_err(bad)? {
                return Err(forbidden());
            }
            p.name.clone()
        }
        _ => return Err(bad("item_kind 只能是 showroom、assembly、unit、index 或 product")),

    };
    validate_share_target(&store, &user, &req.target_kind, &req.target_id)?;
    // Share expiry (share-code ruling 2026-11-30): only group
    // shares carry one — the client's presets are 1 / 5 / 7 /
    // 30 days, absent or non-positive keeps the share open.
    // Person / dept shares never expire in this phase, and
    // the link form has no server record at all.
    let expires_ms = if req.target_kind == "group" {
        match req.valid_days {
            Some(d) if d > 0 => qimu_core::auth::now_ms() + d.min(3650) * 86_400_000,
            _ => 0,
        }
    } else {
        0
    };
    let (id, code) = store
        .create_share_coded(
            &req.item_kind,
            &req.item_id,
            &title,
            &user.id,
            &req.target_kind,
            &req.target_id,
            req.note.as_deref().unwrap_or("").trim(),
            expires_ms,
        )
        .map_err(bad)?;
    Ok(Json(json!({ "share_id": id, "code": code, "expires_ms": expires_ms })))
}

/// Revalidate a share's payload at read / accept time: the share
/// record alone is not proof the content is still there. Showroom
/// items must still exist and pass the same access funnel the read
/// surfaces use (`showroom_item_access` — a rejected, deleted or
/// no-longer-reachable item fails it); assemblies must still exist
/// in their owner's list (the share itself is the access grant);
/// units and indexes must still exist (not deleted or trashed) —
/// for them, too, the share itself is the access grant, and their
/// read funnels count it (`unit_access` / `index_access`).
fn share_item_still_valid(store: &Store, user: &UserRec, share: &Value) -> SResult<bool> {
    let item_id = share["item_id"].as_str().unwrap_or("");
    match share["item_kind"].as_str() {
        Some("product") => {
            // Existence only (assembly-style): the share itself
            // is the access grant, and product_access honors it
            // at read time.
            Ok(store.get_product(item_id).is_ok())
        }
        Some("assembly") => {
            let from = share["from_user"].as_str().unwrap_or("");
            Ok(store
                .list_assemblies(from)?
                .iter()
                .any(|a| a["id"] == item_id))
        }
        Some("unit") => Ok(store
            .list_units(None)?
            .iter()
            .any(|u| u.id == item_id)),
        Some("index") => Ok(store
            .list_indexes(None)?
            .iter()
            .any(|x| x.id == item_id)),
        _ => match store.get_showroom(item_id)? {
            Some(item) => store.showroom_item_access(user, &item),
            None => Ok(false),
        },
    }
}

/// Shares landing in my inbox: targeted at me directly, or at a
/// department I belong to (incl. sub-department reach). Group shares
/// live in the group space instead.
async fn list_inbox(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let my_depts = store.user_dept_ids(&user.id).map_err(bad)?;
    let library = store.list_library(&user.id).map_err(bad)?;
    let mut out = Vec::new();
    for s in store.list_shares().map_err(bad)? {
        if s["from_user"] == user.id {
            continue;
        }
        let visible = match s["target_kind"].as_str() {
            Some("user") => s["target_id"] == user.id,
            Some("dept") => {
                let t = s["target_id"].as_str().unwrap_or("");
                let mut v = false;
                for d in &my_depts {
                    if store.dept_within(d, t).map_err(bad)? {
                        v = true;
                        break;
                    }
                }
                v
            }
            _ => false,
        };
        if visible && !share_expired(&s) && share_item_still_valid(&store, &user, &s).map_err(bad)? {
            let mut s = s;
            s["in_library"] = json!(library.iter().any(|e| e["item_id"] == s["item_id"]));
            out.push(s);
        }
    }
    Ok(Json(json!({ "shares": out })))
}

fn group_space_items(store: &Store, user: &UserRec) -> SResult<Vec<Value>> {
    let groups = store.list_custom_groups_for(&user.id)?;
    let shares = store.list_shares()?;
    let mut out = Vec::new();
    for g in &groups {
        let mut items = Vec::new();
        for s in &shares {
            if s["target_kind"] == "group"
                && s["target_id"] == g["id"]
                && !share_expired(s)
                && share_item_still_valid(store, user, s)?
            {
                items.push(s.clone());
            }
        }
        out.push(json!({ "group": g, "items": items }));
    }
    Ok(out)
}

/// Group space: shares targeted at custom groups I belong to, grouped.
async fn group_space(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let out = group_space_items(&store, &user).map_err(bad)?;
    Ok(Json(json!({ "spaces": out })))
}

#[derive(Deserialize)]
struct AcceptReq {
    folder: Option<String>,
}

async fn accept_share(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<AcceptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| not_found())?;
    // An expired share is closed (share-code ruling
    // 2026-11-30): the row stays for the record, but it can
    // no longer be accepted — by targeted recipients or by
    // code claimers alike.
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    // must be a legitimate recipient (same rules as inbox / group space)
    let my_depts = store.user_dept_ids(&user.id).map_err(bad)?;
    let recipient = match share["target_kind"].as_str() {
        Some("user") => share["target_id"] == user.id,
        Some("dept") => {
            let t = share["target_id"].as_str().unwrap_or("");
            let mut v = false;
            for d in &my_depts {
                if store.dept_within(d, t).map_err(bad)? {
                    v = true;
                    break;
                }
            }
            v
        }
        Some("group") => store
            .custom_group_members(share["target_id"].as_str().unwrap_or(""))
            .map_err(bad)?
            .iter()
            .any(|m| m == &user.id),
        _ => false,
    };
    // A user who resolved this share by its code claimed it
    // (resolve_share records the claim): the code is the
    // credential, so a claimer accepts on the same footing
    // as a targeted recipient.
    let recipient = recipient || store.share_claimed_by(&id, &user.id).map_err(bad)?;
    if !recipient {
        return Err(forbidden());
    }
    // The share record alone is not proof: revalidate the payload
    // the way save_to_library does — gone is 404, unreachable is 403.
    match share["item_kind"].as_str() {
        Some("assembly" | "unit" | "index" | "product") => {
            if !share_item_still_valid(&store, &user, &share).map_err(bad)? {
                return Err(not_found());
            }
        }
        _ => {
            let item = store
                .get_showroom(share["item_id"].as_str().unwrap_or(""))
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            if !store.showroom_item_access(&user, &item).map_err(bad)? {
                return Err(forbidden());
            }
        }
    }
    let lib_id = store
        .add_library_entry(
            &user.id,
            share["item_kind"].as_str().unwrap_or("showroom"),
            share["item_id"].as_str().unwrap_or(""),
            share["title"].as_str().unwrap_or(""),
            req.folder.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "library_id": lib_id })))
}

#[derive(Deserialize)]
struct ResolveShareReq {
    code: String,
}

/// Normalize a typed share code: case-insensitive, with
/// grouping separators (hyphens, spaces) ignored.
fn normalize_share_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// Resolve a share by its code (share-code ruling
/// 2026-11-30): any signed-in org member holding the code
/// may resolve it — the code is the credential. Resolving
/// claims the share for the caller, after which it reaches
/// them exactly like a targeted share (open + accept run
/// through the usual funnels). Expired codes answer with
/// the named cause; the share row itself is never deleted.
async fn resolve_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ResolveShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let code = normalize_share_code(&req.code);
    if code.len() < 6 {
        return Err(bad("分享码无效"));
    }
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["code"].as_str() == Some(code.as_str()));
    let Some(share) = share else {
        return Err(bad("分享码无效"));
    };
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    // The payload must still exist. Existence only — access
    // is what the code itself grants, so the recipient-based
    // funnels do not apply here.
    let item_id = share["item_id"].as_str().unwrap_or("");
    let exists = match share["item_kind"].as_str() {
        Some("assembly") => store
            .list_assemblies(share["from_user"].as_str().unwrap_or(""))
            .map_err(bad)?
            .iter()
            .any(|a| a["id"] == item_id),
        Some("unit") => store
            .list_units(None)
            .map_err(bad)?
            .iter()
            .any(|u| u.id == item_id),
        Some("index") => store
            .list_indexes(None)
            .map_err(bad)?
            .iter()
            .any(|x| x.id == item_id),
        _ => store.get_showroom(item_id).map_err(bad)?.is_some(),
    };
    if !exists {
        return Err(bad("分享内容已不存在"));
    }
    store
        .claim_share(share["id"].as_str().unwrap_or(""), &user.id)
        .map_err(bad)?;
    Ok(Json(json!({ "share": share })))
}

// ---------------- true-link shares (token links, 2026-11-30) ----------------
//
// The link channel's real form (true-link ruling
// 2026-11-30, DESIGN in qimu-truelink): the sender uploads
// the share package, the server holds it in the
// content-addressed file store, and the shareable string
// is `qimu://s/<token>` — the token is the credential.
// All three doors sit behind the same named `auth()` as
// the share-code channel (DESIGN §4): the token works for
// any org member who holds it, and for nobody else.

/// True-link lifetime: a fixed 30 days (DESIGN §3).
const LINK_SHARE_TTL_MS: i64 = 30 * 86_400_000;

/// Decoded package cap for one link share (DESIGN §2).
const LINK_SHARE_MAX_BYTES: usize = 200 * 1024 * 1024;

/// Extract the token from whatever the caller pasted: the
/// full `qimu://s/<token>` string or the bare token. The
/// stored form is validated by shape (32 lowercase hex).
fn link_token_of(raw: &str) -> Option<String> {
    let text = raw.trim();
    let candidate = match text.find("qimu://s/") {
        Some(at) => text[at + "qimu://s/".len()..]
            .split_whitespace()
            .next()
            .unwrap_or(""),
        None => text.split_whitespace().next().unwrap_or(""),
    };
    let token = candidate.trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ','));
    if token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(token.to_lowercase())
    } else {
        None
    }
}

#[derive(Deserialize)]
struct CreateLinkShareReq {
    title: String,
    kind: String, // deck | index | version | pages | product
    note: Option<String>,
    file_name: Option<String>,
    data_base64: String,
}

async fn create_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateLinkShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !matches!(
        req.kind.as_str(),
        "deck" | "index" | "version" | "pages" | "product"
    ) {
        return Err(bad("kind 只能是 deck、index、version、pages 或 product"));
    }
    let bytes = b64d(&req.data_base64)?;
    if bytes.is_empty() {
        return Err(bad("分享包为空"));
    }
    if bytes.len() > LINK_SHARE_MAX_BYTES {
        return Err(bad("分享包超过 200 MB 上限"));
    }
    let store = st.store.lock().unwrap();
    let file_hash = store.file_put(&bytes).map_err(bad)?;
    let token = qimu_core::auth::new_link_token();
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let expires_ms = qimu_core::auth::now_ms() + LINK_SHARE_TTL_MS;
    let file_name = req
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("share.pptx")
        .to_string();
    store
        .create_link_share(
            &token_hash,
            req.title.trim(),
            &req.kind,
            req.note.as_deref().unwrap_or("").trim(),
            &user.id,
            &file_hash,
            &file_name,
            bytes.len() as i64,
            expires_ms,
        )
        .map_err(bad)?;
    // Lazy expiry sweep (DESIGN §3): creation keeps the
    // table clean without a background job.
    let _ = store.sweep_expired_link_shares();
    Ok(Json(json!({
        "link": format!("qimu://s/{token}"),
        "token": token,
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
struct LinkTokenReq {
    token: String,
}

/// Shared lookup for resolve / claim: extract the token,
/// hash it, load the row, and enforce expiry (an expired
/// link is deleted on first touch and answers as expired,
/// DESIGN §3).
fn live_link_share(store: &Store, raw: &str) -> Result<(String, Value), (StatusCode, Json<Value>)> {
    let token = link_token_of(raw).ok_or_else(|| bad("链接无效"))?;
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let share = store
        .get_link_share(&token_hash)
        .map_err(bad)?
        .ok_or_else(|| bad("链接无效或已被删除"))?;
    if share["expires_ms"].as_i64().unwrap_or(0) > 0
        && share["expires_ms"].as_i64().unwrap_or(0) <= qimu_core::auth::now_ms()
    {
        let _ = store.delete_link_share(&token_hash);
        return Err(bad("分享已过期"));
    }
    Ok((token, share))
}

/// Resolve a true link to its summary (DESIGN §2): the
/// token is the credential; any named org member holding
/// it may resolve. Nothing is recorded — possession is
/// the whole grant, and claiming is the download itself.
async fn resolve_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkTokenReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_token, share) = live_link_share(&store, &req.token)?;
    Ok(Json(json!({
        "share": {
            "title": share["title"],
            "kind": share["kind"],
            "note": share["note"],
            "from_name": share["from_name"],
            "size": share["size"],
            "created_ms": share["created_ms"],
            "expires_ms": share["expires_ms"],
        }
    })))
}

/// Claim a true link: download the package (DESIGN §2).
/// The client lands it through its local import pipeline,
/// the same door a pasted file link takes.
async fn claim_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkTokenReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_token, share) = live_link_share(&store, &req.token)?;
    let bytes = store
        .file_get(share["file_hash"].as_str().unwrap_or(""))
        .map_err(bad)?;
    Ok(Json(json!({
        "title": share["title"],
        "kind": share["kind"],
        "file_name": share["file_name"],
        "data_base64": b64e(&bytes),
    })))
}

#[derive(Deserialize)]
struct SaveLibraryReq {
    item_kind: String, // showroom only, for now
    item_id: String,
    folder: Option<String>,
}

/// Save a showroom item into my library — the same library entry
/// the share-accept path creates, for items that reached me
/// through the plaza or a group space rather than an inbox share
/// (the deck detail's 保存到我的库 button). The access gate is
/// the showroom access funnel, identical to share creation and
/// item export: anything I may open, I may save. Idempotent —
/// an existing entry is returned unchanged.
async fn save_to_library(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SaveLibraryReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if req.item_kind != "showroom" {
        return Err(bad("item_kind 只能是 showroom"));
    }
    let store = st.store.lock().unwrap();
    let item = store
        .get_showroom(&req.item_id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if !store.showroom_item_access(&user, &item).map_err(bad)? {
        return Err(forbidden());
    }
    if let Some(e) = store
        .list_library(&user.id)
        .map_err(bad)?
        .iter()
        .find(|e| e["item_kind"] == "showroom" && e["item_id"] == req.item_id)
    {
        return Ok(Json(json!({ "library_id": e["id"] })));
    }
    let lib_id = store
        .add_library_entry(
            &user.id,
            "showroom",
            &item.id,
            &item.title,
            req.folder.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "library_id": lib_id })))
}

async fn list_library(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let entries = store.list_library(&user.id).map_err(bad)?;
    Ok(Json(json!({ "entries": entries })))
}

async fn remove_library_entry(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.remove_library_entry(&id, &user.id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Export a showroom item's deck at item level: live item + (source
/// group visible OR item shared to me / in my library / mine). A
/// guest session exports a live org_public item through the same
/// funnel, always as the company edition (org-model G2).
async fn export_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let guest = has_guest_session(&st, &headers);
    let (entries, source, exporter, kind) = {
        let store = st.store.lock().unwrap();
        let item = store
            .get_showroom(&id)
            .map_err(bad)?
            .ok_or_else(|| not_found())?;
        let exporter: Option<UserRec> = match auth_res {
            Ok(user) => {
                if !store.showroom_item_access(&user, &item).map_err(bad)? {
                    return Err(not_found());
                }
                Some(user)
            }
            Err(e) => {
                if !guest || !store.guest_item_visible(&item) {
                    return Err(e);
                }
                None
            }
        };
        let idx_id = item
            .source_index_id
            .clone()
            .ok_or_else(|| bad("该条目没有来源索引"))?;
        let commit = match &item.commit_id {
            Some(cid) => store.get_commit(cid).map_err(bad)?,
            None => {
                let head = store
                    .branch_head(&idx_id, "main")
                    .map_err(bad)?
                    .ok_or_else(|| bad("来源索引尚无提交"))?;
                store.get_commit(&head).map_err(bad)?
            }
        };
        // Publish pins applied: the export assembles the
        // formal version the push confirmed, not whatever the
        // entries would resolve to today.
        let entries = store.pinned_commit_entries(&item, &commit).map_err(bad)?;
        let source = SourceRef {
            index_id: idx_id,
            branch: "main".to_string(),
            commit_id: commit.id.clone(),
            tag: None,
        };
        // Guests always receive the company edition; named
        // exporters keep their choice of kind.
        let kind = if exporter.is_some() {
            req.kind.as_deref().unwrap_or("personal")
        } else {
            "company"
        };
        (entries, source, exporter, kind)
    };
    let (deck, manifest, page_count) = build_export(
        &st,
        exporter.as_ref(),
        &entries,
        Some(source),
        kind,
        req.include_notes.unwrap_or(false),
    )?;
    Ok(Json(json!({
        "page_count": page_count,
        "manifest": manifest,
        "data_base64": b64e(&deck),
    })))
}

/// Convert an assembled deck PPTX to PDF with the DeckCraft CLI
/// (file.export via `run --export`): the same subprocess pattern as
/// the thumbnail renderer. `form` picks the file.export layout —
/// "slides" (one slide per page), "handout" (6 slides per sheet),
/// "notes" (slide + speaker notes per page); `page` restricts the
/// export to one 0-based deck page. textLayer is pinned on: the PDF
/// carries a real (invisible) text layer over the rasterised slide
/// artwork, so text stays selectable/searchable — the artwork itself
/// is raster at file.export's default 200 dpi, not vector paths
/// (deckcraft-pdf's own model; tools/verify_pdf_export.py is the
/// CI-side evidence gate for exactly this distinction).
fn deck_to_pdf(
    root: &std::path::Path,
    tag: &str,
    deck: &[u8],
    form: &str,
    page: Option<usize>,
) -> Result<Vec<u8>, String> {
    let bin = deckcraft_cli_bin();
    let work = root
        .join("pdf")
        .join(format!(".work-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let cleanup = |work: &std::path::Path| {
        let _ = std::fs::remove_dir_all(work);
    };
    let pptx = work.join("deck.pptx");
    std::fs::write(&pptx, deck).map_err(|e| e.to_string())?;
    let out_pdf = work.join("out.pdf");
    let mut params = json!({ "textLayer": true });
    match form {
        "handout" => {
            params["layout"] = json!("handouts");
            params["perPage"] = json!(6);
        }
        "notes" => {
            params["layout"] = json!("notes");
        }
        _ => {
            params["layout"] = json!("slides");
        }
    }
    if let Some(p) = page {
        params["slides"] = json!([p]);
    }
    let out = std::process::Command::new(&bin)
        .arg("run")
        .arg("--in")
        .arg(&pptx)
        .arg("--export")
        .arg(&out_pdf)
        .arg("--export-params")
        .arg(params.to_string())
        .output()
        .map_err(|e| format!("启动 deckcraft-cli 失败（{bin}）: {e}"))?;
    if !out.status.success() || !out_pdf.exists() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        cleanup(&work);
        return Err(format!("deckcraft-cli 导出 PDF 失败: {stderr}"));
    }
    let bytes = std::fs::read(&out_pdf).map_err(|e| e.to_string())?;
    cleanup(&work);
    if bytes.is_empty() {
        return Err("DeckCraft 导出未产出 PDF".into());
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct PdfExportReq {
    kind: Option<String>,
    form: Option<String>,
    page: Option<usize>,
    include_notes: Option<bool>,
}

/// Export a showroom item's deck as PDF (Q21): the same access funnel
/// as export_showroom (named users by item access; a guest session
/// only for a live org_public item, always the company edition), then
/// the assembled deck goes through DeckCraft file.export. `form`:
/// "slides" (default) | "handout" | "notes"; `page`: one 0-based
/// deck-global page instead of the whole deck. Coexists with the
/// PPTX export — build_export is shared, neither path touches the
/// other's output.
async fn export_showroom_pdf(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PdfExportReq>,
) -> Api<Value> {
    let form = match req.form.as_deref().unwrap_or("slides") {
        f @ ("slides" | "handout" | "notes") => f.to_string(),
        other => return Err(bad(format!("未知 PDF 版式：{other}"))),
    };
    let auth_res = auth(&st, &headers);
    let guest = has_guest_session(&st, &headers);
    let (entries, source, exporter, kind) = {
        let store = st.store.lock().unwrap();
        let item = store
            .get_showroom(&id)
            .map_err(bad)?
            .ok_or_else(|| not_found())?;
        let exporter: Option<UserRec> = match auth_res {
            Ok(user) => {
                if !store.showroom_item_access(&user, &item).map_err(bad)? {
                    return Err(not_found());
                }
                Some(user)
            }
            Err(e) => {
                if !guest || !store.guest_item_visible(&item) {
                    return Err(e);
                }
                None
            }
        };
        let idx_id = item
            .source_index_id
            .clone()
            .ok_or_else(|| bad("该条目没有来源索引"))?;
        let commit = match &item.commit_id {
            Some(cid) => store.get_commit(cid).map_err(bad)?,
            None => {
                let head = store
                    .branch_head(&idx_id, "main")
                    .map_err(bad)?
                    .ok_or_else(|| bad("来源索引尚无提交"))?;
                store.get_commit(&head).map_err(bad)?
            }
        };
        // Publish pins applied: the export assembles the
        // formal version the push confirmed, not whatever the
        // entries would resolve to today.
        let entries = store.pinned_commit_entries(&item, &commit).map_err(bad)?;
        let source = SourceRef {
            index_id: idx_id,
            branch: "main".to_string(),
            commit_id: commit.id.clone(),
            tag: None,
        };
        // Guests always receive the company edition; named
        // exporters keep their choice of kind.
        let kind = if exporter.is_some() {
            req.kind.as_deref().unwrap_or("personal")
        } else {
            "company"
        };
        (entries, source, exporter, kind)
    };
    // The notes form is pointless without the speaker scripts written
    // back into the deck's notes pages, so it implies include_notes.
    let include_notes = req.include_notes.unwrap_or(form == "notes");
    let (deck, _manifest, page_count) = build_export(
        &st,
        exporter.as_ref(),
        &entries,
        Some(source),
        kind,
        include_notes,
    )?;
    if let Some(p) = req.page {
        if (p as i64) >= page_count {
            return Err(bad("页码超出演示稿页数"));
        }
    }
    let pdf = deck_to_pdf(&st.data_dir, &id, &deck, &form, req.page).map_err(bad)?;
    Ok(Json(json!({
        "page_count": if req.page.is_some() { 1 } else { page_count },
        "form": form,
        "data_base64": b64e(&pdf),
    })))
}

#[derive(Deserialize)]
struct AssemblyReq {
    name: String,
    entries: Vec<IndexEntry>,
}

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

fn product_json(store: &Store, p: &ProductRec, with_materials: bool) -> SResult<Value> {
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
fn own_product(
    store: &Store,
    user: &UserRec,
    id: &str,
) -> Result<ProductRec, (StatusCode, Json<Value>)> {
    match store.get_product(id) {
        Ok(p) if p.owner_id == user.id || user.role == "super" => Ok(p),
        _ => Err(not_found()),
    }
}

async fn list_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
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
struct ProductReq {
    name: String,
    #[serde(default)]
    intro: String,
    folder_id: Option<String>,
}

async fn create_product_h(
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

async fn get_product_h(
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

#[derive(Deserialize)]
struct ProductPatchReq {
    name: Option<String>,
    intro: Option<String>,
    cover_ref: Option<String>,
    // Absent = keep, null = clear, string = set.
    folder_id: Option<Value>,
}

async fn patch_product_h(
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

async fn delete_product_h(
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
struct ProductMaterialReq {
    kind: String, // ppt | pdf | link
    #[serde(default)]
    title: String,
    #[serde(default)]
    ref_kind: String, // ppt: deck | index
    #[serde(default)]
    ref_id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    url: String,
}

/// One material's shape rules, shared by the personal face
/// and the phase-2 admin face.
fn validate_product_material(req: &ProductMaterialReq) -> Result<(), (StatusCode, Json<Value>)> {
    match req.kind.as_str() {
        "ppt" => {
            if !matches!(req.ref_kind.as_str(), "deck" | "index") || req.ref_id.trim().is_empty() {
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

async fn add_product_material_h(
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

async fn delete_product_material_h(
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

async fn list_product_folders_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let out: Vec<Value> = store
        .list_product_folders()
        .map_err(bad)?
        .into_iter()
        .filter(|f| f.owner_id == user.id || f.origin == "admin")
        .map(|f| serde_json::to_value(&f).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "folders": out })))
}

#[derive(Deserialize)]
struct ProductFolderReq {
    name: String,
}

async fn create_product_folder_h(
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

async fn delete_product_folder_h(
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
async fn dispatched_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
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

fn require_super(user: &UserRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role != "super" {
        return Err(forbidden());
    }
    Ok(())
}

fn admin_product(store: &Store, id: &str) -> Result<ProductRec, (StatusCode, Json<Value>)> {
    match store.get_product(id) {
        Ok(p) if p.origin == "admin" => Ok(p),
        _ => Err(not_found()),
    }
}

async fn list_admin_products_h(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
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

async fn create_admin_product_h(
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

async fn patch_admin_product_h(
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

async fn delete_admin_product_h(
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
struct ProductShelfReq {
    on: bool,
}

async fn shelf_admin_product_h(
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

async fn add_admin_product_material_h(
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

async fn delete_admin_product_material_h(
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

async fn create_admin_product_folder_h(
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

async fn delete_admin_product_folder_h(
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

async fn list_assemblies(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let list = store.list_assemblies(&user.id).map_err(bad)?;
    Ok(Json(json!({ "assemblies": list })))
}

async fn create_assembly(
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
struct AssemblyExportReq {
    kind: Option<String>,
    include_notes: Option<bool>,
}

async fn export_assembly(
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
async fn peer_ip_layer(
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Ok(v) = addr.ip().to_string().parse::<axum::http::HeaderValue>() {
        req.headers_mut().insert("x-qimu-peer-ip", v);
    }
    next.run(req).await
}

// ---------------- LAN discovery (§4: clients auto-find servers) -------

/// UDP port answering discovery broadcasts; the HTTP port stays 8730.
const DISCOVERY_PORT: u16 = 8731;
const DISCOVERY_MAGIC: &[u8] = b"QIMU_DISCOVER_V1";

fn machine_name() -> String {
    std::env::var("QIMU_SERVER_NAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            std::env::var("HOSTNAME")
                .or_else(|_| std::env::var("COMPUTERNAME"))
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "启幕服务器".to_string())
}

/// The discovery protocol core: a `QIMU_DISCOVER_V1` datagram earns a
/// JSON hello naming this server and its HTTP port; anything else earns
/// silence. Pure, so the protocol is unit-testable without a network.
fn discovery_reply(payload: &[u8], http_port: u16) -> Option<String> {
    if payload != DISCOVERY_MAGIC {
        return None;
    }
    Some(
        json!({
            "app": "qimu",
            "name": machine_name(),
            "port": http_port,
            "version": env!("CARGO_PKG_VERSION"),
        })
        .to_string(),
    )
}

/// Answer discovery broadcasts with a unicast JSON hello so clients on
/// the LAN can list this server without knowing its address.
/// Best-effort: any failure is logged and never affects the HTTP service.
/// Hourly beat for the pending-submission retention sweep
/// (the startup pass runs inline in main). One hour is far
/// below the day-granularity of the retention window, so the
/// effective expiry lag stays within an hour of the deadline.
async fn submission_ttl_task(st: St) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
    tick.tick().await; // the immediate first tick stands in for the startup pass
    loop {
        tick.tick().await;
        let swept = {
            let store = st.store.lock().unwrap();
            store.sweep_expired_submissions(qimu_core::auth::now_ms())
        };
        match swept {
            Ok(ids) if !ids.is_empty() => {
                println!(
                    "投稿过期清扫：{} 份待审投稿已过期，暂存已清理",
                    ids.len()
                );
            }
            Ok(_) => {}
            Err(e) => eprintln!("投稿过期清扫失败：{e}"),
        }
    }
}

async fn discovery_task(http_port: u16) {
    let sock = match tokio::net::UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("discovery: cannot bind UDP {DISCOVERY_PORT}: {e}");
            return;
        }
    };
    println!("qimu-server discovery on udp://0.0.0.0:{DISCOVERY_PORT}");
    let mut buf = [0u8; 512];
    loop {
        match sock.recv_from(&mut buf).await {
            Ok((n, src)) => {
                if let Some(hello) = discovery_reply(&buf[..n], http_port) {
                    let _ = sock.send_to(hello.as_bytes(), src).await;
                }
            }
            Err(e) => {
                eprintln!("discovery: recv error: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    #[test]
    fn magic_gets_a_hello() {
        let hello = discovery_reply(DISCOVERY_MAGIC, 8730).expect("reply");
        let v: Value = serde_json::from_str(&hello).unwrap();
        assert_eq!(v["app"], "qimu");
        assert_eq!(v["port"], 8730);
        assert!(v["name"].as_str().is_some_and(|n| !n.is_empty()));
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn anything_else_gets_silence() {
        assert!(discovery_reply(b"QIMU_DISCOVER_V2", 8730).is_none());
        assert!(discovery_reply(b"", 8730).is_none());
        assert!(discovery_reply(b" QIMU_DISCOVER_V1", 8730).is_none());
    }
}

#[cfg(test)]
mod collaboration_tests {
    use super::*;

    fn user(id: &str, name: &str, role: &str, disabled: bool) -> UserRec {
        UserRec {
            id: id.into(),
            username: name.into(),
            display_name: name.into(),
            dept_id: Some("dept".into()),
            role: role.into(),
            disabled,
            must_change_password: false,
        }
    }

    #[test]
    fn members_cannot_enumerate_org_contacts() {
        let departments = vec![DeptRec {
            id: "dept".into(),
            name: "技术部".into(),
            parent_id: None,
        }];
        let users = vec![user("u1", "alice", "member", false)];
        assert!(contact_rows("member", &departments, users, "").is_empty());
    }

    #[test]
    fn admins_get_filtered_enabled_contacts() {
        let departments = vec![DeptRec {
            id: "dept".into(),
            name: "技术部".into(),
            parent_id: None,
        }];
        let users = vec![
            user("u1", "alice", "member", false),
            user("u2", "bob", "member", true),
        ];
        let rows = contact_rows("dept_admin", &departments, users, "ali");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "u1");
        assert_eq!(rows[0]["dept_name"], "技术部");
    }

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(
                std::env::temp_dir()
                    .join(format!("qimu-server-test-{}-{nonce}", std::process::id())),
            )
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn group_share_requires_membership_and_reaches_only_members() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let group_id = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&group_id, &bob.id).unwrap();

        assert!(validate_share_target(&store, &alice, "group", &group_id).is_ok());
        assert!(validate_share_target(&store, &bob, "group", &group_id).is_ok());
        let denied = validate_share_target(&store, &outsider, "group", &group_id).unwrap_err();
        assert_eq!(denied.0, StatusCode::FORBIDDEN);

        let item = store
            .insert_showroom("演示稿", "", None, None, "Alice", "live")
            .unwrap();
        store
            .create_share(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "请查收",
            )
            .unwrap();

        let bob_spaces = group_space_items(&store, &bob).unwrap();
        assert_eq!(bob_spaces.len(), 1);
        assert_eq!(bob_spaces[0]["group"]["id"], group_id);
        assert_eq!(bob_spaces[0]["items"][0]["item_id"], item.id);
        assert_eq!(bob_spaces[0]["items"][0]["note"], "请查收");
        assert!(group_space_items(&store, &outsider)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn unit_and_index_group_shares_reach_members_and_validate() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let team = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&team, &bob.id).unwrap();

        // The content group is visible to none of them through
        // capabilities, so only a share can grant access.
        let content = store.create_group("内容组").unwrap();
        let unit = store
            .create_unit("内容块", None, &content.id, "Alice", "zh", "")
            .unwrap();
        let index = store
            .create_index("索引", None, &content.id, "Alice", "private", Vec::new())
            .unwrap();
        assert!(!store.unit_access(&bob, &unit).unwrap());
        assert!(!store.index_access(&bob, &index).unwrap());

        store
            .create_share(
                "unit",
                &unit.id,
                &unit.name,
                &alice.id,
                "group",
                &team,
                "",
            )
            .unwrap();
        store
            .create_share(
                "index",
                &index.id,
                &index.name,
                &alice.id,
                "group",
                &team,
                "",
            )
            .unwrap();

        // The member's group space lists both kinds; the share
        // itself grants him read access; the outsider gets
        // neither.
        let bob_spaces = group_space_items(&store, &bob).unwrap();
        assert_eq!(bob_spaces.len(), 1);
        let kinds: Vec<&str> = bob_spaces[0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["item_kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"unit") && kinds.contains(&"index"));
        assert!(store.unit_access(&bob, &unit).unwrap());
        assert!(store.index_access(&bob, &index).unwrap());
        assert!(group_space_items(&store, &outsider)
            .unwrap()
            .is_empty());
        assert!(!store.unit_access(&outsider, &unit).unwrap());

        // Once the unit is trashed, its share stops validating
        // and drops out of the group space; the index share is
        // unaffected.
        store
            .trash_add("unit", &unit.id, &unit.name, "", &alice.id)
            .unwrap();
        let bob_spaces = group_space_items(&store, &bob).unwrap();
        let remaining: Vec<&str> = bob_spaces[0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["item_kind"].as_str().unwrap())
            .collect();
        assert_eq!(remaining, vec!["index"]);
    }

    #[test]
    fn group_share_expiry_closes_and_code_claims_reach() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let group_id = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&group_id, &bob.id).unwrap();
        let item = store
            .insert_showroom("演示稿", "", None, None, "Alice", "live")
            .unwrap();
        let now = qimu_core::auth::now_ms();

        // A live coded group share reaches members and carries
        // an 8-char unambiguous code.
        let (live_id, live_code) = store
            .create_share_coded(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "",
                now + 60_000,
            )
            .unwrap();
        assert_eq!(live_code.len(), 8);
        assert!(live_code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        assert!(!live_code.chars().any(|c| "0O1IL".contains(c)));
        let bob_spaces = group_space_items(&store, &bob).unwrap();
        assert_eq!(bob_spaces[0]["items"].len(), 1);
        assert_eq!(bob_spaces[0]["items"][0]["code"], live_code);

        // An already-expired share is closed from birth:
        // invisible in the group space and no access grant —
        // a code claim on it changes nothing.
        let (dead_id, dead_code) = store
            .create_share_coded(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "",
                now - 1_000,
            )
            .unwrap();
        assert_ne!(live_code, dead_code);
        let bob_spaces = group_space_items(&store, &bob).unwrap();
        assert_eq!(bob_spaces[0]["items"].len(), 1);
        let shares = store.list_shares().unwrap();
        let dead = shares.iter().find(|s| s["id"] == dead_id).unwrap();
        assert!(share_expired(dead));
        let live = shares.iter().find(|s| s["id"] == live_id).unwrap();
        assert!(!share_expired(live));
        store.claim_share(&dead_id, &outsider.id).unwrap();
        assert!(!store.showroom_item_access(&outsider, &item).unwrap());

        // Claiming the live share by code makes it reach the
        // claimer like a targeted recipient.
        store.claim_share(&live_id, &outsider.id).unwrap();
        assert!(store.showroom_item_access(&outsider, &item).unwrap());
    }

    #[test]
    fn showroom_rejects_tags_from_non_main_branches() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let group = store.create_group("技术").unwrap();
        let index = store
            .create_index("索引", None, &group.id, "admin", "private", Vec::new())
            .unwrap();
        let main_tag = store.create_tag(&index.id, "main", "1.0.0").unwrap();
        store.create_branch(&index.id, "draft", "main").unwrap();
        let draft_tag = store.create_tag(&index.id, "draft", "1.0.0").unwrap();

        assert_eq!(
            showroom_source_commit(&store, &index.id, Some(&main_tag.id)).unwrap(),
            main_tag.commit_id
        );
        assert_eq!(
            showroom_source_commit(&store, &index.id, None).unwrap(),
            main_tag.commit_id
        );
        assert_eq!(
            showroom_source_commit(&store, &index.id, Some(&draft_tag.id)),
            Err("只能推送主分支的发布版本".into())
        );
    }
}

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
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let state: St = Arc::new(AppState {
        store: Mutex::new(store),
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
                }))
            }),
        )
        .route("/update/releases.json", get(update_releases))
        .route("/update/:tag/:name", get(update_asset))
        .route("/v1/auth/login", post(login))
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
        .route("/v1/units/:id/use-sel", post(set_use_sel))
        .route("/v1/units/:id/lang-mount", post(set_lang_mount))
        .route("/v1/units/:id/line-order", post(set_line_order))
        .route(
            "/v1/versions/:id/reorder-pages",
            post(reorder_version_pages),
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
        .route("/v1/search", get(search))
        .route("/v1/indexes", get(list_indexes).post(create_index))
        .route("/v1/index-graphs", get(index_graphs))
        .route("/v1/indexes/:id/rename", post(rename_index))
        .route("/v1/indexes/:id/note", post(set_index_note))
        .route("/v1/indexes/:id/folder", post(move_index_to_folder))
        .route("/v1/indexes/:id/english", post(create_english_index))
        .route("/v1/indexes/:id", get(get_index))
        .route("/v1/indexes/:id/push-preview", get(index_push_preview))
        .route(
            "/v1/indexes/:id/commits",
            get(list_commits).post(post_commit),
        )
        .route("/v1/indexes/:id/branches", post(create_branch))
        .route("/v1/indexes/:id/merge/preview", post(merge_preview))
        .route("/v1/indexes/:id/merge", post(merge_execute))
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
        .with_state(state.clone());
    let port: u16 = std::env::var("QIMU_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8730);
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
