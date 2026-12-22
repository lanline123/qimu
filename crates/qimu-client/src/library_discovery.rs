//! Resolve the configured library and execute explicit relocation requests.
use crate::tr;
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn library_dir() -> PathBuf {
    library_resolution().dir
}

pub fn standard_library_dir() -> PathBuf {
    crate::qimu_home().join("library")
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingRelocate {
    pub from: String,
    pub to: String,
}

/// The bootstrap config's contents; absent fields read as `None`.
#[derive(Clone, Default)]
pub struct Bootstrap {
    pub data_dir: Option<String>,
    /// A data-directory move registered in settings, awaiting
    /// execution at the next launch (see `PendingRelocate`).
    pub pending_relocate: Option<PendingRelocate>,
    /// One-shot outcome note of a startup relocation, written by
    /// library resolution and surfaced (then cleared) by the app
    /// so a failed or cancelled move is never silent.
    pub relocate_notice: Option<String>,
}

pub fn bootstrap_path() -> PathBuf {
    crate::qimu_home().join("bootstrap.json")
}

pub fn read_bootstrap() -> Bootstrap {
    let Ok(text) = std::fs::read_to_string(bootstrap_path()) else {
        return Bootstrap::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        // Preserve the file until a settings change writes a new configuration.
        return Bootstrap::default();
    };
    Bootstrap {
        data_dir: v
            .get("data_dir")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        pending_relocate: v.get("pending_relocate").and_then(|p| {
            Some(PendingRelocate {
                from: p.get("from")?.as_str()?.to_string(),
                to: p.get("to")?.as_str()?.to_string(),
            })
        }),
        relocate_notice: v
            .get("relocate_notice")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
    }
}

static RELOCATION_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn relocation_error(message: String) {
    crate::startup_log(&message);
    *RELOCATION_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
}

/// Take (and clear) the one-shot relocation notice, if one is
/// pending. Called once by the app at startup.
pub fn take_relocate_notice() -> Option<String> {
    if let Some(error) = RELOCATION_ERROR.lock().unwrap_or_else(|e| e.into_inner()).take() {
        // The in-memory error already carries the notice; clear
        // the on-disk copy too, or it repeats next launch.
        if read_bootstrap().relocate_notice.is_some() {
            if let Err(e) = update_bootstrap(|b| b.relocate_notice = None) {
                crate::startup_log(&e);
            }
        }
        return Some(error);
    }
    let notice = read_bootstrap().relocate_notice?;
    if let Err(e) = update_bootstrap(|b| b.relocate_notice = None) {
        crate::startup_log(&e);
    }
    Some(notice)
}

/// Write the bootstrap config under the same lock the
/// startup relocation holds while executing, so a settings
/// registration racing another client's registration (or a
/// startup move) cannot silently overwrite it: the loser of
/// the old unlocked read-modify-write was told "registered"
/// and its move simply never happened.
fn bootstrap_lock() -> Result<std::fs::File, String> {
    let dir = crate::qimu_home();
    std::fs::create_dir_all(&dir).map_err(|e| {
        craft_i18n::fmt(tr("无法创建配置目录：{e}"), &[("e", &e.to_string())])
    })?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".bootstrap-move.lock"))
        .map_err(|e| {
            craft_i18n::fmt(tr("本地库路径配置未保存：{e}"), &[("e", &e.to_string())])
        })?;
    lock.lock().map_err(|e| {
        craft_i18n::fmt(tr("本地库路径配置未保存：{e}"), &[("e", &e.to_string())])
    })?;
    Ok(lock)
}

pub fn write_bootstrap(b: &Bootstrap) -> Result<(), String> {
    let _lock = bootstrap_lock()?;
    write_bootstrap_locked(b)
}

/// Locked read-modify-write: the re-read happens inside the
/// lock, so two registrations (or a registration racing a
/// notice clear) compose instead of the later write
/// clobbering the earlier one's fields.
pub fn update_bootstrap(mutate: impl FnOnce(&mut Bootstrap)) -> Result<(), String> {
    let _lock = bootstrap_lock()?;
    let mut b = read_bootstrap();
    mutate(&mut b);
    write_bootstrap_locked(&b)
}

/// The write itself, for callers already holding
/// `.bootstrap-move.lock` (the startup relocation in
/// `resolve_library`).
fn write_bootstrap_locked(b: &Bootstrap) -> Result<(), String> {
    let mut obj = serde_json::Map::new();
    if let Some(d) = &b.data_dir {
        obj.insert("data_dir".to_string(), json!(d));
    }
    if let Some(p) = &b.pending_relocate {
        obj.insert(
            "pending_relocate".to_string(),
            json!({ "from": p.from, "to": p.to }),
        );
    }
    if let Some(n) = &b.relocate_notice {
        obj.insert("relocate_notice".to_string(), json!(n));
    }
    let dir = crate::qimu_home();
    std::fs::create_dir_all(&dir).map_err(|e| {
        craft_i18n::fmt(tr("无法创建配置目录：{e}"), &[("e", &e.to_string())])
    })?;
    let bytes = serde_json::to_vec_pretty(&obj).map_err(|e| e.to_string())?;
    craft_atomic::atomic_write(&dir.join("bootstrap.json"), &bytes).map_err(|e| {
        craft_i18n::fmt(tr("本地库路径配置未保存：{e}"), &[("e", &e.to_string())])
    })
}

