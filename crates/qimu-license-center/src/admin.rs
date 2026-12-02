//! Admin side: password login + cookie sessions, and the JSON
//! API behind the embedded management page (contract §8.3/§8.4).
//! The admin API only *reads statistics and edits license
//! records* — per the general principle it has no way to reach
//! into a client or a server and change its behaviour.

use crate::util::{now_ms, random_token_hex, sha256_hex, short_id, D180_MS, D30_MS, D7_MS, D90_MS};
use crate::AppState;
use argon2::password_hash::{rand_core::OsRng, PasswordHash, SaltString};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const ADMIN_HTML: &str = include_str!("admin.html");
const SESSION_TTL_MS: i64 = 7 * 86_400_000;

pub async fn index() -> Html<&'static str> {
    Html(ADMIN_HTML)
}

// ---------------------------------------------------------------------------
// Passwords & bootstrap (contract §8.5)
// ---------------------------------------------------------------------------

fn hash_password(password: &str) -> String {
    let salt = SaltString::generate(OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .unwrap_or_default()
}

fn verify_password(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// First boot: create the single admin row from the env password,
/// or generate one and print it to the startup log exactly once.
pub fn init_admin(state: &AppState) {
    let created = state.db.with(|conn| {
        let exists = conn
            .query_row("SELECT 1 FROM admin WHERE id = 1", [], |_| Ok(()))
            .is_ok();
        if exists {
            return false;
        }
        let (password, generated) = match std::env::var("QIMU_LC_ADMIN_PASSWORD") {
            Ok(pw) if !pw.is_empty() => (pw, false),
            _ => (crate::util::random_password(), true),
        };
        let hash = hash_password(&password);
        let _ = conn.execute(
            "INSERT INTO admin(id, password_hash, created_at) VALUES(1, ?1, ?2)",
            params![hash, now_ms()],
        );
        if generated {
            println!("==================================================================");
            println!("qimu-license-center: admin account created with a generated password:");
            println!("    {password}");
            println!("Log in and change it immediately (it is shown only this once).");
            println!("==================================================================");
        } else {
            println!("qimu-license-center: admin account created from QIMU_LC_ADMIN_PASSWORD.");
        }
        true
    });
    let _ = created;
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix(&format!("{name}=")) {
            return Some(rest.to_string());
        }
    }
    None
}

fn authed(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(token) = cookie_value(headers, "qlc_session") else {
        return false;
    };
    let hash = sha256_hex(token.as_bytes());
    let now = now_ms();
    state.db.with(|conn| {
        conn.query_row(
            "SELECT expires_at FROM web_sessions WHERE token_hash = ?1",
            params![hash],
            |r| r.get::<_, i64>(0),
        )
        .map(|exp| exp > now)
        .unwrap_or(false)
    })
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"ok": false, "error": "unauthorized"})),
    )
        .into_response()
}

fn guard(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    if authed(state, headers) {
        None
    } else {
        Some(unauthorized())
    }
}

#[derive(Deserialize)]
pub struct LoginBody {
    password: String,
}

pub async fn login(State(state): State<AppState>, Json(body): Json<LoginBody>) -> Response {
    let now = now_ms();
    let stored: Option<String> = state.db.with(|conn| {
        // Expired sessions are swept at login time (§5.4).
        let _ = conn.execute(
            "DELETE FROM web_sessions WHERE expires_at < ?1",
            params![now],
        );
        conn.query_row("SELECT password_hash FROM admin WHERE id = 1", [], |r| {
            r.get(0)
        })
        .ok()
    });
    let ok = stored
        .as_deref()
        .map(|phc| verify_password(&body.password, phc))
        .unwrap_or(false);
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "error": "密码不正确"})),
        )
            .into_response();
    }
    let token = random_token_hex();
    let hash = sha256_hex(token.as_bytes());
    state.db.with(|conn| {
        let _ = conn.execute(
            "INSERT INTO web_sessions(token_hash, created_at, expires_at) VALUES(?1, ?2, ?3)",
            params![hash, now, now + SESSION_TTL_MS],
        );
    });
    let cookie = format!(
        "qlc_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        SESSION_TTL_MS / 1000
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::SET_COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(r#"{"ok":true}"#))
        .expect("static response")
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie_value(&headers, "qlc_session") {
        let hash = sha256_hex(token.as_bytes());
        state.db.with(|conn| {
            let _ = conn.execute(
                "DELETE FROM web_sessions WHERE token_hash = ?1",
                params![hash],
            );
        });
    }
    let cookie = "qlc_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::SET_COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(r#"{"ok":true}"#))
        .expect("static response")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordBody {
    current_password: String,
    new_password: String,
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordBody>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    if body.new_password.len() < 8 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "新密码至少 8 位"})),
        )
            .into_response();
    }
    let stored: Option<String> = state.db.with(|conn| {
        conn.query_row("SELECT password_hash FROM admin WHERE id = 1", [], |r| {
            r.get(0)
        })
        .ok()
    });
    let ok = stored
        .as_deref()
        .map(|phc| verify_password(&body.current_password, phc))
        .unwrap_or(false);
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "error": "现密码不正确"})),
        )
            .into_response();
    }
    let hash = hash_password(&body.new_password);
    state.db.with(|conn| {
        let _ = conn.execute(
            "UPDATE admin SET password_hash = ?1 WHERE id = 1",
            params![hash],
        );
    });
    Json(json!({"ok": true})).into_response()
}

