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

fn copy_offline(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_str(), Some("initial-admin.txt" | "qimu-server.lock" | "qimu.db-shm" | "thumbs" | "startup-error.txt")) {
            continue;
        }
        let kind = entry.file_type()?;
        let target = to.join(name);
        if kind.is_dir() {
            fs::create_dir(&target)?;
            copy_offline(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        } else {
            return Err(std::io::Error::other("数据目录含链接或特殊文件，无法安全备份"));
        }
    }
    Ok(())
}

fn build() -> String {
    format!("{}-{}", env!("CARGO_PKG_VERSION"), option_env!("QIMU_BUILD_ID").unwrap_or("dev"))
}

// The server lock is held and SQLite has not yet opened the database.
// Preserve the WAL and original schema together before any migrations.
pub(crate) fn before_open(data: &Path) -> Result<(), String> {
    if !data.join("qimu.db").exists() ||
        fs::read_to_string(data.join(".server-build")).ok().as_deref() == Some(build().as_str()) {
        return Ok(());
    }
    let final_dir = backup_root(data)?.join(format!("pre-upgrade-{}-{}",
        qimu_core::auth::now_ms(), qimu_core::auth::new_id("snapshot")));
    let partial = final_dir.with_extension("partial");
    fs::create_dir(&partial).map_err(|e| e.to_string())?;
    copy_offline(data, &partial).map_err(|e| e.to_string())?;
    fs::rename(partial, &final_dir).map_err(|e| e.to_string())?;
    println!("升级前本地数据快照已保存到 {}", final_dir.display());
    Ok(())
}

pub(crate) fn record_version(data: &Path) -> Result<(), String> {
    fs::write(data.join(".server-build"), build()).map_err(|e| e.to_string())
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

pub(crate) fn initialize(store: &Store, data: &Path, standalone: bool) -> Result<(), String> {
    let path = data.join("initial-admin.txt");
    if store.user_count()? == 0 {
        let configured = std::env::var("QIMU_ADMIN_PASSWORD").ok().filter(|s| !s.trim().is_empty());
        let password = configured.clone().unwrap_or_else(qimu_core::auth::new_link_token);
        if configured.is_none() && !standalone {
            initial_secret(&path, &password)?;
        }
        if let Err(e) = store.ensure_seed(&password) {
            if configured.is_none() && !standalone { let _ = fs::remove_file(&path); }
            return Err(e);
        }
    }
    if !standalone && path.is_file() {
        let admin = store.user_by_username("admin")?;
        store.set_must_change_password(&admin.id, true)?;
        println!("管理员 admin 的一次性口令保存在 {}，首次登录后必须修改。", path.display());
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
