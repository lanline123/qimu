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
    // Perf P1 (cold start): the three probes are
    // independent (registry spawns + install-tree stats)
    // and run concurrently on the caller's background
    // thread, so the result lands after the slowest
    // probe instead of the sum. A panicked probe reads
    // as "not found", like every other probe failure.
    std::thread::scope(|scope| {
        let powerpoint = scope.spawn(powerpoint_app_path);
        let wps = scope.spawn(wps_app_path);
        let deckcraft = scope.spawn(deckcraft_app_path);
        ExtAppPresence {
            powerpoint: powerpoint.join().ok().flatten(),
            wps: wps.join().ok().flatten(),
            deckcraft: deckcraft.join().ok().flatten(),
        }
    })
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

/// How long a PowerPoint open flight may run before the
/// poll calls it (bridge anti-freeze 2026-12-03): the host
/// is wedged (a modal dialog, a busy STA) and the open is
/// cancelled with the not-responding line. Same timeout
/// discipline as the capture gate's CLIP_CAPTURE_TIMEOUT;
/// the worker thread is left to its fate — a blocked COM
/// call cannot be cancelled — and a later open starts a
/// fresh one. A worker that returns after the timeout may
/// still complete its open in PowerPoint; the client has
/// already reported the timeout by then, exactly the
/// capture gate's disclosed trade-off.
pub(super) const EXT_OPEN_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(8);

