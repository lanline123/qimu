//! HTTP 传输域：服务器连接记录、REST 代理与 raw_call 请求管线。

use super::*;



// ---------------- server connections (multi-server) -----------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ConnStatus {
    Connected,
    Failed,
    LoggedOut,
    /// Legacy anonymous (guest) record state. Guest
    /// browsing was revoked (user ruling 2026-12-20 01:38):
    /// nothing enters this state any more, and standing in
    /// it grants no server access and shows no content.
    /// The variant remains so legacy records and exhaustive
    /// matches keep their shape.
    Anonymous,
}

/// This client's protocol integer (protocol compatibility,
/// 2026-12-03): sent as the `x-qimu-api` header on every REST
/// call so the server can refuse writes from a client whose
/// protocol it can no longer parse — with a Chinese {error}
/// envelope the old client renders as-is. Deliberately
/// decoupled from the package version: it moves only when
/// the wire contract changes incompatibly. The server's
/// /health declares its own `apiVersion`, its `caps`, and
/// the `minClientApi` floor; see the server crate's protocol
/// note (qimu-server main.rs).
pub(super) const CLIENT_API_VERSION: u32 = 1;
pub(super) const API_HEADER: &str = "x-qimu-api";

/// One saved server connection, persisted in ~/.qimu/servers.json as
/// {name, url, username, token, anon}. The client holds several at
/// once; one is "active" and feeds every API call (pages show the
/// active server). An anonymous record (anon = true) is a legacy
/// guest entry from before guest browsing was revoked
/// (2026-12-20 01:38): it is not a session, carries no usable
/// credential, knocks on nothing and shows no organization
/// content — seeing content takes a named login. The anon flag —
/// never token presence — is what marks the record identity-less.
#[derive(Clone)]
pub(super) struct Conn {
    pub(super) name: String,
    pub(super) url: String,
    pub(super) username: String,
    pub(super) token: Option<String>,
    pub(super) status: ConnStatus,
    pub(super) anon: bool,
    /// Protocol facts from the server's /health (apiVersion /
    /// caps / minClientApi), captured by the connect actions
    /// that already fetch /health or validate the connection
    /// (login / add-server / activation) — never by a probe
    /// of their own: an unlogged client makes
    /// no proactive server requests. All three are None when
    /// the server predates the protocol mechanism (its /health
    /// carries no apiVersion), which capability faces read as
    /// "server too old", never as "not subscribed".
    pub(super) api_version: Option<u32>,
    pub(super) caps: Option<Value>,
    pub(super) min_client_api: Option<u32>,
}

/// Zero-access knock predicate (user rulings 2026-12-02
/// and 2026-12-20 01:38 revoking guest browsing: while
/// not logged in — guest / anonymous included — the
/// client makes no server access, sees none of its
/// content, and every background patrol stops; the sole
/// exception is the install/licence statistics handshake
/// in stats_hello.rs). A connection may knock on its
/// organization server only while it stands in the live
/// named session the user established (Connected).
/// Anonymous (legacy guest), LoggedOut and Failed
/// connections never knock — not for the patrol, not for
/// a surface's first read, not for a thumbnail. The
/// connect actions themselves (the user's own named
/// login, the add-server name probe, LAN discovery,
/// manual update check) are explicit gestures and ride
/// raw_call / their own channels, never this predicate's
/// seats; none of them fetches organization content.
pub(super) fn session_may_knock(status: ConnStatus) -> bool {
    status == ConnStatus::Connected
}

pub(super) fn normalize_url(u: &str) -> String {
    u.trim().trim_end_matches('/').to_string()
}

pub(super) fn conn_display_name(url: &str) -> String {
    let host = url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split(['/', ':'])
        .next()
        .unwrap_or(url);
    if host.is_empty() {
        url.to_string()
    } else {
        host.to_string()
    }
}

/// Fetch a server's /health body (the connect actions'
/// shared first step). Callers take the display name and/or
/// the protocol record from the one response — never fetch
/// twice for the two.
pub(super) fn fetch_server_health(url: &str) -> Result<Value, String> {
    let response = raw_call(url, None, "GET", "/health", None, true)?;
    if response.get("status").and_then(Value::as_str) != Some("ok") {
        return Err("服务器健康检查未通过".into());
    }
    Ok(response)
}

/// The display name inside a /health body.
pub(super) fn health_server_name(health: &Value) -> Result<String, String> {
    health
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "服务器未返回名称，请尝试旧版本或手动填写".into())
}

