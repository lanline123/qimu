//! Install-statistics storage, split out of `store.rs` along its
//! section banners (structure audit 2026-12-01 pattern): the
//! server instance identity, the client-install ledger and its IP
//! history. Every item is an `impl Store` block.
//!
//! Statistics contract (qimu-stats CONTRACT.md): this ledger is
//! bookkeeping only. Authorization lives solely at the license
//! center and never gates any function (contract ★); nothing in
//! this file may be consulted to allow or deny anything. Writes
//! ride existing named connections (login / session hello) and
//! are best-effort — a failed statistics write must never fail
//! the business action it rode on.

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};

/// Settings key of this server's instance identity (contract
/// §1.2): minted once, survives restarts and upgrades, reset
/// only by the explicit settings-face action.
pub const STATS_KEY_INSTANCE_ID: &str = "server_instance_id";
/// Settings key: daily report switch, `1`/`0`, default on.
pub const STATS_KEY_REPORT_ENABLED: &str = "stats_report_enabled";
/// Settings key: license-center base URL. Empty (the default)
/// keeps the reporter off entirely.
pub const STATS_KEY_CENTER_URL: &str = "stats_center_url";
/// Settings key: the report token issued by the license center,
/// stored in plaintext on this server only (the center keeps
/// just its SHA-256). Empty = report as an unauthorized server.
pub const STATS_KEY_REPORT_TOKEN: &str = "stats_report_token";
/// Settings key: include the super account in reports, `1`/`0`,
/// default on (contract §4.3: off → adminUser is null).
pub const STATS_KEY_ADMIN_SELF_REPORT: &str = "stats_admin_self_report";

/// last_seen slide throttle (contract §6.3): a sighting less
/// than this long after the last written value skips the write
/// (the first insert always writes).
pub const CLIENT_SEEN_SLIDE_MS: i64 = 10 * 60 * 1000;
/// IP-history touch throttle (contract §6.3): an already-known
/// (install, ip) pair refreshes its last_seen/count at most
/// hourly; a brand-new pair writes immediately, unthrottled.
pub const CLIENT_IP_TOUCH_MS: i64 = 3600 * 1000;

/// Tier windows (contract §6.4, fixed millisecond values; a
/// sighting exactly on the boundary belongs to the fresher
/// tier).
pub const STATS_30D_MS: i64 = 2_592_000_000;
pub const STATS_90D_MS: i64 = 7_776_000_000;
pub const STATS_180D_MS: i64 = 15_552_000_000;

impl Store {
    // ---------- server instance identity & stats settings ----------

    /// This server's instance id (contract §1.2): read from the
    /// settings KV, minted and stored on first ask. Copying the
    /// whole data directory copies the id (a cloned deployment
    /// reads as the same server); `reset_server_instance_id` is
    /// the deliberate way out of a clone.
    pub fn server_instance_id(&self) -> SResult<String> {
        if let Some(v) = self.get_setting(STATS_KEY_INSTANCE_ID)? {
            if !v.trim().is_empty() {
                return Ok(v);
            }
        }
        let id = new_id("srv");
        self.set_setting(STATS_KEY_INSTANCE_ID, &id)?;
        Ok(id)
    }

    /// Mint a fresh instance id over the old one (contract §1.2
    /// clone remedy). The old id's history stays wherever it was
    /// reported; nothing is migrated or deleted here.
    pub fn reset_server_instance_id(&self) -> SResult<String> {
        let id = new_id("srv");
        self.set_setting(STATS_KEY_INSTANCE_ID, &id)?;
        Ok(id)
    }

    /// Read a `1`/`0` statistics flag (`true` also accepted, the
    /// settings family elsewhere in this codebase writes both).
    pub fn stats_flag(&self, key: &str, default_on: bool) -> bool {
        match self.get_setting(key) {
            Ok(Some(v)) => v == "1" || v.eq_ignore_ascii_case("true"),
            _ => default_on,
        }
    }

    // ---------- client install ledger ----------

