//! Library discovery and bootstrap: resolving the local
//! library root, probing and rescuing libraries left behind
//! by older installs, and the bootstrap config that records
//! the resolution (split from `local_store.rs`, which keeps
//! the `LocalStore` facade and re-exports this surface).

use crate::local_store::{pid_alive, read_lock_pid};
use qimu_core::store::Store;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Library root resolution (design §6.2, extended by the
/// library-discovery line, user ruling 2026-11-25): the bootstrap
/// config's `data_dir` wins (see `read_bootstrap`); then the legacy
/// `library_dir` client setting; then an explicit data-dir
/// environment variable (`QIMU_CLIENT_DATA_DIR`, falling back to
/// the legacy shared `QIMU_DATA_DIR` — audit2 F-N2); finally the standard directory
/// `~/.qimu/library`, with a first-run discovery step in front of
/// it: when the standard directory holds no content yet, libraries
/// left behind by older versions in their historical locations are
/// probed and the fullest one is relocated (copied, then verified)
/// into the standard directory, so an upgrade no longer opens onto
/// a blank library while the user's data sits in an old install
/// dir. The configured roots (bootstrap, legacy setting) carry the
/// same floor: one that reads *empty* runs the same discovery
/// before it is adopted, so a configured-but-empty library can
/// never silently short-circuit the scan (2026-11-25 rescan line).
/// The whole resolution runs once per process. After it, a
/// count comparison (`rescue_compare`) weighs the resolved
/// library against every discoverable candidate on every
/// launch, so a candidate one launch had to skip (a live
/// lock, a hot journal) is deferred, never stranded.
pub fn library_dir() -> PathBuf {
    library_resolution().dir
}

/// The standard library directory: the default root a fresh
/// install uses and the target old libraries are relocated into.
pub fn standard_library_dir() -> PathBuf {
    crate::qimu_home().join("library")
}

// ---------------------------------------------------------------------------
// Bootstrap config (user ruling 2026-11-25): a small standalone file
// at `~/.qimu/bootstrap.json` — inside the per-user qimu home, which
// no installer creates, moves or removes (the NSIS packages manage
// only their install dir + registry keys), so the file is found no
// matter where the app is installed or where the library itself
// lives. It records where the library is (`data_dir`) and what to
// do with a relocated old library (`old_library_policy`). A missing
// or corrupt file is not an error: it reads as "no config" and the
// discovery flow runs.

/// What happens to the source of a verified relocation once the new
/// library is live (settings-selectable; stored in the bootstrap
/// config because that file is what governs library placement).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OldLibraryPolicy {
    /// Ask the user (the default when never set).
    Ask,
    /// Delete the source without asking.
    Delete,
    /// Keep the source untouched.
    Keep,
}

impl OldLibraryPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            OldLibraryPolicy::Ask => "ask",
            OldLibraryPolicy::Delete => "delete",
            OldLibraryPolicy::Keep => "keep",
        }
    }

    fn parse(s: &str) -> OldLibraryPolicy {
        match s {
            "delete" => OldLibraryPolicy::Delete,
            "keep" => OldLibraryPolicy::Keep,
            _ => OldLibraryPolicy::Ask,
        }
    }
}

/// A settings-registered data-directory move (audit P1): the
/// settings page only *registers* the intent; the relocation
/// itself runs inside the next launch's library resolution,
/// before the store opens, when the source library is static.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingRelocate {
    pub from: String,
    pub to: String,
}

/// One entry of the rescue deferral ledger (see
/// `Bootstrap::rescue_deferred`): a candidate library the
/// count comparison had to skip at a launch, and why. A skip
/// is a deferral, never an abandonment — the comparison runs
/// on every launch and re-reads the ledger's candidates.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeferredCandidate {
    pub path: String,
    /// `in_use` (a live process holds the library) or
    /// `probe_failed` (its database would not open read-only,
    /// e.g. a hot journal a dead writer left behind).
    pub reason: String,
    pub last_ms: i64,
}

/// The bootstrap config's contents; absent fields read as `None`.
#[derive(Clone, Default)]
pub struct Bootstrap {
    pub data_dir: Option<String>,
    pub old_library_policy: Option<OldLibraryPolicy>,
    /// A data-directory move registered in settings, awaiting
    /// execution at the next launch (see `PendingRelocate`).
    pub pending_relocate: Option<PendingRelocate>,
    /// One-shot outcome note of a startup relocation, written by
    /// library resolution and surfaced (then cleared) by the app
    /// so a failed or cancelled move is never silent.
    pub relocate_notice: Option<String>,
    /// The client version that last completed library resolution
    /// (2026-11-25 rescan line): a stamp that differs from the
    /// running build marks this launch as the first after an
    /// upgrade/reinstall. The stamp only *records* that fact —
    /// the discovery floor in `resolve_library` runs on every
    /// launch (its cost is one probe of the configured directory,
    /// plus candidate probes only when that directory reads
    /// empty), so an empty configured library can never silently
    /// short-circuit discovery the way it could before this
    /// field existed; the stamp never drives a relocation by
    /// itself (a relocation still requires the resolved library
    /// to be empty and a candidate to hold content).
    pub app_version: Option<String>,
    /// A Tier-B rescue switch the user confirmed at the offer
    /// prompt (see `rescue_compare` in this module): the
    /// candidate library to switch to at the next launch.
    /// Executed inside library resolution, before any store
    /// opens; one-shot — the execution consumes it whatever
    /// the outcome.
    pub pending_rescue: Option<String>,
    /// Fingerprint of the last Tier-B rescue offer shown
    /// (candidate path + counts + database mtime): the offer
    /// is made at most once per fingerprint, so dismissing
    /// it does not nag on every launch; a materially changed
    /// candidate (its counts moved) may re-offer.
    pub rescue_offer_seen: Option<String>,
    /// The rescue deferral ledger: candidates the last
    /// launch's count comparison had to skip, with reasons.
    pub rescue_deferred: Vec<DeferredCandidate>,
}