impl App {
    /// Persistent external-open failure notice (user
    /// ruling 2026-11-30): an open failure — a failed
    /// read-back validation, a failed launch — must not
    /// live only in the status line, which the user
    /// misses while looking at the application that was
    /// supposed to open. The notice rides the modal
    /// confirm shell with an acknowledgement action; its
    /// body carries the cache file's full path so the
    /// user can open the file by hand to verify it. The
    /// status line keeps the same text for the record.
    pub(super) fn ext_open_fail(&mut self, body: String) {
        self.msg = body.clone();
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: "外部打开失败".to_string(),
            body,
            confirm_label: "知道了".to_string(),
            danger: false,
            action: ConfirmAction::Acknowledge,
        }));
    }


    /// 用 PowerPoint 打开 (external-open group): a PLAIN
    /// file open in PowerPoint's editing view — the
    /// detected POWERPNT.EXE is launched with the cached
    /// file as its argument, the WPS door's shape; no
    /// slide show starts. The bridge's COM open
    /// (open_and_present) no longer serves this door
    /// (user ruling 2026-11-30, on the qimu-101ppt
    /// diagnosis: the COM hand-off reported success
    /// without ever verifying a document had opened, and
    /// users saw a blank PowerPoint); COM stays with the
    /// 放映打开方式 PowerPoint engine (open_via_powerpoint),
    /// that seat presents, this one hands the deck over
    /// for editing, and neither reads the other's setting.
    pub(super) fn ext_open_in_powerpoint(
        &mut self,
        subject: &share_dialogs::ShareSubject,
    ) {
        if self.ext_apps.powerpoint.is_none() {
            self.msg = "未检测到 PowerPoint：请先安装 PowerPoint 后再试".into();
            return;
        }
        self.submit_ext_open(subject, ExtDoor::PowerPoint);
    }

    /// Submit one external-open acquisition (async P3): the
    /// subject's bytes ride a TM production flight; the
    /// cache write, validation and the door's launch run in
    /// `finish_ext_open` with the sync seats' wording.
    fn submit_ext_open(
        &mut self,
        subject: &share_dialogs::ShareSubject,
        door: ExtDoor,
    ) {
        match self.remote_submit_produce(
            RemoteKind::ShareExtOpen,
            "ext-open",
            ProduceJob::ShareAcquire {
                subject: subject.clone(),
                upload: false,
                named: false,
                title: String::new(),
                valid_days: 0,
                password: String::new(),
                note: String::new(),
                source_kind: String::new(),
                source_id: String::new(),
            },
        ) {
            SubmitResult::Flight(tok) => {
                self.produce_ctx
                    .insert(tok, ProduceCtx::ExtOpen { door });
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("外部打开失败：{}", f.into_string());
            }
        }
    }

    /// The external-open landing (async P3):
    /// ext_open_cache_path's post-acquisition half verbatim
    /// (the content-stamp cache write, the read-back
    /// validation), then the door's own launch.
    pub(super) fn finish_ext_open(&mut self, door: ExtDoor, report: &Value) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            self.msg = format!("外部打开失败：{e}");
            return;
        }
        let title = s(report, "title");
        let bytes = report
            .get("bytes_b64")
            .and_then(|v| v.as_str())
            .and_then(|d| b64d(d).ok())
            .unwrap_or_default();
        // The export gate (PPTX exits audit): this file is
        // handed straight to PowerPoint / WPS — the strictest
        // readers there are — and it is also the landing for
        // bytes the share-acquisition family assembled
        // without a gate at the write. A deck the ordinary
        // export refuses is not written here either; the
        // failure is reported in this dialog's own seat.
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            self.msg = format!("外部打开失败：{e}");
            return;
        }
        let dir = cache_dir();
        let path = dir.join(format!("extopen-{}.pptx", dc_content_stamp64(&bytes)));
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &bytes))
        {
            self.msg = format!("外部打开失败：写出演示文件失败：{e}");
            return;
        }
        if let Err(e) = ext_open_validate(&path) {
            self.ext_open_fail(format!(
                "外部打开失败：{e}\n演示文件路径：{}\n可双击该文件直接打开验证。",
                path.display()
            ));
            return;
        }
        match door {
            ExtDoor::PowerPoint => {
                let Some(powerpnt) = self.ext_apps.powerpoint.clone() else {
                    self.msg =
                        "未检测到 PowerPoint：请先安装 PowerPoint 后再试".into();
                    return;
                };
                match std::process::Command::new(&powerpnt).arg(&path).spawn() {
                    Ok(_) => self.msg = format!("已在 PowerPoint 打开：{title}"),
                    Err(e) => self.ext_open_fail(format!(
                        "PowerPoint 打开失败：{e}\n演示文件已导出到：{}\n可双击该文件直接打开验证。",
                        path.display()
                    )),
                }
            }
            ExtDoor::Wps => {
                let Some(wpp) = self.ext_apps.wps.clone() else {
                    self.msg =
                        "未检测到 WPS 演示：请先安装 WPS Office 后再试".into();
                    return;
                };
                match std::process::Command::new(&wpp).arg(&path).spawn() {
                    Ok(_) => self.msg = format!("已在 WPS 打开：{title}"),
                    Err(e) => self.ext_open_fail(format!(
                        "WPS 打开失败：{e}\n演示文件已导出到：{}\n可双击该文件直接打开验证。",
                        path.display()
                    )),
                }
            }
            ExtDoor::DeckCraft => {
                if self.ext_apps.deckcraft.is_none() {
                    self.msg =
                        "未检测到 DeckCraft 桌面应用：请先安装 DeckCraft 后再试"
                            .into();
                    return;
                }
                self.dc_jump(&path, &title, DcMode::Normal, 0);
            }
        }
    }

    /// 用 WPS 打开 (external-open group): WPS 演示 has no
    /// bridge — the cached file is handed to wpp.exe as a
    /// plain document open (its editing view, no show).
    pub(super) fn ext_open_in_wps(&mut self, subject: &share_dialogs::ShareSubject) {
        if self.ext_apps.wps.is_none() {
            self.msg = "未检测到 WPS 演示：请先安装 WPS Office 后再试".into();
            return;
        }
        self.submit_ext_open(subject, ExtDoor::Wps);
    }

    /// 用 DeckCraft 打开 (external-open group): the same
    /// cached PPTX through the existing jump, in DeckCraft's
    /// editable Normal view — an open, not a presentation
    /// (the present-engine DeckCraft seat keeps its own
    /// modes and messages; dc_jump reports its failures).
    pub(super) fn ext_open_in_deckcraft(
        &mut self,
        subject: &share_dialogs::ShareSubject,
    ) {
        if self.ext_apps.deckcraft.is_none() {
            self.msg = "未检测到 DeckCraft 桌面应用：请先安装 DeckCraft 后再试".into();
            return;
        }
        self.submit_ext_open(subject, ExtDoor::DeckCraft);
    }

    /// DeckCraft as the PRIMARY engine （设置「放映打开方式」=
    /// DeckCraft, ruling 2026-11-25): the external jump, promoted
    /// from its fallback seat. A missing DeckCraft app or a failed
    /// jump is reported and ends the open — the user's chosen
    /// engine never degrades silently into the hosted show, so
    /// every outcome returns true ("handled": callers must not
    /// drop into the built-in presenter behind the user's back).
    /// `dc_jump`'s own failure messages stay as they are.
    pub(super) fn open_via_deckcraft_primary(
        &mut self,
        path: &std::path::Path,
        title: &str,
        mode: DcMode,
        from: usize,
    ) -> bool {
        if deckcraft_app_path().is_none() {
            self.msg = "未检测到 DeckCraft 桌面应用：放映打开方式已设为 DeckCraft，请先安装 DeckCraft 后再试（或在 设置 → 演示偏好 改回内置放映）".into();
            return true;
        }
        self.dc_jump(path, title, mode, from);
        true
    }

    /// PowerPoint as the engine （设置「放映打开方式」=
    /// PowerPoint, ruling 2026-11-25): the deck bytes — already
    /// resolved with notes by the caller's export path — land in
    /// the cache directory under a content stamp (the same naming
    /// discipline as the present/ copies, so a re-open never reads
    /// back a stale deck), and the bridge opens them in
    /// PowerPoint: 播放 starts the slide show, 演示者视图 also
    /// asks for the presenter view, 普通视图 opens without a
    /// show. Any failure is reported and ends the open; no silent
    /// switch to another engine, so every outcome returns true.
    ///
    /// Two-stage since the bridge anti-freeze (2026-12-03):
    /// this submit writes the cache file and hands the COM
    /// open to a worker thread — open_and_present is a
    /// blocking cross-process call with no timeout of its
    /// own, and a PowerPoint wedged on a modal dialog used
    /// to freeze the UI thread (and with it the whole
    /// client) indefinitely. The outcome lands in
    /// `poll_ext_open`, which speaks the lines below
    /// verbatim; "handled" (true) now also covers the
    /// in-flight middle state, the shape the capture gate
    /// established for the same hazard.
    pub(super) fn open_via_powerpoint(
        &mut self,
        title: &str,
        bytes: &[u8],
        mode: DcMode,
        from: usize,
    ) -> bool {
        if matches!(mode, DcMode::Thumbnails | DcMode::Notes) {
            self.msg = "PowerPoint 打开方式不支持缩略图或备注视图，请在 设置 → 演示偏好 切换到 DeckCraft".into();
            return true;
        }
        // One open at a time (the capture gate's re-entry
        // rule): a second submit while a flight is running
        // is dropped with the in-progress line — the first
        // open owns the host and reports when it lands.
        if self.ext_open_rx.is_some() {
            self.msg = "正在用 PowerPoint 打开，请稍候".into();
            return true;
        }
        let dir = cache_dir();
        let path = dir.join(format!("present-{}.pptx", dc_content_stamp64(bytes)));
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, bytes))
        {
            self.msg = format!("PowerPoint 打开失败：写出演示文件失败：{e}");
            return true;
        }
        let pmode = match mode {
            DcMode::Play => qimu_bridge::PresentMode::Play,
            DcMode::Normal => qimu_bridge::PresentMode::Reading,
            DcMode::Presenter => qimu_bridge::PresentMode::Presenter,
            DcMode::Thumbnails | DcMode::Notes => unreachable!(),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome =
                qimu_bridge::platform_bridge().open_and_present(&path, pmode, from);
            // A timed-out open's receiver is gone by the
            // time a wedged worker returns; the send simply
            // fails and the thread ends.
            let _ = tx.send(outcome);
        });
        self.ext_open_rx = Some(rx);
        self.ext_open_started = Some(std::time::Instant::now());
        self.ext_open_ctx = Some((title.to_string(), mode));
        true
    }

    /// The frame poll for the PowerPoint open flight
    /// (bridge anti-freeze 2026-12-03), called from the app
    /// update next to poll_clip_capture: a landed outcome
    /// speaks the submit seat's success / failure lines
    /// verbatim; a worker past the timeout is abandoned
    /// with the host-not-responding line; a worker that
    /// died without sending lands as a plain open failure.
    /// While an open is in flight the poll keeps frames
    /// coming, so the landing is prompt even with no user
    /// input.
    pub(super) fn poll_ext_open(&mut self, ctx: &egui::Context) {
        if self.ext_open_rx.is_none() {
            return;
        }
        // Extract the (owned) receive result first, then
        // mutate the state fields — the disc_rx pattern.
        let recv = self.ext_open_rx.as_ref().map(|rx| rx.try_recv());
        match recv {
            Some(Ok(outcome)) => {
                self.ext_open_rx = None;
                self.ext_open_started = None;
                let Some((title, mode)) = self.ext_open_ctx.take() else {
                    return;
                };
                match outcome {
                    Ok(()) => {
                        self.msg = match mode {
                            DcMode::Play => {
                                format!("已在 PowerPoint 开始演示：{title}")
                            }
                            DcMode::Normal => {
                                format!("已在 PowerPoint 打开：{title}")
                            }
                            DcMode::Presenter => format!(
                                "已在 PowerPoint 开始演示：{title}（演示者视图）"
                            ),
                            DcMode::Thumbnails | DcMode::Notes => unreachable!(),
                        };
                    }
                    Err(e) => {
                        self.msg = format!("PowerPoint 打开失败：{e}");
                    }
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                let overdue = self
                    .ext_open_started
                    .map(|t| t.elapsed() > EXT_OPEN_TIMEOUT)
                    .unwrap_or(false);
                if overdue {
                    self.ext_open_rx = None;
                    self.ext_open_started = None;
                    self.ext_open_ctx = None;
                    self.msg = "PowerPoint 无响应，打开已取消（请确认 PowerPoint 没有弹窗待处理后重试）".into();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.ext_open_rx = None;
                self.ext_open_started = None;
                self.ext_open_ctx = None;
                self.msg = "PowerPoint 打开失败：打开线程意外结束".into();
            }
            None => {}
        }
    }

}