pub(super) fn fetch_server_name(url: &str) -> Result<String, String> {
    health_server_name(&fetch_server_health(url)?)
}

/// Stash a /health response's protocol facts into a
/// connection record. A response without apiVersion (a
/// pre-protocol server) CLEARS the fields: the record then
/// honestly says this server predates the mechanism, which
/// is what the capability faces' version-too-low attribution
/// reads.
pub(super) fn note_conn_protocol(conn: &mut Conn, health: &Value) {
    conn.api_version = health
        .get("apiVersion")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    conn.caps = health.get("caps").filter(|c| c.is_object()).cloned();
    conn.min_client_api = health
        .get("minClientApi")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
}

pub(super) fn load_conns() -> Vec<Conn> {
    let arr = std::fs::read_to_string(qimu_home().join("servers.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    arr.iter()
        .filter_map(|v| {
            let url = normalize_url(v.get("url")?.as_str()?);
            if url.is_empty() {
                return None;
            }
            let anon = v.get("anon").and_then(|a| a.as_bool()).unwrap_or(false);
            // A legacy guest record's stored guest token is
            // dropped at load (guest browsing revoked,
            // 2026-12-20 01:38): it must never knock again,
            // and the next persist writes it away.
            let token = if anon {
                None
            } else {
                v.get("token")
                    .and_then(|t| t.as_str())
                    .filter(|t| !t.is_empty())
                    .map(|t| t.to_string())
            };
            Some(Conn {
                name: v
                    .get("name")
                    .and_then(|n| n.as_str())
                    .filter(|n| !n.is_empty())
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| conn_display_name(&url)),
                url,
                username: v
                    .get("username")
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .to_string(),
                status: if anon {
                    ConnStatus::LoggedOut // legacy guest record: not a session
                } else if token.is_some() {
                    ConnStatus::Failed // until validated at startup
                } else {
                    ConnStatus::LoggedOut
                },
                token,
                anon,
                api_version: v
                    .get("apiVersion")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as u32),
                caps: v.get("caps").filter(|c| c.is_object()).cloned(),
                min_client_api: v
                    .get("minClientApi")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as u32),
            })
        })
        .collect()
}

pub(super) fn save_conns(conns: &[Conn]) {
    let arr: Vec<Value> = conns
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "url": c.url,
                "username": c.username,
                "token": c.token,
                "anon": c.anon,
                "apiVersion": c.api_version,
                "caps": c.caps,
                "minClientApi": c.min_client_api,
            })
        })
        .collect();
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    // Audit2 X6: servers.json holds session tokens — it gets the
    // same atomic write as client-settings.json next door (a bare
    // fs::write could leave it truncated mid-crash), and a failed
    // save is logged instead of silently swallowed.
    if let Err(e) = craft_atomic::atomic_write(
        &dir.join("servers.json"),
        serde_json::to_string_pretty(&Value::Array(arr))
            .unwrap_or_default()
            .as_bytes(),
    ) {
        startup_log(&format!("save_conns failed: {e}"));
    }
}

// No guest-session issuance (user ruling 2026-12-20
// 01:38): the client never asks a server for an anonymous
// session. Unlogged — guest included — means no server
// access and no organization content; the only way in is
// the user's own named login.

/// Why a REST call failed, in the one distinction the client
/// acts on (audit issue 4): `Http` — the server answered with a
/// status, so the box is reachable and the error is a business
/// verdict; `Transport` — the request never landed (connect /
/// DNS / timeout), so the box is unreachable right now. The
/// carried string is byte-identical to the error `raw_call`
/// has always returned.
#[derive(Clone)]
pub(super) enum CallFail {
    Http(String),
    Transport(String),
    /// HTTP 401: the server answered and refused the
    /// session itself (expired / revoked token). Split
    /// from Http so the landing
    /// points can retire the dead session — patrol and
    /// every other knock stop with it (zero-access rule)
    /// instead of sweeping a corpse token forever. The
    /// carried string is the server's verdict text,
    /// exactly as Http carries it.
    Unauthorized(String),
}

