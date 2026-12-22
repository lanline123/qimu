use super::*;
use qimu_core::store_stats::{
    STATS_30D_MS, STATS_90D_MS, STATS_KEY_ADMIN_SELF_REPORT, STATS_KEY_CENTER_URL,
    STATS_KEY_REPORT_ENABLED, STATS_KEY_REPORT_TOKEN,
};

// ---------------- install statistics (contract §4.2 / §4.3 / §6.4) -------
//
// Bookkeeping only, end to end (contract ★): nothing in this
// file gates, degrades or intercepts any function. The ledger
// rides existing named connections; the reporter is a daily
// background courtesy call whose every failure is silent.

/// The most recent report attempt's outcome, kept in memory for
/// the settings face (a restart simply shows "no report yet").
#[derive(Clone)]
pub(crate) struct LastReport {
    pub at_ms: i64,
    pub ok: bool,
    /// authorized | unauthorized | auth_failed, or "" when the
    /// center was never reached (or no report was attempted).
    pub auth_status: String,
    pub error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientHelloReq {
    #[serde(default)]
    install_id: Option<String>,
    #[serde(default)]
    app_version: Option<String>,
    #[serde(default)]
    os: Option<String>,
}

/// The named-session startup handshake (contract §4.2, carry
/// point 2): a restored named session says "this installation
/// is here" once per launch, so presence is recorded at launch
/// instead of at the next password login. No session, a
/// stock guest token, or any other invalid token records
/// nothing and is *not* an error: the statistics path
/// never surfaces as a failure, so this handshake never
/// answers 401 — an unresolvable session simply degrades
/// to recorded:false (audit S2).
pub(crate) async fn client_hello(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ClientHelloReq>,
) -> Api<Value> {
    match session_user(&st, &headers) {
        Ok(Some(_)) => {}
        // No session, a stock guest session, or an invalid
        // token: record nothing, never fail the handshake.
        Ok(None) | Err(_) => {
            return Ok(Json(json!({ "ok": true, "recorded": false })))
        }
    }
    let Some(install_id) = req.install_id.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(Json(json!({ "ok": true, "recorded": false })));
    };
    let store = st.store.lock().unwrap();
    let noted = store.note_client_install(
        install_id,
        peer_ip_str(&headers).as_deref(),
        req.app_version.as_deref().unwrap_or(""),
        req.os.as_deref().unwrap_or(""),
        None,
    );
    match &noted {
        Ok(()) => Ok(Json(json!({ "ok": true, "recorded": true }))),
        Err(e) => {
            // Statistics write failure is swallowed (contract
            // §4.2): the handshake itself succeeded.
            eprintln!("[qimu-server] client hello statistics write failed: {e}");
            Ok(Json(json!({ "ok": true, "recorded": false })))
        }
    }
}

fn tier_of(last_seen_ms: i64, now: i64) -> &'static str {
    if last_seen_ms >= now - STATS_30D_MS {
        "active"
    } else if last_seen_ms >= now - STATS_90D_MS {
        "dormant"
    } else {
        "inactive"
    }
}

fn client_row_json(c: &ClientInstallRec, now: i64) -> Value {
    json!({
        "install_id": c.install_id,
        "install_short": c.install_id.chars().take(8).collect::<String>(),
        "first_seen_ms": c.first_seen_ms,
        "last_seen_ms": c.last_seen_ms,
        "last_ip": c.last_ip,
        "app_version": c.app_version,
        "os": c.os,
        "last_username": c.last_username,
        "tier": tier_of(c.last_seen_ms, now),
    })
}

/// The local statistics face (contract §6.4), super only: this
/// server's own ledger — four counts, version distribution, the
/// client list — plus the statistics settings and the last
/// report outcome, in one read for the settings page.
pub(crate) async fn get_stats_settings(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let now = qimu_core::auth::now_ms();
    let summary = store.client_installs_summary(now).map_err(bad)?;
    let clients = store.client_installs_all().map_err(bad)?;
    let instance_id = store.server_instance_id().map_err(bad)?;
    let last = st.stats_last.lock().unwrap().clone();
    Ok(Json(json!({
        "server_instance_id": instance_id,
        "settings": {
            "report_enabled": (!qimu_core::intranet_only() && store.stats_flag(STATS_KEY_REPORT_ENABLED, true)),
            "center_url": store
                .get_setting(STATS_KEY_CENTER_URL)
                .map_err(bad)?
                .unwrap_or_default(),
            // Like the AI settings face: the token itself never
            // round-trips, only whether one is on file.
            "has_report_token": !store
                .get_setting(STATS_KEY_REPORT_TOKEN)
                .map_err(bad)?
                .unwrap_or_default()
                .is_empty(),
            "admin_self_report": store.stats_flag(STATS_KEY_ADMIN_SELF_REPORT, true),
        },
        "summary": {
            "total": summary.total,
            "stock180": summary.stock180,
            "new30": summary.new30,
            "active30": summary.active30,
            "dormant31_90": summary.dormant31_90,
            "inactive90": summary.inactive90,
            "by_version": summary
                .by_version
                .iter()
                .map(|(v, c)| json!({ "version": v, "count": c }))
                .collect::<Vec<_>>(),
        },
        "clients": clients
            .iter()
            .map(|c| client_row_json(c, now))
            .collect::<Vec<_>>(),
        "last_report": last.map(|l| json!({
            "at_ms": l.at_ms,
            "ok": l.ok,
            "auth_status": l.auth_status,
            "error": l.error,
        })),
    })))
}

