//! 会话域：连接激活、登录/匿名进入、组织在线态、服务器发现与登录窗。

use super::*;


/// LAN discovery: broadcast QIMU_DISCOVER_V1 on UDP 8731 and collect the
/// servers' JSON hellos for ~1.5s (deduped by ip+port).
pub(super) fn discover_servers() -> Vec<Value> {
    use std::net::UdpSocket;
    let mut found: Vec<Value> = Vec::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return found;
    };
    let _ = sock.set_broadcast(true);
    for target in ["255.255.255.255:8731", "127.0.0.1:8731"] {
        let _ = sock.send_to(b"QIMU_DISCOVER_V1", target);
    }
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(200)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let mut buf = [0u8; 2048];
    let mut seen = std::collections::HashSet::new();
    while std::time::Instant::now() < deadline {
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            if let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) {
                if v.get("app").and_then(|a| a.as_str()) == Some("qimu") {
                    let port = v.get("port").and_then(|p| p.as_i64()).unwrap_or(8730);
                    let ip = src.ip().to_string();
                    if seen.insert((ip.clone(), port)) {
                        found.push(json!({
                            "name": v.get("name").cloned().unwrap_or_else(|| json!("启幕服务器")),
                            "ip": ip,
                            "port": port,
                            "url": format!("http://{ip}:{port}"),
                            "version": v.get("version").cloned().unwrap_or_else(|| json!("")),
                        }));
                    }
                }
            }
        }
    }
    found
}


/// Login-field seeds from the process environment — the automation
/// harness's way to start the client already pointed at a test
/// server with credentials (audit2 F-N1). Debug builds only: the
/// shipped packages are compiled with the staging or release
/// profile, both of which inherit release defaults
/// (debug_assertions off), so in a shipped client the environment
/// can neither pre-fill a password nor steer the first login at an
/// attacker-chosen server — the fields start with the plain
/// defaults, exactly as if the variables were unset.
#[cfg(debug_assertions)]
pub(super) fn env_login_seed() -> (String, String, String) {
    (
        std::env::var("QIMU_SERVER").unwrap_or_else(|_| "http://127.0.0.1:8730".into()),
        std::env::var("QIMU_USERNAME").unwrap_or_else(|_| "admin".into()),
        std::env::var("QIMU_PASSWORD").unwrap_or_default(),
    )
}

/// Release-class counterpart of the seed above: constant defaults,
/// the environment is never consulted for credentials.
#[cfg(not(debug_assertions))]
pub(super) fn env_login_seed() -> (String, String, String) {
    (
        "http://127.0.0.1:8730".into(),
        "admin".into(),
        String::new(),
    )
}

/// Whether the automation harness asked for an immediate login
/// (QIMU_AUTOLOGIN). Debug builds only, like the seed: in shipped
/// packages this is a compile-time false and the branch it guards
/// (including its QIMU_OPEN sub-actions) is eliminated.
#[cfg(debug_assertions)]
pub(super) fn env_autologin_requested() -> bool {
    std::env::var("QIMU_AUTOLOGIN").is_ok()
}

/// Release-class counterpart: never.
#[cfg(not(debug_assertions))]
pub(super) fn env_autologin_requested() -> bool {
    false
}
/// Canonical working-data path shapes (modules and their
/// versions/pages, module indexes): the local library is
/// their only road — see the no-library guard in
/// `call_work`.
fn is_canonical_work_path(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    [
        "/v1/modules",
        "/v1/module-indexes",
        "/v1/module-versions",
        "/v1/module-pages",
    ]
    .iter()
    .any(|prefix| {
        path == *prefix
            || path
                .strip_prefix(prefix)
                .map(|rest| rest.starts_with('/'))
                .unwrap_or(false)
    })
}

