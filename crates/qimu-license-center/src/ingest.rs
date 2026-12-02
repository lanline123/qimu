//! Ingest: the two statistics channels of contract §4.
//!   POST /api/qimu/hello   — channel 1, client direct handshake
//!   POST /api/qimu/report  — channel 2, server relay report
//! Red line (contract, general principle): nothing in here may
//! ever gate a feature. These handlers only *record*; every
//! failure mode is a dropped statistic, never a refused service.

use crate::db;
use crate::geo::GeoInfo;
use crate::util::{local_date_string, now_ms, sha256_hex, valid_install_id};
use crate::AppState;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

// ---------------------------------------------------------------------------
// Source IP extraction (contract §5.1)
// ---------------------------------------------------------------------------

/// The peer IP of a request: behind a reverse proxy, the first
/// `x-forwarded-for` segment — but only when the operator opted in
/// via QIMU_LC_TRUST_PROXY. Getting this wrong records the whole
/// world as 127.0.0.1, so the default is the raw TCP peer.
pub fn source_ip(state: &AppState, headers: &HeaderMap, peer: SocketAddr) -> String {
    if state.config.trust_proxy {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            let first = xff.split(',').next().unwrap_or("").trim();
            if !first.is_empty() {
                return first.to_string();
            }
        }
    }
    peer.ip().to_string()
}

// ---------------------------------------------------------------------------
// Rate limiting for the unauthenticated hello endpoint (§8.3)
// ---------------------------------------------------------------------------

pub struct RateLimiter {
    buckets: Mutex<HashMap<String, (i64, u32)>>,
}

