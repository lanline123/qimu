//! 本地环境域：主目录、客户端设置读写、缓存目录与索引、平台默认值与本地加载器。

use super::*;



/// The legacy per-user qimu home: `~/.qimu` (HOME, falling back
/// to USERPROFILE). Still the root on non-Windows platforms,
/// the fallback on Windows machines without a D: drive, and the
/// place pre-D-drive installs keep their data until the one-time
/// migration in `resolve_data_root` moves it.
fn legacy_qimu_home() -> std::path::PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join(".qimu")
}

/// Does `dir` hold anything at all? A missing or unreadable
/// directory reads as empty.
pub(super) fn dir_has_content(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

/// The preferred data root on Windows (user ruling 2026-12-02:
/// qimu's data directories do not belong on the system disk):
/// `D:\QimuData` whenever a D: drive exists. An established root
/// (one that already holds data) is adopted as-is; a fresh one
/// must pass the writability probe — a D: drive that cannot be
/// written degrades to the legacy home instead of failing.
/// `None` off Windows or without a usable D: drive.
#[cfg(target_os = "windows")]
fn preferred_data_root() -> Option<std::path::PathBuf> {
    if !std::path::Path::new("D:\\").is_dir() {
        return None;
    }
    let cand = std::path::PathBuf::from("D:\\QimuData");
    if dir_has_content(&cand) || dir_writable_probe(&cand) {
        Some(cand)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn preferred_data_root() -> Option<std::path::PathBuf> {
    None
}

/// `YYYYMMDD` for today (backup directory naming), computed
/// from the unix day count — the client carries no date library.
fn today_stamp() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}{m:02}{d:02}")
}

/// Copy the data root for the one-time migration: everything
/// travels except the standard library's transient holdings —
/// the advisory lock, the instance registry and the SQLite
/// shared-memory sidecar (the same COPY_SKIP set
/// `relocate_library` uses: copied, they would name stale pids
/// and stale shared state for the library's new home).
fn copy_data_root(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    const SKIP: [&str; 3] = ["qimu-local.lock", "qimu-instances", "qimu.db-shm"];
    std::fs::create_dir_all(new)?;
    for entry in std::fs::read_dir(old)? {
        let entry = entry?;
        let to = new.join(entry.file_name());
        if entry.file_type()?.is_dir() && entry.file_name() == "library" {
            std::fs::create_dir_all(&to)?;
            for sub in std::fs::read_dir(entry.path())? {
                let sub = sub?;
                if SKIP
                    .iter()
                    .any(|s| *s == sub.file_name().to_string_lossy().as_ref())
                {
                    continue;
                }
                let sub_to = to.join(sub.file_name());
                if sub.file_type()?.is_dir() {
                    copy_dir_recursive(&sub.path(), &sub_to)?;
                } else {
                    std::fs::copy(sub.path(), &sub_to)?;
                }
            }
        } else if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// The one-time move of the whole data root (Windows, user
/// ruling 2026-12-02): copy the legacy home into the new root,
/// verify the copy (full path+size manifest, plus — when the
/// standard library travels with the root — a probe of the
/// copied library against the source's counts), then rename
/// the legacy home aside as a dated backup. Any failure reports
/// Err: the caller drops the partial copy and keeps using the
/// legacy home, so a half-moved root can never strand the data.
/// The old home is renamed aside only when nothing else lives
/// in it: a `server-data` directory there belongs to the
/// standalone server's own fallback root (its resolution is
/// independent of the client's), and renaming the home would
/// move the server's data out from under it — in that case the
/// old home stays in place, untouched, as the backup.
fn migrate_data_root(old: &std::path::Path, new: &std::path::Path) -> Result<String, String> {
    copy_data_root(old, new).map_err(|e| format!("复制失败：{e}"))?;
    let skip = |rel: &str| {
        let rel = rel.replace('\\', "/");
        rel == "library/qimu-local.lock"
            || rel == "library/qimu.db-shm"
            || rel.starts_with("library/qimu-instances/")
    };
    let want: Vec<(String, u64)> = dir_manifest(old)
        .into_iter()
        .filter(|(rel, _)| !skip(rel))
        .collect();
    let got = dir_manifest(new);
    if want != got {
        return Err(format!(
            "核对不一致（源 {} 个文件，副本 {} 个文件）",
            want.len(),
            got.len()
        ));
    }
    // Library openability, apples-to-apples: when the standard
    // library travels with the root, the copy must probe to the
    // same counts as the source. A source that will not probe
    // (a crashed writer's hot journal) proves nothing either
    // way — the manifest above already vouches for its copy.
    // The copy is settled first (the same wal checkpoint a
    // library relocation performs), so the probe reads the
    // recovered state rather than refusing a hot copy.
    let old_lib = old.join("library");
    let new_lib = new.join("library");
    if old_lib.join("qimu.db").is_file() {
        if let Ok(conn) = rusqlite::Connection::open(new_lib.join("qimu.db")) {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        if let Some(src_counts) = crate::library_discovery::probe_library(&old_lib) {
            match crate::library_discovery::probe_library(&new_lib) {
                Some(c) if c == src_counts => {}
                _ => return Err("副本中的本地库无法打开或计数不一致".to_string()),
            }
        }
    }
    // Verified: rename the legacy home aside as a dated backup.
    let mut note = format!(
        "数据目录已从 {} 迁移到 {}（内容核对通过）",
        old.display(),
        new.display()
    );
    if dir_has_content(&old.join("server-data")) {
        note.push_str("；旧目录因含服务器数据而原地保留，未改名");
        return Ok(note);
    }
    let home_dir = old.parent().unwrap_or(old);
    let stamp = today_stamp();
    let mut backup = home_dir.join(format!(".qimu-backup-{stamp}"));
    let mut n = 2;
    while backup.exists() {
        backup = home_dir.join(format!(".qimu-backup-{stamp}-{n}"));
        n += 1;
    }
    match std::fs::rename(old, &backup) {
        Ok(()) => note.push_str(&format!("；旧目录已改名为备份 {}", backup.display())),
        Err(e) => note.push_str(&format!("；旧目录改名备份失败（{e}），原地保留")),
    }
    Ok(note)
}

/// The user-custom data root pointer (user ruling 2026-12-02:
/// a user-chosen root outranks every default — the D: drive
/// default governs only where a first install lands). The
/// pointer cannot live inside the root it governs:
/// client-settings.json and bootstrap.json are both root
/// residents, read only after the root is fixed. So it sits in
/// a small file of its own beside the legacy home —
/// `<home>/.qimu-data-root.json`, a path that is a pure formula
/// of HOME/USERPROFILE, readable before any resolution runs,
/// and untouched by the root migration (which renames only
/// `.qimu` itself, never its siblings).
fn custom_root_pointer_path() -> std::path::PathBuf {
    let legacy = legacy_qimu_home();
    match legacy.parent() {
        Some(home) => home.join(".qimu-data-root.json"),
        None => std::path::PathBuf::from(".qimu-data-root.json"),
    }
}

/// The registered custom data root, if any. A missing or
/// corrupt pointer file is not an error: it reads as "no
/// custom root" and the default resolution runs.
pub(super) fn custom_data_root() -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(custom_root_pointer_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let s = v.get("custom_root")?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(s))
    }
}

/// Register (`Some`) or clear (`None`) the custom data root.
/// Takes effect at the next launch — the running process keeps
/// the root it resolved at startup.
pub(super) fn set_custom_data_root(dir: Option<&std::path::Path>) -> Result<(), String> {
    let pointer = custom_root_pointer_path();
    match dir {
        Some(d) => {
            let body = serde_json::to_string_pretty(&json!({
                "custom_root": d.to_string_lossy(),
            }))
            .unwrap_or_default();
            craft_atomic::atomic_write(&pointer, body.as_bytes())
                .map_err(|e| format!("自定义数据根目录保存失败：{e}"))
        }
        None => match std::fs::remove_file(&pointer) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("自定义数据根目录清除失败：{e}")),
        },
    }
}

