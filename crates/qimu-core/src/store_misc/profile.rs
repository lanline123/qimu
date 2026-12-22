//! Profiles, the company profile, key-value settings,
//! languages-in-use and whole-library backup / seeding.

use crate::store::*;
use rusqlite::params;

impl Store {
    pub fn set_profile_field(&self, user_id: &str, field: &str, value: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO profile_fields(user_id, field, value) VALUES(?1,?2,?3) ON CONFLICT(user_id, field) DO UPDATE SET value=excluded.value",
                params![user_id, field, value],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn profile(&self, user_id: &str) -> SResult<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT field, value FROM profile_fields WHERE user_id=?1 ORDER BY field")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn set_company_field(&self, field: &str, value: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO company_profile(field, value) VALUES(?1,?2) ON CONFLICT(field) DO UPDATE SET value=excluded.value",
                params![field, value],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn company_profile(&self) -> SResult<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT field, value FROM company_profile ORDER BY field")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// A cheap change stamp for read caches (perf batch
    /// 2026-12-12): (rows changed by THIS connection since
    /// open, SQLite data_version). The first moves on every
    /// INSERT/UPDATE/DELETE this process commits — through
    /// any seat, dispatch or direct store call alike — so a
    /// cache keyed on it cannot miss a local write the way
    /// hand-placed dirty marks can. The second moves when
    /// ANOTHER connection (a second client, the CLI) commits
    /// to the same database file. Reads move neither.
    pub fn change_stamp(&self) -> (u64, i64) {
        let data_version: i64 = self
            .conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap_or(0);
        (self.conn.total_changes(), data_version)
    }

    pub fn get_setting(&self, key: &str) -> SResult<Option<String>> {
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key=?1",
                params![key],
                |r| r.get(0),
            )
            .ok();
        Ok(v)
    }

    /// Only replace the exact draft this window read. Another open
    /// client may be editing the same library.
    pub fn save_index_draft(&self, previous: &str, value: &str) -> SResult<()> {
        // BEGIN IMMEDIATE (the ensure_seed pattern; conn is not
        // &mut, so no transaction_with_behavior): the write lock
        // is taken BEFORE the previous re-check, so two clients
        // on one library serialize here instead of the loser
        // dying on SQLITE_BUSY_SNAPSHOT after a deferred read.
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let result = (|| -> SResult<()> {
            let current: String = self.conn.query_row(
                "SELECT COALESCE((SELECT value FROM settings WHERE key='index_build_autosave'), '')",
                [], |row| row.get(0),
            ).map_err(db_err)?;
            if current != previous {
                return Err("另一个窗口已更改索引草稿，未覆盖其内容".into());
            }
            self.set_setting("index_build_autosave", value)
        })();
        match result {
            Ok(()) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(()),
                Err(e) => {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    Err(db_err(e))
                }
            },
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO settings(key, value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The content languages this library actually holds
    /// content in (language priority, user ruling
    /// 2026-12-02): the distinct languages of every
    /// canonical module language group (retire batch 5 —
    /// the legacy versions / version_lang_mounts legs
    /// retired; a language exists in this library exactly
    /// when some module version carries a group in it).
    /// Raw stored strings — callers normalize with their
    /// language-code table. The settings language manager
    /// refuses to delete any language listed here. A store
    /// whose canonical schema is not installed yet reads
    /// as no languages, the `list_content_languages`
    /// guard's caliber.
    pub fn languages_in_use(&self) -> SResult<Vec<String>> {
        let installed: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='module_language_contents')",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)?
            != 0;
        if !installed {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT language FROM module_language_contents")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// First-run seed: super admin + one default content group + top folders.
    pub fn ensure_seed(&self, admin_password: &str) -> SResult<()> {
        if self.user_count()? > 0 {
            return Ok(());
        }
        // Multi-open §4.4: two clients first-opening one fresh
        // library in the same moment both pass the check above.
        // The seed therefore runs under BEGIN IMMEDIATE — the
        // write lock is taken BEFORE the re-check, so the loser
        // waits (busy_timeout) and then finds the winner's seed
        // already in place instead of duplicating it (a second
        // admin, a second set of groups/folders) or dying on a
        // constraint halfway through.
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
        let seeded = (|| -> SResult<()> {
            if self.user_count()? > 0 {
                return Ok(());
            }
            let admin = self.create_user("admin", "超级管理员", admin_password, None, "super")?;
            let _ = admin;
            let g = self.create_group("公司介绍")?;
            self.create_group("技术")?;
            self.create_folder("公司介绍", None, "index", None)?;
            self.create_folder("公司技术", None, "index", None)?;
            self.create_folder("公司案例", None, "index", None)?;
            self.set_setting(
                "languages",
                &serde_json::json!(["中文", "英语", "日语"]).to_string(),
            )?;
            let _ = g;
            Ok(())
        })();
        match seeded {
            Ok(()) => match self.conn.execute_batch("COMMIT") {
                Ok(()) => Ok(()),
                Err(e) => {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    Err(db_err(e))
                }
            },
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}
