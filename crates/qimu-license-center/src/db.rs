//! SQLite storage: schema (contract §8.2), daily-aggregate
//! settlement and the retention policy (contract §5.4). The center
//! talks to SQLite directly through rusqlite — it must stay
//! independent of qimu-core.

use crate::util::{date_start_ms, local_date_string, D180_MS, D30_MS, D90_MS, DAY_MS};
use rusqlite::{params, Connection};
use std::sync::Mutex;

pub struct Db(pub Mutex<Connection>);

impl Db {
    pub fn open(path: &std::path::Path) -> rusqlite::Result<Db> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Db(Mutex::new(conn)))
    }

    pub fn with<R>(&self, f: impl FnOnce(&Connection) -> R) -> R {
        let guard = self.0.lock().expect("db mutex poisoned");
        f(&guard)
    }
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS licenses(
  id INTEGER PRIMARY KEY AUTOINCREMENT, customer_name TEXT NOT NULL,
  note TEXT NOT NULL DEFAULT '', deal_type TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'active',
  expires_at INTEGER NOT NULL DEFAULT 0, paid_at INTEGER,
  amount_cents INTEGER, server_instance_id TEXT UNIQUE,
  report_token_hash TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS servers(
  server_instance_id TEXT PRIMARY KEY, first_report_at INTEGER NOT NULL,
  last_report_at INTEGER NOT NULL, last_ip TEXT NOT NULL DEFAULT '',
  last_ip_changed_at INTEGER NOT NULL DEFAULT 0,
  last_lan_hosts TEXT NOT NULL DEFAULT '[]', server_version TEXT NOT NULL DEFAULT '',
  org_name TEXT NOT NULL DEFAULT '', admin_username TEXT NOT NULL DEFAULT '',
  admin_display_name TEXT NOT NULL DEFAULT '', license_id INTEGER,
  last_clients_total INTEGER NOT NULL DEFAULT 0, last_active30 INTEGER NOT NULL DEFAULT 0,
  last_dormant INTEGER NOT NULL DEFAULT 0, last_inactive INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS installs(
  install_id TEXT PRIMARY KEY, first_seen INTEGER NOT NULL,
  last_seen INTEGER NOT NULL, app_version TEXT NOT NULL DEFAULT '',
  os TEXT NOT NULL DEFAULT '', last_ip TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS server_clients(
  server_instance_id TEXT NOT NULL, install_id TEXT NOT NULL,
  first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL,
  last_ip TEXT NOT NULL DEFAULT '', app_version TEXT NOT NULL DEFAULT '',
  os TEXT NOT NULL DEFAULT '', last_username TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (server_instance_id, install_id));
CREATE TABLE IF NOT EXISTS client_ips(
  install_id TEXT NOT NULL, ip TEXT NOT NULL,
  source TEXT NOT NULL,
  server_instance_id TEXT NOT NULL DEFAULT '',
  first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL,
  seen_count INTEGER NOT NULL DEFAULT 1,
  org TEXT NOT NULL DEFAULT '', asn TEXT NOT NULL DEFAULT '',
  isp TEXT NOT NULL DEFAULT '', region TEXT NOT NULL DEFAULT '',
  credibility TEXT NOT NULL DEFAULT 'unknown',
  PRIMARY KEY (install_id, ip, source, server_instance_id));
CREATE TABLE IF NOT EXISTS report_log(
  id INTEGER PRIMARY KEY AUTOINCREMENT, received_at INTEGER NOT NULL,
  server_instance_id TEXT NOT NULL, auth_status TEXT NOT NULL,
  source_ip TEXT NOT NULL DEFAULT '', clients_total INTEGER NOT NULL DEFAULT 0,
  detail_count INTEGER NOT NULL DEFAULT 0, server_version TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS daily_aggregates(
  date TEXT PRIMARY KEY, new_installs INTEGER NOT NULL DEFAULT 0,
  new_servers INTEGER NOT NULL DEFAULT 0, active_installs INTEGER NOT NULL DEFAULT 0,
  hellos INTEGER NOT NULL DEFAULT 0, reports INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS admin(
  id INTEGER PRIMARY KEY CHECK (id = 1), password_hash TEXT NOT NULL,
  created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS web_sessions(
  token_hash TEXT PRIMARY KEY, created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS meta(
  key TEXT PRIMARY KEY, value TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_server_clients_last_seen ON server_clients(last_seen);
CREATE INDEX IF NOT EXISTS idx_client_ips_ip ON client_ips(ip);
CREATE INDEX IF NOT EXISTS idx_installs_last_seen ON installs(last_seen);
CREATE INDEX IF NOT EXISTS idx_installs_first_seen ON installs(first_seen);
CREATE INDEX IF NOT EXISTS idx_report_log_server ON report_log(server_instance_id, received_at);
"#;

pub fn meta_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
}

pub fn meta_set(conn: &Connection, key: &str, value: &str) {
    let _ = conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    );
}

/// Bump one counter of a daily-aggregate row (created on demand).
/// Event counters are attributed to the event's own local date at
/// ingest time, so they stay exact even if settlement runs late.
pub fn bump_daily(conn: &Connection, date: &str, column: &str) {
    // `column` is only ever one of our own literals.
    let sql = format!(
        "INSERT INTO daily_aggregates(date, {column}) VALUES(?1, 1)
         ON CONFLICT(date) DO UPDATE SET {column} = {column} + 1"
    );
    let _ = conn.execute(&sql, params![date]);
}

/// Settle the `active_installs` (end-of-day, 30-day window) figure
/// for every unsettled date before today (contract §5.4: the first
/// ingest event of a day settles the days before it). Computed from
/// current last_seen values, so a center that slept through a day
/// settles it at its first event afterwards — installs seen again
/// since may have slid past that day's end, which only ever makes
/// the settled figure a slight undercount, never an overcount.
pub fn settle_daily_aggregates(conn: &Connection, now: i64, tz_offset_minutes: i64) {
    let today = local_date_string(now, tz_offset_minutes);
    let yesterday = local_date_string(now - DAY_MS, tz_offset_minutes);
    let through = match meta_get(conn, "agg_settled_through") {
        Some(v) => v,
        None => {
            meta_set(conn, "agg_settled_through", &yesterday);
            return;
        }
    };
    if through >= yesterday {
        return;
    }
    // Walk each unsettled date after `through`, up to yesterday.
    let mut cursor = through.clone();
    for _ in 0..370 {
        // next date after cursor
        let Some(start) = date_start_ms(&cursor, tz_offset_minutes) else {
            break;
        };
        let next = local_date_string(start + DAY_MS, tz_offset_minutes);
        if next > yesterday {
            break;
        }
        let day_end = start + 2 * DAY_MS - 1; // end of `next`'s day in ms
        let active: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM installs WHERE last_seen >= ?1 AND last_seen <= ?2",
                params![day_end - D30_MS, day_end],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let _ = conn.execute(
            "INSERT INTO daily_aggregates(date, active_installs) VALUES(?1, ?2)
             ON CONFLICT(date) DO UPDATE SET active_installs = excluded.active_installs",
            params![next, active],
        );
        cursor = next;
    }
    meta_set(conn, "agg_settled_through", &cursor);
}

/// Retention policy (contract §5.4). Runs daily and once at
/// startup. installs / servers / daily_aggregates are never pruned
/// — they are the root of the cumulative figures.
pub fn run_retention(conn: &Connection, now: i64) {
    let detail_cutoff = now - D180_MS;
    let _ = conn.execute(
        "DELETE FROM server_clients WHERE last_seen < ?1",
        params![detail_cutoff],
    );
    let _ = conn.execute(
        "DELETE FROM client_ips WHERE last_seen < ?1",
        params![detail_cutoff],
    );
    let _ = conn.execute(
        "DELETE FROM report_log WHERE received_at < ?1",
        params![now - D90_MS],
    );
    let _ = conn.execute(
        "DELETE FROM web_sessions WHERE expires_at < ?1",
        params![now],
    );
}