#[derive(Deserialize)]
pub(crate) struct StatsSettingsReq {
    report_enabled: Option<bool>,
    center_url: Option<String>,
    report_token: Option<String>,
    admin_self_report: Option<bool>,
}

pub(crate) async fn put_stats_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<StatsSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if let Some(on) = req.report_enabled {
        store
            .set_setting(STATS_KEY_REPORT_ENABLED, if on { "1" } else { "0" })
            .map_err(bad)?;
    }
    if let Some(url) = &req.center_url {
        store
            .set_setting(STATS_KEY_CENTER_URL, url.trim())
            .map_err(bad)?;
    }
    if let Some(token) = &req.report_token {
        store
            .set_setting(STATS_KEY_REPORT_TOKEN, token.trim())
            .map_err(bad)?;
    }
    if let Some(on) = req.admin_self_report {
        store
            .set_setting(STATS_KEY_ADMIN_SELF_REPORT, if on { "1" } else { "0" })
            .map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// One installation's full IP history (contract §6.4 expand
/// row), super only.
pub(crate) async fn stats_client_ips(
    State(st): State<St>,
    headers: HeaderMap,
    Path(install_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let ips = store.client_install_ips(&install_id).map_err(bad)?;
    Ok(Json(json!({
        "install_id": install_id,
        "ips": ips
            .iter()
            .map(|r| json!({
                "ip": r.ip,
                "first_seen_ms": r.first_seen_ms,
                "last_seen_ms": r.last_seen_ms,
                "seen_count": r.seen_count,
            }))
            .collect::<Vec<_>>(),
    })))
}

/// The clone remedy (contract §1.2): mint a fresh instance id.
/// The old id's reported history is untouched.
pub(crate) async fn stats_reset_instance(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let id = store.reset_server_instance_id().map_err(bad)?;
    Ok(Json(json!({ "ok": true, "server_instance_id": id })))
}

/// "Report now" (contract §4.3): one cycle, run off the async
/// runtime (the HTTP client is blocking); the outcome — success
/// or the failure reason — is data for the settings page, never
/// an HTTP error of its own.
pub(crate) async fn stats_report_now(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let st2 = st.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let port = st2
            .http_port
            .load(std::sync::atomic::Ordering::Relaxed);
        run_report_once(&st2, port)
    })
    .await
    .unwrap_or_else(|_| LastReport {
        at_ms: qimu_core::auth::now_ms(),
        ok: false,
        auth_status: String::new(),
        error: "上报任务异常终止".to_string(),
    });
    Ok(Json(json!({
        "ok": outcome.ok,
        "auth_status": outcome.auth_status,
        "error": outcome.error,
        "at_ms": outcome.at_ms,
    })))
}

// ---------------- the daily reporter (contract §4.3) ----------------

/// Best-effort primary LAN address for `lanHosts`: a UDP
/// "connect" sends nothing — it just makes the OS pick the
/// outbound interface, whose address is the one LAN clients
/// use to reach this server.
fn lan_hosts(port: u16) -> Vec<String> {
    let ip = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip())
        .ok()
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    match ip {
        Some(ip) => vec![format!("{ip}:{port}")],
        None => Vec::new(),
    }
}

