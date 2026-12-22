use qimu_core::store::Store;
use std::{fs, io::Write, path::{Path, PathBuf}};

pub(crate) fn backup_root(data: &Path) -> Result<PathBuf, String> {
    let root = data.canonicalize().map_err(|e| e.to_string())?;
    let dir = match std::env::var_os("QIMU_BACKUP_DIR") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => root.with_file_name(format!("{}-backups",
            root.file_name().ok_or("数据目录不能是磁盘根目录")?.to_string_lossy())),
    };
    if !dir.is_absolute() { return Err("QIMU_BACKUP_DIR 须为绝对路径".into()); }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    if dir.starts_with(root) { return Err("请选择数据目录之外的备份位置".into()); }
    Ok(dir)
}

/// Snapshot exclusions apply at the data-directory top level only:
/// a nested file that happens to share one of these names is user
/// content and must be copied. Old in-directory manual backups
/// (`backups/`) and migration snapshots (`qimu.db.bak-*`) are also
/// excluded so an upgrade snapshot does not re-copy every historical
/// backup.
fn top_level_excluded(name: &str) -> bool {
    matches!(name, "initial-admin.txt" | "initial-admin.pending" | "qimu-server.lock"
        | ".qimu-library.lock" | ".qimu-gc.lock" | ".upgrade-pending"
        | "qimu.db-shm" | "thumbs" | "startup-error.txt" | "backups")
        || name.starts_with("qimu.db.bak-")
}

fn copy_offline(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if top && name.to_str().is_some_and(top_level_excluded) {
            continue;
        }
        let kind = entry.file_type()?;
        let target = to.join(&name);
        if kind.is_dir() {
            fs::create_dir(&target)?;
            copy_offline(&entry.path(), &target, false)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        } else {
            return Err(std::io::Error::other(format!(
                "数据目录含链接或特殊文件，无法安全备份：{}", entry.path().display())));
        }
    }
    Ok(())
}

/// Snapshot directory prefix carrying the build identity, so a retry
/// of the same build can recognise (and reuse) its completed
/// snapshot instead of copying the whole data directory again.
fn snapshot_prefix(build_id: &str) -> String {
    let safe: String = build_id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .collect();
    // Double-dash terminator: one build id being a prefix of another
    // ("abc" vs "abc-def") must not match the other's snapshots.
    format!("pre-upgrade-{safe}--")
}

fn build() -> String {
    format!("{}-{}", env!("CARGO_PKG_VERSION"), option_env!("QIMU_BUILD_ID").unwrap_or("dev"))
}

// The server lock is held and SQLite has not yet opened the database.
// Preserve the WAL and original schema together before any migrations.
pub(crate) fn before_open(data: &Path) -> Result<(), String> {
    if !data.join("qimu.db").try_exists().map_err(|e| e.to_string())? ||
        fs::read_to_string(data.join(".server-build")).ok().as_deref() == Some(build().as_str()) {
        return Ok(());
    }
    let root = backup_root(data)?;
    let prefix = snapshot_prefix(&build());
    // Multiple libraries may share a backup root. Only a marker in this
    // library can identify a retry. Do not remove other jobs' partial copies.
    let _guard = Store::begin_library_maintenance(data)?;
    let pending = data.join(".upgrade-pending");
    if let Ok(name) = fs::read_to_string(&pending) {
        if name.starts_with(&prefix)
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
            && !name.ends_with(".partial")
            && root.join(&name).join("qimu.db").is_file()
        {
            println!("复用本库本次升级前快照：{}", root.join(name).display());
            return Ok(());
        }
    }
    let final_dir = root.join(format!("{prefix}{}-{}",
        qimu_core::auth::now_ms(), qimu_core::auth::new_id("snapshot")));
    let partial = PathBuf::from(format!("{}.partial", final_dir.display()));
    fs::create_dir(&partial).map_err(|e| e.to_string())?;
    let attempt = copy_offline(data, &partial, true).map_err(|e| e.to_string())
        .and_then(|()| fs::rename(&partial, &final_dir).map_err(|e| e.to_string()));
    if let Err(e) = attempt {
        if let Err(clean) = fs::remove_dir_all(&partial) {
            eprintln!("清理失败快照 {} 失败：{clean}", partial.display());
        }
        return Err(e);
    }
    let name = final_dir.file_name().and_then(|n| n.to_str()).ok_or("升级快照目录名无效")?;
    fs::write(pending, name).map_err(|e| format!("登记升级快照失败：{e}"))?;
    println!("升级前本地数据快照已保存到 {}", final_dir.display());
    Ok(())
}