impl CallFail {
    pub(super) fn into_string(self) -> String {
        match self {
            CallFail::Http(s) | CallFail::Unauthorized(s) => s,
            // A transport failure's raw text is the ureq
            // rendering — full URL, OS error and all. That
            // text is for logs, never for the user's screen
            // (user ruling 2026-12-02, the 127.0.0.1:8730
            // incident): every caller of this conversion is
            // display-bound eventually, so the translation
            // lives here, at the one conversion point, and
            // the reachability latch in App::call — which
            // matches on the CallFail kind BEFORE this
            // conversion — is untouched by it.
            CallFail::Transport(s) => humanize_transport_error(&s),
        }
    }
}

/// The business-error text of a non-success response body:
/// the server's `error` field when the body is JSON carrying
/// one, else the raw body. Shared by the ureq pipeline above
/// and the reqwest pipeline (remote.rs, async L0) so both
/// engines word a server verdict identically — the extraction
/// is the equivalence contract, so it lives in exactly one
/// place.
pub(super) fn http_error_text(text: &str) -> String {
    if let Some(error) = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .filter(|s| !s.trim().is_empty())
    {
        return error;
    }
    let trimmed = text.trim();
    // Q8：空响应体、HTML 错误页、无 error 字段的 JSON 都
    // 不是给用户看的话——原文脱敏进日志，屏幕给下一步。
    // 纯文本业务裁决（服务器的中文一句话）仍原样保留。
    let unusable = trimmed.is_empty()
        || trimmed.starts_with('<')
        || trimmed.starts_with('{')
        || trimmed.starts_with('[');
    if unusable {
        startup_log(&format!(
            "http error body (kept off screen): {}",
            crate::error_text::redact_sensitive(trimmed)
        ));
        return tr("服务器暂时出错，请稍后重试；若反复出现，请联系管理员").to_string();
    }
    text.to_string()
}

/// Translate a transport failure into the one human sentence
/// the screen may show; the raw text goes to the perf log
/// only. Business errors (the Http kind) never pass through
/// here — a server's own verdict keeps its wording.
fn humanize_transport_error(raw: &str) -> String {
    // Q8：原文进常开的 startup 日志（perf 日志默认关，
    // 只写那里等于没记、事后无从定位）；脱敏由日志座做。
    startup_log(&format!("transport error (kept off screen): {raw}"));
    tr("服务器不可达，请检查网络连接后重试").to_string()
}

/// The shared REST agent for ordinary calls (audit H2): bounded
/// connect/read timeouts, so a server that vanishes without a
/// RST can no longer freeze the UI thread (or a worker thread)
/// forever. The values are LAN-generous — a 5 s connect bound and
/// a 120 s read-inactivity window leave slow servers and large
/// import payloads room, while guaranteeing every call returns.
pub(super) fn rest_agent() -> ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(5))
                .timeout_read(std::time::Duration::from_secs(120))
                .build()
        })
        .clone()
}

/// The thumbnail fetch agent (audit H2): thumbnails are small and
/// plentiful, so their read bound is tighter than the general
/// REST agent's — a stalled fetch resolves as a (retryable)
/// failure instead of pinning the card in Loading forever.
pub(super) fn thumb_agent() -> ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(5))
                .timeout_read(std::time::Duration::from_secs(30))
                .build()
        })
        .clone()
}

/// P4 SYNC WHITELIST (async close-out, 2026-12-03): the raw
/// entries in this file are the bottom of every synchronous
/// seat the whitelist keeps — `App::call`/`call_k` (session.rs)
/// delegate here, and the direct `raw_call` callers are only
/// the connection lifecycle (login / activation / validation
/// probes / logout / server shutdown, all in session.rs), the
/// ruled stats-hello exception (stats_hello.rs, worker thread),
/// and worker threads (migration, attachment download, the
/// org / trash probes). `work_call_thread` below is
/// worker-thread-only by construction. New UI-thread remote
/// work goes through the TaskManager (remote.rs), never
/// through here.
///
/// One HTTP call against an explicit server/token (App::call delegates
/// here with the active connection). `short_timeout` is for session
/// validation probes, where a dead server must not stall startup.
pub(super) fn raw_call_k(
    url: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<Value>,
    short_timeout: bool,
) -> Result<Value, CallFail> {
    // Phase-1 measurement M3 (design §4.1): every REST call is
    // timed and counted (thread-local counters feed the refresh
    // summaries); with the perf switch off this is one flag read.
    if !perf_enabled() {
        return raw_call_k_impl(url, token, method, path, body, short_timeout);
    }
    let t = std::time::Instant::now();
    let r = raw_call_k_impl(url, token, method, path, body, short_timeout);
    let ms = t.elapsed().as_millis();
    perf_rest_note(ms);
    perf_log(&format!("rest {method} {path} {ms}ms"));
    r
}

