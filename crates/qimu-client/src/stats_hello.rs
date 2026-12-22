//! 安装统计域（统计项目线 C）：安装身份 installId、直连授权
//! 中心握手器、组织通道搭载的身份字段。契约 = qimu-stats/
//! CONTRACT.md §1.1 / §4.1 / §4.2。总原则：统计是纯旁路——
//! 握手失败、关握手、中心地址为空，客户端全功能无差异；
//! 客户端没有任何授权概念（契约 §2），本模块不存、不查、
//! 不显示任何授权状态；installId 只用于统计，不许外溢。

use super::*;

/// 内置默认授权中心地址（契约 §4.1）：授权中心已上线
/// （https://qimu-auth.recy.cc，2026-12-03）。空 = 通道一
/// 完全静默，不发任何请求（设置里的 stats_center_url_direct 可覆盖它）。
pub(super) const DEFAULT_CENTER_URL: &str = "https://qimu-auth.recy.cc";

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// This installation's stable id: minted once, then read back
/// from client settings forever. The pattern is lan_device_id's
/// (client-settings.json, merge-written), but the value is
/// minted independently — the two ids never share a value, and
/// this one is decoupled from any account (contract §1.1).
pub(super) fn install_id() -> String {
    let existing = client_settings()["install_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if !existing.is_empty() {
        return existing;
    }
    let fresh = qimu_core::auth::new_id("inst");
    save_client_settings(json!({ "install_id": fresh }));
    fresh
}

/// This machine's business device id (user ruling
/// 2026-12-20): minted once, persisted under its own
/// client-settings key, and carried on login bodies as
/// `deviceId` so the server can tell one account's
/// machines apart (per-device share-claim cursors).
/// Deliberately NOT the installId: that value is
/// statistics-only and must not double as a business
/// identity. Clearing client settings (or reinstalling
/// into a fresh home) mints a new device id — the
/// machine then reads as a new device and may claim
/// each share's standing package once more; nothing is
/// lost, the account-level claim registry stands.
pub(super) fn device_id() -> String {
    let existing = client_settings()["device_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if !existing.is_empty() {
        return existing;
    }
    let fresh = qimu_core::auth::new_id("dev");
    save_client_settings(json!({ "device_id": fresh }));
    fresh
}

pub(super) fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub(super) fn os_name() -> &'static str {
    std::env::consts::OS
}

/// The three identity fields the org channel rides on login
/// bodies and on the startup hello (contract §4.2 — a closed
/// set; nothing else may be added here).
pub(super) fn identity_json() -> Value {
    identity_json_with(&install_id(), app_version(), os_name())
}

/// The handshake body from its three ruled fields and
/// nothing else (user ruling 2026-12-02: the statistics
/// handshake is the sole unlogged exception and carries
/// only installId / version / OS — the set is closed and
/// must not grow; Q2 audit 2026-12-19 removed the
/// serverInstanceId correlation field the direct hello
/// had added on top).
fn identity_json_with(install_id: &str, app_version: &str, os: &str) -> Value {
    json!({
        "installId": install_id,
        "appVersion": app_version,
        "os": os,
    })
}

/// Whether the direct-center handshake channel is switched on
/// (client-settings key `stats_hello_enabled`, default ON —
/// contract §4.1). The org channel (§4.2) is NOT behind this
/// switch: it is the org server counting its own connections.
pub(super) fn stats_hello_enabled() -> bool {
    if qimu_core::intranet_only() { return false; }
    client_settings()["stats_hello_enabled"]
        .as_bool()
        .unwrap_or(true)
}