/// Can `dir` serve as a fresh root (create + write probe where
/// the platform probe exists)? Consulted only for a custom
/// root that would start empty — an established root is
/// adopted without probing, exactly like the D: root below.
fn custom_root_usable(dir: &std::path::Path) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        dir_writable_probe(dir)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::fs::create_dir_all(dir).is_ok()
    }
}

/// Adopt the user-custom root, when one is registered. The
/// default migration never moves a custom root away: an
/// established custom root (one holding data) is used as-is;
/// an empty one receives the data through the same verified
/// one-time migration the D: root uses, from whichever root
/// the default chain would have adopted (the data's current
/// home), and a failed move keeps the data's current root for
/// this launch and retries at the next. `None` means the
/// custom root is unusable (a file, nested inside another
/// root or containing it, or not creatable): the caller falls
/// through to the default resolution with the reason in
/// DATA_ROOT_NOTE — a bad pointer must never strand the data.
fn adopt_custom_root(
    legacy: &std::path::Path,
    custom: &std::path::Path,
) -> Option<std::path::PathBuf> {
    if custom == legacy {
        // Pinned to the legacy home itself (the user's way to
        // stay put): that IS the resolution.
        return Some(legacy.to_path_buf());
    }
    if dir_has_content(custom) {
        let _ = DATA_ROOT_NOTE.set(Some(format!(
            "数据目录：{}（用户自定义）",
            custom.display()
        )));
        return Some(custom.to_path_buf());
    }
    if custom.starts_with(legacy) || legacy.starts_with(custom) {
        let _ = DATA_ROOT_NOTE.set(Some(format!(
            "自定义数据目录 {} 与原目录 {} 互相嵌套，已忽略自定义设置，继续按默认规则解析",
            custom.display(),
            legacy.display()
        )));
        return None;
    }
    if custom.exists() && !custom.is_dir() {
        let _ = DATA_ROOT_NOTE.set(Some(format!(
            "自定义数据目录 {} 是一个文件，已忽略自定义设置，继续按默认规则解析",
            custom.display()
        )));
        return None;
    }
    // The custom root is empty: the data's current home is the
    // root the default chain would adopt — the D: root when it
    // holds data, else the legacy home when it does.
    let source = match preferred_data_root() {
        Some(d) if d != custom && dir_has_content(&d) => Some(d),
        _ if dir_has_content(legacy) => Some(legacy.to_path_buf()),
        _ => None,
    };
    match source {
        Some(src) => {
            if custom.starts_with(&src) || src.starts_with(custom) {
                let _ = DATA_ROOT_NOTE.set(Some(format!(
                    "自定义数据目录 {} 与当前数据目录 {} 互相嵌套，已忽略自定义设置，继续按默认规则解析",
                    custom.display(),
                    src.display()
                )));
                return None;
            }
            match migrate_data_root(&src, custom) {
                Ok(note) => {
                    eprintln!("[qimu] {note}");
                    let _ = DATA_ROOT_NOTE.set(Some(note));
                    Some(custom.to_path_buf())
                }
                Err(e) => {
                    if !src.exists() && dir_has_content(custom) {
                        // A concurrent launch completed the move.
                        return Some(custom.to_path_buf());
                    }
                    // Same failure contract as the D: move:
                    // drop the partial copy, keep the data's
                    // current root, retry at the next launch.
                    let _ = std::fs::remove_dir_all(custom);
                    let note = format!(
                        "数据目录迁移到自定义目录 {} 失败（{e}），本次继续使用当前目录 {}，数据未做任何改动",
                        custom.display(),
                        src.display()
                    );
                    eprintln!("[qimu] {note}");
                    let _ = DATA_ROOT_NOTE.set(Some(note));
                    Some(src)
                }
            }
        }
        None => {
            // Fresh install with a custom root: start there.
            if custom_root_usable(custom) {
                let _ = DATA_ROOT_NOTE.set(Some(format!(
                    "数据目录：{}（用户自定义，新根目录）",
                    custom.display()
                )));
                Some(custom.to_path_buf())
            } else {
                let _ = DATA_ROOT_NOTE.set(Some(format!(
                    "自定义数据目录 {} 无法创建或写入，已忽略自定义设置，继续按默认规则解析",
                    custom.display()
                )));
                None
            }
        }
    }
}