impl RateLimiter {
    pub fn new() -> RateLimiter {
        RateLimiter {
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Fixed-window counter; returns false when over the limit.
    fn allow(&self, key: String, window: i64, limit: u32, now: i64) -> bool {
        let bucket = now / window;
        let mut map = self.buckets.lock().expect("rate mutex poisoned");
        if map.len() > 8192 {
            map.retain(|_, (b, _)| *b >= bucket - 1);
        }
        let entry = map.entry(key).or_insert((bucket, 0));
        if entry.0 != bucket {
            *entry = (bucket, 0);
        }
        entry.1 += 1;
        entry.1 <= limit
    }

    pub fn allow_hello(&self, ip: &str, install_id: &str, now: i64) -> bool {
        // 600/hour per source IP, 50/day per installId (§8.3).
        self.allow(format!("ip:{ip}"), 3_600_000, 600, now)
            && self.allow(format!("inst:{install_id}"), 86_400_000, 50, now)
    }
}

// ---------------------------------------------------------------------------
// Geo attribution with the client_ips cache (contract §7: resolve
// once per IP, then copy from any existing row)
// ---------------------------------------------------------------------------

fn geo_for(state: &AppState, conn: &Connection, ip_str: &str) -> GeoInfo {
    let cached = conn.query_row(
        "SELECT org, asn, isp, region, credibility FROM client_ips WHERE ip = ?1 LIMIT 1",
        params![ip_str],
        |r| {
            Ok(GeoInfo {
                org: r.get(0)?,
                asn: r.get(1)?,
                isp: r.get(2)?,
                region: r.get(3)?,
                credibility: r.get(4)?,
            })
        },
    );
    if let Ok(info) = cached {
        return info;
    }
    match ip_str.parse::<IpAddr>() {
        Ok(ip) => state.geo.read().expect("geo lock poisoned").resolve(&ip),
        Err(_) => GeoInfo {
            credibility: "unknown".to_string(),
            ..Default::default()
        },
    }
}

// ---------------------------------------------------------------------------
// POST /api/qimu/hello — channel 1 (contract §4.1)
// ---------------------------------------------------------------------------

pub async fn hello(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if body.len() > 4096 {
        return bad_request("body_too_large");
    }
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return bad_request("bad_json");
    };
    let install_id = value
        .get("installId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !valid_install_id(&install_id) {
        return bad_request("bad_install_id");
    }
    let app_version = value
        .get("appVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let os = value
        .get("os")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    // Optional association clue only (§4.1): recorded on the IP row
    // for the company view; never creates a server record.
    let assoc_server = value
        .get("serverInstanceId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let now = now_ms();
    let ip = source_ip(&state, &headers, peer);
    if !state.rate.allow_hello(&ip, &install_id, now) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"ok": false, "error": "rate_limited"})),
        )
            .into_response();
    }
    state.geo.write().expect("geo lock poisoned").maybe_reload();
    let date = local_date_string(now, state.config.tz_offset_minutes);
    state.db.with(|conn| {
        db::settle_daily_aggregates(conn, now, state.config.tz_offset_minutes);
        let geo = geo_for(&state, conn, &ip);
        let is_new = conn
            .query_row(
                "SELECT 1 FROM installs WHERE install_id = ?1",
                params![install_id],
                |_| Ok(()),
            )
            .is_err();
        let _ = conn.execute(
            "INSERT INTO installs(install_id, first_seen, last_seen, app_version, os, last_ip)
             VALUES(?1, ?2, ?2, ?3, ?4, ?5)
             ON CONFLICT(install_id) DO UPDATE SET
               last_seen = MAX(installs.last_seen, excluded.last_seen),
               last_ip = CASE WHEN excluded.last_seen >= installs.last_seen
                            THEN excluded.last_ip ELSE installs.last_ip END,
               app_version = CASE WHEN excluded.app_version <> '' THEN excluded.app_version
                                  ELSE installs.app_version END,
               os = CASE WHEN excluded.os <> '' THEN excluded.os ELSE installs.os END",
            params![install_id, now, app_version, os, ip],
        );
        if is_new {
            db::bump_daily(conn, &date, "new_installs");
        }
        let _ = conn.execute(
            "INSERT INTO client_ips(install_id, ip, source, server_instance_id,
                    first_seen, last_seen, seen_count, org, asn, isp, region, credibility)
             VALUES(?1, ?2, 'direct', ?3, ?4, ?4, 1, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(install_id, ip, source, server_instance_id) DO UPDATE SET
               last_seen = MAX(client_ips.last_seen, excluded.last_seen),
               seen_count = client_ips.seen_count + 1",
            params![
                install_id,
                ip,
                assoc_server,
                now,
                geo.org,
                geo.asn,
                geo.isp,
                geo.region,
                geo.credibility
            ],
        );
        db::bump_daily(conn, &date, "hellos");
    });
    (StatusCode::OK, Json(json!({"ok": true, "serverTime": now}))).into_response()
}