// ---------------------------------------------------------------------------
// Library probing + relocation. Probing is strictly read-only: it
// opens `qimu.db` with SQLITE_OPEN_READ_ONLY and never goes through
// `Store::open` (which creates tables, seeds the owner and runs
// backfills — a probe must not mutate the library it inspects).

/// Core content counts of a library: (modules, versions,
/// indexes) plus the page-entity and submission counts (audit
/// P3: the verification must cover the tables a relocation can
/// silently lose, not only the original three). The counts
/// read the canonical tables since retire batch 5. The
/// verification currency of every relocation.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct LibraryCounts {
    pub modules: usize,
    pub versions: usize,
    pub indexes: usize,
    pub pages: usize,
    pub submissions: usize,
}

impl LibraryCounts {
    pub fn has_content(&self) -> bool {
        self.modules + self.versions + self.indexes + self.pages + self.submissions > 0
    }

}

/// Recognize a library at `dir` and count its core content. A
/// directory is a qimu library when it holds a `qimu.db` that opens
/// as SQLite and carries the canonical core tables (`modules`,
/// `module_versions`, `module_indexes`). `None` for anything
/// else — including a database
/// a crashed writer left a hot journal on (a read-only open refuses
/// it); such a candidate is skipped, never forced.
pub fn probe_library(dir: &std::path::Path) -> Option<LibraryCounts> {
    let db = dir.join("qimu.db");
    if !db.is_file() {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    // A library another process is mid-write on should read as
    // "busy", not "not a library": wait out short transactions
    // (audit2 X2, same timeout as Store::open).
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
    let tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' \
             AND name IN ('modules','module_versions','module_indexes')",
            [],
            |r| r.get(0),
        )
        .ok()?;
    if tables < 3 {
        return None;
    }
    let count = |t: &str| -> Option<i64> {
        conn.query_row(&format!("SELECT COUNT(*) FROM \"{t}\""), [], |r| r.get(0))
            .ok()
    };
    Some(LibraryCounts {
        modules: count("modules")? as usize,
        versions: count("module_versions")? as usize,
        indexes: count("module_indexes")? as usize,
        pages: count("module_pages")? as usize,
        submissions: count("submissions")? as usize,
    })
}

/// Files a relocation never copies: the client advisory lock
/// (a copied lock would point at a stale pid — and the target
/// must take its own), the instance registry directory
/// (multi-open §4.0: copied registrations would name stale
/// pids for the same reason; the target registers itself on
/// open) and the SQLite shared-memory sidecar (transient
/// index state, rebuilt on open). The write-ahead log and the
/// rollback journal DO travel (audit P3): `relocate_library`
/// checkpoints the source first, which normally folds them into
/// the `.db`; when checkpointing is impossible (read-only media,
/// a locked source), the copied sidecars are what let SQLite
/// recover the last committed state at the target instead of
/// silently presenting an older database.
pub(crate) const COPY_SKIP: [&str; 5] = [".qimu-library.lock", ".qimu-gc.lock", "qimu-local.lock", "qimu-instances", "qimu.db-shm"];