/// A one-line account of how the data root was resolved, when
/// there is something worth telling (a migration, a fallback).
/// Written to the startup log by `qimu_home` once the root is
/// fixed — the resolution itself cannot log through
/// `startup_log`, which reads the root it is resolving.
static DATA_ROOT_NOTE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

fn resolve_data_root() -> std::path::PathBuf {
    let legacy = legacy_qimu_home();
    // A user-custom root outranks every default (user ruling
    // 2026-12-02): it is consulted first, and the chain below
    // runs only when no custom root is registered or the
    // registered one is unusable.
    if let Some(custom) = custom_data_root() {
        if let Some(root) = adopt_custom_root(&legacy, &custom) {
            return root;
        }
    }
    let Some(new_root) = preferred_data_root() else {
        return legacy;
    };
    if new_root == legacy || dir_has_content(&new_root) {
        // An established new root (or no move at all): adopt
        // it; an existing root is never merged into.
        return new_root;
    }
    if !dir_has_content(&legacy) {
        // Fresh install: start on the new root directly.
        let _ = DATA_ROOT_NOTE.set(Some(format!(
            "数据目录：{}（新安装，默认根目录）",
            new_root.display()
        )));
        return new_root;
    }
    match migrate_data_root(&legacy, &new_root) {
        Ok(note) => {
            eprintln!("[qimu] {note}");
            let _ = DATA_ROOT_NOTE.set(Some(note));
            new_root
        }
        Err(e) => {
            // Another process may have completed the move
            // meanwhile (its rename took the legacy home away):
            // adopt the new root rather than "falling back" to
            // a home that no longer exists.
            if !legacy.exists() && dir_has_content(&new_root) {
                return new_root;
            }
            // Never strand the data: drop the partial copy and
            // keep using the legacy home; the next launch
            // retries the move.
            let _ = std::fs::remove_dir_all(&new_root);
            let note = format!(
                "数据目录迁移到 {} 失败（{e}），本次继续使用原目录 {}，数据未做任何改动",
                new_root.display(),
                legacy.display()
            );
            eprintln!("[qimu] {note}");
            let _ = DATA_ROOT_NOTE.set(Some(note));
            legacy
        }
    }
}

