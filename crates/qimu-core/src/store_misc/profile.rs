//! Profiles, the company profile, key-value settings,
//! languages-in-use and whole-library backup / seeding.

use crate::store::*;
use rusqlite::params;
use std::path::Path;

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

    /// Create a consistent snapshot backup of `qimu.db` (via `VACUUM INTO`)
    /// plus the library's content files under `dest_dir/files/`. Returns the
    /// number of content files written.
    ///
    /// Under the local blob backend this is the historical behavior: a
    /// recursive copy of `files/`. Under a cloud backend (object-storage
    /// design §7) `files/` no longer holds the content, so every object in
    /// the referenced set is pulled back through the instance backend and
    /// laid out in the local shape instead — the backup opens as a plain
    /// local library. An object the backend does not hold (written before
    /// the switch, not yet lazily backfilled) is taken from the local file
    /// when one is still there; an object missing from both is counted and
    /// logged, never silently treated as backed up.
    pub fn backup_to(&self, dest_dir: &Path) -> SResult<usize> {
        // Q3: a backup inside the library itself would copy
        // files/ into itself recursively and snapshot a
        // database that contains its own backup; refuse it.
        // Canonicalized on both sides (Q3 audit fix-forward):
        // a symlinked destination pointing into the library
        // walked straight past the lexical absolute-path
        // check. Creating the directory first is what makes
        // canonicalize possible; refusing then leaves at
        // most an empty directory behind.
        std::fs::create_dir_all(dest_dir).map_err(|e| format!("创建备份目录失败：{e}"))?;
        if let (Ok(dest_abs), Ok(root_abs)) = (
            std::fs::canonicalize(dest_dir),
            std::fs::canonicalize(&self.root),
        ) {
            if dest_abs == root_abs || dest_abs.starts_with(&root_abs) {
                return Err("备份目录不能位于当前库目录之内".into());
            }
        }
        let dest_db = dest_dir.join("qimu.db");
        // Q3: vacuum to a staged name and verify it
        // restorable BEFORE replacing any previous backup.
        // The old order deleted the previous backup first,
        // so a failed VACUUM destroyed the last good copy.
        let staged = dest_dir.join(format!(
            ".qimu.db.backup-{}-{}",
            std::process::id(),
            crate::auth::now_ms()
        ));
        let staged_result = crate::module_model::vacuum_into_verified(
            &self.conn,
            &staged,
            None,
        )
        .map_err(db_err);
        if let Err(e) = staged_result {
            let _ = std::fs::remove_file(&staged);
            return Err(format!("备份数据库失败（旧备份未受影响）：{e}"));
        }
        if dest_db.exists() {
            std::fs::remove_file(&dest_db).map_err(|e| format!("清理旧备份数据库失败：{e}"))?;
        }
        std::fs::rename(&staged, &dest_db)
            .map_err(|e| format!("备份数据库落位失败：{e}"))?;

        fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<usize> {
            if !src.exists() {
                return Ok(0);
            }
            std::fs::create_dir_all(dst)?;
            let mut count = 0;
            for entry in std::fs::read_dir(src)? {
                let entry = entry?;
                let ty = entry.file_type()?;
                let to = dst.join(entry.file_name());
                if ty.is_dir() {
                    count += copy_dir_recursive(&entry.path(), &to)?;
                } else if ty.is_file() {
                    std::fs::copy(entry.path(), &to)?;
                    count += 1;
                }
            }
            Ok(count)
        }

        let files_dst = dest_dir.join("files");
        if self.blob_backend_desc() == "local" {
            let files_src = self.root.join("files");
            copy_dir_recursive(&files_src, &files_dst)
                .map_err(|e| format!("复制内容文件失败：{e}"))
        } else {
            let backend = self.blob();
            let refs = self.referenced_file_hashes()?;
            std::fs::create_dir_all(&files_dst)
                .map_err(|e| format!("创建备份目录失败：{e}"))?;
            let mut count = 0usize;
            let mut missing = 0usize;
            for hash in &refs {
                // Referenced hashes are validated 64-char
                // lowercase hex by the reference set itself.
                let dst = files_dst.join(&hash[..2]).join(format!("{hash}.bin"));
                if backend.exists(hash)? {
                    let bytes = backend.get(hash)?;
                    if let Some(parent) = dst.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("创建备份目录失败：{e}"))?;
                    }
                    std::fs::write(&dst, &bytes)
                        .map_err(|e| format!("写入备份文件失败：{e}"))?;
                } else {
                    let src = self.file_path(hash);
                    if src.exists() {
                        if let Some(parent) = dst.parent() {
                            std::fs::create_dir_all(parent)
                                .map_err(|e| format!("创建备份目录失败：{e}"))?;
                        }
                        std::fs::copy(&src, &dst)
                            .map_err(|e| format!("复制内容文件失败：{e}"))?;
                    } else {
                        missing += 1;
                        continue;
                    }
                }
                count += 1;
            }
            if missing > 0 {
                eprintln!(
                    "[qimu-core] backup: {missing} referenced object(s) absent from                      the backend and the local files, skipped"
                );
            }
            Ok(count)
        }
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
