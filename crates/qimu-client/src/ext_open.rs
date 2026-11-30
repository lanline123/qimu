//! External-open support: cache-file read-back validation,
//! installed-app detection (PowerPoint / WPS / DeckCraft) and
//! the present-engine preference.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// Smallest plausible size for a real assembled deck, in
/// bytes: the assembler's output always carries the source
/// package's theme and master parts (many KB), so anything
/// under this floor is an empty shell, not a deck.
pub(super) const EXT_OPEN_MIN_BYTES: u64 = 1024;

/// Read-back validation for the external-open cache file
/// (user ruling 2026-11-30): the file must sit at a
/// plausible size, parse as a PPTX package and contain at
/// least one slide. Returns the slide count on success.
pub(super) fn ext_open_validate(path: &std::path::Path) -> Result<usize, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("回读校验失败：读取文件信息失败：{e}"))?
        .len();
    if len < EXT_OPEN_MIN_BYTES {
        return Err(format!(
            "回读校验失败：文件只有 {len} 字节，不是完整的演示文件"
        ));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("回读校验失败：回读文件失败：{e}"))?;
    let pkg = qimu_core::pptx::Package::load(&bytes)
        .map_err(|e| format!("回读校验失败：文件结构不可读：{e}"))?;
    let count = qimu_core::pptx::slides(&pkg)
        .map(|v| v.len())
        .map_err(|e| format!("回读校验失败：读取页数失败：{e}"))?;
    if count == 0 {
        return Err("回读校验失败：文件中没有幻灯片".to_string());
    }
    Ok(count)
}

/// Which of the bottom bar's external-open applications
/// （用 PowerPoint / WPS / DeckCraft 打开, user ruling
/// 2026-11-30) this machine has. Probed ONCE at startup
/// (`detect_ext_apps`) and cached on the App for the whole
/// session: the deck bar reads the cache every frame and
/// never re-probes — the probes are cheap, but a frame loop
/// is not their place. A `None` path greys the button with
/// a 未检测到 reason; the launch handlers re-check the
/// cache and report rather than fail silently.
#[derive(Clone)]
pub(super) struct ExtAppPresence {
    pub(super) powerpoint: Option<std::path::PathBuf>,
    pub(super) wps: Option<std::path::PathBuf>,
    pub(super) deckcraft: Option<std::path::PathBuf>,
}

pub(super) fn detect_ext_apps() -> ExtAppPresence {
    ExtAppPresence {
        powerpoint: powerpoint_app_path(),
        wps: wps_app_path(),
        deckcraft: deckcraft_app_path(),
    }
}