    /// Record one sighting of a client installation (contract
    /// §6.1–§6.3): upsert the ledger row and the IP-history row
    /// for the stamped peer IP. `username` is written only by
    /// the login carry point (pass None from the hello point so
    /// a hello never blanks it). Callers on business paths
    /// swallow errors from here — statistics never fail a login.
    pub fn note_client_install(
        &self,
        install_id: &str,
        ip: Option<&str>,
        app_version: &str,
        os: &str,
        username: Option<&str>,
    ) -> SResult<()> {
        if install_id.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        let ip = ip.unwrap_or("");
        let existing: Option<(i64, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT last_seen_ms, last_ip, app_version, os, last_username \
                 FROM client_installs WHERE install_id=?1",
                params![install_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(db_err)?;
        match existing {
            None => {
                self.conn
                    .execute(
                        "INSERT INTO client_installs(install_id, first_seen_ms, last_seen_ms, \
                         last_ip, app_version, os, last_username) VALUES(?1,?2,?2,?3,?4,?5,?6)",
                        params![
                            install_id,
                            now,
                            ip,
                            app_version,
                            os,
                            username.unwrap_or("")
                        ],
                    )
                    .map_err(db_err)?;
            }
            Some((last_seen, last_ip, old_ver, old_os, old_user)) => {
                // A write happens on the slide throttle, or
                // immediately when a carried fact actually
                // changed (a new IP must reach last_ip at once:
                // the ledger's last_ip is defined as the most
                // recent sighting's IP, contract §6.2).
                let changed = (!ip.is_empty() && ip != last_ip)
                    || (!app_version.is_empty() && app_version != old_ver)
                    || (!os.is_empty() && os != old_os)
                    || username
                        .map(|u| !u.is_empty() && u != old_user)
                        .unwrap_or(false);
                if changed || now - last_seen >= CLIENT_SEEN_SLIDE_MS {
                    self.conn
                        .execute(
                            "UPDATE client_installs SET last_seen_ms=?2, last_ip=?3, \
                             app_version=?4, os=?5, last_username=?6 WHERE install_id=?1",
                            params![
                                install_id,
                                now,
                                if ip.is_empty() { last_ip.as_str() } else { ip },
                                if app_version.is_empty() {
                                    old_ver.as_str()
                                } else {
                                    app_version
                                },
                                if os.is_empty() { old_os.as_str() } else { os },
                                match username {
                                    Some(u) if !u.is_empty() => u,
                                    _ => old_user.as_str(),
                                },
                            ],
                        )
                        .map_err(db_err)?;
                }
            }
        }
        // IP history (contract §6.2): a new pair writes at once;
        // a known pair refreshes at most hourly.
        if !ip.is_empty() {
            let pair_last: Option<i64> = self
                .conn
                .query_row(
                    "SELECT last_seen_ms FROM client_install_ips \
                     WHERE install_id=?1 AND ip=?2",
                    params![install_id, ip],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?;
            match pair_last {
                None => {
                    self.conn
                        .execute(
                            "INSERT INTO client_install_ips(install_id, ip, first_seen_ms, \
                             last_seen_ms, seen_count) VALUES(?1,?2,?3,?3,1)",
                            params![install_id, ip, now],
                        )
                        .map_err(db_err)?;
                }
                Some(ip_last) if now - ip_last >= CLIENT_IP_TOUCH_MS => {
                    self.conn
                        .execute(
                            "UPDATE client_install_ips SET last_seen_ms=?3, \
                             seen_count=seen_count+1 WHERE install_id=?1 AND ip=?2",
                            params![install_id, ip, now],
                        )
                        .map_err(db_err)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Slide one installation's last_seen from the session
    /// validation path (contract §6.3, same action chain as the
    /// session touch). Best-effort by construction: the UPDATE
    /// carries the slide throttle in its WHERE clause, and any
    /// error is swallowed — a session read must never fail over
    /// statistics.
    pub fn slide_client_install(&self, install_id: &str) {
        if install_id.is_empty() {
            return;
        }
        let now = now_ms();
        let _ = self.conn.execute(
            "UPDATE client_installs SET last_seen_ms=?2 \
             WHERE install_id=?1 AND last_seen_ms<=?3",
            params![install_id, now, now - CLIENT_SEEN_SLIDE_MS],
        );
    }

    /// Every ledger row, freshest first (the local statistics
    /// face and the report snapshot both read this).
    pub fn client_installs_all(&self) -> SResult<Vec<ClientInstallRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT install_id, first_seen_ms, last_seen_ms, last_ip, \
                 app_version, os, last_username FROM client_installs \
                 ORDER BY last_seen_ms DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ClientInstallRec {
                    install_id: r.get(0)?,
                    first_seen_ms: r.get(1)?,
                    last_seen_ms: r.get(2)?,
                    last_ip: r.get(3)?,
                    app_version: r.get(4)?,
                    os: r.get(5)?,
                    last_username: r.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// One installation's full IP history, freshest first.
    pub fn client_install_ips(&self, install_id: &str) -> SResult<Vec<ClientInstallIpRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT install_id, ip, first_seen_ms, last_seen_ms, seen_count \
                 FROM client_install_ips WHERE install_id=?1 ORDER BY last_seen_ms DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![install_id], |r| {
                Ok(ClientInstallIpRec {
                    install_id: r.get(0)?,
                    ip: r.get(1)?,
                    first_seen_ms: r.get(2)?,
                    last_seen_ms: r.get(3)?,
                    seen_count: r.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The local-face summary at `now` (contract §6.4,
    /// this-server scope; tier boundaries belong to the fresher
    /// tier).
    pub fn client_installs_summary(&self, now: i64) -> SResult<ClientStatsSummary> {
        let (total, stock180, new30, active30, dormant, inactive) = self
            .conn
            .query_row(
                "SELECT COUNT(*), \
                 COALESCE(SUM(CASE WHEN last_seen_ms>=?1 THEN 1 ELSE 0 END),0), \
                 COALESCE(SUM(CASE WHEN first_seen_ms>=?2 THEN 1 ELSE 0 END),0), \
                 COALESCE(SUM(CASE WHEN last_seen_ms>=?2 THEN 1 ELSE 0 END),0), \
                 COALESCE(SUM(CASE WHEN last_seen_ms<?2 AND last_seen_ms>=?3 THEN 1 ELSE 0 END),0), \
                 COALESCE(SUM(CASE WHEN last_seen_ms<?3 THEN 1 ELSE 0 END),0) \
                 FROM client_installs",
                params![now - STATS_180D_MS, now - STATS_30D_MS, now - STATS_90D_MS],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                },
            )
            .map_err(db_err)?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT app_version, COUNT(*) FROM client_installs \
                 GROUP BY app_version ORDER BY COUNT(*) DESC, app_version",
            )
            .map_err(db_err)?;
        let by_version = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(ClientStatsSummary {
            total,
            stock180,
            new30,
            active30,
            dormant31_90: dormant,
            inactive90: inactive,
            by_version,
        })
    }
}

#[cfg(test)]
mod stats_tests {
    use super::*;
    use std::path::PathBuf;

    fn store() -> (Store, PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-stats-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    #[test]
    fn instance_id_is_stable_until_reset() {
        let (store, root) = store();
        let a = store.server_instance_id().unwrap();
        assert!(!a.is_empty());
        assert_eq!(store.server_instance_id().unwrap(), a);
        let b = store.reset_server_instance_id().unwrap();
        assert_ne!(a, b);
        assert_eq!(store.server_instance_id().unwrap(), b);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn note_records_install_and_ip_history() {
        let (store, root) = store();
        store
            .note_client_install("inst_1", Some("10.0.0.5"), "0.1.0", "windows", Some("alice"))
            .unwrap();
        let rows = store.client_installs_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_ip, "10.0.0.5");
        assert_eq!(rows[0].last_username, "alice");
        // Same IP again at once: the hourly IP touch throttle
        // keeps the count at 1.
        store
            .note_client_install("inst_1", Some("10.0.0.5"), "0.1.0", "windows", Some("alice"))
            .unwrap();
        let ips = store.client_install_ips("inst_1").unwrap();
        assert_eq!(ips.len(), 1);
        assert_eq!(ips[0].seen_count, 1);
        // A second network: new history row at once, last_ip
        // follows immediately.
        store
            .note_client_install("inst_1", Some("10.0.0.9"), "0.1.0", "windows", None)
            .unwrap();
        let ips = store.client_install_ips("inst_1").unwrap();
        assert_eq!(ips.len(), 2);
        let rows = store.client_installs_all().unwrap();
        assert_eq!(rows[0].last_ip, "10.0.0.9");
        // The hello point (username None) never blanks the
        // login-recorded username.
        assert_eq!(rows[0].last_username, "alice");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn slide_respects_the_ten_minute_throttle() {
        let (store, root) = store();
        store
            .note_client_install("inst_1", Some("10.0.0.5"), "0.1.0", "windows", None)
            .unwrap();
        let now = now_ms();
        store
            .conn
            .execute(
                "UPDATE client_installs SET last_seen_ms=?2 WHERE install_id=?1",
                params!["inst_1", now - 5 * 60 * 1000],
            )
            .unwrap();
        store.slide_client_install("inst_1");
        let rows = store.client_installs_all().unwrap();
        assert_eq!(rows[0].last_seen_ms, now - 5 * 60 * 1000);
        store
            .conn
            .execute(
                "UPDATE client_installs SET last_seen_ms=?2 WHERE install_id=?1",
                params!["inst_1", now - 11 * 60 * 1000],
            )
            .unwrap();
        store.slide_client_install("inst_1");
        let rows = store.client_installs_all().unwrap();
        assert!(rows[0].last_seen_ms > now - 60 * 1000);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn summary_counts_the_four_scopes() {
        let (store, root) = store();
        let now = now_ms();
        let day = 24 * 3600 * 1000;
        for (id, first, last) in [
            ("a", now, now),
            ("b", now - 40 * day, now - 40 * day),
            ("c", now - 200 * day, now - 100 * day),
            ("d", now - 200 * day, now - 200 * day),
        ] {
            store
                .conn
                .execute(
                    "INSERT INTO client_installs(install_id, first_seen_ms, last_seen_ms, \
                     last_ip, app_version, os, last_username) \
                     VALUES(?1,?2,?3,'','0.1.0','windows','')",
                    params![id, first, last],
                )
                .unwrap();
        }
        let s = store.client_installs_summary(now).unwrap();
        assert_eq!(s.total, 4);
        assert_eq!(s.stock180, 3);
        assert_eq!(s.new30, 1);
        assert_eq!(s.active30, 1);
        assert_eq!(s.dormant31_90, 1);
        assert_eq!(s.inactive90, 2);
        assert_eq!(s.by_version, vec![("0.1.0".to_string(), 4)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