// ---------------------------------------------------------------------------
// Shared derivations
// ---------------------------------------------------------------------------

/// The display tier of a server (contract §8.4 page 4):
/// unauthorized / expired / deal type.
fn server_auth_label(license: Option<&(String, i64, String)>, now: i64) -> String {
    match license {
        None => "unauthorized".to_string(),
        Some((_, expires_at, status))
            if status.as_str() == "active" && *expires_at > 0 && *expires_at <= now =>
        {
            "expired".to_string()
        }
        Some((deal_type, _, _)) => deal_type.clone(),
    }
}

fn activity_of(last_seen: i64, now: i64) -> &'static str {
    if last_seen >= now - D30_MS {
        "active"
    } else if last_seen >= now - D90_MS {
        "dormant"
    } else {
        "inactive"
    }
}

fn server_activity_of(last_report: i64, now: i64) -> &'static str {
    if last_report >= now - D7_MS {
        "active"
    } else if last_report >= now - D30_MS {
        "lost"
    } else {
        "long_lost"
    }
}

type LicenseLite = (String, i64, String); // (deal_type, expires_at, status)

fn license_lite(conn: &Connection, license_id: Option<i64>) -> Option<LicenseLite> {
    license_id.and_then(|id| {
        conn.query_row(
            "SELECT deal_type, expires_at, status FROM licenses WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()
    })
}

fn count(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> i64 {
    conn.query_row(sql, args, |r| r.get(0)).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// GET /api/admin/overview (contract §8.4 page 2)
// ---------------------------------------------------------------------------

pub async fn overview(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let today = crate::util::local_date_string(now, state.config.tz_offset_minutes);
    let payload = state.db.with(|conn| {
        let paid = count(
            conn,
            "SELECT COUNT(*) FROM licenses WHERE deal_type = 'official' AND status = 'active'
             AND (expires_at = 0 OR expires_at > ?1)",
            &[&now],
        );
        let trial = count(
            conn,
            "SELECT COUNT(*) FROM licenses WHERE deal_type = 'trial' AND status = 'active'
             AND (expires_at = 0 OR expires_at > ?1)",
            &[&now],
        );
        let gift = count(
            conn,
            "SELECT COUNT(*) FROM licenses WHERE deal_type = 'gift' AND status = 'active'
             AND (expires_at = 0 OR expires_at > ?1)",
            &[&now],
        );
        let expired = count(
            conn,
            "SELECT COUNT(*) FROM licenses WHERE status = 'active' AND expires_at > 0 AND expires_at <= ?1",
            &[&now],
        );
        let unauthorized_servers = count(
            conn,
            "SELECT COUNT(*) FROM servers WHERE license_id IS NULL",
            &[],
        );
        let servers_total = count(conn, "SELECT COUNT(*) FROM servers", &[]);
        let servers_stock = count(
            conn,
            "SELECT COUNT(*) FROM servers WHERE last_report_at >= ?1",
            &[&(now - D180_MS)],
        );
        let servers_active = count(
            conn,
            "SELECT COUNT(*) FROM servers WHERE last_report_at >= ?1",
            &[&(now - D7_MS)],
        );
        let servers_lost = count(
            conn,
            "SELECT COUNT(*) FROM servers WHERE last_report_at < ?1 AND last_report_at >= ?2",
            &[&(now - D7_MS), &(now - D30_MS)],
        );
        let servers_long_lost = count(
            conn,
            "SELECT COUNT(*) FROM servers WHERE last_report_at < ?1",
            &[&(now - D30_MS)],
        );
        let inst_total = count(conn, "SELECT COUNT(*) FROM installs", &[]);
        let inst_stock = count(
            conn,
            "SELECT COUNT(*) FROM installs WHERE last_seen >= ?1",
            &[&(now - D180_MS)],
        );
        let inst_active = count(
            conn,
            "SELECT COUNT(*) FROM installs WHERE last_seen >= ?1",
            &[&(now - D30_MS)],
        );
        let inst_dormant = count(
            conn,
            "SELECT COUNT(*) FROM installs WHERE last_seen < ?1 AND last_seen >= ?2",
            &[&(now - D30_MS), &(now - D90_MS)],
        );
        let inst_inactive = count(
            conn,
            "SELECT COUNT(*) FROM installs WHERE last_seen < ?1",
            &[&(now - D90_MS)],
        );
        // 90-day daily series (missing dates read as zero).
        let dates = crate::util::date_series(&today, 90, state.config.tz_offset_minutes);
        let mut by_date: HashMap<String, (i64, i64, i64)> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT date, new_installs, new_servers, active_installs FROM daily_aggregates
             WHERE date >= ?1",
        ) {
            let rows = stmt.query_map(params![dates.first().cloned().unwrap_or_default()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            });
            if let Ok(rows) = rows {
                for row in rows.flatten() {
                    by_date.insert(row.0, (row.1, row.2, row.3));
                }
            }
        }
        let series: Vec<Value> = dates
            .iter()
            .map(|d| {
                let (ni, ns, ai) = by_date.get(d).copied().unwrap_or((0, 0, 0));
                // Today's end-of-day figure is not settled yet;
                // show the live 30-day count instead.
                let active = if *d == today { inst_active } else { ai };
                json!({"date": d, "newInstalls": ni, "newServers": ns, "activeInstalls": active})
            })
            .collect();
        // Version distribution (global, deduplicated).
        let mut versions: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT app_version, COUNT(*) FROM installs GROUP BY app_version ORDER BY COUNT(*) DESC",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for row in rows.flatten() {
                    versions.push(json!({"version": if row.0.is_empty() { "未知".to_string() } else { row.0 }, "count": row.1}));
                }
            }
        }
        // Anomaly榜 (top 5 each).
        let mut expired_list: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id, customer_name, expires_at FROM licenses
             WHERE status = 'active' AND expires_at > 0 AND expires_at <= ?1
             ORDER BY expires_at ASC LIMIT 5",
        ) {
            if let Ok(rows) = stmt.query_map(params![now], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            }) {
                for row in rows.flatten() {
                    expired_list.push(json!({"id": row.0, "customerName": row.1, "expiresAt": row.2}));
                }
            }
        }
        let mut lost_list: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT server_instance_id, org_name, last_report_at FROM servers
             WHERE last_report_at < ?1 ORDER BY last_report_at ASC LIMIT 5",
        ) {
            if let Ok(rows) = stmt.query_map(params![now - D30_MS], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            }) {
                for row in rows.flatten() {
                    lost_list.push(json!({"instanceId": row.0, "shortId": short_id(&row.0), "orgName": row.1, "lastReportAt": row.2}));
                }
            }
        }
        let mut unauth_list: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT server_instance_id, org_name, last_report_at FROM servers
             WHERE license_id IS NULL ORDER BY last_report_at DESC LIMIT 5",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            }) {
                for row in rows.flatten() {
                    unauth_list.push(json!({"instanceId": row.0, "shortId": short_id(&row.0), "orgName": row.1, "lastReportAt": row.2}));
                }
            }
        }
        json!({
            "licenses": {"paid": paid, "trial": trial, "gift": gift, "expired": expired,
                         "unauthorizedServers": unauthorized_servers},
            "servers": {"total": servers_total, "stock": servers_stock, "active": servers_active,
                        "lost": servers_lost, "longLost": servers_long_lost},
            "installs": {"total": inst_total, "stock": inst_stock, "active": inst_active,
                         "dormant": inst_dormant, "inactive": inst_inactive,
                         "scopeNote": "全局去重"},
            "series": series,
            "versions": versions,
            "anomalies": {"expiredLicenses": expired_list, "longLostServers": lost_list,
                          "unauthorizedServers": unauth_list},
            "serverTime": now
        })
    });
    Json(payload).into_response()
}