fn bad_request(error: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"ok": false, "error": error})),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// POST /api/qimu/report — channel 2 (contract §4.3 + §5.3)
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct ReportBody {
    server_instance_id: String,
    report_token: Option<String>,
    server_version: String,
    org_name: String,
    admin_user: Option<AdminUser>,
    lan_hosts: Option<Vec<String>>,
    #[allow(dead_code)]
    reported_at: i64,
    clients: Option<ClientsAgg>,
    clients_detail: Option<Vec<ClientDetail>>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct AdminUser {
    username: String,
    display_name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct ClientsAgg {
    total: i64,
    active30: i64,
    #[serde(rename = "dormant31_90")]
    dormant31_90: i64,
    inactive90: i64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct ClientDetail {
    install_id: String,
    first_seen: i64,
    last_seen: i64,
    last_ip: String,
    app_version: String,
    os: String,
    last_username: String,
    ip_history: Vec<IpHistoryEntry>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct IpHistoryEntry {
    ip: String,
    first_seen: i64,
    last_seen: i64,
    count: i64,
}

enum AuthOutcome {
    Authorized(i64),
    Unauthorized,
    Failed,
}

pub async fn report(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return bad_request("bad_json");
    };
    let instance_id = value
        .get("serverInstanceId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if instance_id.is_empty() {
        return bad_request("missing_server_instance_id");
    }
    let Ok(report) = serde_json::from_value::<ReportBody>(value) else {
        return bad_request("bad_structure");
    };
    let now = now_ms();
    let ip = source_ip(&state, &headers, peer);
    state.geo.write().expect("geo lock poisoned").maybe_reload();
    let date = local_date_string(now, state.config.tz_offset_minutes);
    let detail = report.clients_detail.clone().unwrap_or_default();
    let clients_total = report
        .clients
        .as_ref()
        .map(|c| c.total)
        .unwrap_or(detail.len() as i64);

    let auth_status = state.db.with(|conn| {
        db::settle_daily_aggregates(conn, now, state.config.tz_offset_minutes);
        // ---- §5.3 authentication & binding -------------------------
        let token = report.report_token.as_deref().unwrap_or("");
        let mut outcome = AuthOutcome::Unauthorized;
        if !token.is_empty() {
            let hash = sha256_hex(token.as_bytes());
            let matched: Option<(i64, Option<String>)> = conn
                .query_row(
                    "SELECT id, server_instance_id FROM licenses WHERE report_token_hash = ?1",
                    params![hash],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            if let Some((license_id, bound)) = matched {
                outcome = match bound.as_deref() {
                    None => {
                        // Auto-bind on first report — unless the
                        // instance is already bound to another
                        // license (never steal a binding).
                        let stolen = conn
                            .query_row(
                                "SELECT 1 FROM licenses WHERE server_instance_id = ?1 AND id <> ?2",
                                params![instance_id, license_id],
                                |_| Ok(()),
                            )
                            .is_ok();
                        if stolen {
                            AuthOutcome::Failed
                        } else {
                            let _ = conn.execute(
                                "UPDATE licenses SET server_instance_id = ?1, updated_at = ?2 WHERE id = ?3",
                                params![instance_id, now, license_id],
                            );
                            AuthOutcome::Authorized(license_id)
                        }
                    }
                    Some(b) if b == instance_id => AuthOutcome::Authorized(license_id),
                    Some(_) => AuthOutcome::Failed,
                };
            }
        }
        if matches!(outcome, AuthOutcome::Unauthorized) {
            // Anti-pollution (§5.3 rule 3): an instance already
            // bound to a license only ever accepts that license's
            // own authorized reports.
            let bound_exists = conn
                .query_row(
                    "SELECT 1 FROM licenses WHERE server_instance_id = ?1",
                    params![instance_id],
                    |_| Ok(()),
                )
                .is_ok();
            if bound_exists {
                outcome = AuthOutcome::Failed;
            }
        }
        let auth_status = match &outcome {
            AuthOutcome::Authorized(_) => "authorized",
            AuthOutcome::Unauthorized => "unauthorized",
            AuthOutcome::Failed => "auth_failed",
        };
        // ---- report log: every outcome is logged (§1.4) ------------
        let _ = conn.execute(
            "INSERT INTO report_log(received_at, server_instance_id, auth_status,
                    source_ip, clients_total, detail_count, server_version)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                now,
                instance_id,
                auth_status,
                ip,
                clients_total,
                detail.len() as i64,
                report.server_version
            ],
        );
        db::bump_daily(conn, &date, "reports");
        // auth_failed ingests nothing beyond the log line — a real
        // credential was presented but does not match this
        // instance; writing its payload anywhere would let a
        // leaked token forge another server's statistics.
        if matches!(outcome, AuthOutcome::Failed) {
            return auth_status;
        }
        // ---- server record -----------------------------------------
        let existing: Option<i64> = conn
            .query_row(
                "SELECT first_report_at FROM servers WHERE server_instance_id = ?1",
                params![instance_id],
                |r| r.get(0),
            )
            .ok();
        let is_new_server = existing.is_none();
        let license_id: Option<i64> = match &outcome {
            AuthOutcome::Authorized(id) => Some(*id),
            _ => None,
        };
        let (admin_username, admin_display) = match &report.admin_user {
            Some(u) => (u.username.clone(), u.display_name.clone()),
            None => (String::new(), String::new()),
        };
        let lan_hosts_json = match &report.lan_hosts {
            Some(hosts) => serde_json::to_string(hosts).unwrap_or_else(|_| "[]".to_string()),
            None => conn
                .query_row(
                    "SELECT last_lan_hosts FROM servers WHERE server_instance_id = ?1",
                    params![instance_id],
                    |r| r.get::<_, String>(0),
                )
                .unwrap_or_else(|_| "[]".to_string()),
        };
        let agg = report.clients.clone().unwrap_or_default();
        let _ = conn.execute(
            "INSERT INTO servers(server_instance_id, first_report_at, last_report_at,
                    last_ip, last_ip_changed_at, last_lan_hosts, server_version,
                    org_name, admin_username, admin_display_name, license_id,
                    last_clients_total, last_active30, last_dormant, last_inactive)
             VALUES(?1, ?2, ?2, ?3, ?2, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(server_instance_id) DO UPDATE SET
               last_report_at = excluded.last_report_at,
               last_ip = excluded.last_ip,
               last_ip_changed_at = CASE WHEN excluded.last_ip <> servers.last_ip
                                         THEN excluded.last_ip_changed_at
                                         ELSE servers.last_ip_changed_at END,
               last_lan_hosts = excluded.last_lan_hosts,
               server_version = CASE WHEN excluded.server_version <> ''
                                      THEN excluded.server_version ELSE servers.server_version END,
               org_name = CASE WHEN excluded.org_name <> '' THEN excluded.org_name
                               ELSE servers.org_name END,
               admin_username = excluded.admin_username,
               admin_display_name = excluded.admin_display_name,
               license_id = excluded.license_id,
               last_clients_total = excluded.last_clients_total,
               last_active30 = excluded.last_active30,
               last_dormant = excluded.last_dormant,
               last_inactive = excluded.last_inactive",
            params![
                instance_id,
                now,
                ip,
                lan_hosts_json,
                report.server_version,
                report.org_name,
                admin_username,
                admin_display,
                license_id,
                agg.total,
                agg.active30,
                agg.dormant31_90,
                agg.inactive90
            ],
        );
        // last_ip_changed_at uses `now` via the insert value ?2 —
        // for a fresh row it equals first_report_at; on conflict
        // the CASE above decides. (The ?2 in the changed-at slot
        // of VALUES is first_report_at's slot, i.e. `now`.)
        if is_new_server {
            db::bump_daily(conn, &date, "new_servers");
        }
        // ---- per-client detail --------------------------------------
        for client in &detail {
            if !valid_install_id(&client.install_id) {
                continue;
            }
            let first_seen = if client.first_seen > 0 {
                client.first_seen
            } else {
                client.last_seen.max(0)
            };
            let last_seen = client.last_seen.max(first_seen);
            merge_server_client(conn, &instance_id, client, first_seen, last_seen);
            merge_install_global(conn, client, first_seen, last_seen);
            merge_ip_history(&state, conn, &instance_id, client, first_seen, last_seen);
        }
        auth_status
    });
    (
        StatusCode::OK,
        Json(json!({"ok": true, "authStatus": auth_status, "serverTime": now})),
    )
        .into_response()
}

fn merge_server_client(
    conn: &Connection,
    instance_id: &str,
    client: &ClientDetail,
    first_seen: i64,
    last_seen: i64,
) {
    let _ = conn.execute(
        "INSERT INTO server_clients(server_instance_id, install_id, first_seen, last_seen,
                last_ip, app_version, os, last_username)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(server_instance_id, install_id) DO UPDATE SET
           first_seen = MIN(server_clients.first_seen, excluded.first_seen),
           last_seen = MAX(server_clients.last_seen, excluded.last_seen),
           last_ip = CASE WHEN excluded.last_seen >= server_clients.last_seen
                          THEN excluded.last_ip ELSE server_clients.last_ip END,
           app_version = CASE WHEN excluded.last_seen >= server_clients.last_seen
                                   AND excluded.app_version <> ''
                              THEN excluded.app_version ELSE server_clients.app_version END,
           os = CASE WHEN excluded.last_seen >= server_clients.last_seen
                          AND excluded.os <> ''
                     THEN excluded.os ELSE server_clients.os END,
           last_username = CASE WHEN excluded.last_seen >= server_clients.last_seen
                                     AND excluded.last_username <> ''
                                THEN excluded.last_username ELSE server_clients.last_username END",
        params![
            instance_id,
            client.install_id,
            first_seen,
            last_seen,
            client.last_ip,
            client.app_version,
            client.os,
            client.last_username
        ],
    );
}

fn merge_install_global(conn: &Connection, client: &ClientDetail, first_seen: i64, last_seen: i64) {
    let _ = conn.execute(
        "INSERT INTO installs(install_id, first_seen, last_seen, app_version, os, last_ip)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(install_id) DO UPDATE SET
           first_seen = MIN(installs.first_seen, excluded.first_seen),
           last_seen = MAX(installs.last_seen, excluded.last_seen),
           last_ip = CASE WHEN excluded.last_seen >= installs.last_seen
                          THEN excluded.last_ip ELSE installs.last_ip END,
           app_version = CASE WHEN excluded.last_seen >= installs.last_seen
                                   AND excluded.app_version <> ''
                              THEN excluded.app_version ELSE installs.app_version END,
           os = CASE WHEN excluded.last_seen >= installs.last_seen AND excluded.os <> ''
                     THEN excluded.os ELSE installs.os END",
        params![
            client.install_id,
            first_seen,
            last_seen,
            client.app_version,
            client.os,
            client.last_ip
        ],
    );
}

fn merge_ip_history(
    state: &AppState,
    conn: &Connection,
    instance_id: &str,
    client: &ClientDetail,
    first_seen: i64,
    last_seen: i64,
) {
    let mut entries: Vec<&IpHistoryEntry> = client.ip_history.iter().collect();
    // The detail's current IP must be visible even when the server
    // sent an empty history (§4.3 caps history at 50; lastIp is
    // always current).
    let synthesized;
    if !client.last_ip.is_empty() && !entries.iter().any(|e| e.ip == client.last_ip) {
        synthesized = IpHistoryEntry {
            ip: client.last_ip.clone(),
            first_seen,
            last_seen,
            count: 1,
        };
        entries.push(&synthesized);
    }
    for entry in entries {
        if entry.ip.is_empty() {
            continue;
        }
        let e_first = if entry.first_seen > 0 {
            entry.first_seen
        } else {
            entry.last_seen
        };
        let e_last = entry.last_seen.max(e_first);
        let geo = geo_for(state, conn, &entry.ip);
        let _ = conn.execute(
            "INSERT INTO client_ips(install_id, ip, source, server_instance_id,
                    first_seen, last_seen, seen_count, org, asn, isp, region, credibility)
             VALUES(?1, ?2, 'relay', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(install_id, ip, source, server_instance_id) DO UPDATE SET
               first_seen = MIN(client_ips.first_seen, excluded.first_seen),
               last_seen = MAX(client_ips.last_seen, excluded.last_seen),
               seen_count = MAX(client_ips.seen_count, excluded.seen_count)",
            params![
                client.install_id,
                entry.ip,
                instance_id,
                e_first,
                e_last,
                entry.count.max(1),
                geo.org,
                geo.asn,
                geo.isp,
                geo.region,
                geo.credibility
            ],
        );
    }
}