/// Local per-machine state lives under the data root: the saved
/// server connections (servers.json), small client settings
/// (client-settings.json), the bootstrap config, the standard
/// library directory, the logs and the temporary caches —
/// unless the user moves a piece (the library via the bootstrap
/// config, the offline cache via its own setting). The root
/// itself is resolved once per process, in this order (user
/// rulings 2026-12-02): a user-custom root registered in
/// settings (the pointer beside the legacy home, see
/// `custom_data_root`) wins over every default; otherwise, on
/// Windows, `D:\QimuData` when a D: drive exists (data does
/// not belong on the system disk — that default governs only
/// where a first install lands), with a one-time verified
/// migration of the legacy `~/.qimu` home; everywhere else —
/// and on Windows machines without a D: drive — it stays the
/// legacy home.
pub(super) fn qimu_home() -> std::path::PathBuf {
    static ROOT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let root = ROOT.get_or_init(resolve_data_root).clone();
    // Flush the resolution note into the startup log exactly
    // once (deferred: the log lives under the root itself).
    // The flag is swapped BEFORE logging: startup_log itself
    // calls qimu_home, and the swap keeps that re-entrant call
    // from logging (or deadlocking on a lock) a second time.
    static NOTE_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !NOTE_LOGGED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        if let Some(Some(note)) = DATA_ROOT_NOTE.get() {
            startup_log(note);
        }
    }
    root
}

pub(super) fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// The parsed client-settings.json, cached behind the
/// file's (mtime, len) stamp (perf batch 2026-12-12):
/// `client_settings` is read on the frame path (sidebar
/// width, dialog title size, wall seats, …), and the
/// uncached form paid a file read plus a full JSON parse
/// on every call. The stamp is one stat; the file is
/// re-read and re-parsed only when it actually moved —
/// our own saves (save_client_settings refreshes the
/// cache in place) and an external edit alike. A missing
/// file stamps as (None, 0) and reads as {} exactly as
/// before; its later appearance moves the stamp.
fn client_settings_cache(
) -> &'static std::sync::RwLock<Option<((Option<std::time::SystemTime>, u64), Value)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::RwLock<Option<((Option<std::time::SystemTime>, u64), Value)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

fn client_settings_stamp(path: &std::path::Path) -> (Option<std::time::SystemTime>, u64) {
    match std::fs::metadata(path) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    }
}

pub(super) fn client_settings() -> Value {
    // Audit2 X10 (light): a corrupt settings file used to degrade
    // to {} silently — every preference "forgotten" with no trace.
    // Behavior is unchanged ({} fallback), but the loss is logged.
    let path = qimu_home().join("client-settings.json");
    let stamp = client_settings_stamp(&path);
    if let Ok(cache) = client_settings_cache().read() {
        if let Some((cached_stamp, value)) = &*cache {
            if *cached_stamp == stamp {
                return value.clone();
            }
        }
    }
    let value = match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| {
            startup_log(&format!(
                "client-settings.json unreadable ({e}); defaults in use"
            ));
            json!({})
        }),
        Err(_) => json!({}),
    };
    if let Ok(mut cache) = client_settings_cache().write() {
        *cache = Some((stamp, value.clone()));
    }
    value
}