// ---------------------------------------------------------------------------
// Licenses (contract §1.3 / §8.3)
// ---------------------------------------------------------------------------

fn license_json(conn: &Connection, row: &LicenseRow, now: i64) -> Value {
    let client_count = match &row.server_instance_id {
        Some(instance) => count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1",
            &[instance],
        ),
        None => 0,
    };
    json!({
        "id": row.id,
        "customerName": row.customer_name,
        "note": row.note,
        "dealType": row.deal_type,
        "status": row.status,
        "expiresAt": row.expires_at,
        "paidAt": row.paid_at,
        "amountCents": row.amount_cents,
        "serverInstanceId": row.server_instance_id,
        "serverShortId": row.server_instance_id.as_deref().map(short_id),
        "clientCount": client_count,
        "tier": server_auth_label(
            Some(&(row.deal_type.clone(), row.expires_at, row.status.clone())),
            now,
        ),
        "createdAt": row.created_at,
        "updatedAt": row.updated_at
    })
}

struct LicenseRow {
    id: i64,
    customer_name: String,
    note: String,
    deal_type: String,
    status: String,
    expires_at: i64,
    paid_at: Option<i64>,
    amount_cents: Option<i64>,
    server_instance_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

fn read_license(conn: &Connection, id: i64) -> Option<LicenseRow> {
    conn.query_row(
        "SELECT id, customer_name, note, deal_type, status, expires_at, paid_at,
                amount_cents, server_instance_id, created_at, updated_at
         FROM licenses WHERE id = ?1",
        params![id],
        |r| {
            Ok(LicenseRow {
                id: r.get(0)?,
                customer_name: r.get(1)?,
                note: r.get(2)?,
                deal_type: r.get(3)?,
                status: r.get(4)?,
                expires_at: r.get(5)?,
                paid_at: r.get(6)?,
                amount_cents: r.get(7)?,
                server_instance_id: r.get(8)?,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        },
    )
    .ok()
}

fn all_licenses(conn: &Connection) -> Vec<LicenseRow> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, customer_name, note, deal_type, status, expires_at, paid_at,
                amount_cents, server_instance_id, created_at, updated_at
         FROM licenses ORDER BY id ASC",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(LicenseRow {
                id: r.get(0)?,
                customer_name: r.get(1)?,
                note: r.get(2)?,
                deal_type: r.get(3)?,
                status: r.get(4)?,
                expires_at: r.get(5)?,
                paid_at: r.get(6)?,
                amount_cents: r.get(7)?,
                server_instance_id: r.get(8)?,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        }) {
            out = rows.flatten().collect();
        }
    }
    out
}