pub(crate) fn record_version(data: &Path) -> Result<(), String> {
    // Record the version first, then clear the snapshot marker.
    // The old order could delete the marker and then fail writing
    // the version: the next start saw a version mismatch with no
    // marker and snapshotted the already-migrated database as if
    // it were the pre-upgrade state, orphaning the real snapshot.
    // In this order a failed version write leaves the marker (and
    // snapshot reuse) intact, and a failed marker removal leaves
    // a stale marker that before_open ignores by prefix on the
    // next upgrade — so that failure only warns instead of
    // killing an already-listening server.
    fs::write(data.join(".server-build"), build()).map_err(|e| e.to_string())?;
    match fs::remove_file(data.join(".upgrade-pending")) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("警告：清除升级快照标记失败（下次升级将自动覆盖）：{e}"),
    }
    Ok(())
}

fn initial_secret(path: &Path, password: &str) -> Result<(), String> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| format!("无法创建一次性口令文件 {}：{e}", path.display()))?;
    let write = (|| -> Result<(), String> {
    #[cfg(windows)] {
        use std::process::Command;
        let sys = PathBuf::from(std::env::var_os("SystemRoot").ok_or("找不到系统目录")?).join("System32");
        let user = Command::new(sys.join("whoami.exe")).args(["/user", "/fo", "csv", "/nh"])
            .output().map_err(|e| e.to_string())?;
        let output = String::from_utf8_lossy(&user.stdout);
        let sid = output.trim().rsplit(',').next().unwrap_or("").trim_matches('"');
        if !sid.starts_with("S-1-") { return Err("无法识别当前 Windows 用户".into()); }
        let status = Command::new(sys.join("icacls.exe")).arg(path)
            .args(["/inheritance:r", "/grant:r", "*S-1-5-32-544:F", "*S-1-5-18:F"])
            .arg(format!("*{sid}:F")).status().map_err(|e| e.to_string())?;
        if !status.success() { return Err("无法限制初始口令文件的访问权限".into()); }
    }
    writeln!(file, "{password}").and_then(|_| file.sync_all()).map_err(|e| e.to_string())
    })();
    drop(file);
    if write.is_err() { let _ = fs::remove_file(path); }
    write
}

#[derive(Debug, PartialEq, Eq)]
enum ResidualAction { SetMustChange, DeleteStale, KeepAndWarn }

/// What a leftover `initial-admin.txt` means on a non-standalone
/// start. The file alone no longer forces a password change on every
/// start: only a just-seeded random password, an admin already
/// flagged must-change (awaiting first login), or a standalone seed
/// awaiting its first non-standalone login (`pending_marker`) keep
/// the flag. An admin who already changed the password
/// (must-change=false, no marker) makes the file stale residue to
/// delete. A missing admin is a warning, never a startup failure.
fn residual_action(seeded_random: bool, admin_must_change: Option<bool>, pending_marker: bool) -> ResidualAction {
    match admin_must_change {
        None => ResidualAction::KeepAndWarn,
        Some(_) if seeded_random => ResidualAction::SetMustChange,
        Some(true) => ResidualAction::SetMustChange,
        Some(false) if pending_marker => ResidualAction::SetMustChange,
        Some(false) => ResidualAction::DeleteStale,
    }
}

