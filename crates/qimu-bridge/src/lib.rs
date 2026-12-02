//! qimu-bridge — the presentation-host capability (spec §4.3).
//!
//! Phase 1 decision (2026-11-14): NO standalone Office add-in. The Rust
//! client drives the *running* presentation host through COM automation
//! instead — no add-in deployment / trust-center burden, and it works
//! across host versions. WPS 演示 is reached through this same
//! late-binding route (host resolution falls back from
//! `PowerPoint.Application` to `KWPP.Application`); the phase-2 add-in
//! idea was dropped in favour of that fallback (paste phase-2
//! evaluation, 2026-12-01).
//!
//! The hard requirement this layer exists for: accepting an update replaces
//! slides **in place in the currently open file** — same presentation, same
//! path, unsaved changes stay in the user's hands. Producing a new updated
//! file is never the acceptance path.
//!
//! Platform status:
//! - Windows: COM automation implementation (`windows_impl`), driving
//!   the running host through IDispatch late binding.
//! - Other platforms: `StubBridge` reports the bridge as unavailable;
//!   the file-level flow (CLI `deck apply`) remains fully functional.

use serde::Serialize;

/// Paste diagnostics log (paste hardening 2026-12-02): the
/// bridge's half of `paste-debug.log`. The client owns the
/// canonical location (`qimu_home()/paste-debug.log`) and
/// hands it over through `set_paste_log_path` at startup;
/// until then — or if it never does — the bridge appends to
/// the same file name in the OS temp dir, so a capture never
/// loses its trace over a path detail. Lines are one per COM
/// step (step name, outcome, the error's own text, nothing
/// about page content), each written with its own
/// open/append/close so the last line on disk is exactly the
/// step a hang stopped at. Rotation is size-based and shared
/// with the client's writer: past ~1 MB the file is renamed
/// to `paste-debug.log.1` (one previous generation), success
/// and failure alike — the log is a ring, not an archive.
static PASTE_LOG_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_paste_log_path(path: std::path::PathBuf) {
    let _ = PASTE_LOG_PATH.set(path);
}