/// Merge `patch` keys into client-settings.json and write it back.
pub(super) fn save_client_settings(patch: Value) {
    let mut cur = client_settings();
    if let (Some(obj), Some(p)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if v.is_null() {
                obj.remove(k);
            } else {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("client-settings.json");
    let _ = craft_atomic::atomic_write(
        &path,
        serde_json::to_string_pretty(&cur)
            .unwrap_or_default()
            .as_bytes(),
    );
    // Keep the read cache on the value just written (perf
    // batch 2026-12-12), stamped by the file as it now
    // stands, so the next frame's reads hit the cache
    // instead of re-parsing our own save.
    if let Ok(mut cache) = client_settings_cache().write() {
        *cache = Some((client_settings_stamp(&path), cur));
    }
}

/// Probe that `dir` can serve as a cache root: create it, then write
/// and remove a scratch file (named per process, so two clients
/// probing the same fresh directory do not trip over each other).
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn dir_writable_probe(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".qimu-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"qimu") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Platform-preferred default cache root (user ruling 2026-11-24):
/// keep cache bulk off the system disk — Windows prefers the D:
/// drive, macOS a writable non-system volume. `None` keeps the
/// historic beside-the-executable default. Probed once per process
/// (see `platform_cache_resolved`): a volume (un)mounted mid-run does
/// not move a running client's cache, same as the exe-side default.
#[cfg(target_os = "windows")]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    let cand = std::path::PathBuf::from("D:\\Qimu\\cache");
    if std::path::Path::new("D:\\").is_dir() && dir_writable_probe(&cand) {
        Some(cand)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    let vols = std::fs::read_dir("/Volumes").ok()?;
    let mut best: Option<(u64, std::path::PathBuf)> = None;
    for entry in vols.flatten() {
        let vol = entry.path();
        if !vol.is_dir() {
            continue;
        }
        // The boot volume appears in /Volumes as a link to `/` (or a
        // folder canonicalizing to it) — never a candidate.
        if std::fs::canonicalize(&vol)
            .map(|c| c == std::path::Path::new("/"))
            .unwrap_or(false)
        {
            continue;
        }
        let cand = vol.join("Qimu").join("cache");
        if !dir_writable_probe(&cand) {
            continue;
        }
        // Among writable candidates the roomiest volume wins.
        let free = df_available_kb(&vol).unwrap_or(0);
        if best.as_ref().map(|(f, _)| free > *f).unwrap_or(true) {
            best = Some((free, cand));
        }
    }
    best.map(|(_, p)| p)
}

/// Available KiB on the volume holding `path`, via `df -k` (its
/// fourth column). `None` when df is missing or its output does not
/// parse — callers treat that as zero, never as an error.
#[cfg(target_os = "macos")]
pub(super) fn df_available_kb(path: &std::path::Path) -> Option<u64> {
    let out = std::process::Command::new("df")
        .arg("-k")
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    line.split_whitespace().nth(3)?.parse().ok()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    None
}

/// The platform default, resolved at most once per process.
pub(super) fn platform_cache_resolved() -> Option<std::path::PathBuf> {
    static PLATFORM_DEFAULT: std::sync::OnceLock<Option<std::path::PathBuf>> =
        std::sync::OnceLock::new();
    PLATFORM_DEFAULT.get_or_init(platform_cache_default).clone()
}

/// Offline cache (§3.17): adopted snapshots live in the cache directory
/// with a small JSON index — usable with no server at all. The directory
/// is a local setting: a user-configured path always wins; the default
/// prefers a platform location off the system disk (Windows: `D:\Qimu`,
/// macOS: a writable non-system volume) and otherwise falls back to a
/// `cache` folder beside the client executable (the install dir); the
/// user can move it in 设置.
pub(super) fn default_cache_dir() -> std::path::PathBuf {
    platform_cache_resolved().unwrap_or_else(|| exe_dir().join("cache"))
}

pub(super) fn legacy_cache_dir() -> std::path::PathBuf {
    qimu_home().join("cache")
}

pub(super) fn cache_dir() -> std::path::PathBuf {
    client_settings()
        .get("cache_dir")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(default_cache_dir)
}


pub(super) fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Relative (path, size) listing used to verify a directory copy.
pub(super) fn dir_manifest(root: &std::path::Path) -> Vec<(String, u64)> {
    fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, u64)>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else if let Ok(m) = e.metadata() {
                    let rel = p
                        .strip_prefix(base)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .into_owned();
                    out.push((rel, m.len()));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// One-time move of the pre-config era cache (~/.qimu/cache) to the new
/// default location (beside the executable). Only when the user has not
/// configured a path themselves. If the copy cannot be verified, the old
/// directory is kept and pinned as the configured path — nothing is lost.
pub(super) fn migrate_cache_dir_once() {
    if client_settings()
        .get("cache_dir")
        .and_then(|v| v.as_str())
        .is_some()
    {
        return;
    }
    let legacy = legacy_cache_dir();
    let target = default_cache_dir();
    if legacy == target || !legacy.is_dir() {
        return;
    }
    let has_content = std::fs::read_dir(&legacy)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    if !has_content || target.join("index.json").exists() {
        return;
    }
    let copied = copy_dir_recursive(&legacy, &target)
        .map(|_| dir_manifest(&legacy) == dir_manifest(&target))
        .unwrap_or(false);
    if copied {
        let _ = std::fs::remove_dir_all(&legacy);
    } else {
        save_client_settings(json!({ "cache_dir": legacy.to_string_lossy() }));
    }
}

pub(super) fn load_cache_index() -> Vec<Value> {
    // Audit2 X10 (light): same treatment as client_settings — a
    // corrupt cache index still falls back to empty, but not
    // silently (the encrypted files it orphaned are the symptom
    // the user would otherwise report as "cache vanished").
    let path = cache_dir().join("index.json");
    match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str::<Value>(&t)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_else(|| {
                startup_log("cache index.json unreadable; starting with an empty cache index");
                Vec::new()
            }),
        Err(_) => Vec::new(),
    }
}

/// Fingerprint of a showroom item's pinned formal version: its
/// pinned commit plus the ordered version ids its entries
/// resolve to. A cached bundle records the fingerprint of the
/// formal version it captured; when a fresh live list shows a
/// different one, the bundle no longer matches the formal
/// version (pin audit N3). FNV-1a 64 — a change detector, not a
/// security digest: it only has to notice a re-pin, never to
/// resist forgery.
pub(super) fn pin_fingerprint(commit_id: &str, version_ids: &[String]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(commit_id.as_bytes());
    mix(&[0xff]);
    for id in version_ids {
        mix(id.as_bytes());
        mix(&[0xfe]);
    }
    format!("{h:016x}")
}



/// Plaza folder assignments (user ruling 2026-11-25, option (a)):
/// a showroom item carries its OWN folder home in the plaza
/// sidebar's "showroom"-scope folder tree — the wall filters by
/// the item's assignment, never by its source index's folder
/// (the two id spaces are disjoint since sidebar isolation, so
/// the old filter could only ever produce an empty wall).
///
/// The assignment is a client-side mapping, persisted in
/// client-settings.json under `plaza_item_folders` as
/// { item_id: folder_id }: the server's showroom record has no
/// folder field (see the report's server-gap note), and the
/// plaza folders themselves are this client's organizational
/// view, so the mapping lives and dies with the client. Keying
/// by item id keeps the assignment across live-list replacement
/// and lets offline cache-backfilled items carry one too.
pub(super) fn load_plaza_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["plaza_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The local decks' library-folder assignments, persisted in
/// client-settings.json under `library_item_folders` as
/// { deck_id: folder_id } — the plaza map's shape, one scope
/// over (move-to-folder, user ruling 2026-12-02). A local deck
/// homes in no folder column: its showroom row's folder_id
/// names a "showroom"-scope folder (core validates it so, and
/// the publish dialog spends it), never one of the library
/// tree's folders — scope trees are isolated — so the library
/// filing is a client-side mapping, like the plaza local
/// assignment the plaza wall falls back to.
pub(super) fn load_library_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["library_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The server showroom items this client has deleted through
/// the local-copy path (org-copy line, user ruling 2026-12-02):
/// the delete landed on a materialized local copy, and this
/// shadow set — persisted in client-settings.json under
/// `org_shadowed_items` as an array of item ids — keeps the
/// server original from resurfacing on the wall when a later
/// refresh re-fetches it. The original itself is never touched
/// on the server; restoring the copy from the trash does not
/// lift the shadow (the restored copy is an independent local
/// deck from then on).
pub(super) fn load_org_shadowed() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Some(arr) = client_settings()["org_shadowed_items"].as_array() {
        for v in arr {
            if let Some(id) = v.as_str() {
                if !id.is_empty() {
                    out.insert(id.to_string());
                }
            }
        }
    }
    out
}

/// The sidebar folder trees' collapsed folders (folder
/// collapse, our own addition — the prototype tree renders
/// fully expanded at all times; user ruling 2026-12-02):
/// persisted in client-settings.json under
/// `folder_collapsed_items` as an array of folder ids,
/// loaded as a set. An id in the set hides that folder's
/// whole subtree in every scope tree; folder ids are
/// globally unique across scopes, so one flat set serves
/// all five trees without per-scope keys.
pub(super) fn load_folder_collapsed() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Some(arr) = client_settings()["folder_collapsed_items"].as_array() {
        for v in arr {
            if let Some(id) = v.as_str() {
                if !id.is_empty() {
                    out.insert(id.to_string());
                }
            }
        }
    }
    out
}

pub(super) fn save_folder_collapsed(set: &std::collections::HashSet<String>) {
    let arr: Vec<Value> = set
        .iter()
        .map(|id| Value::String(id.clone()))
        .collect();
    save_client_settings(json!({ "folder_collapsed_items": arr }));
}

/// The left fixed sidebar's width (sidebar resize, user
/// ruling 2026-12-02): persisted in client-settings.json
/// under `sidebar_width` as a plain number — one width for
/// every page's panel, in the same settings family as
/// `folder_collapsed_items` above. A missing or unreadable
/// value falls back to the default; a stored value is
/// clamped to the drag limits, so a hand-edited settings
/// file cannot strand the panel at an unusable width.
pub(super) fn load_sidebar_width() -> f32 {
    match client_settings()["sidebar_width"].as_f64() {
        Some(w) => (w as f32).clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX),
        None => SIDEBAR_WIDTH_DEFAULT,
    }
}

pub(super) fn save_sidebar_width(width: f32) {
    save_client_settings(json!({ "sidebar_width": width }));
}

/// The dialog title size (user ruling 2026-12-07 08:53:
/// the dialog title standard is a fixed 18, and the size
/// also becomes adjustable in settings): persisted in
/// client-settings.json under `dialog_title_size` as a
/// plain number, in the same settings family as
/// `sidebar_width` above. A missing or unreadable value
/// falls back to the standard 18 (the title kit's
/// TITLE_PAGE_SIZE); a stored value is clamped to
/// DIALOG_TITLE_SIZE_MIN..=DIALOG_TITLE_SIZE_MAX, so a
/// hand-edited settings file cannot strand dialog titles
/// at an unusable size. Only dialog titles read this
/// (widgets::dialog_title_text); content-page titles keep
/// the fixed 18 (widgets::title_text).
pub(super) const DIALOG_TITLE_SIZE_MIN: f32 = 12.0;
pub(super) const DIALOG_TITLE_SIZE_MAX: f32 = 28.0;
/// The dialog title size default (tail line T8,
/// 2026-12-19: the long-pending 18-vs-19 call settles on
/// 18 — the title kit's page-title caliber, so a dialog
/// title and a content-page title stand at one size until
/// the user adjusts the setting away from it).
pub(super) const DIALOG_TITLE_SIZE_DEFAULT: f32 = TITLE_PAGE_SIZE;

pub(super) fn load_dialog_title_size() -> f32 {
    match client_settings()["dialog_title_size"].as_f64() {
        Some(v) => (v as f32).clamp(DIALOG_TITLE_SIZE_MIN, DIALOG_TITLE_SIZE_MAX),
        None => DIALOG_TITLE_SIZE_DEFAULT,
    }
}

pub(super) fn save_dialog_title_size(size: f32) {
    let size = size.clamp(DIALOG_TITLE_SIZE_MIN, DIALOG_TITLE_SIZE_MAX);
    save_client_settings(json!({ "dialog_title_size": size }));
}

/// The #105 light's language-rail collapse state (user
/// ruling 2026-12-03): persisted in client-settings.json
/// under `light_rail_collapsed` as a plain bool, in the
/// same settings family as `sidebar_width` above. Absent
/// or unreadable means expanded — the rail only stays
/// folded when a stored true says the user folded it.
/// The live value rides on App (see
/// `light_rail_collapsed` in main.rs).
pub(super) fn load_light_rail_collapsed() -> bool {
    client_settings()["light_rail_collapsed"]
        .as_bool()
        .unwrap_or(false)
}

pub(super) fn save_light_rail_collapsed(collapsed: bool) {
    save_client_settings(json!({ "light_rail_collapsed": collapsed }));
}

/// The #105 light's notes-pane split (user ruling
/// 2026-12-03): an invisible drag band in the seam
/// between the stage and the notes box resizes the
/// box, and dragging it shut closes the pane. The
/// open height persists in client-settings.json under
/// `light_note_h` as a plain number — clamped to
/// LIGHT_NOTE_H_MIN..=LIGHT_NOTE_H_LOAD_MAX on load so
/// a hand-edited settings file cannot strand the pane;
/// the live drag additionally caps it at
/// LIGHT_NOTE_H_MAX_RATIO of the stage column's
/// height. The closed flag persists under
/// `light_note_closed` as a plain bool; absent values
/// mean the default height, pane open. The live values
/// ride on App (see `light_note_h` / `light_note_closed`
/// in main.rs).
pub(super) const LIGHT_NOTE_H_DEFAULT: f32 = 132.0;
pub(super) const LIGHT_NOTE_H_MIN: f32 = 60.0;
pub(super) const LIGHT_NOTE_H_LOAD_MAX: f32 = 1200.0;
pub(super) const LIGHT_NOTE_H_MAX_RATIO: f32 = 0.6;
/// A drag that would take the open height below this
/// closes the pane instead of clamping (half the
/// minimum open height).
pub(super) const LIGHT_NOTE_CLOSE_UNDER: f32 = 30.0;
/// The split band's hit height while the pane is
/// open, and the slim hit edge left in the same slot
/// while it is closed (an upward drag there reopens).
pub(super) const LIGHT_NOTE_SPLIT_H: f32 = 8.0;
pub(super) const LIGHT_NOTE_EDGE_H: f32 = 10.0;

pub(super) fn load_light_note_h() -> f32 {
    match client_settings()["light_note_h"].as_f64() {
        Some(h) => (h as f32).clamp(LIGHT_NOTE_H_MIN, LIGHT_NOTE_H_LOAD_MAX),
        None => LIGHT_NOTE_H_DEFAULT,
    }
}

pub(super) fn save_light_note_h(h: f32) {
    save_client_settings(json!({ "light_note_h": h }));
}

pub(super) fn load_light_note_closed() -> bool {
    client_settings()["light_note_closed"]
        .as_bool()
        .unwrap_or(false)
}

pub(super) fn save_light_note_closed(closed: bool) {
    save_client_settings(json!({ "light_note_closed": closed }));
}


pub(super) fn load_cache_auto() -> bool {
    client_settings()["auto_cache"].as_bool().unwrap_or(false)
}

pub(super) fn load_my_contacts() -> Vec<String> {
    client_settings()["my_contacts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The inbox shares' folder assignments, persisted in
/// client-settings.json under `inbox_item_folders` as
/// { item_id: folder_id } — the library decks' assignment
/// map's shape, one scope over (move-to-folder, user ruling
/// 2026-12-02). A share record homes in no folder model at
/// all — no column, no core backfill carries inbox-scope
/// folders — so the filing is a client-side mapping, like
/// the plaza local assignment and the library decks' map.
/// Keying by item_id matches the inbox wall's own identity
/// space (the id its selection lives in), so the assignment
/// survives inbox-list replacement.
pub(super) fn load_inbox_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["inbox_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The merged 全部 showroom wall's manual seat order,
/// persisted in client-settings.json under `all_wall_seats`
/// as an array of selection ids (the merged wall's own id
/// space: `sr_entry_sel_id`) — the load_my_contacts array
/// shape, carrying an order instead of a set (the #10
/// in-wall drag reorder, user ruling 2026-12-02). The order
/// is this client's view state only: it is never written
/// into any deck record, so a server deck's seat needs no
/// materialized copy and no server round-trip — the same
/// reason the inbox filing above can live in a client map.
pub(super) fn load_all_wall_seats() -> Vec<String> {
    client_settings()["all_wall_seats"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The restored 全部 showroom wall's manual seat order
/// (user ruling 2026-12-04 restoring the zone): the
/// load_all_wall_seats shape on its own key
/// (`uni_wall_seats`). The list starts empty — the org
/// wall inherited the old `all_wall_seats` list at the
/// convergence and its drags have rewritten it since,
/// so the restored wall's order is its own from its
/// first drop on.
pub(super) fn load_uni_wall_seats() -> Vec<String> {
    client_settings()["uni_wall_seats"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Persist the cache index. Returns false when the write failed
/// (audit2 E-M4: callers used to report "已缓存" unconditionally —
/// the entry then vanished on restart and its encrypted file
/// became an orphan).
pub(super) fn save_cache_index(entries: &[Value]) -> bool {
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    craft_atomic::atomic_write(
        &dir.join("index.json"),
        serde_json::to_string_pretty(&json!(entries))
            .unwrap_or_default()
            .as_bytes(),
    )
    .is_ok()
}