pub(crate) fn initialize(store: &Store, data: &Path, standalone: bool) -> Result<(), String> {
    let path = data.join("initial-admin.txt");
    // Secret-free marker written when standalone seeds the random
    // password: must-change is not set in standalone, so without it
    // a later non-standalone start could not tell "standalone seed
    // awaiting first login" (keep the file, force change) from
    // "password already changed" (delete the stale file) — and
    // deleting it would lock admin out with an unknown password.
    let marker = data.join("initial-admin.pending");
    let mut seeded_random = false;
    if store.user_count()? == 0 {
        let configured = std::env::var("QIMU_ADMIN_PASSWORD").ok().filter(|s| !s.trim().is_empty());
        let mut created_file = false;
        let password = match configured.clone() {
            Some(pw) => pw,
            None if path.is_file() => {
                // A previous start wrote the file but died before
                // seeding (or the database was deleted to
                // re-initialise): reuse the password in the file
                // instead of failing on create_new AlreadyExists.
                let existing = fs::read_to_string(&path)
                    .map_err(|e| format!("无法读取一次性口令文件 {}：{e}", path.display()))?;
                let pw = existing.trim().to_owned();
                if pw.is_empty() {
                    return Err(format!(
                        "一次性口令文件 {} 为空，无法种子管理员；请删除该文件后重试", path.display()));
                }
                seeded_random = true;
                pw
            }
            None => {
                let pw = qimu_core::auth::new_link_token();
                // Standalone writes the file too: turning standalone
                // off later must not strand admin behind a random
                // password nobody ever saw. Must-change is still
                // only set in non-standalone mode (below / marker).
                initial_secret(&path, &pw)?;
                created_file = true;
                seeded_random = true;
                pw
            }
        };
        if let Err(e) = store.ensure_seed(&password) {
            if created_file { let _ = fs::remove_file(&path); }
            return Err(e);
        }
        if configured.is_some() {
            // Env-configured seed: any leftover file/marker does not
            // hold the real password; clear it so it cannot mislead
            // or re-force a change on later starts.
            let _ = fs::remove_file(&marker);
            if let Err(e) = fs::remove_file(&path) {
                if path.is_file() {
                    eprintln!("清理陈旧一次性口令文件 {} 失败：{e}", path.display());
                }
            }
        } else if standalone {
            fs::write(&marker, "pending\n").map_err(|e| format!(
                "无法写入待首登标记 {}：{e}；请先读取 {} 中的口令再关闭单机模式",
                marker.display(), path.display()))?;
        }
    }
    if standalone {
        if !path.is_file() { let _ = fs::remove_file(&marker); }
        return Ok(());
    }
    if !path.is_file() {
        let _ = fs::remove_file(&marker);
        return Ok(());
    }
    let admin = store.user_by_username("admin");
    let action = residual_action(seeded_random,
        admin.as_ref().ok().map(|a| a.must_change_password), marker.is_file());
    match action {
        ResidualAction::KeepAndWarn => {
            let e = admin.err().map(|e| e.to_string()).unwrap_or_default();
            eprintln!("警告：一次性口令文件 {} 存在但查不到 admin（{e}），保留文件、不强制改密",
                path.display());
        }
        ResidualAction::SetMustChange => {
            let admin = admin.expect("residual_action 已确认 admin 存在");
            store.set_must_change_password(&admin.id, true)?;
            let _ = fs::remove_file(&marker);
            println!("管理员 admin 的一次性口令保存在 {}，首次登录后必须修改。", path.display());
        }
        ResidualAction::DeleteStale => {
            // Password already changed: the file is stale residue.
            // Delete it without re-setting must-change, so a failed
            // delete cannot loop "change -> restart -> change".
            let _ = fs::remove_file(&marker);
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("清理陈旧一次性口令文件 {} 失败：{e}（不强制改密）", path.display());
            }
        }
    }
    Ok(())
}

pub(crate) async fn termination() {
    #[cfg(windows)]
    if crate::windows_service::active() {
        crate::windows_service::STOP.notified().await;
        return;
    }
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = term.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_exclusions() {
        assert!(top_level_excluded("backups"));
        assert!(top_level_excluded("qimu.db.bak-20261220"));
        assert!(top_level_excluded("initial-admin.txt"));
        assert!(top_level_excluded("initial-admin.pending"));
        assert!(!top_level_excluded("qimu.db"));
        assert!(!top_level_excluded("files"));
    }

    #[test]
    fn snapshot_prefix_carries_sanitized_build() {
        assert_eq!(snapshot_prefix("0.1.0-abc"), "pre-upgrade-0.1.0-abc--");
        assert_eq!(snapshot_prefix("0.1.0-a/b c"), "pre-upgrade-0.1.0-a-b-c--");
    }

    #[test]
    fn residual_actions() {
        // Just seeded / awaiting first login / standalone pending.
        assert_eq!(residual_action(true, Some(false), false), ResidualAction::SetMustChange);
        assert_eq!(residual_action(false, Some(true), false), ResidualAction::SetMustChange);
        assert_eq!(residual_action(false, Some(false), true), ResidualAction::SetMustChange);
        // Already changed: stale file, do not re-force.
        assert_eq!(residual_action(false, Some(false), false), ResidualAction::DeleteStale);
        // Admin missing: warn and keep, never fatal.
        assert_eq!(residual_action(false, None, false), ResidualAction::KeepAndWarn);
        assert_eq!(residual_action(true, None, true), ResidualAction::KeepAndWarn);
    }

    #[test]
    fn copy_offline_excludes_only_top_level() {
        let base = std::env::temp_dir().join(format!(
            "qimu-release-test-{}-{}", std::process::id(), qimu_core::auth::now_ms()));
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("backups")).unwrap();
        fs::create_dir_all(src.join("files").join("backups")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("backups").join("old.txt"), "old").unwrap();
        fs::write(src.join("qimu.db.bak-1"), "bak").unwrap();
        fs::write(src.join("qimu.db"), "db").unwrap();
        fs::write(src.join("files").join("backups").join("nested.txt"), "nested").unwrap();
        fs::write(src.join("files").join("initial-admin.txt"), "nested").unwrap();
        copy_offline(&src, &dst, true).unwrap();
        assert!(!dst.join("backups").exists());
        assert!(!dst.join("qimu.db.bak-1").exists());
        assert!(dst.join("qimu.db").is_file());
        assert!(dst.join("files").join("backups").join("nested.txt").is_file());
        assert!(dst.join("files").join("initial-admin.txt").is_file());
        let _ = fs::remove_dir_all(&base);
    }
}