pub fn paste_log(step: &str, msg: &str) {
    let path = PASTE_LOG_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("qimu-paste-debug.log"));
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[{millis}] bridge {step}: {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

/// Display name for a host id (the `BridgeStatus.host` vocabulary,
/// also carried by the capture / publish results): what the client
/// prints when it names the host a capture came from or a publish
/// went to.
pub fn host_display_name(host: &str) -> &'static str {
    match host {
        "powerpoint" => "PowerPoint",
        "wps" => "WPS",
        _ => "演示软件",
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeStatus {
    /// "powerpoint" | "wps" | "none"
    pub host: String,
    pub running: bool,
    /// e.g. "16.0" when a running instance answered.
    pub version: Option<String>,
    /// Full path of the active presentation, when one is open.
    pub active_path: Option<String>,
    pub detail: String,
}

/// One in-place slide-range replacement inside the open presentation.
///
/// The slides currently occupying `start..start+remove_count` (1-based,
/// matching PowerPoint's own indexing) are deleted and the slides of the
/// fragment file are inserted at `start`. `remove_count == 0` is a pure
/// insertion; an empty `fragment_path` with `remove_count > 0` is a pure
/// deletion.
#[derive(Debug, Clone)]
pub struct SlideReplacement {
    /// 1-based position in the open presentation.
    pub start: usize,
    pub remove_count: usize,
    /// Path to a .pptx fragment file holding the replacement slides.
    pub fragment_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplaceReport {
    pub path: String,
    pub applied: usize,
    pub slides_before: usize,
    pub slides_after: usize,
}

/// How PowerPoint should open a deck handed over for presentation:
/// the client's three views （播放 / 普通视图 / 演示者视图） mapped
/// onto the PowerPoint object model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentMode {
    /// Open the deck and start its slide show.
    Play,
    /// Open the deck only — no slide show; the user reads and
    /// navigates in PowerPoint's normal view.
    Reading,
    /// Open the deck, start the slide show, and ask PowerPoint for
    /// its presenter view (best effort — see the Windows impl).
    Presenter,
}

/// The outcome of a slide capture, with the miss split out so
/// callers can tell the user the true reason (paste diagnosis
/// 2026-12-02): "no host running" and "host running but the
/// clipboard yielded no slides" are different problems with
/// different remedies, and collapsing both into "the clipboard
/// is empty" misreports the second — and, when the host is
/// simply closed, the first as well.
#[derive(Debug, Clone)]
pub enum CaptureOutcome {
    /// The copied slides, as a standalone .pptx fragment in a
    /// temp location (the caller reads it and deletes it),
    /// with the capturing host's id (the `BridgeStatus.host`
    /// vocabulary — the plain capture's pair, carried through).
    Captured(std::path::PathBuf, String),
    /// No host application is running right now.
    NoHost,
    /// A host is running, but the clipboard yielded no slides:
    /// nothing was copied, or the paste produced zero pages.
    /// Carries the running host's id, so the caller's message
    /// can name the host the user actually copied in.
    NoSlides(String),
}

/// What the system clipboard holds right now, read with
/// user32 calls only (clipboard arbitration 2026-12-02):
/// the format list and the owning process — never a COM
/// call, never a host attach. This is the evidence the
/// client's unified paste dispatch routes on, and the
/// (throttled) evidence the paste buttons co-light on;
/// it must stay cheap enough for both.
#[derive(Debug, Clone, Default)]
pub struct ClipboardProbe {
    /// Names of the formats present: registered formats
    /// (>= 0xC000) by their registered name, standard
    /// formats by their CF_* name. Empty when the
    /// clipboard is empty or could not be opened.
    pub format_names: Vec<String>,
    /// CF_HDROP is present (files copied in Explorer) —
    /// the file channel's doorbell; the paths themselves
    /// come from `read_clipboard_files`.
    pub has_files: bool,
    /// Base name of the executable that owns the clipboard
    /// content (the process that set it), lower-cased —
    /// e.g. "powerpnt.exe". None when there is no owner
    /// or it cannot be resolved.
    pub owner_exe: Option<String>,
}

pub trait PowerPointBridge {
    fn status(&self) -> BridgeStatus;

    /// Cheap system clipboard generation counter. `None` means the platform
    /// cannot expose one; callers then retain the legacy in-app-first behavior.
    fn clipboard_sequence_number(&self) -> Option<u32> {
        None
    }

    /// Open `path` in PowerPoint and present it per `mode`; the
    /// show modes start the slide show at `from` (0-based page).
    ///
    /// Unlike the editing paths in this trait, this entry MAY start
    /// PowerPoint when none is running: the user explicitly chose
    /// to open the deck in PowerPoint, and the window comes up
    /// visible. (The audit2 E-M8 rule — never let a probe or an
    /// edit launch a hidden PowerPoint — still binds `status`,
    /// `replace_slides_in_place`, `capture_copied_slides` and
    /// `publish_slides_to_clipboard` exactly as before.)
    ///
    /// The default implementation reports the bridge as
    /// unavailable; the Windows COM implementation overrides it.
    fn open_and_present(
        &self,
        _path: &std::path::Path,
        _mode: PresentMode,
        _from: usize,
    ) -> Result<(), String> {
        Err("PowerPoint 打开仅在 Windows + PowerPoint 环境可用".into())
    }

    /// Replace slides in the presentation that is *currently open* in
    /// PowerPoint. Fails unless the open presentation's path equals
    /// `expected_path` — the bridge never edits a different deck than the
    /// one the update was computed for.
    fn replace_slides_in_place(
        &self,
        expected_path: &str,
        replacements: &[SlideReplacement],
    ) -> Result<ReplaceReport, String>;

    /// Capture the slides the user has copied in the running host
    /// (§5.9) as a standalone .pptx fragment in a temp location, so
    /// the client can publish them as a new content block's first
    /// version. The second element of the pair is the capturing
    /// host's id (`BridgeStatus.host` vocabulary): a host captures
    /// only its own copies, so callers label the source with it.
    ///
    /// `Ok(None)` means "nothing capturable right now" (no running
    /// host, or the clipboard holds no slides for the running
    /// hosts) — callers must say so in one line and must NOT
    /// silently create an empty block.
    /// The default implementation reports exactly that; the Windows COM
    /// implementation overrides it.
    fn capture_copied_slides(&self) -> Result<Option<(std::path::PathBuf, String)>, String> {
        Ok(None)
    }

    /// `capture_copied_slides` with the miss reason split out
    /// (see `CaptureOutcome`), so a caller whose paste found
    /// nothing can say WHY — the host is not running, or the
    /// host yielded no slides — instead of a blanket "clipboard
    /// is empty". The default implementation maps the plain
    /// capture onto the outcome, consulting `status` to tell a
    /// missing host from an empty yield (the status also names
    /// the running host the empty yield is attributed to); the
    /// Windows implementation overrides it with the precise
    /// split taken from inside the capture itself (no second
    /// probe).
    fn capture_copied_slides_detailed(&self) -> Result<CaptureOutcome, String> {
        match self.capture_copied_slides()? {
            Some((path, host)) => Ok(CaptureOutcome::Captured(path, host)),
            None => Ok(if self.status().running {
                CaptureOutcome::NoSlides(self.status().host.clone())
            } else {
                CaptureOutcome::NoHost
            }),
        }
    }

    /// Publish a fragment's slides onto the system clipboard in the
    /// host's own slide format (the reverse of
    /// `capture_copied_slides`): afterwards the user can paste the
    /// slides straight into an open deck of that host. The returned
    /// host id names the host that rendered the clipboard format.
    ///
    /// `Ok(None)` means "not published" — no running host, or the
    /// platform has no bridge. The caller's in-app clipboard still
    /// holds the fragment; only the host leg is missing, and
    /// callers must say so rather than claim interop happened.
    /// The default implementation reports exactly that; the Windows
    /// COM implementation overrides it.
    fn publish_slides_to_clipboard(
        &self,
        _fragment_path: &std::path::Path,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }

    /// Read the file paths on the system clipboard (CF_HDROP —
    /// the user copied one or more files in Explorer). An empty
    /// vec means "no files on the clipboard" (or the platform
    /// has no bridge): callers treat it as one more empty source,
    /// never as an error worth reporting on its own. The Windows
    /// implementation overrides this; the default reports no
    /// files.
    fn read_clipboard_files(&self) -> Vec<std::path::PathBuf> {
        Vec::new()
    }

    /// Probe the system clipboard's format list and owner
    /// (clipboard arbitration 2026-12-02). user32 reads
    /// only — no COM initialization, no host contact — so
    /// callers may run it at paste-gesture time and,
    /// throttled, at render time. The default reports an
    /// empty clipboard (the platform has no probe);
    /// callers read that as "no external evidence" and
    /// fall back to the in-app channel, never as an error.
    /// The Windows implementation overrides this.
    fn clipboard_probe(&self) -> ClipboardProbe {
        ClipboardProbe::default()
    }
}

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
pub use windows_impl::WindowsBridge;

#[cfg(not(windows))]
pub struct StubBridge;

#[cfg(not(windows))]
impl PowerPointBridge for StubBridge {
    fn status(&self) -> BridgeStatus {
        BridgeStatus {
            host: "none".into(),
            running: false,
            version: None,
            active_path: None,
            detail:
                "COM 桥仅在 Windows + PowerPoint / WPS 环境可用；当前平台走文件级流程（qimu deck apply）"
                    .into(),
        }
    }

    fn replace_slides_in_place(
        &self,
        _expected_path: &str,
        _replacements: &[SlideReplacement],
    ) -> Result<ReplaceReport, String> {
        Err("COM 桥仅在 Windows 上可用".into())
    }
}

/// The bridge for the current platform.
#[cfg(windows)]
pub fn platform_bridge() -> Box<dyn PowerPointBridge> {
    Box::new(WindowsBridge)
}

#[cfg(not(windows))]
pub fn platform_bridge() -> Box<dyn PowerPointBridge> {
    Box::new(StubBridge)
}