impl Bootstrap {
    /// The effective disposition policy: `Ask` until set otherwise.
    pub fn policy(&self) -> OldLibraryPolicy {
        self.old_library_policy.unwrap_or(OldLibraryPolicy::Ask)
    }
}

pub fn bootstrap_path() -> PathBuf {
    crate::qimu_home().join("bootstrap.json")
}

pub fn read_bootstrap() -> Bootstrap {
    let Ok(text) = std::fs::read_to_string(bootstrap_path()) else {
        return Bootstrap::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        // Corrupt config: behave as if there were none (discovery
        // runs); the file is left in place until a relocation or a
        // settings change writes a fresh one.
        return Bootstrap::default();
    };
    Bootstrap {
        data_dir: v
            .get("data_dir")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        old_library_policy: v
            .get("old_library_policy")
            .and_then(|x| x.as_str())
            .map(OldLibraryPolicy::parse),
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
        app_version: v
            .get("app_version")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        pending_rescue: v
            .get("pending_rescue")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        rescue_offer_seen: v
            .get("rescue_offer_seen")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        rescue_deferred: v
            .get("rescue_deferred")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        Some(DeferredCandidate {
                            path: e.get("path")?.as_str()?.to_string(),
                            reason: e.get("reason")?.as_str()?.to_string(),
                            last_ms: e.get("last_ms")?.as_i64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// Take (and clear) the one-shot relocation notice, if one is
/// pending. Called once by the app at startup.
pub fn take_relocate_notice() -> Option<String> {
    let mut b = read_bootstrap();
    let notice = b.relocate_notice.take()?;
    write_bootstrap(&b);
    Some(notice)
}

pub fn write_bootstrap(b: &Bootstrap) {
    let mut obj = serde_json::Map::new();
    if let Some(d) = &b.data_dir {
        obj.insert("data_dir".to_string(), json!(d));
    }
    if let Some(p) = &b.old_library_policy {
        obj.insert("old_library_policy".to_string(), json!(p.as_str()));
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
    if let Some(v) = &b.app_version {
        obj.insert("app_version".to_string(), json!(v));
    }
    if let Some(p) = &b.pending_rescue {
        obj.insert("pending_rescue".to_string(), json!(p));
    }
    if let Some(s) = &b.rescue_offer_seen {
        obj.insert("rescue_offer_seen".to_string(), json!(s));
    }
    if !b.rescue_deferred.is_empty() {
        obj.insert(
            "rescue_deferred".to_string(),
            json!(b
                .rescue_deferred
                .iter()
                .map(|d| json!({ "path": d.path, "reason": d.reason, "last_ms": d.last_ms }))
                .collect::<Vec<_>>()),
        );
    }
    let dir = crate::qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    let _ = craft_atomic::atomic_write(
        &dir.join("bootstrap.json"),
        serde_json::to_string_pretty(&Value::Object(obj))
            .unwrap_or_default()
            .as_bytes(),
    );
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
        self.modules + self.versions + self.indexes > 0
    }

    /// "Fullest library" ranking key: modules first, then versions,
    /// then indexes; the caller breaks remaining ties by the
    /// database file's modification time.
    fn rank(&self) -> (usize, usize, usize) {
        (self.modules, self.versions, self.indexes)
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
    // The page-entity and submission counts read as 0 on a
    // library from before those tables (and so does its copy
    // — the comparison stays apples-to-apples).
    let count_or_zero = |t: &str| -> usize {
        conn.query_row(&format!("SELECT COUNT(*) FROM \"{t}\""), [], |r| {
            r.get::<_, i64>(0)
        })
        .map(|n| n as usize)
        .unwrap_or(0)
    };
    Some(LibraryCounts {
        modules: count("modules")? as usize,
        versions: count("module_versions")? as usize,
        indexes: count("module_indexes")? as usize,
        pages: count_or_zero("module_pages"),
        submissions: count_or_zero("submissions"),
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
const COPY_SKIP: [&str; 3] = ["qimu-local.lock", "qimu-instances", "qimu.db-shm"];

/// Best-effort fold of a library's write-ahead log (and rollback
/// of any hot journal) into its `qimu.db`. A plain open performs
/// journal recovery; the checkpoint then truncates the wal. Used
/// on relocation sources and targets so probes and copies see the
/// last committed state. Failures are ignored by design: a source
/// that cannot be opened read-write is still copied verbatim
/// (sidecars included) and the counts check arbitrates.
fn checkpoint_db(dir: &std::path::Path) {
    let db = dir.join("qimu.db");
    if !db.is_file() {
        return;
    }
    if let Ok(conn) = rusqlite::Connection::open(&db) {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

/// Copy the library at `src` into `dst` and verify the copy by
/// core counts. The source is never modified. On any failure the
/// partial copy is removed again (exactly the top-level entries
/// this call copied, plus `dst` itself when this call created it),
/// so a half-copied directory is never left behind to be mistaken
/// for a library.
pub fn relocate_library(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<LibraryCounts, String> {
    // Settle the source first (audit P3): an old version killed
    // mid-write can leave committed rows only in its wal — the
    // read-only probe alone could count (and the copy carry) an
    // older state and still "verify".
    checkpoint_db(src);
    let src_counts = probe_library(src)
        .ok_or_else(|| "源目录不是可识别的启幕库（缺少 qimu.db 或核心表）".to_string())?;
    if src == dst {
        return Ok(src_counts);
    }
    let dst_existed = dst.exists();
    std::fs::create_dir_all(dst).map_err(|e| format!("无法创建目标目录：{e}"))?;
    let mut copied: Vec<PathBuf> = Vec::new();
    let attempt = (|| -> Result<(), String> {
        let rd = std::fs::read_dir(src).map_err(|e| e.to_string())?;
        for entry in rd {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            if COPY_SKIP.iter().any(|s| *s == name.to_string_lossy().as_ref()) {
                continue;
            }
            let to = dst.join(&name);
            let ft = entry.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                crate::copy_dir_recursive(&entry.path(), &to).map_err(|e| e.to_string())?;
            } else {
                std::fs::copy(entry.path(), &to).map_err(|e| e.to_string())?;
            }
            copied.push(to);
        }
        Ok(())
    })();
    // Settle the copy the same way before verifying it, so the
    // probe reads the recovered, checkpointed state.
    if attempt.is_ok() {
        checkpoint_db(dst);
    }
    let verified = attempt.and_then(|()| match probe_library(dst) {
        Some(c) if c == src_counts => Ok(c),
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
    });
    if verified.is_err() {
        for p in &copied {
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(p);
            } else {
                let _ = std::fs::remove_file(p);
            }
        }
        if !dst_existed {
            let _ = std::fs::remove_dir(dst);
        }
    }
    verified
}

/// Historical install roots whose `qimu-data` may hold a library an
/// older version created — every entry is evidenced by this tree:
/// the current exe-side dir (the server's and the pre-P4 client's
/// data root: server `data_dir()` resolution + all three NSIS
/// scripts pre-creating `$INSTDIR\qimu-data`), and the NSIS default
/// install dirs with their `.onInit` D-drive rewrites —
/// `启幕-客户端.nsi` (`$PROGRAMFILES64\启幕客户端` /
/// `D:\Program Files\启幕客户端`), `启幕.nsi`
/// (`$PROGRAMFILES64\启幕` / `D:\Program Files\启幕`),
/// `启幕-服务器.nsi` (`$PROGRAMFILES64\启幕服务器` /
/// `D:\Program Files\启幕服务器`), plus the install roots the
/// three scripts recorded in the registry (`InstallDir`), which
/// cover custom install paths the fixed list cannot know. The
/// standard directory itself is excluded (it is the relocation
/// target, not a candidate). Note `D:\Qimu` is deliberately
/// absent: that root belongs to the offline *cache*
/// (`platform_cache_default`), no version ever rooted the
/// library there.
pub fn candidate_library_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    push(crate::exe_dir().join("qimu-data"));
    #[cfg(target_os = "windows")]
    {
        let program_files = std::env::var("ProgramFiles")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Program Files"));
        for base in [PathBuf::from("D:\\Program Files"), program_files] {
            for app in ["启幕客户端", "启幕", "启幕服务器"] {
                push(base.join(app).join("qimu-data"));
            }
        }
        // Historical install roots the fixed list above cannot
        // know: wherever an older installer actually put the app
        // (a custom path chosen in the wizard). All three NSIS
        // scripts record it as `InstallDir` under their HKLM key
        // and their `.onInit` reads it back on upgrade — the
        // client now reads the same keys for discovery, so a
        // library left in a custom install dir is found too
        // (2026-11-25 rescan line; before this, such a library
        // was invisible to discovery no matter its content).
        for root in registry_install_dirs() {
            push(root.join("qimu-data"));
        }
    }
    let standard = standard_library_dir();
    out.retain(|p| *p != standard);
    out
}

/// Install roots recorded by the three NSIS packages
/// (`HKLM\Software\QimuClient` / `Qimu` / `QimuServer`, value
/// `InstallDir`). Read through `reg.exe` — the same
/// standard-tool subprocess pattern `pid_alive` uses for
/// tasklist; every failure (key absent, reg missing, unparsable
/// output) reads as "no recorded root", never as an error.
#[cfg(target_os = "windows")]
fn registry_install_dirs() -> Vec<PathBuf> {
    fn query(key: &str) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = Vec::new();
        let mut cmd = std::process::Command::new("reg");
        cmd.args([
            "query",
            &format!("HKLM\\Software\\{key}"),
            "/v",
            "InstallDir",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let Ok(o) = cmd.output() else { return found };
        if !o.status.success() {
            return found;
        }
        // Output line shape: `    InstallDir    REG_SZ    D:\Apps\启幕`.
        // Split on the type token rather than on columns of
        // spaces (the path itself may contain spaces).
        let text = String::from_utf8_lossy(&o.stdout);
        for line in text.lines() {
            if let Some((_, path)) = line.split_once("REG_SZ") {
                let p = path.trim();
                if !p.is_empty() {
                    found.push(PathBuf::from(p));
                }
            }
        }
        found
    }
    // Perf P1 (cold start): the three reg.exe spawns run
    // concurrently — this scan sits in every launch's
    // library resolution, in front of the first frame,
    // and serial process spawns stack. Key order (and
    // the dedupe) is preserved.
    let per_key: Vec<Vec<PathBuf>> = std::thread::scope(|scope| {
        let handles: Vec<_> = ["QimuClient", "Qimu", "QimuServer"]
            .iter()
            .map(|key| scope.spawn(move || query(key)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut out: Vec<PathBuf> = Vec::new();
    for pb in per_key.into_iter().flatten() {
        if !out.contains(&pb) {
            out.push(pb);
        }
    }
    out
}

/// Is a live client holding this library? A candidate a live
/// client has open is skipped by discovery: copying a database
/// another process is writing could tear the copy (its counts
/// check would likely catch it, but there is no reason to race
/// a live writer when the fallback — leaving it alone — is
/// always safe). Two holdings are recognized: the legacy
/// single-owner lock of a pre-multi-open build still running
/// against the library, and any live registration in the
/// instance registry (multi-open §4.0).
fn library_in_use(dir: &std::path::Path) -> bool {
    let lock = dir.join("qimu-local.lock");
    if lock.exists() {
        if let Some(pid) = read_lock_pid(&lock) {
            if pid_alive(pid) {
                return true;
            }
        }
    }
    let registry = dir.join("qimu-instances");
    if let Ok(entries) = std::fs::read_dir(&registry) {
        for entry in entries.flatten() {
            if let Some(pid) = read_lock_pid(&entry.path()) {
                if pid_alive(pid) {
                    return true;
                }
            }
        }
    }
    false
}

/// One candidate directory's evaluation: held by a live
/// client, or probed (counts when it is a library).
enum CandidateEval {
    InUse,
    Probed(Option<LibraryCounts>),
}

fn eval_candidate(cand: &std::path::Path, journal_retry: bool) -> CandidateEval {
    if library_in_use(cand) {
        return CandidateEval::InUse;
    }
    let probed = probe_library(cand).or_else(|| {
        // Bounded in-launch retry (the rescue compare's
        // discipline): a database a dead writer left a hot
        // journal on refuses the read-only probe; when no
        // live process holds the library, one recovery
        // pass folds the journal back and the probe is
        // retried once.
        if journal_retry
            && cand.join("qimu.db").is_file()
            && cand.join("qimu.db-journal").is_file()
        {
            checkpoint_db(cand);
            probe_library(cand)
        } else {
            None
        }
    });
    CandidateEval::Probed(probed)
}

/// Perf P1 (cold start): evaluate every candidate
/// concurrently and return the outcomes in candidate
/// order, so callers fold them exactly as the serial
/// loop did (deferred order, fullest-wins tie-breaking).
/// The evaluations are independent — stats, read-only
/// probes, and on Windows `tasklist` spawns for lock
/// holders — and this scan runs on every launch's
/// library resolution, in front of the first frame;
/// serially, each candidate's subprocess and probe
/// latency stacked. A panicked evaluation reads as
/// "not a library", the same verdict a failed probe
/// gives.
fn eval_candidates_parallel(
    dirs: &[PathBuf],
    journal_retry: bool,
) -> Vec<CandidateEval> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .iter()
            .map(|cand| scope.spawn(move || eval_candidate(cand, journal_retry)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(CandidateEval::Probed(None)))
            .collect()
    })
}

/// How the resolved library dir was arrived at (settings display +
/// the startup disposition hook).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibraryOrigin {
    /// The bootstrap config's `data_dir`.
    Bootstrap,
    /// The legacy `library_dir` client setting.
    LegacySetting,
    /// A data-dir environment variable (`QIMU_CLIENT_DATA_DIR`,
    /// or the legacy `QIMU_DATA_DIR`).
    Env,
    /// The standard directory (already populated, or fresh).
    Standard,
    /// An old library was relocated into the standard directory.
    Migrated,
    /// Relocation failed; the old library is used in place.
    FallbackSource,
}

/// A Tier-B rescue offer carried by the resolution (see
/// `rescue_compare`): a candidate library holding decisively
/// more content than the one that was resolved. The app
/// surfaces it as a prompt; nothing moves unless the user
/// confirms, and the switch itself runs at the next launch.
#[derive(Clone)]
pub struct RescueOffer {
    pub candidate: PathBuf,
    pub candidate_counts: LibraryCounts,
    pub current_counts: LibraryCounts,
}

/// The outcome of the once-per-process library resolution.
#[derive(Clone)]
pub struct LibraryResolution {
    pub dir: PathBuf,
    pub origin: LibraryOrigin,
    /// The source of a verified relocation into the standard
    /// directory — the one directory the disposition policy may
    /// act on. Never set on the fallback path: there the source
    /// IS the live library and no policy may delete it.
    pub migrated_from: Option<PathBuf>,
    /// A Tier-B rescue offer (see `rescue_compare`), if the
    /// count comparison produced one this launch.
    pub rescue_offer: Option<RescueOffer>,
}

pub fn library_resolution() -> LibraryResolution {
    static RES: std::sync::OnceLock<LibraryResolution> = std::sync::OnceLock::new();
    RES.get_or_init(resolve_library).clone()
}

/// The fullest content-bearing library waiting in a historical
/// location, if any: candidates another client is writing are
/// skipped (see `library_in_use`), content-free candidates never
/// qualify, and the fullest wins (ties broken by the database's
/// modification time). Shared by the standard-directory
/// discovery and the empty-configured-library floor.
fn discover_best_candidate() -> Option<PathBuf> {
    let dirs = candidate_library_dirs();
    let evals = eval_candidates_parallel(&dirs, false);
    let mut best: Option<(LibraryCounts, std::time::SystemTime, PathBuf)> = None;
    for (cand, eval) in dirs.into_iter().zip(evals) {
        let CandidateEval::Probed(Some(c)) = eval else {
            continue;
        };
        if !c.has_content() {
            continue;
        }
        let mtime = std::fs::metadata(cand.join("qimu.db"))
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let better = match &best {
            None => true,
            Some((bc, bm, _)) => (c.rank(), mtime) > (bc.rank(), *bm),
        };
        if better {
            best = Some((c, mtime, cand));
        }
    }
    best.map(|(_, _, src)| src)
}

/// The empty-configured-library floor (2026-11-25 rescan line):
/// relocate the fullest discovered old library into `target` —
/// an explicitly configured library root that currently reads
/// empty — and resolve to `target`. On relocation failure,
/// resolve to the old library *in place* instead (never to the
/// empty target), leaving a notice; the configured path is kept
/// unchanged so the next launch retries the move. `None` when
/// no candidate holds content — the caller then opens the empty
/// target as a fresh library, exactly as before. On success the
/// resolution carries `migrated_from`, so the stored
/// disposition policy applies to the source exactly as it does
/// for a standard-directory migration; because the trigger is
/// "target reads empty", a completed relocation can never
/// re-trigger (the target is non-empty from then on).
fn rescue_into_configured(
    target: &std::path::Path,
    boot: &Bootstrap,
    origin: LibraryOrigin,
) -> Option<LibraryResolution> {
    // Historical locations first (fullest wins); the standard
    // directory is the last-resort source — it is the relocation
    // *target* of the unconfigured flow, never a candidate, but
    // a configured root that reads empty while the standard
    // directory holds the user's library (a settings experiment
    // left `data_dir` pointing at a fresh path) must not strand
    // that library either.
    let src = discover_best_candidate().or_else(|| {
        let std_dir = standard_library_dir();
        if std_dir != target
            && !library_in_use(&std_dir)
            && probe_library(&std_dir).map(|c| c.has_content()).unwrap_or(false)
        {
            Some(std_dir)
        } else {
            None
        }
    })?;
    if src == target {
        return None;
    }
    match relocate_library(&src, target) {
        Ok(_) => Some(LibraryResolution {
            dir: target.to_path_buf(),
            origin,
            migrated_from: Some(src),
            rescue_offer: None,
        }),
        Err(e) => {
            eprintln!(
                "[qimu] 旧库搬入配置目录失败（{e}），改按原目录打开：{}",
                src.display()
            );
            let mut nb = boot.clone();
            nb.relocate_notice = Some(format!(
                "在旧位置 {} 找到有内容的旧库，但搬入数据目录 {} 失败（{e}）；已按原目录打开，数据没有丢失，数据目录设置未变更，下次启动会重试搬迁",
                src.display(),
                target.display()
            ));
            write_bootstrap(&nb);
            Some(LibraryResolution {
                dir: src,
                origin: LibraryOrigin::FallbackSource,
                migrated_from: None,
                rescue_offer: None,
            })
        }
    }
}

/// Milliseconds since the unix epoch (ledger timestamps).
fn rescue_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn candidate_db_mtime(dir: &std::path::Path) -> std::time::SystemTime {
    std::fs::metadata(dir.join("qimu.db"))
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

/// The Tier-B dominance rule (see `rescue_compare`): the
/// candidate must out-rank the current library on the
/// "fullest" ordering and hold at least twice its content
/// (plus a small absolute margin), with a floor so trivial
/// libraries never trigger anything.
fn rescue_dominates(candidate: LibraryCounts, current: LibraryCounts) -> bool {
    let total = |c: LibraryCounts| c.modules + c.versions + c.indexes;
    candidate.rank() > current.rank()
        && total(candidate) >= 2 * total(current) + 8
        && total(candidate) >= 16
}

/// The count-comparison rescue (Tier B, 2026-11-30 librescue
/// line; the move semantics are the user ruling 2026-11-25).
/// The 2026-11-25 floor only ever rescues into a library
/// that reads *empty*: once the opened library holds any
/// content at all, candidates were never compared again —
/// so a candidate skipped on the one launch that mattered
/// (a live lock, a hot journal) was stranded forever as
/// soon as the new library gained its first deck. This pass
/// therefore runs on EVERY launch, after the ordinary
/// resolution: it weighs the resolved library against every
/// discoverable candidate by content counts, keeps a
/// persisted ledger of the candidates it had to skip (the
/// deferral is on disk, so the next launch re-weighs them),
/// and when one candidate holds decisively more, it starts
/// the rescue flow.
///
/// It never moves anything on its own authority. A dominant
/// candidate is *offered* — once per fingerprint (path +
/// counts + mtime, see `Bootstrap::rescue_offer_seen`) — and
/// only a user-confirmed switch, registered as
/// `Bootstrap::pending_rescue`, executes here at the next
/// launch, before any store opens.
///
/// Why counts decide and timestamps do not veto: in the
/// stranding scenario the old library is *necessarily* the
/// older file — it stopped being written when the user
/// reinstalled — and the fresh library's newer mtime is the
/// expected shape of the accident, not evidence of
/// deliberate new work. The protections for genuinely new
/// work in the current library are the significance bar in
/// `rescue_dominates` (a library rebuilt to a comparable
/// scale never triggers), the explicit prompt, and the
/// execution itself: the displaced library is renamed aside
/// intact — never deleted, never merged — and the startup
/// notice names where it went.
fn rescue_compare(res: LibraryResolution) -> LibraryResolution {
    // A Tier-A relocation already landed this launch, or the
    // directory was pinned by an explicit environment
    // override (a deliberate pointer, not an accident of
    // resolution): no comparison either way.
    if res.migrated_from.is_some() || res.origin == LibraryOrigin::Env {
        return res;
    }
    let cur_dir = res.dir.clone();
    let Some(cur) = probe_library(&cur_dir) else {
        // The resolved library will not even probe (corrupt,
        // hot journal): it is adopted as-is and Store::open
        // surfaces the problem — there are no trustworthy
        // counts to weigh a switch against.
        return res;
    };
    // Weigh every discoverable candidate: the historical
    // locations plus the standard directory (the configured
    // flow's last-resort source), the resolved directory
    // itself excluded.
    let mut dirs = candidate_library_dirs();
    let std_dir = standard_library_dir();
    if std_dir != cur_dir && !dirs.contains(&std_dir) {
        dirs.push(std_dir);
    }
    dirs.retain(|d| *d != cur_dir);
    let now = rescue_epoch_ms();
    let mut boot = read_bootstrap();
    let mut deferred: Vec<DeferredCandidate> = Vec::new();
    let mut best: Option<(LibraryCounts, std::time::SystemTime, PathBuf)> = None;
    // Perf P1: candidates evaluate concurrently (see
    // eval_candidates_parallel); the fold below runs in
    // candidate order, so deferred records and the
    // fullest-wins selection are unchanged. A candidate
    // whose probe still fails after the journal retry is
    // deferred to the next launch, not forced.
    let evals = eval_candidates_parallel(&dirs, true);
    for (cand, eval) in dirs.iter().zip(evals) {
        let c = match eval {
            CandidateEval::InUse => {
                deferred.push(DeferredCandidate {
                    path: cand.to_string_lossy().into_owned(),
                    reason: "in_use".to_string(),
                    last_ms: now,
                });
                continue;
            }
            CandidateEval::Probed(Some(c)) => c,
            CandidateEval::Probed(None) => {
                if cand.join("qimu.db").is_file() {
                    deferred.push(DeferredCandidate {
                        path: cand.to_string_lossy().into_owned(),
                        reason: "probe_failed".to_string(),
                        last_ms: now,
                    });
                }
                continue;
            }
        };
        if !c.has_content() {
            continue;
        }
        let mtime = candidate_db_mtime(cand);
        let better = match &best {
            None => true,
            Some((bc, bm, _)) => (c.rank(), mtime) > (bc.rank(), *bm),
        };
        if better {
            best = Some((c, mtime, cand.clone()));
        }
    }
    if boot.rescue_deferred != deferred {
        boot.rescue_deferred = deferred;
        write_bootstrap(&boot);
    }
    // A user-confirmed switch executes before anything else:
    // it re-validates against the same dominance rule (an
    // empty current library needs no dominance — switching
    // to the fullest candidate is what the floor itself
    // would do) before touching a byte. The registration is
    // one-shot whatever happens next.
    if let Some(pending) = boot.pending_rescue.take() {
        write_bootstrap(&boot);
        let pend_dir = PathBuf::from(&pending);
        let still_valid = match &best {
            Some((cc, _, cd)) => {
                *cd == pend_dir && (!cur.has_content() || rescue_dominates(*cc, cur))
            }
            None => false,
        };
        if still_valid {
            let (_, _, cand_dir) = best.clone().unwrap();
            if let Some(switch) = execute_rescue_switch(&res, &cand_dir) {
                return switch;
            }
            // Execution failed (its notice is on record):
            // clear the shown-fingerprint so the offer can
            // re-fire next launch and the user can retry;
            // dismissing that re-offer snoozes it again.
            let mut nb = read_bootstrap();
            nb.rescue_offer_seen = None;
            write_bootstrap(&nb);
            return res;
        }
        let mut nb = read_bootstrap();
        if nb.relocate_notice.is_none() {
            nb.relocate_notice = Some(format!(
                "旧库切换已取消：{} 的内容已不再明显多于当前库，未做任何改动",
                pend_dir.display()
            ));
        }
        write_bootstrap(&nb);
        return res;
    }
    if !cur.has_content() {
        // Tier A territory: the inner resolution's discovery
        // floor already ran for this shape.
        return res;
    }
    let Some((cand_counts, cand_mtime, cand_dir)) = best else {
        return res;
    };
    if !rescue_dominates(cand_counts, cur) {
        return res;
    }
    // Offer once per fingerprint.
    let fingerprint = format!(
        "{}|{}|{}|{}|{}",
        cand_dir.display(),
        cand_counts.modules,
        cand_counts.versions,
        cand_counts.indexes,
        cand_mtime
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    if boot.rescue_offer_seen.as_deref() == Some(fingerprint.as_str()) {
        return res;
    }
    boot.rescue_offer_seen = Some(fingerprint);
    write_bootstrap(&boot);
    LibraryResolution {
        rescue_offer: Some(RescueOffer {
            candidate: cand_dir,
            candidate_counts: cand_counts,
            current_counts: cur,
        }),
        ..res
    }
}

/// Execute a user-confirmed Tier-B switch (see
/// `rescue_compare`): the fullest old library takes the
/// resolved directory's place, with the ruling's mechanics
/// — copy, count verification, source preserved — and the
/// one addition a non-empty target forces: the library
/// being displaced is first renamed aside, intact, to a
/// timestamped sibling (`<name>-superseded-<unix secs>`),
/// never deleted and never merged; the startup notice
/// names it, and pointing the data directory at it undoes
/// the switch. Any failure before the copy verifies puts
/// the displaced library back and leaves the candidate
/// untouched. On success the resolution carries
/// `migrated_from`, so the stored disposition policy
/// applies to the source exactly as after a Tier-A
/// relocation. Returns the resolution to use, or None when
/// the switch did not happen.
fn execute_rescue_switch(
    res: &LibraryResolution,
    candidate: &std::path::Path,
) -> Option<LibraryResolution> {
    let target = res.dir.clone();
    let parent = target.parent()?.to_path_buf();
    let name = target.file_name()?.to_string_lossy().into_owned();
    let stamp = rescue_epoch_ms() / 1000;
    let mut backup = parent.join(format!("{name}-superseded-{stamp}"));
    let mut n = 2;
    while backup.exists() {
        backup = parent.join(format!("{name}-superseded-{stamp}-{n}"));
        n += 1;
    }
    let fail = |e: String| -> Option<LibraryResolution> {
        eprintln!("[qimu] 旧库切换失败（{e}），当前库未做改动");
        let mut nb = read_bootstrap();
        if nb.relocate_notice.is_none() {
            nb.relocate_notice = Some(format!(
                "切换到旧库 {} 失败（{e}）；当前库未做任何改动，仍在使用当前库",
                candidate.display()
            ));
        }
        write_bootstrap(&nb);
        None
    };
    if let Err(e) = std::fs::rename(&target, &backup) {
        return fail(format!("当前库改名保留失败：{e}"));
    }
    match relocate_library(candidate, &target) {
        Ok(counts) => {
            eprintln!(
                "[qimu] 旧库切换完成：{} -> {}（切换前的库保留在 {}）",
                candidate.display(),
                target.display(),
                backup.display()
            );
            let mut nb = read_bootstrap();
            nb.relocate_notice = Some(format!(
                "已切换到旧库 {}（内容核对通过：{} 模块 / {} 版本 / {} 索引）；切换前的库完整保留在 {}，未删除——如需换回，在设置里把数据目录指到该目录即可",
                candidate.display(),
                counts.modules,
                counts.versions,
                counts.indexes,
                backup.display()
            ));
            write_bootstrap(&nb);
            Some(LibraryResolution {
                dir: target,
                origin: res.origin,
                migrated_from: Some(candidate.to_path_buf()),
                rescue_offer: None,
            })
        }
        Err(e) => {
            // relocate_library already removed its partial
            // copies; put the displaced library back.
            if target.exists() {
                let _ = std::fs::remove_dir_all(&target);
            }
            match std::fs::rename(&backup, &target) {
                Ok(()) => fail(e),
                Err(re) => {
                    // The worst case, and it must not be
                    // silent: the user's library sits at the
                    // backup path, complete, under a
                    // different name — say exactly where.
                    eprintln!(
                        "[qimu] 旧库切换失败且当前库放回原位失败（{re}）：库在 {}",
                        backup.display()
                    );
                    let mut nb = read_bootstrap();
                    nb.relocate_notice = Some(format!(
                        "切换到旧库失败（{e}），且当前库自动放回原位失败（{re}）；你的库完整保留在 {}，请在设置里把数据目录指到该目录",
                        backup.display()
                    ));
                    write_bootstrap(&nb);
                    None
                }
            }
        }
    }
}

/// Record the running build's version in the bootstrap config
/// (see `Bootstrap::app_version`). Runs after resolution, as a
/// read-modify-write, so it preserves whatever the resolution
/// itself just wrote (a new `data_dir`, a notice).
fn stamp_app_version() {
    let cur = env!("CARGO_PKG_VERSION");
    let mut b = read_bootstrap();
    if b.app_version.as_deref() != Some(cur) {
        b.app_version = Some(cur.to_string());
        write_bootstrap(&b);
    }
}

fn resolve_library() -> LibraryResolution {
    let resolved = resolve_library_inner();
    let resolved = rescue_compare(resolved);
    stamp_app_version();
    resolved
}

fn resolve_library_inner() -> LibraryResolution {
    let res = |dir: PathBuf, origin: LibraryOrigin, migrated_from: Option<PathBuf>| {
        LibraryResolution {
            dir,
            origin,
            migrated_from,
            rescue_offer: None,
        }
    };
    // 0. A settings-registered data-directory move executes
    //    first (audit P1): this is the one moment the source
    //    library is guaranteed static — no store is open yet —
    //    so the copy can never fork away from the running
    //    session's writes the way a live copy did. A move whose
    //    target meanwhile gained a library of its own is
    //    cancelled, never forced over it; a failed move keeps the
    //    old directory and leaves a notice for the user.
    let mut boot = read_bootstrap();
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
            write_bootstrap(&boot);
        } else {
            match relocate_library(&from, &to) {
                Ok(_) => {
                    boot.data_dir = Some(to.to_string_lossy().into_owned());
                    boot.pending_relocate = None;
                    boot.relocate_notice = Some(format!(
                        "数据目录已搬迁到 {}（内容核对通过）",
                        to.display()
                    ));
                    write_bootstrap(&boot);
                    return res(to, LibraryOrigin::Bootstrap, None);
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
                    write_bootstrap(&boot);
                }
            }
        }
    }
    // 1. The bootstrap config wins — but with a floor under it
    //    (2026-11-25 rescan line). The pre-floor rule adopted the
    //    configured path whenever it was missing, empty, or held
    //    any `qimu.db` at all, and skipped discovery entirely:
    //    a configured directory an intermediate build had opened
    //    once (leaving a valid but content-free `qimu.db`), or a
    //    configured path whose directory was later moved away,
    //    therefore opened onto an empty library forever while
    //    the user's real library sat undiscovered in a historical
    //    location. Now the configured path is adopted outright
    //    only when it provably holds content — or when its
    //    database will not even probe (corrupt, hot journal):
    //    not provably empty, so it is adopted as before and
    //    Store::open surfaces whatever is wrong. When it reads
    //    as an *empty* library root — no directory yet, an empty
    //    directory, or a library with zero content — discovery
    //    runs first (`rescue_into_configured`), and a
    //    content-bearing old library is relocated into the
    //    configured place: the user's chosen home stays the
    //    home. A path that exists, is non-empty and holds no
    //    `qimu.db` is still NOT adopted (audit P4): it may be a
    //    stray folder sitting where the library used to live —
    //    discovery runs, and the configured path only gets its
    //    fresh library when discovery finds nothing anywhere.
    let mut configured_stray: Option<PathBuf> = None;
    if let Some(d) = boot.data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(d);
        let probed = probe_library(&p);
        if p.exists() && !p.is_dir() {
            // a file: invalid, fall through
        } else if p.join("qimu.db").is_file() && probed.is_none() {
            return res(p, LibraryOrigin::Bootstrap, None);
        } else if probed.map(|c| c.has_content()).unwrap_or(false) {
            return res(p, LibraryOrigin::Bootstrap, None);
        } else if !p.exists() || dir_is_empty(&p) || p.join("qimu.db").is_file() {
            if let Some(r) = rescue_into_configured(&p, &boot, LibraryOrigin::Bootstrap) {
                return r;
            }
            return res(p, LibraryOrigin::Bootstrap, None);
        } else {
            configured_stray = Some(p);
        }
    }
    // 2. The legacy client setting (design §6.2 hook; predates the
    //    bootstrap file, kept so a hand-set value keeps working).
    if let Some(p) = crate::client_settings()
        .get("library_dir")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        let p = PathBuf::from(p);
        // The same empty-library floor as the bootstrap path
        // (2026-11-25 rescan line): a legacy-configured root
        // that reads empty must not short-circuit discovery
        // either. Anything else about this compat hook is
        // unchanged.
        let reads_empty = match probe_library(&p) {
            Some(c) => !c.has_content(),
            None => !p.join("qimu.db").is_file() && (!p.exists() || dir_is_empty(&p)),
        };
        if reads_empty {
            if let Some(r) = rescue_into_configured(&p, &boot, LibraryOrigin::LegacySetting) {
                return r;
            }
        }
        return res(p, LibraryOrigin::LegacySetting, None);
    }
    // 3. An explicit data-dir environment variable: the
    //    client-specific QIMU_CLIENT_DATA_DIR first, the legacy
    //    QIMU_DATA_DIR as fallback (audit2 F-N2: the legacy name is
    //    shared with the server's data root, so a machine-wide
    //    setting could collide the two onto one directory; the
    //    specific names win whenever both are set).
    for var in ["QIMU_CLIENT_DATA_DIR", "QIMU_DATA_DIR"] {
        if let Ok(d) = std::env::var(var) {
            if !d.trim().is_empty() {
                return res(PathBuf::from(d), LibraryOrigin::Env, None);
            }
        }
    }
    // 4. The standard directory — unless it is still empty, in
    //    which case an older version's library may be waiting in a
    //    historical location: discover, relocate, verify.
    let standard = standard_library_dir();
    if probe_library(&standard).map(|c| c.has_content()).unwrap_or(false) {
        return res(standard, LibraryOrigin::Standard, None);
    }
    if let Some(src) = discover_best_candidate() {
        match relocate_library(&src, &standard) {
            Ok(_) => {
                let mut nb = boot.clone();
                nb.data_dir = Some(standard.to_string_lossy().into_owned());
                write_bootstrap(&nb);
                return res(standard, LibraryOrigin::Migrated, Some(src));
            }
            Err(e) => {
                // Fallback: claim the old library in place. It is
                // now the live library — `migrated_from` stays None
                // so no disposition policy can ever delete it.
                eprintln!(
                    "[qimu] 旧库搬迁失败（{e}），改按原目录打开：{}",
                    src.display()
                );
                let mut nb = boot.clone();
                nb.data_dir = Some(src.to_string_lossy().into_owned());
                write_bootstrap(&nb);
                return res(src, LibraryOrigin::FallbackSource, None);
            }
        }
    }
    if let Some(p) = configured_stray {
        // Discovery found nothing anywhere: the configured path
        // gets the fresh library after all (it held no library,
        // so nothing is orphaned by opening one there).
        return res(p, LibraryOrigin::Bootstrap, None);
    }
    res(standard, LibraryOrigin::Standard, None)
}

/// Whether a directory holds no entries at all. An unreadable
/// directory counts as non-empty (never adopted sight unseen).
fn dir_is_empty(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut it| it.next().is_none())
        .unwrap_or(false)
}