/// The §4.3 report body: this server's identity, its aggregate
/// counts and the full client-ledger snapshot (statistics
/// fields only — no business content of any kind).
pub(crate) fn build_report_payload(store: &Store, http_port: u16) -> SResult<Value> {
    let now = qimu_core::auth::now_ms();
    let summary = store.client_installs_summary(now)?;
    let installs = store.client_installs_all()?;
    let mut detail = Vec::with_capacity(installs.len());
    for c in &installs {
        let ips = store.client_install_ips(&c.install_id)?;
        let hist: Vec<Value> = ips
            .iter()
            .take(50)
            .map(|r| {
                json!({
                    "ip": r.ip,
                    "firstSeen": r.first_seen_ms,
                    "lastSeen": r.last_seen_ms,
                    "count": r.seen_count,
                })
            })
            .collect();
        detail.push(json!({
            "installId": c.install_id,
            "firstSeen": c.first_seen_ms,
            "lastSeen": c.last_seen_ms,
            "lastIp": c.last_ip,
            "appVersion": c.app_version,
            "os": c.os,
            "lastUsername": c.last_username,
            "ipHistory": hist,
        }));
    }
    let mut by_version = serde_json::Map::new();
    for (v, n) in &summary.by_version {
        by_version.insert(v.clone(), json!(n));
    }
    let admin_user = if store.stats_flag(STATS_KEY_ADMIN_SELF_REPORT, true) {
        match store.seed_owner() {
            Ok(owner) => json!({
                "username": owner.username,
                "displayName": owner.display_name,
            }),
            Err(_) => Value::Null,
        }
    } else {
        Value::Null
    };
    let org_name = store
        .company_profile()
        .map(|fields| {
            fields
                .into_iter()
                .find(|(k, _)| k == "company_name")
                .map(|(_, v)| v)
                .unwrap_or_default()
        })
        .unwrap_or_default();
    Ok(json!({
        "serverInstanceId": store.server_instance_id()?,
        "reportToken": store
            .get_setting(STATS_KEY_REPORT_TOKEN)?
            .unwrap_or_default(),
        "serverVersion": env!("CARGO_PKG_VERSION"),
        "orgName": org_name,
        "adminUser": admin_user,
        "lanHosts": lan_hosts(http_port),
        "reportedAt": now,
        "clients": {
            "total": summary.total,
            "active30": summary.active30,
            "dormant31_90": summary.dormant31_90,
            "inactive90": summary.inactive90,
            "byVersion": Value::Object(by_version),
        },
        "clientsDetail": detail,
    }))
}

/// One report cycle. Never fails outward: a skipped or failed
/// cycle lands in the outcome (shown on the settings face) and
/// is otherwise silent; nothing is queued — the next cycle
/// sends a fresh full snapshot, which is what makes retries
/// unnecessary (contract §4.3).
pub(crate) fn run_report_once(st: &St, http_port: u16) -> LastReport {
    let mut outcome = LastReport {
        at_ms: qimu_core::auth::now_ms(),
        ok: false,
        auth_status: String::new(),
        error: String::new(),
    };
    let prepared: Result<(String, Value), String> = {
        let store = st.store.lock().unwrap();
        if qimu_core::intranet_only() || !store.stats_flag(STATS_KEY_REPORT_ENABLED, true) {
            Err("上报开关已关闭".to_string())
        } else {
            match store.get_setting(STATS_KEY_CENTER_URL) {
                Ok(Some(url)) if !url.trim().is_empty() => build_report_payload(&store, http_port)
                    .map(|p| (url.trim().trim_end_matches('/').to_string(), p)),
                Ok(_) => Err("未填写授权中心地址".to_string()),
                Err(e) => Err(format!("读取统计设置失败：{e}")),
            }
        }
    };
    match prepared {
        Err(reason) => {
            outcome.error = reason;
        }
        Ok((base, payload)) => {
            let agent = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(20))
                .build();
            match agent.post(&format!("{base}/api/qimu/report")).send_json(payload) {
                Ok(resp) => match resp.into_json::<Value>() {
                    Ok(v) => {
                        outcome.ok = true;
                        outcome.auth_status = v
                            .get("authStatus")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    Err(e) => {
                        outcome.error = format!("授权中心响应无法解析：{e}");
                    }
                },
                Err(ureq::Error::Status(code, resp)) => {
                    let body = resp.into_string().unwrap_or_default();
                    outcome.error = format!("授权中心返回 HTTP {code}：{body}");
                }
                Err(e) => {
                    outcome.error = format!("上报失败：{e}");
                }
            }
        }
    }
    *st.stats_last.lock().unwrap() = Some(outcome.clone());
    outcome
}

/// The daily beat (contract §4.3): first cycle within 10
/// minutes of startup, then every 24 hours ±1 hour of jitter.
/// This task only supplies the beat — `run_report_once` makes
/// every decision and never throws.
pub(crate) async fn stats_report_task(st: St) {
    let first_delay = 120 + (qimu_core::auth::now_ms().rem_euclid(480) as u64);
    tokio::time::sleep(std::time::Duration::from_secs(first_delay)).await;
    loop {
        let st2 = st.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let port = st2
                .http_port
                .load(std::sync::atomic::Ordering::Relaxed);
            run_report_once(&st2, port)
        })
        .await;
        let jitter = qimu_core::auth::now_ms().rem_euclid(7200) - 3600;
        let wait = (24 * 3600 + jitter).max(3600) as u64;
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    }
}