/// The raw user-entered center URL override for the DIRECT
/// channel (client-settings key `stats_center_url_direct`),
/// before the built-in default applies. The key carries the
/// `_direct` suffix on purpose (settings-home alignment M1):
/// the org server's own settings table holds a different
/// `stats_center_url` for the RELAY channel, and the two
/// same-named values were too easy to mistake for one
/// another. The pre-rename key is still read as a fallback
/// so an address saved before the rename keeps working; new
/// saves land under the new key only.
pub(super) fn stats_center_override() -> String {
    let direct = client_settings()["stats_center_url_direct"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if !direct.is_empty() {
        return direct;
    }
    client_settings()["stats_center_url"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Effective DIRECT-center base URL: the settings override
/// wins over the built-in default; an empty result keeps
/// channel one completely silent (contract §4.1).
pub(super) fn stats_direct_center_url() -> String {
    let over = stats_center_override();
    if !over.is_empty() {
        return over;
    }
    DEFAULT_CENTER_URL.trim().to_string()
}

/// Remember the org server instance id a server volunteered on
/// a login / identity response (either key spelling). Kept
/// locally only: the direct hello's field set is closed at
/// installId / version / OS (user ruling 2026-12-02), so this
/// id is never sent anywhere by the handshake.
pub(super) fn note_server_instance(resp: &Value) {
    let found = ["serverInstanceId", "server_instance_id"]
        .iter()
        .find_map(|k| resp.get(*k).and_then(|v| v.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(id) = found {
        if client_settings()["stats_server_instance_id"].as_str() != Some(id.as_str()) {
            save_client_settings(json!({ "stats_server_instance_id": id }));
        }
    }
}

// ---- direct-center handshake schedule (contract §4.1) ----
//
// The schedule lives in client-settings.json (last ok / last
// try / consecutive-failure streak) and is the single source
// of truth: a process restart never resets the backoff, and
// the due gate below is also what keeps the channel inside
// its envelope of at most 2 hellos per day (the startup fire
// plus the 24h periodic fire of one success cycle).

fn hello_state() -> (i64, i64, i64) {
    let s = client_settings();
    let g = |k: &str| s[k].as_i64().unwrap_or(0);
    (
        g("stats_hello_last_ok_ms"),
        g("stats_hello_last_try_ms"),
        g("stats_hello_fail_streak"),
    )
}

fn backoff_ms(streak: i64) -> i64 {
    match streak {
        1 => HOUR_MS,     // 1h
        2 => 4 * HOUR_MS, // 4h
        _ => DAY_MS,      // 24h cap
    }
}

fn center_hello_due(now: i64) -> bool {
    if !stats_hello_enabled() {
        return false;
    }
    if stats_direct_center_url().is_empty() {
        return false;
    }
    let (last_ok, last_try, streak) = hello_state();
    if streak > 0 {
        now >= last_try.saturating_add(backoff_ms(streak))
    } else {
        last_ok == 0 || now >= last_ok.saturating_add(DAY_MS)
    }
}

/// Fire one direct-center hello if one is due. Fire-and-forget
/// on a worker thread with the short-timeout agent: the result
/// only rewrites the persisted schedule. Failure is silent by
/// design — no popup, no message, no functional difference
/// (contract §4.1, general principle 3).
pub(super) fn kick_center_hello() {
    let now = qimu_core::auth::now_ms();
    if !center_hello_due(now) {
        return;
    }
    let url = stats_direct_center_url();
    std::thread::spawn(move || {
        // Closed three-field set (see identity_json_with):
        // no server-instance correlation rides the hello.
        let body = identity_json();
        let tried = qimu_core::auth::now_ms();
        match raw_call(&url, None, "POST", "/api/qimu/hello", Some(body), true) {
            Ok(_) => save_client_settings(json!({
                "stats_hello_last_try_ms": tried,
                "stats_hello_last_ok_ms": tried,
                "stats_hello_fail_streak": 0,
            })),
            Err(_) => {
                let (_, _, streak) = hello_state();
                save_client_settings(json!({
                    "stats_hello_last_try_ms": tried,
                    "stats_hello_fail_streak": streak + 1,
                }));
            }
        }
    });
}

impl App {
    /// Startup statistics contact (contract §4.1 + §4.2), fired
    /// once from App::new's common tail: a direct-center hello
    /// if due, and — only when a named session was restored —
    /// one startup hello to the org server over its existing
    /// session channel, moving the install's "seen" moment from
    /// the next login to this launch. Unlogged / anonymous
    /// starts send nothing to any org server (the zero-access
    /// rule); a failed org hello is dropped silently and never
    /// triggers re-login or any extra request.
    pub(super) fn kick_stats_hellos(&mut self) {
        kick_center_hello();
        if self.named_session_active() {
            if let Some(c) = self.active.and_then(|i| self.conns.get(i)) {
                let (url, token) = (c.url.clone(), c.token.clone());
                std::thread::spawn(move || {
                    let _ = raw_call(
                        &url,
                        token.as_deref(),
                        "POST",
                        "/v1/client/hello",
                        Some(identity_json()),
                        true,
                    );
                });
            }
        }
    }

    /// Frame-loop driver for the 24h periodic direct hello:
    /// evaluates the persisted schedule at most once a minute;
    /// kick_center_hello itself decides whether anything is due.
    pub(super) fn drive_stats_hello(&mut self) {
        let now = std::time::Instant::now();
        if let Some(t) = self.stats_drive_last {
            if now.duration_since(t) < std::time::Duration::from_secs(60) {
                return;
            }
        }
        self.stats_drive_last = Some(now);
        kick_center_hello();
    }
}

#[cfg(test)]
mod q2_tests {
    use super::*;

    /// The unlogged exception's body is exactly the three
    /// ruled fields — a fourth key fails this test before
    /// it can ship (Q2 audit 2026-12-19).
    #[test]
    fn handshake_body_is_exactly_three_fields() {
        let body = identity_json_with("inst-x", "1.2.3", "windows");
        let obj = body.as_object().expect("object body");
        let mut keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["appVersion", "installId", "os"]);
        assert_eq!(obj["installId"], json!("inst-x"));
        assert_eq!(obj["appVersion"], json!("1.2.3"));
        assert_eq!(obj["os"], json!("windows"));
    }
}