/// The `(Default)` value of an App Paths registry key, read
/// through reg.exe — the one registry read this client
/// needs, kept std-only (no new dependency for a startup
/// probe). Any failure (no reg.exe, key absent, unparsable
/// output) is simply "not found there": the file probes
/// behind this one still get their turn.
#[cfg(windows)]
pub(super) fn app_paths_value(exe: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::process::CommandExt;
    for hive in ["HKLM", "HKCU"] {
        let key =
            format!("{hive}\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}");
        let Ok(out) = std::process::Command::new("reg")
            .args(["query", key.as_str(), "/ve"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some((_, path)) = line.split_once("REG_SZ") {
                let path = std::path::PathBuf::from(path.trim().trim_matches('"'));
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub(super) fn app_paths_value(_exe: &str) -> Option<std::path::PathBuf> {
    None
}

/// An executable by bare name on PATH (the tail probe of
/// the three locators below, mirroring the PATH leg of
/// deckcraft_app_path).
pub(super) fn exe_on_path(name: &str) -> Option<std::path::PathBuf> {
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Locate Microsoft PowerPoint (external-open group,
/// ruling 2026-11-30): the App Paths registry value first
/// (the canonical install record), then the standard
/// Office install layouts under Program Files (the
/// ClickToRun root\Office16 tree and the MSI OfficeNN
/// folders), then PATH. Only an existing POWERPNT.EXE
/// counts — the same discipline deckcraft_app_path
/// applies to its env var.
pub(super) fn powerpoint_app_path() -> Option<std::path::PathBuf> {
    if let Some(p) = app_paths_value("POWERPNT.EXE") {
        return Some(p);
    }
    const LAYOUTS: &[&[&str]] = &[
        &["root", "Office16"],
        &["Office16"],
        &["root", "Office15"],
        &["Office15"],
        &["Office14"],
    ];
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        let Ok(pf) = std::env::var(var) else {
            continue;
        };
        if pf.is_empty() {
            continue;
        }
        let root = std::path::PathBuf::from(pf).join("Microsoft Office");
        for layout in LAYOUTS {
            let mut p = root.clone();
            for seg in *layout {
                p.push(seg);
            }
            p.push("POWERPNT.EXE");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    exe_on_path("POWERPNT.EXE")
}

/// Locate WPS 演示 (external-open group, ruling
/// 2026-11-30): the App Paths registry value for wpp.exe,
/// then the Kingsoft install trees — WPS installs per-user
/// under LocalAppData\Kingsoft\WPS Office\<version>
/// \office6 (the version folder's name varies, so the
/// tree is scanned one level), with the machine-wide
/// Program Files trees behind it — then PATH. Only an
/// existing wpp.exe counts.
pub(super) fn wps_app_path() -> Option<std::path::PathBuf> {
    if let Some(p) = app_paths_value("wpp.exe") {
        return Some(p);
    }
    let mut bases: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            bases.push(
                std::path::PathBuf::from(local)
                    .join("Kingsoft")
                    .join("WPS Office"),
            );
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(pf) = std::env::var(var) {
            if !pf.is_empty() {
                bases.push(
                    std::path::PathBuf::from(pf)
                        .join("Kingsoft")
                        .join("WPS Office"),
                );
            }
        }
    }
    for base in &bases {
        // The direct layout first (office6 straight under
        // the base), then one version level down.
        let direct = base.join("office6").join("wpp.exe");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = std::fs::read_dir(base) {
            for entry in entries.flatten() {
                let p = entry.path().join("office6").join("wpp.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    exe_on_path("wpp.exe")
}

/// Locate the DeckCraft desktop app: $QIMU_DECKCRAFT_APP, then a
/// deckcraft executable next to this client, then PATH. This mirrors
/// the server's deckcraft-cli convention (deckcraft_cli_bin).
pub(super) fn deckcraft_app_path() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("QIMU_DECKCRAFT_APP") {
        // Audit2 E-L6: a stale env path used to be trusted blindly —
        // every door then believed DeckCraft was installed, skipped
        // the install prompt and failed opaquely in the jump. Only
        // an existing file counts.
        if !p.is_empty() {
            let path = std::path::PathBuf::from(p);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let name = format!("deckcraft{}", std::env::consts::EXE_SUFFIX);
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name(&name);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(&name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Free loopback port for a fresh DeckCraft control channel.
pub(super) fn dc_free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
}

/// Content stamp for disposable present copies: FNV-1a of the deck
/// bytes, 8 hex chars. The export response carries no commit id, so
/// the stamp stands in for the design's "{commit 短戳}" — the name
/// changes exactly when the content does.
pub(super) fn dc_content_stamp(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

/// Full-width (64-bit) content stamp for the unified opener's
/// disposable copies (audit2 E-N3): those names carry no item
/// scope, so the folded 32-bit stamp alone made collisions between
/// different decks a matter of volume; the full hash plus the byte
/// length is the name.
pub(super) fn dc_content_stamp64(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}-{}", bytes.len())
}

/// Device-local preference. Preserve explicit choices from the old settings file.
pub(super) fn load_dc_auto_quit() -> bool {
    client_settings()["deckcraft_auto_quit"]
        .as_bool()
        .or_else(|| {
            let text = std::fs::read_to_string(qimu_home().join("present.json")).ok()?;
            serde_json::from_str::<Value>(&text).ok()?["auto_quit"].as_bool()
        })
        .unwrap_or(false)
}

/// Which engine the unified view opener presents with
/// （设置 → 演示偏好「放映打开方式」, user ruling 2026-11-25).
/// Device-local preference in client-settings.json, persisted and
/// loaded exactly like `deckcraft_auto_quit` next door.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PresentEngine {
    /// The in-process hosted show; the DeckCraft jump remains its
    /// fallback (the pre-setting behaviour, and the default).
    Builtin,
    /// The external DeckCraft app as the PRIMARY path (the jump,
    /// promoted from fallback). A missing app or a failed jump is
    /// reported — never a silent switch to another engine.
    DeckCraft,
    /// The deck is written into the cache directory and opened in
    /// PowerPoint through the bridge, slide show auto-started.
    PowerPoint,
}

impl PresentEngine {
    /// The client-settings.json spelling of this choice.
    pub(super) fn key(self) -> &'static str {
        match self {
            PresentEngine::Builtin => "builtin",
            PresentEngine::DeckCraft => "deckcraft",
            PresentEngine::PowerPoint => "powerpoint",
        }
    }
}

pub(super) fn load_present_engine() -> PresentEngine {
    match client_settings()["present_engine"].as_str() {
        Some("deckcraft") => PresentEngine::DeckCraft,
        Some("powerpoint") => PresentEngine::PowerPoint,
        _ => PresentEngine::Builtin,
    }
}