pub async fn list_licenses(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        let items: Vec<Value> = all_licenses(conn)
            .iter()
            .map(|row| license_json(conn, row, now))
            .collect();
        json!({"items": items})
    });
    Json(payload).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseBody {
    customer_name: String,
    #[serde(default)]
    note: String,
    deal_type: String,
    #[serde(default = "default_active")]
    status: String,
    #[serde(default)]
    expires_at: i64,
    paid_at: Option<i64>,
    amount_cents: Option<i64>,
}

fn default_active() -> String {
    "active".to_string()
}

fn valid_deal_type(v: &str) -> bool {
    matches!(v, "official" | "trial" | "gift")
}

pub async fn create_license(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LicenseBody>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    if body.customer_name.trim().is_empty() || !valid_deal_type(&body.deal_type) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "客户名必填、dealType 须为 official/trial/gift"})),
        )
            .into_response();
    }
    let now = now_ms();
    let token = random_token_hex();
    let token_hash = sha256_hex(token.as_bytes());
    let payload = state.db.with(|conn| {
        let _ = conn.execute(
            "INSERT INTO licenses(customer_name, note, deal_type, status, expires_at,
                    paid_at, amount_cents, server_instance_id, report_token_hash,
                    created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?9)",
            params![
                body.customer_name,
                body.note,
                body.deal_type,
                body.status,
                body.expires_at,
                body.paid_at,
                body.amount_cents,
                token_hash,
                now
            ],
        );
        let id = conn.last_insert_rowid();
        let row = read_license(conn, id);
        json!({
            "ok": true,
            "license": row.map(|r| license_json(conn, &r, now)),
            // The plaintext token is shown exactly once (here);
            // the center stores only its SHA-256.
            "reportToken": token
        })
    });
    Json(payload).into_response()
}

pub async fn update_license(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<LicenseBody>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    if body.customer_name.trim().is_empty() || !valid_deal_type(&body.deal_type) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "客户名必填、dealType 须为 official/trial/gift"})),
        )
            .into_response();
    }
    let now = now_ms();
    let updated = state.db.with(|conn| {
        conn.execute(
            "UPDATE licenses SET customer_name = ?1, note = ?2, deal_type = ?3,
                    status = ?4, expires_at = ?5, paid_at = ?6, amount_cents = ?7,
                    updated_at = ?8 WHERE id = ?9",
            params![
                body.customer_name,
                body.note,
                body.deal_type,
                body.status,
                body.expires_at,
                body.paid_at,
                body.amount_cents,
                now,
                id
            ],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    });
    if !updated {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "license_not_found"})),
        )
            .into_response();
    }
    Json(json!({"ok": true})).into_response()
}

pub async fn delete_license(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let result = state.db.with(|conn| {
        let row = read_license(conn, id);
        match row {
            None => "not_found",
            Some(r) if r.server_instance_id.is_some() => "bound",
            Some(_) => {
                let referenced = count(
                    conn,
                    "SELECT COUNT(*) FROM servers WHERE license_id = ?1",
                    &[&id],
                );
                if referenced > 0 {
                    "bound"
                } else {
                    let _ = conn.execute("DELETE FROM licenses WHERE id = ?1", params![id]);
                    "deleted"
                }
            }
        }
    });
    match result {
        "deleted" => Json(json!({"ok": true})).into_response(),
        "not_found" => (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "license_not_found"})),
        )
            .into_response(),
        _ => (
            StatusCode::CONFLICT,
            Json(json!({"ok": false, "error": "已绑定或有关联上报的授权不能删除，只能停用"})),
        )
            .into_response(),
    }
}