/// Best-effort fold of a library's write-ahead log (and rollback
/// of any hot journal) into its `qimu.db`. A plain open performs
/// journal recovery; the checkpoint then truncates the wal. Used
/// on relocation sources and targets so probes and copies see the
/// last committed state. Failures are ignored by design: a source
/// that cannot be opened read-write is still copied verbatim
/// (sidecars included) and the counts check arbitrates.
pub(crate) fn checkpoint_db(dir: &std::path::Path) {
    let db = dir.join("qimu.db");
    if !db.is_file() {
        return;
    }
    if let Ok(conn) = rusqlite::Connection::open(&db) {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

/// Verify the staged files and database counts before publishing the directory.
pub fn relocate_library(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<LibraryCounts, String> {
    // Settle the source first (audit P3): an old version killed
    // mid-write can leave committed rows only in its wal — the
    // read-only probe alone could count (and the copy carry) an
    // older state and still "verify".
    let _guard = qimu_core::store::Store::begin_library_maintenance(src)?;
    checkpoint_db(src);
    let src_counts = probe_library(src)
        .ok_or_else(|| "源目录不是可识别的启幕库（缺少 qimu.db 或核心表）".to_string())?;
    if src == dst {
        return Ok(src_counts);
    }
    if src.starts_with(dst) || dst.starts_with(src) {
        return Err("源目录和目标目录不能互相嵌套".into());
    }
    let stage = crate::local_env::MigrationStage::create(src, dst)?;
    crate::local_env::copy_migration_tree(src, stage.path(), Some(src))
        .map_err(|e| format!("复制核对失败：{e}"))?;
    checkpoint_db(stage.path());
    match probe_library(stage.path()) {
        Some(c) if c == src_counts => {
            stage.publish(dst)?;
            Ok(c)
        }
        Some(c) => Err(format!(
            "搬迁后计数不一致（源：{} 模块 / {} 版本 / {} 索引 / {} 页面 / {} 投稿；目标：{} / {} / {} / {} / {}）",
            src_counts.modules,
            src_counts.versions,
            src_counts.indexes,
            src_counts.pages,
            src_counts.submissions,
            c.modules,
            c.versions,
            c.indexes,
            c.pages,
            c.submissions
        )),
        None => Err("搬迁后目标目录无法识别为启幕库".to_string()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibraryOrigin {
    Bootstrap,
    Env,
    Standard,
}

#[derive(Clone)]
pub struct LibraryResolution {
    pub dir: PathBuf,
    pub origin: LibraryOrigin,
}

pub fn library_resolution() -> LibraryResolution {
    static RES: std::sync::OnceLock<LibraryResolution> = std::sync::OnceLock::new();
    RES.get_or_init(resolve_library).clone()
}

fn resolve_library() -> LibraryResolution {
    // 0. A settings-registered data-directory move executes
    //    first (audit P1): this is the one moment the source
    //    library is guaranteed static — no store is open yet —
    //    so the copy can never fork away from the running
    //    session's writes the way a live copy did. A move whose
    //    target meanwhile gained a library of its own is
    //    cancelled, never forced over it; a failed move keeps the
    //    old directory and leaves a notice for the user.
    let mut boot = read_bootstrap();
    // Concurrent launches must agree on the published path. A second
    // launcher waits for the first to finish, then reads its decision.
    let _migration_lock = if boot.pending_relocate.is_some() {
        let lock = std::fs::OpenOptions::new()
            .create(true).truncate(false).write(true)
            .open(crate::qimu_home().join(".bootstrap-move.lock"))
            .and_then(|file| {
                file.lock()?;
                Ok(file)
            });
        match lock {
            Ok(file) => {
                boot = read_bootstrap();
                Some(file)
            }
            Err(e) => {
                if let Some(request) = boot.pending_relocate.take() {
                    relocation_error(format!("无法锁定搬迁配置：{e}；仍使用原目录 {}", request.from));
                    boot.data_dir = Some(request.from);
                }
                None
            }
        }
    } else {
        None
    };
    if let Some(pend) = boot.pending_relocate.clone() {
        let from = PathBuf::from(&pend.from);
        let to = PathBuf::from(&pend.to);
        let target_taken = probe_library(&to)
            .map(|c| c.has_content())
            .unwrap_or(false);
        if target_taken {
            boot.pending_relocate = None;
            boot.relocate_notice = Some(format!(
                "数据目录搬迁已取消：目标目录 {} 里已有另一个启幕库，未做任何改动",
                to.display()
            ));
            if let Err(e) = write_bootstrap_locked(&boot) {
                relocation_error(format!("{}；{e}", boot.relocate_notice.as_deref().unwrap_or_default()));
            }
        } else {
            match relocate_library(&from, &to) {
                Ok(_) => {
                    boot.data_dir = Some(to.to_string_lossy().into_owned());
                    boot.pending_relocate = None;
                    boot.relocate_notice = Some(format!(
                        "数据目录已搬迁到 {}（内容核对通过）",
                        to.display()
                    ));
                    if let Err(e) = write_bootstrap_locked(&boot) {
                        relocation_error(format!(
                            "{e}；仍使用原目录 {}。目标 {} 仅为副本，未切换。",
                            from.display(), to.display()
                        ));
                        return LibraryResolution { dir: from, origin: LibraryOrigin::Bootstrap };
                    }
                    return LibraryResolution { dir: to, origin: LibraryOrigin::Bootstrap };
                }
                Err(e) => {
                    boot.pending_relocate = None;
                    if boot.data_dir.is_none() {
                        boot.data_dir = Some(from.to_string_lossy().into_owned());
                    }
                    boot.relocate_notice = Some(format!(
                        "数据目录搬迁失败：{e}；仍在使用原目录 {}",
                        from.display()
                    ));
                    if let Err(e) = write_bootstrap_locked(&boot) {
                        relocation_error(format!("{}；{e}", boot.relocate_notice.as_deref().unwrap_or_default()));
                    }
                }
            }
        }
    }
    if let Some(dir) = boot.data_dir.filter(|d| !d.trim().is_empty()) {
        return LibraryResolution { dir: PathBuf::from(dir), origin: LibraryOrigin::Bootstrap };
    }
    if let Some(dir) = std::env::var_os("QIMU_CLIENT_DATA_DIR").filter(|d| !d.is_empty()) {
        return LibraryResolution { dir: PathBuf::from(dir), origin: LibraryOrigin::Env };
    }
    LibraryResolution { dir: standard_library_dir(), origin: LibraryOrigin::Standard }
}