impl App {
    /// P4 SYNC WHITELIST (async close-out, 2026-12-03):
    /// `call` / `call_k` / `call_work` are closed to new remote
    /// call sites — every frame-freezing remote read/write now
    /// rides the TaskManager (remote.rs). The synchronous
    /// entries remain for the audited seats only (full
    /// inventory in the P4 report): the connection sequence
    /// itself (do_login below; activation and validation in
    /// this file, all on raw_call), the editor save
    /// double-gate's first gate, call_work's local-dispatch
    /// seat (below), worker threads, and the individually
    /// `P4 sync-registered` sites. A new call site outside
    /// that inventory re-opens the freeze surface the async
    /// program removed.
    pub(super) fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.call_k(method, path, body).map_err(CallFail::into_string)
    }

    /// The kind-carrying form of `call`: same request, same
    /// reachability latch, but the failure keeps its
    /// `CallFail` kind for callers that must act on the
    /// distinction (the org materialization fetch: a transport
    /// failure means the deck's content is not on this
    /// machine, a business error is the server's own verdict
    /// and keeps its wording).
    pub(super) fn call_k(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallFail> {
        // Zero-access knock gate (user ruling 2026-12-02,
        // Q2 audit): this seat knocks on the active
        // connection's server, so it may run only while
        // that connection stands in a live named or
        // explicitly-entered anonymous session
        // (`session_may_knock`). A logged-out, failed or
        // absent connection refuses here without a knock —
        // surfaces that forgot their own org-online gate
        // can no longer leak an unauthenticated request.
        // The one exemption is the login POST itself: it
        // is the user-initiated gesture that ESTABLISHES
        // the session, and do_login rides this seat.
        let establishing = method == "POST" && path == "/v1/auth/login";
        if !establishing
            && !self
                .active
                .and_then(|i| self.conns.get(i))
                .is_some_and(|c| session_may_knock(c.status))
        {
            return Err(CallFail::Http(
                tr("未登录：本次操作不会访问服务器，请先登录").to_string(),
            ));
        }
        // Transport backoff gate for reads (dead-server third
        // mouth, 2026-12-03): while the patrol backoff is
        // running, a GET does not knock at all — it returns the
        // transport verdict the last real failure produced, so
        // a user-initiated read (the server-owned unit detail
        // above all) answers at once with 「服务器不可达」
        // instead of freezing the frame for the OS's ~2 s
        // loopback refusal on every click. The gate is a pure
        // read of the cooldown the call layer itself arms: it
        // feeds nothing (no knock happened, so the ladder does
        // not advance), clears nothing, and spawns no probe —
        // recovery stays with the patrol's expiry probe and
        // with any answered call. Writes are NOT gated: a
        // user-initiated action still knocks immediately, and
        // its outcome re-feeds the ladder exactly as before.
        // Login and the other connection actions never pass
        // through here (they use raw_call, or POST), so
        // establishing a session can never be gated.
        if method == "GET" && self.org_cooldown_active() {
            return Err(CallFail::Transport(format!(
                "backoff gate: GET {path} not attempted while the org transport cooldown is running"
            )));
        }
        // Reachability latch (audit issue 4): every call against
        // the active server feeds `org_unreachable` — a transport
        // failure marks the server unreachable, so `org_online`
        // turns false at once instead of trusting a stale
        // session status; any answered call (success or business
        // error) proves reachability and clears the mark. The
        // error strings callers see are unchanged.
        let r = raw_call_k(
            &self.server,
            self.token.as_deref(),
            method,
            path,
            body,
            false,
        );
        match &r {
            Ok(_) | Err(CallFail::Http(_)) | Err(CallFail::Unauthorized(_)) => {
                self.org_unreachable.set(false);
                // An answered call also ends any transport
                // backoff (dead-server freeze fix, 2026-12-02):
                // the server demonstrably answers, so the
                // patrol knocks at its normal cadence again
                // from the next refresh on.
                self.org_cooldown_until.set(None);
                self.org_cooldown_strikes.set(0);
            }
            Err(CallFail::Transport(_)) => {
                self.org_unreachable.set(true);
                self.note_org_transport_failure();
            }
        }
        r
    }

    /// Working-data call (local-first P1/P4): the working-data
    /// paths are served by the in-process local library; anything
    /// the local dispatcher does not claim — organization surfaces,
    /// objects that live on the server — falls through to REST
    /// unchanged. With no local library (its open failed), reads
    /// and organization writes still fall through to REST, but a
    /// WRITE the dispatcher would have claimed is refused on the
    /// spot (architecture guard, user ruling 2026-12-02): working
    /// data never touches the server — only an index formally
    /// published to the showroom may be pushed up to apply for
    /// public release — so in the degraded state such a write has
    /// nowhere lawful to land. The startup modal has already told
    /// the user the library is closed; this refusal is the wall
    /// behind that notice.
    ///
    /// The dispatch outcome is read in full (fallthrough split,
    /// 2026-12-03): an object this library does not hold still
    /// falls through to REST, but a working-data write shape
    /// with NO local arm at all is refused on the spot in local
    /// words — a missing arm is a local feature gap, and letting
    /// it fall through would dress it up as a network failure.
    ///
    /// P4 whitelist seat: with the library open, the shapes
    /// the local dispatcher claims are answered in-process —
    /// this entry is the synchronous local seat (DESIGN C5),
    /// not a network path. Its REST fallthrough is exercised
    /// only by registered seats: org_copy's retained sync
    /// fetch, the share/present acquisition family
    /// (share_*_bytes / load_unit_version_deck), the editor
    /// save chain, and best-effort constructor reads.
    /// Remote-first work belongs to the TaskManager.
    pub(super) fn call_work(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        if let Some(local) = &self.local {
            // call_work is App's seat, i.e. the UI thread: the
            // no-retry dispatch seat — a busy verdict surfaces
            // at once instead of re-running the whole call
            // behind backoff sleeps on the frame thread (106
            // freeze fix, 2026-12-02).
            match local.dispatch_ui_outcome(method, path, body.as_ref()) {
                crate::local_dispatch::DispatchOutcome::Answered(r) => return r,
                crate::local_dispatch::DispatchOutcome::NotHeld => {
                    // An arm owns the shape but this library
                    // does not hold the object — the standing
                    // fallthrough to REST for server-owned
                    // objects, unchanged.
                }
                crate::local_dispatch::DispatchOutcome::NoRoute => {
                    // No local arm owns this shape at all. For
                    // a working-data write that is a LOCAL
                    // feature gap, not a network condition:
                    // refuse here in honest local words rather
                    // than fall through to REST, where the
                    // failure would surface as 「服务器不可达」
                    // (the batch55 language-marking regression:
                    // the route had been deleted locally while
                    // the client still called it). Unclaimed
                    // shapes are organization surfaces by
                    // design and keep the fallthrough.
                    if crate::local_dispatch::claimed_write(method, path) {
                        return Err(tr("本地功能不可用：该操作尚未接入本地库，本次操作已拦下，不会写入服务器").to_string());
                    }
                }
            }
        } else if crate::local_dispatch::claimed_write(method, path) {
            return Err(tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string());
        } else if is_canonical_work_path(path) {
            // Canonical working data has exactly one road —
            // the local library (user ruling 2026-12-12
            // abolishing the REST fallback). With the
            // library closed these reads must not fall
            // through to the server's canonical lists and
            // dress server data up as the local walls.
            return Err(tr("本地库未打开，本地内容不可用").to_string());
        }
        self.call(method, path, body)
    }

    /// Identity gate for LOCAL actions (local-first P1, design
    /// §6.2): an action whose data lands in the local library —
    /// import, create, paste, folder edits, index work — never
    /// needs a remote identity, so with the local library open it
    /// proceeds ungated. Organization actions (submit, review,
    /// org settings) keep using `need_identity`.
    pub(super) fn need_identity_local(&mut self, action: &str) -> bool {
        if self.local.is_some() {
            return true;
        }
        self.need_identity(action)
    }

    pub(super) fn do_login(&mut self) {
        self.server = normalize_url(&self.server);
        let r = self.call(
            "POST",
            "/v1/auth/login",
            Some(json!({ "username": self.username, "password": self.password, "installId": install_id(), "appVersion": app_version(), "os": os_name() })),
        );
        match r {
            Ok(v) => {
                note_server_instance(&v);
                self.token = v
                    .get("token")
                    .and_then(|t| t.as_str())
                    .filter(|t| !t.is_empty())
                    .map(|s| s.to_string());
                // Q8：成功响应却无登录凭证，不报假成功、
                // 不落连接记录。
                if self.token.is_none() {
                    startup_log("login ok response without token");
                    self.msg = "登录失败：服务器未返回登录凭证，请重试；若反复出现，请联系管理员".into();
                    return;
                }
                self.user = v.get("user").cloned();
                self.note_must_change(&v);
                self.msg = "登录成功".into();
                self.login_open = false;
                // Persist this server as a saved connection so the next
                // start goes straight in. One /health fetch serves
                // both the display name and the connection's
                // protocol record (apiVersion / caps /
                // minClientApi) — it rides this login action,
                // never a probe of its own.
                let url = self.server.clone();
                let health = fetch_server_health(&url).ok();
                let name = health
                    .as_ref()
                    .and_then(|h| health_server_name(h).ok())
                    .unwrap_or_else(|| conn_display_name(&url));
                let idx = match self
                    .conns
                    .iter()
                    .position(|c| c.url == url && c.username == self.username)
                {
                    Some(i) => {
                        self.conns[i].name = name;
                        self.conns[i].token = self.token.clone();
                        self.conns[i].status = ConnStatus::Connected;
                        if let Some(h) = &health {
                            note_conn_protocol(&mut self.conns[i], h);
                        }
                        i
                    }
                    None => {
                        let mut conn = Conn {
                            name,
                            url,
                            username: self.username.clone(),
                            token: self.token.clone(),
                            status: ConnStatus::Connected,
                            anon: false,
                            api_version: None,
                            caps: None,
                            min_client_api: None,
                        };
                        if let Some(h) = &health {
                            note_conn_protocol(&mut conn, h);
                        }
                        self.conns.push(conn);
                        self.conns.len() - 1
                    }
                };
                self.active = Some(idx);
                self.persist_conns();
                // A fresh identity was just established: reset the
                // account context before loading this account's
                // surfaces, so nothing of a previous identity
                // (another user, another server, a guest session)
                // survives the login.
                self.clear_account_state();
                self.refresh_all();
                self.check_update(false);
            }
            Err(e) => self.msg = format!("登录失败：{e}"),
        }
    }

    /// True when the active connection is a named (real-name)
    /// session — identity decisions key on the connection's
    /// anon flag plus its live status, the same pair
    /// `anon_active` reads from the other side.
    pub(super) fn named_session_active(&self) -> bool {
        self.active
            .and_then(|i| self.conns.get(i))
            .is_some_and(|c| !c.anon && c.status == ConnStatus::Connected)
    }

    pub(super) fn persist_conns(&self) {
        save_conns(&self.conns);
        let active_url = self
            .active
            .and_then(|i| self.conns.get(i))
            .map(|c| c.url.clone());
        save_client_settings(json!({ "active_server": active_url }));
    }

    /// Mirror the active connection into the working fields every API
    /// call reads (self.server / self.token / self.username).
    pub(super) fn sync_from_active(&mut self) {
        // Re-mirroring follows a fresh validation (activate /
        // restore / server switch): the reachability latch
        // starts clean for the new context (audit issue 4).
        self.org_unreachable.set(false);
        // The transport backoff and any in-flight liveness
        // probe belong to the old context too (dead-server
        // freeze fix, 2026-12-02): the new server starts with
        // a clean knock budget, and a stale probe verdict for
        // the old address dies with its dropped channel.
        self.org_cooldown_until.set(None);
        self.org_cooldown_strikes.set(0);
        self.org_probe_rx = None;
        if let Some(i) = self.active {
            if let Some(c) = self.conns.get(i) {
                self.server = c.url.clone();
                self.username = c.username.clone();
                // A named session mirrors its user token; an
                // anonymous connection mirrors its guest token
                // (org-model G1), so guest reads carry the
                // session. Identity decisions never key on this
                // field — the connection's anon flag is the key.
                self.token =
                    if c.status == ConnStatus::Connected || c.status == ConnStatus::Anonymous {
                        c.token.clone()
                    } else {
                        None
                    };
                return;
            }
        }
        self.token = None;
    }

    /// Validate conn i's saved token against /v1/me; returns the user
    /// object when the session is still alive.
    /// P4 sync whitelist: startup/activation validation probes
    /// (DESIGN C4) — short-timeout raw_call, part of the
    /// connection sequence itself.
    pub(super) fn validate_conn(&mut self, i: usize) -> Option<Value> {
        let (url, token) = {
            let c = self.conns.get(i)?;
            (c.url.clone(), c.token.clone())
        };
        if self.conns[i].anon {
            // Anonymous connection (org-model G1): the connection
            // holds a server-issued guest token; validation probes
            // the guest surface *with* it. An expired guest session
            // (24h by design) is silently re-issued — guest expiry
            // must be invisible. A pre-G1 server never issued a
            // token and refuses bearer probes; there the tokenless
            // probe remains the check, and a stale token is dropped.
            let probe = |t: Option<&str>| {
                raw_call(&url, t, "GET", "/v1/showroom?state=live", None, true).is_ok()
            };
            let mut ok = probe(token.as_deref());
            if !ok {
                if let Some(t) = issue_guest_token(&url) {
                    self.conns[i].token = Some(t.clone());
                    ok = probe(Some(&t));
                }
            }
            if !ok && self.conns[i].token.is_some() && probe(None) {
                self.conns[i].token = None;
                ok = true;
            }
            self.conns[i].status = if ok {
                ConnStatus::Anonymous
            } else {
                ConnStatus::Failed
            };
            if ok {
                self.capture_conn_protocol(i);
            }
            return None;
        }
        let out = match token {
            None => {
                self.conns[i].status = ConnStatus::LoggedOut;
                None
            }
            Some(t) => match raw_call(&url, Some(&t), "GET", "/v1/me", None, true) {
                Ok(v) => {
                    self.conns[i].status = ConnStatus::Connected;
                    // Perf P1: the payload's side facts are
                    // noted here, where the full /v1/me body
                    // is in hand, so callers never re-fetch
                    // it just to read them (restore used to
                    // issue a second identical GET for the
                    // picked connection). Both notes are
                    // idempotent.
                    note_server_instance(&v);
                    self.note_must_change(&v);
                    v.get("user").cloned()
                }
                Err(_) => {
                    self.conns[i].status = ConnStatus::Failed;
                    None
                }
            },
        };
        if self.conns[i].status == ConnStatus::Connected {
            self.capture_conn_protocol(i);
        }
        out
    }

    /// Protocol capture (2026-12-03): after a connection
    /// validates, refresh its stored protocol facts from
    /// /health. This rides the validation sequence that
    /// already ran (startup restore / activation) — it is
    /// never a probe of its own, and a failed health fetch
    /// keeps the previous record untouched.
    pub(super) fn capture_conn_protocol(&mut self, i: usize) {
        let Some(url) = self.conns.get(i).map(|c| c.url.clone()) else {
            return;
        };
        if let Ok(health) = fetch_server_health(&url) {
            if let Some(c) = self.conns.get_mut(i) {
                note_conn_protocol(c, &health);
            }
        }
    }

    /// G2 contract: a login / session payload flagging that the
    /// account still uses a must-change password (e.g. the seeded
    /// default). The flag may ride at the payload's top level or
    /// inside its `user` object; either raises the forced change
    /// dialog (`force_change_pw_ui`).
    pub(super) fn note_must_change(&mut self, v: &Value) {
        let flag = |x: &Value| {
            x.get("must_change_password")
                .and_then(|b| b.as_bool())
                .unwrap_or(false)
        };
        if flag(v) || v.get("user").map(|u| flag(u)).unwrap_or(false) {
            self.must_change_pw = true;
        }
    }

    /// Make conn i the active server: validate, mirror fields, reload.
    /// P4 sync whitelist: the /v1/me re-read below is inside the
    /// connection-activation sequence (its value is consumed
    /// inline before sync_from_active runs).
    pub(super) fn activate(&mut self, i: usize) {
        if i >= self.conns.len() {
            return;
        }
        if self.active != Some(i) {
            self.clear_account_state();
        }
        self.active = Some(i);
        // The validated identity replaces whatever was there —
        // unconditionally: a failed validation (or an anonymous
        // connection, which validates to None) must never leave
        // the previous account's user object on screen.
        self.user = self.validate_conn(i);
        self.sync_from_active();
        self.persist_conns();
        if self.conns[i].status == ConnStatus::Connected {
            self.msg = format!("已切换到服务器 {}", self.conns[i].name);
            self.refresh_all();
        } else if self.conns[i].status == ConnStatus::Anonymous {
            self.msg = format!(
                "已匿名连接 {}：可浏览公开内容，发布与审批需实名登录",
                self.conns[i].name
            );
            self.refresh_guest();
        } else if self.conns[i].status == ConnStatus::Failed {
            // A failed revalidation must not be silent (audit
            // L2): the previous identity's object is already
            // cleared above; say plainly that this connection did
            // not come back.
            self.say(format!(
                "连接 {} 失败或会话已过期，未能切换；请重新登录",
                self.conns[i].name
            ));
        } else if self.conns[i].status == ConnStatus::LoggedOut {
            self.say(format!("服务器 {} 尚未登录", self.conns[i].name));
        }
        // G2 contract: a session that comes back flagged
        // must-change raises the forced change dialog.
        if let Some(u) = self.user.clone() {
            self.note_must_change(&u);
        }
    }

    /// Startup path when no env-driven login was requested: load saved
    /// connections, validate them, enter through the remembered active
    /// one (or the first that still answers). With nothing saved, make
    /// sure a local server is up so the login screen is ready to use.
    pub(super) fn restore_connections(&mut self, local_preloaded: bool) {
        self.conns = load_conns();
        if self.conns.is_empty() {
            // No organization server saved: the client runs purely
            // on its in-process local library (P4 — standalone is a
            // real mode, not a bundled server in disguise; nothing
            // is spawned, nothing is adopted). Organization surfaces
            // stay empty until the user adds a server.
            // Perf P1: when App::new already pre-loaded the
            // local lists for the first frame, only the org
            // sweep's local fallbacks remain to run.
            if local_preloaded {
                self.refresh_org();
            } else {
                self.refresh_all();
            }
            return;
        }
        // Zero-access startup (user ruling 2026-12-02, Q2
        // audit 2026-12-19): the restore used to validate
        // EVERY saved connection — probing anonymous
        // connections (and silently re-issuing their guest
        // sessions) and knocking on non-active named
        // servers before the user had logged into anything
        // this launch. Now exactly one connection may be
        // validated: the remembered active one, and only
        // when it is a named session carrying a token —
        // that is the user staying logged in, not a new
        // access. An anonymous, logged-out or non-active
        // connection is never probed at startup; activating
        // it later is the user's gesture and validates
        // then (activate / activate_anonymous).
        let saved = client_settings()
            .get("active_server")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let meta: Vec<(String, bool, bool)> = self
            .conns
            .iter()
            .map(|c| (c.url.clone(), c.anon, c.token.is_some()))
            .collect();
        let (pick, validate) = restore_plan(&meta, saved.as_deref());
        if let Some(i) = validate {
            self.user = self.validate_conn(i);
        }
        self.persist_conns();
        let mut refresh_all_ran = false;
        if let Some(i) = pick {
            self.active = Some(i);
            self.sync_from_active();
            if self.conns[i].status == ConnStatus::Connected {
                self.refresh_all();
                refresh_all_ran = true;
            }
        }
        if self.token.is_none() || self.anon_active() {
            self.refresh_guest();
        }
        // Startup local load (2026-11-25 rescan fix): the
        // working lists (folders / groups / units / indexes)
        // are this machine's own data and must be loaded at
        // startup whatever the connection restore decided.
        // Until now they loaded only as a side effect of
        // refresh_all, which this function calls solely when
        // the picked connection validated as Connected; on the
        // anonymous / failed / logged-out outcomes only
        // refresh_guest ran (showroom + cache index — never the
        // local lists), so a first launch after a reinstall
        // showed empty walls over a full local library until
        // the first write op's trailing refresh_all happened
        // to load them. refresh_local is idempotent (four
        // local reads plus the per-index detail pass). Perf
        // P1: on the Connected path refresh_all above just
        // ran it and nothing since (the guest refresh is an
        // async submit or a cache-index reload) writes the
        // local lists, so the duplicate pass is skipped
        // there; on every other path this is the load
        // itself (or, with App::new's first-frame preload,
        // a freshness re-read after the validation waits).
        if self.local.is_some() && !refresh_all_ran {
            self.refresh_local();
        }
        // Startup floor for the three organization faces
        // (org_floor): whatever refresh path the restore took
        // above — full sweep on a validated connection, guest
        // refresh on a failed one — the faces start from the
        // last successfully landed lists when this machine has
        // them for the picked connection's account, so a server
        // that is down at launch does not present as "never
        // connected". Fill-if-empty: a sweep landing later in
        // the session overwrites with live data as usual.
        self.backfill_org_lists_floor();
    }

    pub(super) fn fetch_add_server_name(&mut self) {
        let url = normalize_url(&self.add_url);
        if url.is_empty() {
            self.msg = "请先填写服务器地址".into();
            return;
        }
        // Async P3: the probe rides the TM probe door (a
        // user-initiated connect action — no refusal, no
        // backoff gate); the name/failure lands in
        // `finish_server_name` with the sync wording.
        match self.remote_submit_probe(
            RemoteKind::ServerNameProbe,
            "server-name",
            url,
            "/health".to_string(),
        ) {
            SubmitResult::Flight(tok) => {
                self.dialog_ctx.insert(
                    tok,
                    DialogCtx::ServerName {
                        site: NameProbeSite::AddConn,
                    },
                );
            }
            _ => {
                self.msg = "获取服务器名称失败：无法发起探测".into();
            }
        }
    }

    /// Settings → 添加服务器： log in against the typed address and, on
    /// success, save + activate the new connection.
    /// P4 sync whitelist: a user-initiated login action (the
    /// zero-access rule's own exemption) — the login POST is
    /// the connection sequence, not a data call.
    pub(super) fn add_server_login(&mut self) {
        let url = normalize_url(&self.add_url);
        if url.is_empty() || self.add_user.trim().is_empty() {
            self.msg = "请填写服务器地址和账号".into();
            return;
        }
        let username = self.add_user.trim().to_string();
        match raw_call(
            &url,
            None,
            "POST",
            "/v1/auth/login",
            Some(json!({ "username": username, "password": self.add_pass, "installId": install_id(), "appVersion": app_version(), "os": os_name() })),
            false,
        ) {
            Ok(v) => {
                note_server_instance(&v);
                self.note_must_change(&v);
                let token = v
                    .get("token")
                    .and_then(|t| t.as_str())
                    .filter(|t| !t.is_empty())
                    .map(|s| s.to_string());
                if token.is_none() {
                    startup_log("add-server login ok response without token");
                    self.msg =
                        "添加服务器失败：服务器未返回登录凭证，请重试；若反复出现，请联系管理员"
                            .into();
                    return;
                }
                // This add action's one /health fetch: the
                // display name (unless the user typed one)
                // and the connection's protocol record.
                let health = fetch_server_health(&url).ok();
                let custom = self.add_name.trim();
                let name = if !custom.is_empty() {
                    custom.to_string()
                } else {
                    health
                        .as_ref()
                        .and_then(|h| health_server_name(h).ok())
                        .unwrap_or_else(|| conn_display_name(&url))
                };
                let idx = match self
                    .conns
                    .iter()
                    .position(|c| c.url == url && c.username == username)
                {
                    Some(i) => {
                        self.conns[i].name = name;
                        self.conns[i].token = token;
                        self.conns[i].status = ConnStatus::Connected;
                        if let Some(h) = &health {
                            note_conn_protocol(&mut self.conns[i], h);
                        }
                        i
                    }
                    None => {
                        let mut conn = Conn {
                            name,
                            url,
                            username,
                            token,
                            status: ConnStatus::Connected,
                            anon: false,
                            api_version: None,
                            caps: None,
                            min_client_api: None,
                        };
                        if let Some(h) = &health {
                            note_conn_protocol(&mut conn, h);
                        }
                        self.conns.push(conn);
                        self.conns.len() - 1
                    }
                };
                self.add_pass.clear();
                self.activate(idx);
                self.msg = "服务器已添加并连接".into();
            }
            Err(e) => self.msg = format!("添加服务器失败：{e}"),
        }
    }

    /// Enter a server anonymously (user ruling 2026-11-23): the
    /// address alone makes the connection — a guest session that
    /// can browse the server's public content and nothing more.
    /// The anonymous connection is a separate saved entry from any
    /// named one for the same address, so entering anonymously
    /// never touches a saved named session. A guest session is
    /// issued first (org-model G1); an unreachable (or
    /// pre-guest-surface) server is reported, not silently
    /// "connected".
    pub(super) fn activate_anonymous(&mut self, url: &str) -> bool {
        self.activate_anonymous_named(url, None)
    }

    pub(super) fn activate_anonymous_named(&mut self, url: &str, name: Option<String>) -> bool {
        let url = normalize_url(url);
        if url.is_empty() {
            self.msg = "请先填写服务器地址".into();
            return false;
        }
        // One /health fetch on this connect action: the
        // display name when the caller supplied none, and
        // the connection's protocol record either way.
        let health = fetch_server_health(&url).ok();
        let name = name.unwrap_or_else(|| {
            health
                .as_ref()
                .and_then(|h| health_server_name(h).ok())
                .unwrap_or_else(|| conn_display_name(&url))
        });
        // Org-model G1: entering anonymously takes a real guest
        // session from the server (POST /v1/auth/guest) — the
        // token is what the reads ride on, and what makes the
        // anonymous surface revocable and auditable server-side.
        // A pre-G1 server issues nothing; there the historical
        // tokenless probe decides, unchanged.
        let issued = issue_guest_token(&url);
        if issued.is_none()
            && raw_call(&url, None, "GET", "/v1/showroom?state=live", None, true).is_err()
        {
            self.msg = format!("无法匿名连接 {url}：服务器不可达，或版本过旧不支持匿名浏览");
            return false;
        }
        let idx = match self.conns.iter().position(|c| c.url == url && c.anon) {
            Some(i) => {
                self.conns[i].name = name;
                self.conns[i].status = ConnStatus::Anonymous;
                if issued.is_some() {
                    self.conns[i].token = issued.clone();
                }
                if let Some(h) = &health {
                    note_conn_protocol(&mut self.conns[i], h);
                }
                i
            }
            None => {
                let mut conn = Conn {
                    name,
                    url: url.clone(),
                    username: String::new(),
                    token: issued.clone(),
                    status: ConnStatus::Anonymous,
                    anon: true,
                    api_version: None,
                    caps: None,
                    min_client_api: None,
                };
                if let Some(h) = &health {
                    note_conn_protocol(&mut conn, h);
                }
                self.conns.push(conn);
                self.conns.len() - 1
            }
        };
        self.active = Some(idx);
        self.server = url;
        self.token = issued;
        self.user = None;
        // This entry mirrors the connection by hand instead of
        // routing through sync_from_active, so it clears the
        // reachability latch itself (audit issues 3+4): the
        // probes above just proved this server answers, and the
        // new guest context must not inherit the previous
        // connection's unreachable mark. The transport backoff
        // is the same class of inherited mark and is cleared
        // with it (sync_from_active clears both): since the
        // read gate in `call_k` consults the cooldown, a stale
        // one would otherwise gate this fresh context's reads
        // for a server that was just proven alive.
        self.org_unreachable.set(false);
        self.org_cooldown_until.set(None);
        self.org_cooldown_strikes.set(0);
        self.persist_conns();
        // A different identity context than whatever was on screen:
        // drop the previous context's server data, then load the
        // guest one. Local data (offline cache) is untouched.
        self.clear_account_state();
        self.refresh_guest();
        self.msg = format!(
            "已匿名连接 {}：可浏览公开内容，发布与审批需实名登录",
            self.conns[idx].name
        );
        true
    }

    /// The login popup's 「匿名进入」: connect to the typed server
    /// address as a guest. Success closes the popup (as a named
    /// login does); failure keeps it open with the reason inside.
    pub(super) fn enter_anonymous(&mut self) {
        let url = self.server.clone();
        if self.activate_anonymous(&url) {
            self.login_open = false;
        }
    }

    /// Settings → 添加服务器, the anonymous counterpart of
    /// add_server_login: save + activate a guest connection for
    /// the typed address, no account involved.
    pub(super) fn add_server_anon(&mut self) {
        let url = normalize_url(&self.add_url);
        if url.is_empty() {
            self.msg = "请填写服务器地址".into();
            return;
        }
        // Only a user-typed name is passed in; an absent one
        // lets the connect action name the server from the
        // same /health fetch that captures its protocol
        // record.
        let custom = self.add_name.trim();
        let name = if custom.is_empty() {
            None
        } else {
            Some(custom.to_string())
        };
        self.activate_anonymous_named(&url, name);
    }

    pub(super) fn start_discovery(&mut self) {
        if self.disc_scanning {
            return;
        }
        self.disc_scanning = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.disc_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(discover_servers());
        });
    }

    pub(super) fn disconnect_conn(&mut self, i: usize) {
        let Some(conn) = self.conns.get(i) else {
            return;
        };
        if let Some(token) = conn.token.as_deref() {
            // P4 sync whitelist: fire-and-forget logout POST
            // on the connection being dropped (short timeout,
            // verdict discarded) — connection lifecycle.
            let _ = raw_call(
                &conn.url,
                Some(token),
                "POST",
                "/v1/auth/logout",
                None,
                true,
            );
        }
        let name = conn.name.clone();
        if let Some(conn) = self.conns.get_mut(i) {
            conn.token = None;
            conn.status = ConnStatus::LoggedOut;
        }
        if self.active == Some(i) {
            self.token = None;
            self.user = None;
            self.clear_account_state();
        }
        self.persist_conns();
        self.msg = format!("已断开服务器 {name}（保存的地址保留）");
    }

    /// 设置 → 服务器卡片「关闭服务器」 (user ruling 2026-11-25):
    /// permission prompts come first — per the button-state
    /// standard the button is never greyed for permission, it
    /// stays clickable and explains — then the danger
    /// confirmation. The server re-checks the same gate, so a
    /// saved connection whose role is not known locally (not the
    /// active one) goes to the confirmation and lets the server
    /// decide.
    pub(super) fn ask_shutdown_server(&mut self, i: usize) {
        let Some(c) = self.conns.get(i) else {
            return;
        };
        if c.anon {
            self.msg = "关闭服务器需要以管理员身份登录该服务器（当前是匿名连接）".into();
            return;
        }
        if self.active == Some(i) {
            let role = self
                .user
                .as_ref()
                .map(|u| s(u, "role"))
                .unwrap_or_default();
            if role != "super" {
                self.msg = "关闭服务器需要超级管理员权限（当前账号不是超级管理员）".into();
                return;
            }
        }
        let name = c.name.clone();
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: "关闭服务器".to_string(),
            body: format!(
                "将关闭服务器「{name}」。关闭后，局域网内的客户端都将断开连接，组织内容暂时无法访问；恢复需要在服务器所在的电脑上重新启动启幕服务器，或等下次登录时自启。"
            ),
            confirm_label: "关闭服务器".to_string(),
            danger: true,
            action: ConfirmAction::ShutdownServer(i),
        }));
    }

    /// Execute the confirmed server shutdown: POST the admin
    /// endpoint with that connection's own token (never the
    /// active connection's), then let the local state fall to
    /// disconnected quietly — no logout call (the server is
    /// going away), no reconnect attempt, one message only.
    /// P4 sync-registered: a rare admin action whose verdict
    /// is consumed inline (the connection record is rewritten
    /// on success); registered in the P4 report.
    pub(super) fn do_shutdown_server(&mut self, i: usize) {
        let Some(c) = self.conns.get(i).cloned() else {
            return;
        };
        let Some(token) = c.token.as_deref() else {
            self.msg = "关闭服务器需要先以管理员身份登录该服务器".into();
            return;
        };
        match raw_call(
            &c.url,
            Some(token),
            "POST",
            "/v1/admin/shutdown",
            Some(json!({})),
            false,
        ) {
            Ok(_) => {
                let name = c.name.clone();
                if let Some(conn) = self.conns.get_mut(i) {
                    conn.token = None;
                    conn.status = ConnStatus::LoggedOut;
                }
                if self.active == Some(i) {
                    self.token = None;
                    self.user = None;
                    self.clear_account_state();
                }
                self.persist_conns();
                self.msg = format!(
                    "服务器「{name}」已关闭（局域网客户端已断开，恢复需在服务器电脑上重新启动）"
                );
            }
            Err(e) => {
                self.msg = format!("关闭服务器失败：{e}");
            }
        }
    }

    pub(super) fn active_server_label(&self) -> String {
        if let Some(i) = self.active {
            if let Some(c) = self.conns.get(i) {
                return c.name.clone();
            }
        }
        if !self.current_server_name.is_empty() {
            return self.current_server_name.clone();
        }
        conn_display_name(&self.server)
    }

    /// Log out of the active connection (the old top bar's 退出 action,
    /// now on the tool row's exit slot and the 文件 menu).
    pub(super) fn logout(&mut self) {
        // P4 sync whitelist: fire-and-forget logout POST —
        // the verdict is discarded by design; part of the
        // connection sequence.
        let _ = self.call("POST", "/v1/auth/logout", None);
        self.token = None;
        self.user = None;
        if let Some(i) = self.active {
            let (anon, url) = self
                .conns
                .get(i)
                .map(|c| (c.anon, c.url.clone()))
                .unwrap_or((false, String::new()));
            if let Some(c) = self.conns.get_mut(i) {
                c.token = None;
                c.status = ConnStatus::LoggedOut;
            }
            if anon {
                // Logging out of an anonymous connection: fall
                // back to a FRESH guest session, so status, token
                // and org_online() agree again (audit L3 — the old
                // code kept status=Anonymous with the token
                // cleared, claiming "online" while every guest
                // read failed). If the server cannot issue one,
                // the connection honestly reads as logged out.
                if let Some(t) = issue_guest_token(&url) {
                    if let Some(c) = self.conns.get_mut(i) {
                        c.token = Some(t.clone());
                        c.status = ConnStatus::Anonymous;
                    }
                    self.token = Some(t);
                }
            }
            self.persist_conns();
        }
        // The shell stays usable logged out: drop the previous
        // identity's server data (it must not linger on screen) and
        // fall back to the guest surface (published showroom + the
        // local offline cache).
        self.clear_account_state();
        self.refresh_guest();
    }

    /// Session expiry landing (Q2 audit 2026-12-19): a 401
    /// verdict against the active connection means the
    /// session itself is dead (expired / revoked token,
    /// guest session gone). Retire it on the spot — status
    /// to LoggedOut, token dropped, account state cleared
    /// through the one funnel — so the patrol, the message
    /// long-poll and every other knock stop with it
    /// (zero-access rule) instead of sweeping a corpse
    /// token until the next restart. Re-login is the
    /// user's gesture; nothing retries automatically.
    pub(super) fn expire_active_session(&mut self) {
        if !self.org_attached() {
            return;
        }
        if let Some(i) = self.active {
            if let Some(c) = self.conns.get_mut(i) {
                c.token = None;
                c.status = ConnStatus::LoggedOut;
            }
        }
        self.token = None;
        self.user = None;
        self.clear_account_state();
        self.persist_conns();
        self.msg = "登录已过期，已停止访问服务器，请重新登录".into();
        self.refresh_guest();
    }

    /// Identity gate — anonymous connections only (user rulings
    /// 2026-11-23). Standalone/local use never trips it: with a
    /// named session, or with no anonymous connection active (the
    /// local standalone form, where the bundled server is the
    /// user's own data plane), every action proceeds ungated —
    /// local functions need no account, full stop. An anonymous
    /// (guest) session on an organization server is read-only by
    /// design, so write-class actions there — import, create,
    /// publish, review — explain and open the login popup for a
    /// named login instead of dying at the server with a bare 401.
    /// Closing the popup leaves page and context untouched;
    /// nothing is retried automatically after login.
    pub(super) fn need_identity(&mut self, action: &str) -> bool {
        if !self.anon_active() {
            return true;
        }
        self.msg = format!("「{action}」需要实名登录：匿名连接只能浏览公开内容，请先登录");
        self.login_open = true;
        false
    }

    /// True when the active connection is an anonymous (guest)
    /// session: connected for reading, carrying no named identity.
    /// Keyed on the connection's anon flag rather than on token
    /// presence, so the mode survived the move to server-issued
    /// guest tokens (org-model G1) unchanged — the guest token now
    /// rides in the same token fields a named session uses.
    pub(super) fn anon_active(&self) -> bool {
        self.active
            .and_then(|i| self.conns.get(i))
            .map(|c| c.anon && c.status == ConnStatus::Anonymous)
            .unwrap_or(false)
    }

    /// What a client without a named session may load: the
    /// showroom's public items (the server serves live items
    /// anonymously — this is both the standalone local server's
    /// own plaza and an organization server's public surface)
    /// plus the local offline cache index. Named-session data
    /// loads through refresh_all instead.
    pub(super) fn refresh_guest(&mut self) {
        // With no server configured there is no guest surface
        // to read (local-first gate, 2026-11-30): skip the probe
        // at the seed address and floor the wall with the local
        // cache index directly. The same floor applies while
        // the transport backoff runs (dead-server freeze fix,
        // 2026-12-02): the live fetch would only pay a dead
        // server's refusal latency inside this frame.
        // Async P3: the live fetch rides a TM flight; its Ok
        // arm and the floor run in `on_guest_showroom_landed`
        // / `guest_floor` with the sync body verbatim.
        if self.conns.is_empty() || self.org_patrol_blocked() {
            self.guest_floor();
            return;
        }
        match self.remote_submit_get(
            RemoteKind::GuestShowroom,
            "guest-showroom",
            "/v1/showroom?state=live".to_string(),
        ) {
            SubmitResult::Flight(_) => {}
            _ => self.guest_floor(),
        }
    }

    /// refresh_guest's floor: reload the stale-cache index
    /// (its entries remain removable in the cache manager);
    /// the wall itself stands on the local library's rows.
    fn guest_floor(&mut self) {
        self.cache_entries = load_cache_index();
    }

    /// The guest live fetch's landing (async P3): the sync
    /// Ok arm verbatim, then the shared tail (the cache
    /// index reload; no backfill — a live list landed).
    pub(super) fn on_guest_showroom_landed(&mut self, ev: RemoteEvent) {
        match ev.outcome {
            Ok(v) => {
                self.showroom_live = self.org_unshadowed(
                    v.get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
                self.cache_entries = load_cache_index();
            }
            Err(_) => self.guest_floor(),
        }
    }



    /// Account-context reset — THE single point every identity
    /// change routes through (activate, do_login, logout,
    /// disconnect_conn, anonymous entry, active-server deletion).
    /// Boundary (local-first): everything the *organization*
    /// surface fed is dropped — the org tree and org settings,
    /// showroom and review data, team / inbox / library lists,
    /// the share / pull / push dialogs, server-derived caches.
    /// Everything the *local library* owns is NOT touched: the
    /// working lists while it is open, the offline cache, the
    /// PPT clipboard, the trash — local content belongs to this
    /// machine, not to whichever account happens to be active.
    /// Only with no local library open (its open failed; the
    /// REST fallback that used to feed the working lists was
    /// abolished 2026-12-12) do the working lists and the
    /// trash reset here too (audit H3).
    /// Async workers and armed confirmations belong to the
    /// context that spawned them and are closed out here as well
    /// (audits H1 / M2 / N4).
    pub(super) fn clear_account_state(&mut self) {
        // Async L0 (DESIGN §2.3): this is the one funnel every
        // identity-context change passes through (login,
        // logout, connection switch, anonymous re-entry, the
        // org settings reset) — so the session generation bumps
        // here, once, and no change point can be missed. TM
        // results stamped with the old generation are void on
        // arrival; the messages pull slot belonged to the old
        // context too and resets with it (its in-flight event
        // will be dropped by the generation check).
        self.session_gen = self.session_gen.wrapping_add(1);
        self.msg_pull_state = CallState::Idle;
        // Async P1-A: the sweep's flight bookkeeping resets
        // with the same funnel — the old context's sweep
        // flights are voided by the generation bump above,
        // so no fill-in will ever close their entries.
        self.sweep_flights.clear();
        // Async P2-C: org/showroom and review write contexts
        // belong to the old identity under the same rule.
        self.org_write_ctx.clear();
        self.review_write_ctx.clear();
        // Credential drafts typed for the previous context.
        self.password.clear();
        self.add_pass.clear();
        // Settings: org-fed sections and org admin form drafts
        // (the section navigation position itself is kept).
        self.settings.profile.clear();
        self.settings.company.clear();
        self.settings.company_mat_name.clear();
        self.settings.company_mat_note.clear();
        self.settings.languages_text.clear();
        self.settings.lang_input.clear();
        self.settings.glossary_text.clear();
        self.settings.glossary_src.clear();
        self.settings.glossary_dst.clear();
        self.settings.ai_provider.clear();
        self.settings.ai_endpoint.clear();
        self.settings.ai_model.clear();
        self.settings.ai_key.clear();
        self.settings.ai_has_key = false;
        self.settings.ai_loaded = false;
        self.settings.sub_ttl_loaded = false;
        self.settings.ent_loaded = false;
        self.settings.ent_subscribed = false;
        self.settings.ent_features.clear();
        self.settings.ent_expires_ms = 0;
        self.settings.mig_status_loaded = false;
        self.settings.pub_self_maint = true;
        self.settings.pub_default_mode = "review".into();
        self.settings.pub_minor_mode = "follow".into();
        self.settings.dept_name.clear();
        self.settings.dept_rename.clear();
        self.settings.org_sel_dept = None;
        self.settings.user_name.clear();
        self.settings.user_display.clear();
        self.settings.user_password.clear();
        self.settings.user_dept_pick.clear();
        self.settings.user_role_pick = "member".into();
        self.settings.edit_user_id.clear();
        self.settings.edit_user_dept.clear();
        self.settings.edit_user_role.clear();
        self.settings.group_name.clear();
        self.settings.grants_loaded = false;
        self.settings.grant_group.clear();
        self.settings.grant_subject_type = "dept".into();
        self.settings.grant_subject_id.clear();
        self.settings.grant_capability = "view".into();
        self.settings.pw_old.clear();
        self.settings.pw_new.clear();
        self.settings.pw_new2.clear();
        self.settings.pw_status.clear();
        self.settings.contact_picker_open = false;
        self.settings.org_contacts.clear();
        self.settings.org_contacts_loaded = false;
        self.settings.server_backup_info = None;
        self.settings.server_backup_loaded = false;
        // Org data proper.
        self.org = json!({});
        self.grants.clear();
        self.cache_policy = json!({ "allowed": true, "max_mb": 500 });
        self.enterprise_status = json!({ "subscribed": false, "features": {} });
        self.ai_status = None;
        self.lang_options.clear();
        self.showroom_live.clear();
        self.showroom_pending.clear();
        self.submissions_pending.clear();
        self.my_submissions.clear();
        self.sub_reject = None;
        self.inbox.clear();
        self.group_spaces.clear();
        self.my_teams.clear();
        // The three faces' persisted floor belongs to the
        // identity being left, exactly like the in-memory lists
        // above: forget it in the same funnel so no later
        // identity on this machine inherits it.
        org_floor_forget();
        self.library_refs.clear();
        self.new_team_name.clear();
        self.team_member_pick.clear();
        self.my_id.clear();
        self.thumbs.clear();
        self.stage_slides.clear();
        // Review face: processed records and any open detail
        // frame (its deck is an org submission's source index).
        self.review = ReviewState::new();
        // Dialogs and previews carrying org content.
        self.share_dialog = None;
        self.pull_dialog = None;
        self.share_code_dialog = None;
        self.share_sent_dialog = None;
        self.share_unlock_dialog = None;
        self.link_update_queue.clear();
        self.pdf_view = None;
        // Overlays: the DeckInfo overlay snapshots an org showroom
        // item; an armed Confirm would execute against the NEW
        // context if left open (purge-all above all) — both go
        // (audit M2). The folder-delete confirm is an App field
        // with the same exposure and goes too. Page-editor
        // overlays are local work and stay.
        self.overlays
            .retain(|o| !matches!(o, Overlay::DeckInfo(_) | Overlay::Confirm(_)));
        self.folder_delete_confirm = None;
        // Message center: the mirror list is visibility-filtered
        // by owner, so the previous identity's list must not
        // linger; the pull cursor belongs to that identity too
        // (reusing it could skip the new user's older
        // notifications). The stored mirror rows themselves stay
        // — they are filtered by owner at read time.
        self.messages.clear();
        self.msg_filter = None;
        self.msg_pull_since = 0;
        self.msg_pull_seq = 0;
        self.msg_wait_unsupported = false;
        self.msg_clear_open = false;
        self.workspace_controls.unread = 0;
        // In-flight translation belongs to the previous account:
        // its worker polls the old server with the old token.
        // Clear the busy state and bump the generation so the
        // worker's eventual result is dropped, never applied to
        // this context (audit H1).
        self.translating = None;
        self.translate_gen += 1;
        // The toolbar translation batch and its prep belong
        // to the same context: a standing batch must not
        // land its summary (or its confirmation's jobs) in
        // the next account's library.
        self.translate_batch = None;
        self.translate_prepping = false;
        self.translate_prep_notes = None;
        // Phase-1 (design §5.1): the dirty set dies with the
        // context that marked it — same point as the generation
        // bumps — or the next frame would consume the previous
        // account's marks against the new account's data face.
        self.dirty.clear();
        self.last_local_reread = None;
        // The snapshot-retry latch belongs to the old context's
        // in-flight import too; with the dirt gone nothing would
        // ever clear it and the 50ms retry tick would spin on.
        self.open_refresh_pending = false;
        // Same for an in-flight folder delete: with no local
        // library it ran against the previous context, so its
        // result must not land here either.
        self.folder_deleting = None;
        self.folder_del_gen += 1;
        // The forced-change gate belongs to the identity that
        // raised it.
        self.must_change_pw = false;
        self.pw_change_old.clear();
        self.pw_change_new.clear();
        self.pw_change_new2.clear();
        self.pw_change_error.clear();
        // Trash (audit H3): with the local library open, the
        // trash is this machine's own data and stays. With no
        // library open the previous context's list and preview
        // frame must not survive the switch.
        if self.local.is_none() {
            self.trash = TrashState::new();
            // An in-flight import with no library open likewise
            // captured the previous connection (audit N4). In
            // local mode the import targets the
            // local library regardless of account and is left
            // running.
            self.importing = None;
            self.import_open_units.clear();
            self.import_gen += 1;
            // A seam import-insert ticket (line ZA) names
            // the killed import: it retires with it, so no
            // later terminal beat can fire its insertion.
            self.canonical_import_insert_abandon();
        }
        // Showroom navigation: back to the wall, no stale
        // selection of the previous account's items.
        self.showroom.stack.pop_to(0);
        self.showroom.selected_card = None;
        self.showroom.multi.clear();
        self.showroom.group_id = None;
        self.showroom.folder = None;
        self.showroom.folder_anchor = None;
        self.showroom.library_anchor = None;
        self.showroom.inbox_anchor = None;
        // Derived caches (refetched / rebuilt on next refresh).
        // Navigation hygiene for the index and workspace faces
        // (view state only — the data itself is local, below).
        self.workspace_controls = WorkspaceControls::default();
        // Working lists: local-library property while it is
        // open (refresh_local owns them). With no library
        // open they stand empty — the REST fallback that
        // used to feed them was abolished (user ruling
        // 2026-12-12) — and the clear below is a landing
        // too: move the generation so gen-keyed caches
        // never key on the pre-logout table.
        if self.local.is_none() {
            self.folders.clear();
            self.groups.clear();
            self.folders_gen += 1;
        }
    }

    /// The signed-in user's id ("" when logged out or a guest —
    /// guests hold no id and receive no messages).
    pub(super) fn user_id(&self) -> String {
        self.user.as_ref().map(|u| s(u, "id")).unwrap_or_default()
    }

    pub(super) fn role(&self) -> String {
        self.user
            .as_ref()
            .and_then(|u| u.get("role"))
            .and_then(|r| r.as_str())
            .unwrap_or("member")
            .to_string()
    }

    /// Organization-face reachability (T3): the active
    /// connection is in a live session state — a named session or
    /// an anonymous guest session, the same condition
    /// `sync_from_active` mirrors the token on. Anything else (no
    /// active connection, a failed probe, a logged-out session)
    /// means the showroom's server-backed walls cannot be reached
    /// right now. The reachability latch (`org_unreachable`,
    /// audit issue 4) is the second conjunct: a session that was
    /// live but whose server has stopped answering is offline.
    /// Whether an organization session is attached at all —
    /// a named or anonymous connection in a live session
    /// state, WITHOUT org_online's reachability latch: UI
    /// that belongs to the organization face (e.g. the #406
    /// dual-track notes) must not vanish mid-view because
    /// the server stopped answering.
    pub(super) fn org_attached(&self) -> bool {
        self.active
            .and_then(|i| self.conns.get(i))
            .is_some_and(|c| session_may_knock(c.status))
    }

    pub(super) fn org_online(&self) -> bool {
        // The session status says who we are; the reachability
        // latch says whether the server has answered lately
        // (audit issue 4). Both must hold.
        !self.org_unreachable.get()
            && self
                .active
                .and_then(|i| self.conns.get(i))
                .is_some_and(|c| {
                    matches!(c.status, ConnStatus::Connected | ConnStatus::Anonymous)
                })
    }

    /// One transport failure against the active server, fed by
    /// the call layer beside the reachability latch (and by the
    /// probe drain for the probe's own failures): arm the
    /// patrol backoff. The ladder doubles per consecutive
    /// failure — 60s, 120s, 240s, then a 300s cap — so a server
    /// that comes back is re-probed within a minute at first,
    /// while a permanently dead address costs at most one
    /// off-frame probe per five minutes once the ladder tops
    /// out. Pure bookkeeping beside the latch: the latch's own
    /// set/clear rules are unchanged.
    pub(super) fn note_org_transport_failure(&self) {
        let strikes = self.org_cooldown_strikes.get().saturating_add(1).min(8);
        self.org_cooldown_strikes.set(strikes);
        let secs = (60u64 << (strikes - 1).min(3)).min(300);
        self.org_cooldown_until
            .set(Some(std::time::Instant::now() + std::time::Duration::from_secs(secs)));
    }

    /// Whether the transport backoff armed by
    /// `note_org_transport_failure` is still running — the
    /// pure state read behind both gates: the patrol's
    /// (`org_patrol_blocked`, which adds the login gate and
    /// the expiry probe on top) and the read gate in
    /// `call_k` (which adds nothing else: no login
    /// condition, no probe, no ladder feed).
    pub(super) fn org_cooldown_active(&self) -> bool {
        matches!(
            self.org_cooldown_until.get(),
            Some(until) if std::time::Instant::now() < until
        )
    }

    /// Whether the org patrol (refresh_org's sweep,
    /// refresh_guest's live fetch, apply_dirty's org group)
    /// must hold its REST fire this cycle: a backoff is
    /// running, a liveness probe is already in flight, or the
    /// backoff just expired — in which case the re-probe is
    /// fired on a worker thread NOW and the patrol still holds
    /// this cycle; the verdict re-marks the org slices when it
    /// lands (see poll_org_probe). With no active connection
    /// there is no patrol target at all: hold, and never fire
    /// a probe at whatever address `server` happens to hold.
    /// User-initiated calls never pass through here — the
    /// login gate and the probe belong to the patrol alone.
    /// Their writes knock immediately, and every real knock's
    /// outcome re-feeds the backoff through the call layer;
    /// since the third-mouth fix (2026-12-03) their reads
    /// consult the same cooldown in `call_k` instead of
    /// knocking a known-dead server on every click.
    ///
    /// The patrol's master gate is the login state (user
    /// ruling 2026-12-02: while not logged in, the client
    /// needs no server access at all). The gate keys on the
    /// named session, NOT on whether connection records exist:
    /// a saved connection whose session is logged out,
    /// anonymous, or failed leaves the patrol fully held —
    /// no sweep REST, and no probe is ever spawned from here —
    /// however many records sit in the list. The backoff
    /// ladder below only ever operates inside a named
    /// session; the moment one is active, this returns to
    /// exactly the pre-gate behavior.
    pub(super) fn org_patrol_blocked(&mut self) -> bool {
        if !self.named_session_active() {
            return true;
        }
        if self.org_probe_rx.is_some() {
            return true;
        }
        match self.org_cooldown_until.get() {
            None => false,
            Some(until) if std::time::Instant::now() < until => true,
            Some(_) => {
                if self.active.is_some() {
                    self.spawn_org_probe();
                }
                true
            }
        }
    }

    /// The liveness re-probe, on a worker thread (the
    /// update-check / LAN-discovery channel precedent): a
    /// short-timeout GET of the sweep's own first slice.
    /// Answered-or-not is the whole verdict — an HTTP error
    /// proves reachability exactly as it does for the latch;
    /// only a transport failure says dead. The frame never
    /// waits on this: against a dead loopback the OS alone
    /// takes ~2s to surface a refusal (SYN retransmissions),
    /// which is precisely the cost this moves off the frame.
    pub(super) fn spawn_org_probe(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let url = self.server.clone();
        let token = self.token.clone();
        self.org_probe_rx = Some(rx);
        std::thread::spawn(move || {
            let alive = !matches!(
                raw_call_k(&url, token.as_deref(), "GET", "/v1/org", None, true),
                Err(CallFail::Transport(_))
            );
            let _ = tx.send((url, alive));
        });
    }

    /// Frame-point liveness-probe service (called beside
    /// poll_external_changes, ahead of apply_dirty): fire the
    /// re-probe when a backoff expires — so a returning server
    /// is picked up even in an idle window — and drain a
    /// landed verdict, so a reachable one re-fires the sweep
    /// in the same frame's apply_dirty. A verdict for an
    /// address that is no longer the active one is dropped:
    /// the context that asked for it is gone (a context
    /// switch also drops the channel itself, in
    /// sync_from_active).
    ///
    /// Login gate (the same ruling as org_patrol_blocked's):
    /// logged out, this service does nothing at all — it
    /// fires no probe, and a verdict still in flight from
    /// before the logout is dropped together with its
    /// channel, so it can never land, clear the backoff and
    /// re-mark OrgAll into a logged-out client. (Logout does
    /// not pass through sync_from_active, so without this
    /// the channel would otherwise survive it.)
    pub(super) fn poll_org_probe(&mut self) {
        if !self.named_session_active() {
            self.org_probe_rx = None;
            return;
        }
        if self.org_probe_rx.is_none() {
            if self.active.is_some() {
                if let Some(until) = self.org_cooldown_until.get() {
                    if std::time::Instant::now() >= until {
                        self.spawn_org_probe();
                    }
                }
            }
            return;
        }
        let verdict = self
            .org_probe_rx
            .as_ref()
            .map(|rx| rx.try_recv())
            .unwrap_or(Err(std::sync::mpsc::TryRecvError::Disconnected));
        match verdict {
            Ok((url, alive)) => {
                self.org_probe_rx = None;
                if url != self.server {
                    return;
                }
                if alive {
                    // The probe was an answered call: apply
                    // the latch's own answered-call update,
                    // end the backoff, and re-mark the sweep
                    // for this frame's drain.
                    self.org_unreachable.set(false);
                    self.org_cooldown_until.set(None);
                    self.org_cooldown_strikes.set(0);
                    self.changed(Change::OrgAll);
                } else {
                    self.org_unreachable.set(true);
                    self.note_org_transport_failure();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The probe thread died without a verdict:
                // count it as a failed probe so the backoff
                // re-arms instead of wedging on a channel that
                // will never speak again.
                self.org_probe_rx = None;
                self.note_org_transport_failure();
            }
        }
    }

    pub(super) fn require_org_online(&mut self, action: &str) -> bool {
        if self.org_online() {
            return true;
        }
        self.msg = format!(
            "{action}：{}",
            tr("需要连接服务器；离线内容仍可打开。")
        );
        false
    }

    /// The login popup (user rulings 2026-11-23): login is a modal
    /// dialog over the main window — never a page, never an entry
    /// gate. The server address is the primary field: with an
    /// address alone, 「匿名进入」 connects a guest session that can
    /// browse the server's public content; the account fields are
    /// for a named login, which publishing / review / signed
    /// actions require. It reuses the pre-existing login form state
    /// (server / username / password live on App and feed do_login),
    /// so the connection restore and local-server autostart logic
    /// are untouched, and closing + reopening keeps whatever was
    /// typed.
    ///
    /// Close behavior (each path only flips `login_open` — nothing
    /// is submitted, cleared or rolled back on close, at any stage,
    /// including mid-typing and after a failed submit):
    /// - the title-bar X (egui's .open binding);
    /// - the 「取消」 button;
    /// - the Esc key.
    /// There is no mask layer (the codebase's other dialogs have
    /// none either); the window itself is the modal surface. A
    /// failed login keeps the popup open with the error shown
    /// inside; a successful one closes it via do_login.
    pub(super) fn login_window(&mut self, ui: &mut egui::Ui) {
        if !self.login_open {
            return;
        }
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            self.login_open = false;
            return;
        }
        let mut open = true;
        let mut cancel = false;
        egui::Window::new("登录")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.vertical_centered(|ui| {
                    self.logo_ui(ui, 56.0);
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("启幕")
                            .strong()
                            .size(24.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(tr("PPT 内容管理与更新系统"))
                            .size(13.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
                ui.add_space(18.0);
                egui::Grid::new("login_grid")
                    .num_columns(2)
                    .spacing([10.0, 14.0])
                    .show(ui, |ui| {
                        for (label, val, pw) in [
                            ("服务器", &mut self.server, false),
                            ("账号", &mut self.username, false),
                            ("密码", &mut self.password, true),
                        ] {
                            ui.label(
                                egui::RichText::new(tr(label))
                                    .size(13.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.add_sized(
                                [300.0, 34.0],
                                egui::TextEdit::singleline(val)
                                    .password(pw)
                                    .margin(egui::vec2(10.0, 8.0)),
                            );
                            ui.end_row();
                        }
                    });
                if !self.msg.is_empty() {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(&self.msg)
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(tr(
                        "只填服务器地址可「匿名进入」：浏览公开内容；发布、审批需实名登录。",
                    ))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(tr(
                        "账号用于访问组织已公开的内容，并使用提交、审批、群组与分享等组织功能；你的素材和文件夹只保存在本机，不会同步到服务器。",
                    ))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let login_btn = egui::Button::new(
                            egui::RichText::new(tr("登录"))
                                .size(14.0)
                                .color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .corner_radius(6)
                        .min_size(egui::vec2(110.0, 36.0));
                        if ui
                            .add_enabled(
                                !self.server.trim().is_empty()
                                    && !self.username.trim().is_empty()
                                    && !self.password.is_empty(),
                                login_btn,
                            )
                            .clicked()
                        {
                            self.do_login();
                        }
                        if ui.button(tr("取消")).clicked() {
                            cancel = true;
                        }
                        if ui
                            .add_enabled(
                                !self.server.trim().is_empty(),
                                egui::Button::new(tr("匿名进入")),
                            )
                            .clicked()
                        {
                            self.enter_anonymous();
                        }
                    });
                });
            });
        if cancel || !open {
            self.login_open = false;
        }
    }

}

impl App {
    /// The server-name probe's landing (async P3):
    /// fetch_server_name's extraction, verbatim — the
    /// health gate, then the trimmed non-empty name; every
    /// failure lands on the form's failure line.
    pub(super) fn finish_server_name(
        &mut self,
        site: NameProbeSite,
        outcome: Result<Value, CallFail>,
    ) {
        match site {
            NameProbeSite::AddConn => {
                let name = outcome
                    .map_err(|f| f.into_string())
                    .and_then(|response| {
                        if response.get("status").and_then(Value::as_str)
                            != Some("ok")
                        {
                            return Err("服务器健康检查未通过".to_string());
                        }
                        response
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_string)
                            .ok_or_else(|| {
                                "服务器未返回名称，请尝试旧版本或手动填写"
                                    .to_string()
                            })
                    });
                match name {
                    Ok(name) => {
                        self.add_name = name.clone();
                        self.msg = format!("已获取服务器名称：{name}");
                    }
                    Err(error) => {
                        self.msg = format!("获取服务器名称失败：{error}");
                    }
                }
            }
        }
    }
}

/// Startup restore plan (zero-access rule, Q2 audit
/// 2026-12-19): given the saved connections as
/// (url, anon, has_token) and the remembered active
/// server url, decide which connection becomes active
/// and which ONE may be validated against its server.
/// Validation is lawful only for the remembered active
/// connection when it is a named session with a token
/// (the user staying logged in). Anonymous, logged-out
/// and non-active connections are never probed at
/// startup. Pure, so the rule is testable without a
/// server.
pub(super) fn restore_plan(
    conns: &[(String, bool, bool)],
    saved_active: Option<&str>,
) -> (Option<usize>, Option<usize>) {
    if conns.is_empty() {
        return (None, None);
    }
    let pick = saved_active
        .and_then(|u| conns.iter().position(|c| c.0 == u))
        .unwrap_or(0);
    let (_, anon, has_token) = &conns[pick];
    let remembered = saved_active == Some(conns[pick].0.as_str());
    let validate = if remembered && !anon && *has_token {
        Some(pick)
    } else {
        None
    };
    (Some(pick), validate)
}

#[cfg(test)]
mod q2_restore_tests {
    use super::restore_plan;

    fn meta(rows: &[(&str, bool, bool)]) -> Vec<(String, bool, bool)> {
        rows.iter()
            .map(|(u, a, t)| (u.to_string(), *a, *t))
            .collect()
    }

    #[test]
    fn only_remembered_named_session_validates_at_startup() {
        // Remembered named session with a token: validate it.
        let conns = meta(&[("http://a:8730", false, true), ("http://b:8730", false, true)]);
        assert_eq!(
            restore_plan(&conns, Some("http://a:8730")),
            (Some(0), Some(0))
        );
        // The other named server is never probed.
        assert_eq!(
            restore_plan(&conns, Some("http://b:8730")),
            (Some(1), Some(1))
        );
        // Remembered anonymous connection: picked, never probed
        // (no guest re-issue at startup).
        let conns = meta(&[("http://a:8730", true, true)]);
        assert_eq!(
            restore_plan(&conns, Some("http://a:8730")),
            (Some(0), None)
        );
        // Remembered but logged out (no token): no probe.
        let conns = meta(&[("http://a:8730", false, false)]);
        assert_eq!(
            restore_plan(&conns, Some("http://a:8730")),
            (Some(0), None)
        );
        // Nothing remembered: first connection stands active
        // for display, but nothing is validated.
        let conns = meta(&[("http://a:8730", false, true)]);
        assert_eq!(restore_plan(&conns, None), (Some(0), None));
        // Empty: nothing.
        assert_eq!(restore_plan(&[], Some("http://a:8730")), (None, None));
    }
}