pub async fn regenerate_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let token = random_token_hex();
    let token_hash = sha256_hex(token.as_bytes());
    let updated = state.db.with(|conn| {
        conn.execute(
            "UPDATE licenses SET report_token_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![token_hash, now, id],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    });
    if !updated {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "license_not_found"})),
        )
            .into_response();
    }
    Json(json!({"ok": true, "reportToken": token})).into_response()
}

pub async fn unbind_license(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    state.db.with(|conn| {
        // History stays on the old server record; only the link
        // is released (contract §8.3 unbind).
        let _ = conn.execute(
            "UPDATE licenses SET server_instance_id = NULL, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        );
        let _ = conn.execute(
            "UPDATE servers SET license_id = NULL WHERE license_id = ?1",
            params![id],
        );
    });
    Json(json!({"ok": true})).into_response()
}

// ---------------------------------------------------------------------------
// Servers (contract §8.4 pages 4–5)
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct ServersQuery {
    auth: Option<String>,
    activity: Option<String>,
}

struct ServerRow {
    instance_id: String,
    first_report_at: i64,
    last_report_at: i64,
    last_ip: String,
    last_ip_changed_at: i64,
    last_lan_hosts: String,
    server_version: String,
    org_name: String,
    admin_username: String,
    admin_display_name: String,
    license_id: Option<i64>,
    snap_total: i64,
    snap_active: i64,
}

fn read_server(conn: &Connection, instance_id: &str) -> Option<ServerRow> {
    conn.query_row(
        "SELECT server_instance_id, first_report_at, last_report_at, last_ip,
                last_ip_changed_at, last_lan_hosts, server_version, org_name,
                admin_username, admin_display_name, license_id,
                last_clients_total, last_active30
         FROM servers WHERE server_instance_id = ?1",
        params![instance_id],
        |r| {
            Ok(ServerRow {
                instance_id: r.get(0)?,
                first_report_at: r.get(1)?,
                last_report_at: r.get(2)?,
                last_ip: r.get(3)?,
                last_ip_changed_at: r.get(4)?,
                last_lan_hosts: r.get(5)?,
                server_version: r.get(6)?,
                org_name: r.get(7)?,
                admin_username: r.get(8)?,
                admin_display_name: r.get(9)?,
                license_id: r.get(10)?,
                snap_total: r.get(11)?,
                snap_active: r.get(12)?,
            })
        },
    )
    .ok()
}

fn server_counts(
    conn: &Connection,
    instance_id: &str,
    snap_total: i64,
    snap_active: i64,
    now: i64,
) -> (i64, i64) {
    // Detail-derived counts are authoritative; the report's own
    // aggregate snapshot is the fallback when detail is absent
    // (contract §4.3).
    let total = count(
        conn,
        "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1",
        &[&instance_id],
    );
    if total == 0 && snap_total > 0 {
        return (snap_total, snap_active);
    }
    let active = count(
        conn,
        "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND last_seen >= ?2",
        &[&instance_id, &(now - D30_MS)],
    );
    (total, active)
}

fn server_json(conn: &Connection, row: &ServerRow, now: i64) -> Value {
    let license = license_lite(conn, row.license_id);
    let customer = row.license_id.and_then(|id| {
        conn.query_row(
            "SELECT customer_name FROM licenses WHERE id = ?1",
            params![id],
            |r| r.get::<_, String>(0),
        )
        .ok()
    });
    let (clients_total, clients_active) =
        server_counts(conn, &row.instance_id, row.snap_total, row.snap_active, now);
    json!({
        "instanceId": row.instance_id,
        "shortId": short_id(&row.instance_id),
        "customerName": customer,
        "orgName": row.org_name,
        "authStatus": server_auth_label(license.as_ref(), now),
        "licenseId": row.license_id,
        "serverVersion": row.server_version,
        "lastIp": row.last_ip,
        "lastIpChangedAt": row.last_ip_changed_at,
        "ipRecentlyChanged": row.last_ip_changed_at >= now - D7_MS && row.last_ip_changed_at > row.first_report_at,
        "adminUsername": row.admin_username,
        "adminDisplayName": row.admin_display_name,
        "clientsTotal": clients_total,
        "clientsActive": clients_active,
        "firstReportAt": row.first_report_at,
        "lastReportAt": row.last_report_at,
        "activity": server_activity_of(row.last_report_at, now)
    })
}

pub async fn list_servers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ServersQuery>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        let mut rows: Vec<ServerRow> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT server_instance_id, first_report_at, last_report_at, last_ip,
                    last_ip_changed_at, last_lan_hosts, server_version, org_name,
                    admin_username, admin_display_name, license_id,
                    last_clients_total, last_active30
             FROM servers ORDER BY last_report_at DESC",
        ) {
            if let Ok(mapped) = stmt.query_map([], |r| {
                Ok(ServerRow {
                    instance_id: r.get(0)?,
                    first_report_at: r.get(1)?,
                    last_report_at: r.get(2)?,
                    last_ip: r.get(3)?,
                    last_ip_changed_at: r.get(4)?,
                    last_lan_hosts: r.get(5)?,
                    server_version: r.get(6)?,
                    org_name: r.get(7)?,
                    admin_username: r.get(8)?,
                    admin_display_name: r.get(9)?,
                    license_id: r.get(10)?,
                    snap_total: r.get(11)?,
                    snap_active: r.get(12)?,
                })
            }) {
                rows = mapped.flatten().collect();
            }
        }
        let items: Vec<Value> = rows
            .iter()
            .map(|row| server_json(conn, row, now))
            .filter(|item| {
                let auth_ok = match query.auth.as_deref() {
                    None | Some("") => true,
                    Some(want) => item["authStatus"].as_str() == Some(want),
                };
                let act_ok = match query.activity.as_deref() {
                    None | Some("") => true,
                    Some(want) => item["activity"].as_str() == Some(want),
                };
                auth_ok && act_ok
            })
            .collect();
        json!({"items": items, "scopeNote": "本机口径"})
    });
    Json(payload).into_response()
}