pub(super) fn raw_call_k_impl(
    url: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<Value>,
    short_timeout: bool,
) -> Result<Value, CallFail> {
    let full = format!("{}{}", normalize_url(url), path);
    let mut req = if short_timeout {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_millis(1200))
            .timeout_read(std::time::Duration::from_secs(3))
            .build();
        match method {
            "GET" => agent.get(&full),
            "PUT" => agent.put(&full),
            "PATCH" => agent.patch(&full),
            "DELETE" => agent.delete(&full),
            _ => agent.post(&full),
        }
    } else {
        let agent = rest_agent();
        match method {
            "GET" => agent.get(&full),
            "PUT" => agent.put(&full),
            "PATCH" => agent.patch(&full),
            "DELETE" => agent.delete(&full),
            _ => agent.post(&full),
        }
    };
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    // The protocol header rides every call (reads included —
    // the server gates only writes, and a uniform header
    // keeps the two REST engines identical here too).
    req = req.set(API_HEADER, &CLIENT_API_VERSION.to_string());
    let resp = match body {
        Some(b) => req.send_json(b),
        None => req.call(),
    };
    match resp {
        Ok(r) => r.into_json::<Value>().map_err(|e| {
            // Q8：成功状态却不是 JSON（代理/网关页等）——
            // serde 原文不上屏，进日志，屏幕给下一步。
            startup_log(&format!("http success body not json: {e}"));
            CallFail::Http(
                tr("服务器返回了无法识别的内容，请稍后重试；若反复出现，请联系管理员")
                    .to_string(),
            )
        }),
        Err(ureq::Error::Status(401, r)) => {
            let text = r.into_string().unwrap_or_default();
            Err(CallFail::Unauthorized(http_error_text(&text)))
        }
        Err(ureq::Error::Status(_, r)) => {
            let text = r.into_string().unwrap_or_default();
            Err(CallFail::Http(http_error_text(&text)))
        }
        Err(e) => Err(CallFail::Transport(format!("请求失败: {e}"))),
    }
}

/// The string-error shape every other caller of the REST layer
/// (validation probes, server-name fetch) was
/// written against; `raw_call_k` is the kind-carrying form and
/// `App::call` uses it to feed the reachability latch.
pub(super) fn raw_call(
    url: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<Value>,
    short_timeout: bool,
) -> Result<Value, String> {
    raw_call_k(url, token, method, path, body, short_timeout).map_err(CallFail::into_string)
}

/// The worker-thread twin of `App::call_work` (the thumbnail
/// worker's precedent): local dispatch first, REST fallback via
/// `raw_call`. The one deliberate difference is the reachability
/// latch, which is UI-thread state — the import completion path
/// refreshes on the UI thread and re-feeds the latch there.
pub(super) fn work_call_thread(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    if let Some(local) = local {
        if let Some(r) = local.dispatch(method, path, body.as_ref()) {
            return r;
        }
    } else if crate::local_dispatch::claimed_write(method, path) {
        // The same no-local throat guard as call_work
        // (session.rs): a claimed write with no local library
        // open is refused here, never sent to the server.
        return Err(tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string());
    }
    // Zero-access gate (Q2 audit 2026-12-19; guest
    // browsing revoked 2026-12-20 01:38): this worker seat
    // carries no connection record, so the token is its
    // session evidence — only a live named session presents
    // one (a legacy guest record mirrors no token). A
    // tokenless fallthrough is a logged-out client and
    // must not knock; local dispatch above already had
    // its say.
    if token.is_none() {
        return Err(tr("未登录：本次操作不会访问服务器，请先登录").to_string());
    }
    raw_call(server, token, method, path, body, false)
}

#[cfg(test)]
mod q2_tests {
    use super::*;

    /// The zero-access knock table (user rulings
    /// 2026-12-02 and 2026-12-20 01:38 revoking guest
    /// browsing): only a live named session may knock.
    #[test]
    fn session_may_knock_table() {
        assert!(session_may_knock(ConnStatus::Connected));
        assert!(!session_may_knock(ConnStatus::Anonymous));
        assert!(!session_may_knock(ConnStatus::LoggedOut));
        assert!(!session_may_knock(ConnStatus::Failed));
    }
}