pub async fn server_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(instance_id): Path<String>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        let Some(row) = read_server(conn, &instance_id) else {
            return json!({"ok": false, "error": "server_not_found"});
        };
        let base = server_json(conn, &row, now);
        let license = row
            .license_id
            .and_then(|id| read_license(conn, id))
            .map(|r| license_json(conn, &r, now));
        // Local four metrics from this server's own detail rows.
        let total = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1",
            &[&instance_id],
        );
        let stock = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND last_seen >= ?2",
            &[&instance_id, &(now - D180_MS)],
        );
        let new30 = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND first_seen >= ?2",
            &[&instance_id, &(now - D30_MS)],
        );
        let active = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND last_seen >= ?2",
            &[&instance_id, &(now - D30_MS)],
        );
        let dormant = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND last_seen < ?2 AND last_seen >= ?3",
            &[&instance_id, &(now - D30_MS), &(now - D90_MS)],
        );
        let inactive = count(
            conn,
            "SELECT COUNT(*) FROM server_clients WHERE server_instance_id = ?1 AND last_seen < ?2",
            &[&instance_id, &(now - D90_MS)],
        );
        // Client table.
        let mut clients: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT install_id, app_version, os, last_ip, last_username, first_seen, last_seen
             FROM server_clients WHERE server_instance_id = ?1 ORDER BY last_seen DESC LIMIT 500",
        ) {
            if let Ok(rows) = stmt.query_map(params![instance_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            }) {
                for c in rows.flatten() {
                    clients.push(json!({
                        "installId": c.0, "shortId": short_id(&c.0),
                        "appVersion": c.1, "os": c.2, "lastIp": c.3,
                        "lastUsername": c.4, "firstSeen": c.5, "lastSeen": c.6,
                        "activity": activity_of(c.6, now)
                    }));
                }
            }
        }
        // Report log (latest 50) + IP change history derived from
        // its source-IP sequence (contract §7.4).
        let mut log: Vec<Value> = Vec::new();
        let mut ip_changes: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT received_at, auth_status, source_ip, clients_total, detail_count, server_version
             FROM report_log WHERE server_instance_id = ?1 ORDER BY received_at ASC LIMIT 500",
        ) {
            if let Ok(rows) = stmt.query_map(params![instance_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            }) {
                let all: Vec<_> = rows.flatten().collect();
                let mut last_ip_seen = String::new();
                for entry in &all {
                    if !entry.2.is_empty() && entry.2 != last_ip_seen {
                        ip_changes.push(json!({"ip": entry.2, "since": entry.0}));
                        last_ip_seen = entry.2.clone();
                    }
                }
                for entry in all.iter().rev().take(50) {
                    log.push(json!({
                        "receivedAt": entry.0, "authStatus": entry.1,
                        "sourceIp": entry.2, "clientsTotal": entry.3,
                        "detailCount": entry.4, "serverVersion": entry.5
                    }));
                }
            }
        }
        let lan_hosts: Value =
            serde_json::from_str(&row.last_lan_hosts).unwrap_or_else(|_| json!([]));
        json!({
            "ok": true,
            "server": base,
            "license": license,
            "localMetrics": {"total": total, "stock": stock, "new30": new30,
                             "active": active, "dormant": dormant, "inactive": inactive,
                             "scopeNote": "本机口径"},
            "clients": clients,
            "reportLog": log,
            "ipChanges": ip_changes,
            "lanHosts": lan_hosts
        })
    });
    if payload["ok"] == json!(false) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "server_not_found"})),
        )
            .into_response();
    }
    Json(payload).into_response()
}

// ---------------------------------------------------------------------------
// Client detail (contract §8.4 page 6)
// ---------------------------------------------------------------------------

pub async fn client_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(install_id): Path<String>,
) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        let install = conn.query_row(
            "SELECT install_id, first_seen, last_seen, app_version, os, last_ip
             FROM installs WHERE install_id = ?1",
            params![install_id],
            |r| {
                Ok(json!({
                    "installId": r.get::<_, String>(0)?,
                    "firstSeen": r.get::<_, i64>(1)?,
                    "lastSeen": r.get::<_, i64>(2)?,
                    "appVersion": r.get::<_, String>(3)?,
                    "os": r.get::<_, String>(4)?,
                    "lastIp": r.get::<_, String>(5)?
                }))
            },
        );
        let Ok(install) = install else {
            return json!({"ok": false, "error": "client_not_found"});
        };
        let mut servers: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT sc.server_instance_id, sc.first_seen, sc.last_seen, sc.last_ip,
                    sc.last_username, s.org_name, l.customer_name
             FROM server_clients sc
             LEFT JOIN servers s ON s.server_instance_id = sc.server_instance_id
             LEFT JOIN licenses l ON l.id = s.license_id
             WHERE sc.install_id = ?1 ORDER BY sc.last_seen DESC",
        ) {
            if let Ok(rows) = stmt.query_map(params![install_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            }) {
                for s in rows.flatten() {
                    servers.push(json!({
                        "instanceId": s.0, "shortId": short_id(&s.0),
                        "firstSeen": s.1, "lastSeen": s.2, "lastIp": s.3,
                        "lastUsername": s.4,
                        "orgName": s.5.unwrap_or_default(),
                        "customerName": s.6
                    }));
                }
            }
        }
        let mut ips: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT ip, source, server_instance_id, first_seen, last_seen, seen_count,
                    org, asn, isp, region, credibility
             FROM client_ips WHERE install_id = ?1 ORDER BY last_seen DESC",
        ) {
            if let Ok(rows) = stmt.query_map(params![install_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                ))
            }) {
                for ip in rows.flatten() {
                    ips.push(json!({
                        "ip": ip.0, "source": ip.1,
                        "serverInstanceId": ip.2,
                        "serverShortId": if ip.2.is_empty() { Value::Null } else { json!(short_id(&ip.2)) },
                        "firstSeen": ip.3, "lastSeen": ip.4, "seenCount": ip.5,
                        "org": ip.6, "asn": ip.7, "isp": ip.8, "region": ip.9,
                        "credibility": ip.10,
                        "activity": activity_of(ip.4, now)
                    }));
                }
            }
        }
        json!({"ok": true, "install": install, "servers": servers, "ips": ips})
    });
    if payload["ok"] == json!(false) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"ok": false, "error": "client_not_found"})),
        )
            .into_response();
    }
    Json(payload).into_response()
}

// ---------------------------------------------------------------------------
// Companies view (contract §7.3): the same data as "by server",
// aggregated by attributed organisation instead.
// ---------------------------------------------------------------------------

pub async fn companies(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        // Fallback organisation for private IPs: the organisation
        // of the server the sighting belongs to.
        let mut server_org: HashMap<String, String> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT s.server_instance_id, s.org_name, l.customer_name
             FROM servers s LEFT JOIN licenses l ON l.id = s.license_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            }) {
                for (instance, org_name, customer) in rows.flatten() {
                    let name = customer
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            if org_name.is_empty() {
                                "未归属组织".to_string()
                            } else {
                                org_name
                            }
                        });
                    server_org.insert(instance, name);
                }
            }
        }
        let mut install_seen: HashMap<String, i64> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT install_id, last_seen FROM installs") {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for (id, seen) in rows.flatten() {
                    install_seen.insert(id, seen);
                }
            }
        }
        struct Bucket {
            kind: String,
            installs: HashSet<String>,
            ips: HashSet<String>,
            servers: HashSet<String>,
        }
        let mut buckets: HashMap<String, Bucket> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT install_id, ip, source, server_instance_id, org, isp, credibility
             FROM client_ips",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            }) {
                for (install_id, ip, source, server_id, org, isp, credibility) in rows.flatten() {
                    let (name, kind) = match credibility.as_str() {
                        "org" => (org.clone(), "org"),
                        "isp" => (
                            format!("运营商：{}", if isp.is_empty() { org.clone() } else { isp.clone() }),
                            "isp",
                        ),
                        "private" => {
                            if source == "relay" {
                                (
                                    server_org
                                        .get(&server_id)
                                        .cloned()
                                        .unwrap_or_else(|| "未归属组织".to_string()),
                                    "private",
                                )
                            } else {
                                ("未归属组织".to_string(), "private")
                            }
                        }
                        _ => ("归属未知".to_string(), "unknown"),
                    };
                    let bucket = buckets.entry(name).or_insert_with(|| Bucket {
                        kind: kind.to_string(),
                        installs: HashSet::new(),
                        ips: HashSet::new(),
                        servers: HashSet::new(),
                    });
                    bucket.installs.insert(install_id);
                    bucket.ips.insert(ip);
                    if !server_id.is_empty() {
                        bucket.servers.insert(server_id);
                    }
                }
            }
        }
        let mut items: Vec<Value> = buckets
            .iter()
            .map(|(name, b)| {
                let active = b
                    .installs
                    .iter()
                    .filter(|id| {
                        install_seen
                            .get(*id)
                            .map(|seen| *seen >= now - D30_MS)
                            .unwrap_or(false)
                    })
                    .count();
                json!({
                    "name": name,
                    "kind": b.kind,
                    "installsTotal": b.installs.len(),
                    "installsActive": active,
                    "ipCount": b.ips.len(),
                    "servers": b.servers.iter().map(|s| json!({"instanceId": s, "shortId": short_id(s)})).collect::<Vec<_>>()
                })
            })
            .collect();
        items.sort_by(|a, b| {
            b["installsTotal"]
                .as_u64()
                .unwrap_or(0)
                .cmp(&a["installsTotal"].as_u64().unwrap_or(0))
        });
        json!({
            "items": items,
            "note": "与「按服务器看」是同一数据的两个视角：一家公司多台服务器时此处合并计数；多人共用一个公网出口 IP 时按归属组织聚合 distinct 安装数。归属为运营商的只显运营商名，不作公司名。"
        })
    });
    Json(payload).into_response()
}

// ---------------------------------------------------------------------------
// Billing cross-check (contract §8.4 page 8)
// ---------------------------------------------------------------------------

pub async fn billing(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let now = now_ms();
    let payload = state.db.with(|conn| {
        let rows: Vec<Value> = all_licenses(conn)
            .iter()
            .map(|lic| {
                let mut v = license_json(conn, lic, now);
                let server = lic.server_instance_id.as_deref().and_then(|instance| {
                    read_server(conn, instance).map(|s| {
                        json!({
                            "instanceId": s.instance_id,
                            "shortId": short_id(&s.instance_id),
                            "lastReportAt": s.last_report_at,
                            "activity": server_activity_of(s.last_report_at, now),
                            "lastIp": s.last_ip
                        })
                    })
                });
                v["boundServer"] = server.unwrap_or(Value::Null);
                v["reported"] =
                    json!(lic.server_instance_id.is_some() && v["boundServer"] != Value::Null);
                v
            })
            .collect();
        let unbound: Vec<Value> = all_licenses(conn)
            .iter()
            .filter(|lic| lic.server_instance_id.is_none())
            .map(|lic| license_json(conn, lic, now))
            .collect();
        let mut unauthorized: Vec<Value> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT server_instance_id, first_report_at, last_report_at, last_ip,
                    last_ip_changed_at, last_lan_hosts, server_version, org_name,
                    admin_username, admin_display_name, license_id,
                    last_clients_total, last_active30
             FROM servers WHERE license_id IS NULL ORDER BY last_report_at DESC",
        ) {
            if let Ok(mapped) = stmt.query_map([], |r| {
                Ok(ServerRow {
                    instance_id: r.get(0)?,
                    first_report_at: r.get(1)?,
                    last_report_at: r.get(2)?,
                    last_ip: r.get(3)?,
                    last_ip_changed_at: r.get(4)?,
                    last_lan_hosts: r.get(5)?,
                    server_version: r.get(6)?,
                    org_name: r.get(7)?,
                    admin_username: r.get(8)?,
                    admin_display_name: r.get(9)?,
                    license_id: r.get(10)?,
                    snap_total: r.get(11)?,
                    snap_active: r.get(12)?,
                })
            }) {
                for row in mapped.flatten() {
                    unauthorized.push(server_json(conn, &row, now));
                }
            }
        }
        json!({
            "rows": rows,
            "unboundLicenses": unbound,
            "unauthorizedServers": unauthorized
        })
    });
    Json(payload).into_response()
}

// ---------------------------------------------------------------------------
// Meta (contract §8.3 / §7.5)
// ---------------------------------------------------------------------------

pub async fn meta(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(resp) = guard(&state, &headers) {
        return resp;
    }
    let geo = state.geo.read().expect("geo lock poisoned");
    let geo_json = |info: &crate::geo::GeoFileInfo| {
        json!({
            "present": info.present,
            "name": info.name,
            "size": info.size,
            "mtimeMs": info.mtime_ms,
            "version": info.version
        })
    };
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "geo": {
            "xdb": geo_json(&geo.xdb_info),
            "asn": geo_json(&geo.mmdb_info),
            "loaded": geo.xdb_info.present || geo.mmdb_info.present
        },
        "retention": {"detailDays": 180, "reportLogDays": 90, "aggregates": "permanent"},
        "trustProxy": state.config.trust_proxy,
        "tzOffsetMinutes": state.config.tz_offset_minutes,
        "serverTime": now_ms()
    }))
    .into_response()
}
