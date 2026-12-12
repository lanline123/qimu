//! 外部捕获：宿主剪贴板捕获的门控、轮询与恢复，take 仲裁的外部一侧。
//!
//! 本模块是入口能力而非旧模型本体（六阶段盘点 §5.1／DF2-G7）：
//! 它原住旧剪贴板域，批次 3 删域前由线 G7
//! 迁到此处安家——触发点与用户可见行为不变，但不再依赖旧域的
//! 任何类型与状态：
//! - 捕获到的页片段经 canonical 片段内核（LocalStore::
//!   land_paste_fragment）落成本地共享实体＋引用，再以 PageRefs
//!   载荷进 S4 统一剪贴板（page_ref_state 的 Clipboard Manager，
//!   规范 §四的唯一货币）——不再写旧片段存档；
//! - 外部通道的诚实失败臂以统一剪贴板是否站立为准，不再读旧
//!   片段文件；内部通道（旧片段存档与 clip_take）已随旧剪贴板
//!   域在六阶段 R4（裁定 D3）整体退役——本模块自此也是外部
//!   粘贴分发与落点表（paste_dispatch_external / paste_landing /
//!   paste_files_landing，原旧域 plan.rs）的安家处。
//! 系统剪贴板的文件通道（CF_HDROP 整份文件）经本模块的
//! paste_files_landing 落 importing 的 P5 导入漏斗（P5-8 已
//! 切换），与本模块的片段通道并行。

use super::*;

use crate::page_ref_state::{ClipItem, ListId, WorkspaceKind};

/// The three outcomes of taking paste content from the
/// fragment sources, kept distinct for the Ctrl+V dispatch
/// (paste plan §2.4): `Empty` is the one outcome that may
/// fall through to the CF_HDROP file channel; `Failed` has
/// already reported itself and must not fall through — a
/// whole-deck import starting right after a clipboard read
/// error would bury the real failure under a second flow.
/// `Empty` carries WHY the bridge capture missed (paste
/// diagnosis 2026-12-02): once the file channel has also come
/// up empty, the final message names that reason instead of
/// a blanket "剪贴板是空的" — a line that was false whenever
/// the host was simply closed or the copy never landed.
pub(crate) enum ClipTake {
    Bytes(Vec<u8>),
    Empty(ClipMiss),
    Failed,
    /// A bridge capture is running on its worker thread
    /// (paste hardening 2026-12-02): the gesture that asked
    /// stops here, and the frame poll replays it when the
    /// capture lands. Nothing has been said yet — a capture
    /// that lands speaks through the replayed take, a second
    /// press during the wait speaks the in-progress line,
    /// and a capture that never lands speaks the timeout.
    Pending,
}

/// The client's half of the paste diagnostics log
/// (`qimu_home()/paste-debug.log`; the bridge appends its
/// COM steps to the same file — see `qimu_bridge::paste_log`,
/// whose path this hands over on first use). One line per
/// key dispatch in the paste chain: step name, verdict, the
/// error's own text, never page content. Rotation matches
/// the bridge's: past ~1 MB the file becomes
/// `paste-debug.log.1`, success and failure alike.
pub(crate) fn paste_log(step: &str, msg: &str) {
    static BRIDGE_PATH_SET: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    let path = qimu_home().join("paste-debug.log");
    let _ = BRIDGE_PATH_SET.get_or_init(|| {
        qimu_bridge::set_paste_log_path(path.clone());
    });
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, dir.join("paste-debug.log.1"));
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[{millis}] client {step}: {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

/// A paste gesture a landed bridge capture resumes (paste
/// hardening 2026-12-02): the capture runs on a worker
/// thread, so the gesture that needed it returns at once
/// and the frame poll re-runs the entry named here once the
/// outcome is stashed for its take chain to consume. Since
/// the dual-channel separation (2026-12-02) a capture can
/// only be started by the EXPLICIT external entries, so
/// only their gestures exist here — the internal entries
/// (Ctrl+V, the deck-bar buttons, the index pastes) never
/// capture and never arm a resume.
pub(crate) enum ClipResume {
    /// The 文件 menu's 从 PowerPoint / WPS 粘贴
    /// (paste_dispatch_external, below).
    DispatchExternal,
    /// 「粘贴 PPT 页新建」 (content.rs::create_unit_from_paste).
    PasteNew,
}

/// What the capture gate hands a paste gesture (paste
/// hardening 2026-12-02): either a finished worker's outcome
/// to interpret now, or word that a capture is in flight and
/// the gesture must stop (the poll resumes the recorded
/// gesture when it lands).
pub(crate) enum CaptureGate {
    Outcome(Result<qimu_bridge::CaptureOutcome, String>),
    Pending,
}

/// How long a capture may run before the poll calls it: the
/// host is wedged (a modal dialog, a busy STA) and the paste
/// is cancelled with the timeout line. The worker thread is
/// left to its fate — a later paste starts a fresh one.
pub(crate) const CLIP_CAPTURE_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(8);

/// Why the bridge capture missed, mirrored from the two miss
/// arms of `qimu_bridge::CaptureOutcome`.
pub(crate) enum ClipMiss {
    /// No host (PowerPoint or WPS) is running.
    NoHost,
    /// A host is running, but it yielded no slides. Carries
    /// the running host's id, so the message can name the
    /// host the user actually copied in (batch10 merge of
    /// the WPS and paste-fix lines).
    NoSlides(String),
    /// The internal channel found nothing: no fragment
    /// stands in the in-app clipboard (dual-channel
    /// separation 2026-12-02). Not a host miss — the line
    /// names the two doors (copy inside the app, or the
    /// explicit external entry) instead of borrowing a
    /// host-shaped message for an in-app emptiness.
    InAppEmpty,
}

/// The host-slides verdict over a bridge ClipboardProbe
/// (clipboard arbitration 2026-12-02). Two signal layers,
/// either sufficient, both deliberately conservative —
/// every miss lands on the safe side (the internal route
/// or the honest empty line), never on a wrong external
/// paste:
///
/// - STRONG (a format name): "PowerPoint 12.0 Internal
///   Slides", the slide-container format PowerPoint
///   registers when slides are copied. Documented
///   clipboard-format vocabulary, not re-verifiable from
///   inside this repo — which is why it is not the only
///   layer: a miss here falls through to the corroborated
///   layer, and a miss on both merely loses the gesture
///   to the internal route (the explicit menu entry
///   still reaches the host).
/// - CORROBORATED (owner + payload): the clipboard's
///   owning process is a presentation host
///   (powerpnt.exe / wpp.exe / wps.exe) AND the payload
///   carries an OLE embed format ("Embed Source" /
///   "Object Descriptor") — the shape of a slide copy,
///   as opposed to text copied out of a running host
///   (the owner matches, the payload does not). This
///   layer is also the WPS leg: WPS's own slide format
///   names cannot be verified from here, so WPS copies
///   are recognised by owner + payload shape — a
///   hypothesis, graded as such in the line's REPORT,
///   with the same safe side as every other miss.
pub(crate) fn probe_has_host_slides(probe: &qimu_bridge::ClipboardProbe) -> bool {
    if probe
        .format_names
        .iter()
        .any(|n| n == "PowerPoint 12.0 Internal Slides")
    {
        return true;
    }
    let host_owner = matches!(
        probe.owner_exe.as_deref(),
        Some("powerpnt.exe") | Some("wpp.exe") | Some("wps.exe")
    );
    host_owner
        && probe
            .format_names
            .iter()
            .any(|n| n == "Embed Source" || n == "Object Descriptor")
}

impl App {
    /// The external channel's take: run the bridge capture
    /// and serve what IT yields. Entered only from the
    /// explicit external entry (paste_dispatch_external);
    /// the seqfix mid-capture generation guard and the
    /// batch21-23 honest failure arms below are the pasterule
    /// (2026-12-02 12:12) in its original home — inside this
    /// channel a changed clipboard still voids the in-app
    /// fragment for THIS gesture: the user asked for the
    /// host's pages, so a capture miss fails honestly rather
    /// than silently serving the fragment. The sequence
    /// counter appears only here (the capture worker's end
    /// sample and this guard), never in the internal channel.
    pub(crate) fn clip_take_external(&mut self) -> ClipTake {
        let armed = self.clip_cap_armed.take();
        paste_log(
            "clip_take",
            &format!(
                "entry (external) unified_clip={} armed_resume={}",
                !self.page_ref.clipboard.is_empty(),
                armed.is_some()
            ),
        );

        let outcome = match self.capture_gate(armed) {
            CaptureGate::Outcome(o) => o,
            CaptureGate::Pending => return ClipTake::Pending,
        };

        // A clipboard may change while the COM worker is running. Never
        // accept a capture whose generation has moved on by the time it
        // is consumed; leave the baseline untouched so the next paste can
        // retry against the new generation.
        //
        // The reference generation is the one the worker sampled the
        // moment the bridge returned (seqfix 2026-12-02), NOT the one
        // that triggered the capture: driving the host through the COM
        // Paste makes the host re-publish / re-render its clipboard
        // formats, so the counter advances during EVERY healthy capture
        // (real-machine paste-debug.log: exactly +29 per capture,
        // twenty-plus captures in a row, every one discarded) and
        // comparing against the start generation threw away every
        // capture and fell back to the stale in-app fragment. When the
        // worker's probe found no counter, fall back to the start
        // generation (the pre-seqfix behavior).
        let capture_sequence = self.clip_cap_sequence.take();
        let end_sequence = self.clip_cap_end_sequence.take();
        let after_sequence = qimu_bridge::platform_bridge().clipboard_sequence_number();
        let reference_sequence = end_sequence.or(capture_sequence);
        if reference_sequence.is_some() && after_sequence.is_some()
            && reference_sequence != after_sequence
        {
            if let Ok(qimu_bridge::CaptureOutcome::Captured(path, _)) = &outcome {
                let _ = std::fs::remove_file(path);
            }
            paste_log(
                "clip_take",
                &format!("clipboard changed during capture: started={capture_sequence:?} end={end_sequence:?} now={after_sequence:?}; discard capture"),
            );
            // The clipboard moved on mid-capture, so the user
            // demonstrably has newer content than the in-app
            // fragment: handing the fragment back would silently
            // paste stale pages (freshfix 2026-12-02). Fail
            // honestly with the same line the no-fragment case
            // already used; the baseline stays untouched, so a
            // plain retry re-captures the new generation.
            self.say(tr("系统剪贴板在读取期间发生变化，请重试粘贴"));
            return ClipTake::Failed;
        }

        paste_log(
            "clip_take",
            &format!("capture generation check ok: started={capture_sequence:?} end={end_sequence:?} now={after_sequence:?}"),
        );

        match outcome {
            Ok(qimu_bridge::CaptureOutcome::Captured(path, host)) => {
                paste_log(
                    "clip_take",
                    &format!("capture outcome Captured host={host} path={}", path.display()),
                );
                let read = std::fs::read(&path);
                let _ = std::fs::remove_file(&path);
                match read {
                    Ok(bytes) => {
                        paste_log("clip_take", &format!("captured fragment read, {} bytes", bytes.len()));
                        // Line G7: the captured pages' standing
                        // home is the unified clipboard now — the
                        // fragment lands through the canonical
                        // kernel and stands as a PageRefs payload
                        // (see land_captured_fragment below). The
                        // in-flight gesture still receives the
                        // bytes themselves, exactly as before.
                        self.land_captured_fragment(&bytes);
                        ClipTake::Bytes(bytes)
                    }
                    Err(e) => {
                        paste_log("clip_take", &format!("captured fragment read err: {e}; NOT serving in-app fragment"));
                        self.say(craft_i18n::fmt(
                            tr("读取 PowerPoint / WPS 剪贴板失败：{e}"),
                            &[("e", &e.to_string())],
                        ));
                        // The capture landed but its bytes are
                        // unreadable, so no host pages were
                        // obtained for a clipboard that
                        // demonstrably changed: serving the
                        // in-app fragment here would paste stale
                        // pages under the user's ruling (pasterule
                        // 2026-12-02). Fail with the read error
                        // said above instead.
                        ClipTake::Failed
                    }
                }
            }
            Ok(qimu_bridge::CaptureOutcome::NoHost) => {
                paste_log("clip_take", "capture outcome NoHost; NOT serving in-app fragment, sequence not adopted (next paste re-probes)");
                // The clipboard demonstrably changed since the
                // in-app fragment was stored, and no presentation
                // host is running to read the new content from.
                // Under the user's ruling (pasterule 2026-12-02)
                // a paste after a verdict of "changed" may only
                // ever serve pages captured from PowerPoint/WPS —
                // never the stale in-app payload. The
                // sequence is NOT adopted either (freshfix
                // 2026-12-02): adopting would flatten the baseline
                // onto content that was never captured, and if a
                // host later comes up holding those very slides,
                // every subsequent paste would keep serving the
                // fragment without ever probing again. With the
                // baseline left stale, the next paste re-probes
                // and retries the capture.
                // Line G7: "a standing in-app payload" is
                // read off the unified clipboard now, not the
                // legacy fragment store — the verdicts are the
                // same: a payload stands -> the host line is
                // said here and the take fails honestly; none
                // stands -> the Empty miss is preserved
                // verbatim for the caller to speak.
                if self.page_ref.clipboard.is_empty() {
                    ClipTake::Empty(ClipMiss::NoHost)
                } else {
                    self.say_clip_miss(&ClipMiss::NoHost);
                    ClipTake::Failed
                }
            }
            Ok(qimu_bridge::CaptureOutcome::NoSlides(host)) => {
                paste_log("clip_take", &format!("capture outcome NoSlides host={host}; NOT serving in-app fragment, sequence not adopted"));
                // A host ran but yielded no slides for content
                // the user demonstrably copied (the sequence
                // moved). Serving the in-app payload here would
                // silently paste stale pages (freshfix
                // 2026-12-02). The sequence is not adopted, so
                // the next paste retries the capture.
                // Line G7: same standing check as the NoHost
                // arm — the unified clipboard, not the legacy
                // fragment store.
                if self.page_ref.clipboard.is_empty() {
                    ClipTake::Empty(ClipMiss::NoSlides(host))
                } else {
                    self.say(craft_i18n::fmt(
                        tr("没有从 {host} 取到页面（请确认已在 {host} 中复制页面）"),
                        &[("host", qimu_bridge::host_display_name(&host))],
                    ));
                    ClipTake::Failed
                }
            }
            Err(e) => {
                paste_log("clip_take", &format!("capture outcome Err: {e}; keeping sequence baseline, NOT serving in-app fragment"));
                // Do not adopt the changed sequence on a COM error: the next
                // paste retries host capture instead of masking a copied page.
                // And do not serve the in-app payload either (freshfix
                // 2026-12-02): the user copied new pages and the capture
                // failed — silently pasting the old payload made that
                // failure invisible. Fail with the capture error itself.
                // Line G7: the capture error speaks for
                // itself here (the legacy fragment's own read
                // failure no longer pre-empts it — that store
                // is not this channel's state any more).
                self.say(craft_i18n::fmt(
                    tr("读取 PowerPoint / WPS 剪贴板失败：{e}"),
                    &[("e", &e)],
                ));
                ClipTake::Failed
            }
        }
    }

    /// The capture gate (paste hardening 2026-12-02): the
    /// one door between a paste gesture and the bridge
    /// capture. A landed outcome is handed over at once;
    /// with no capture in flight a worker thread is started
    /// (the bridge is constructed inside it — COM initializes
    /// on that thread, and a wedged host wedges only it) and
    /// the gesture stops at Pending; with one already in
    /// flight the gesture is dropped with the in-progress
    /// line — the FIRST gesture owns the capture and resumes
    /// when it lands (the re-entry rule; later presses never
    /// queue a second paste behind the user's back).
    pub(crate) fn capture_gate(&mut self, resume: Option<ClipResume>) -> CaptureGate {
        if let Some(outcome) = self.clip_cap_outcome.take() {
            return CaptureGate::Outcome(outcome);
        }
        if self.clip_cap_rx.is_some() {
            paste_log("capture_gate", "press dropped: capture already in flight");
            self.say(craft_i18n::fmt(
                tr("正在从 {host} 取页，请稍候"),
                &[("host", "PowerPoint / WPS")],
            ));
            return CaptureGate::Pending;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome =
                qimu_bridge::platform_bridge().capture_copied_slides_detailed();
            // Sample the clipboard generation the moment the
            // bridge returns, before the outcome is stored
            // (seqfix 2026-12-02): the capture itself makes the
            // host re-publish its clipboard formats, so the
            // generation that legitimately pairs with this
            // outcome is the one AFTER the capture, never the
            // one that triggered it. clip_take's mid-capture
            // guard compares against this sample.
            let end_sequence =
                qimu_bridge::platform_bridge().clipboard_sequence_number();
            // A timed-out capture's receiver is gone by the
            // time a wedged worker returns; the send simply
            // fails and the thread ends.
            let _ = tx.send((outcome, end_sequence));
        });
        self.clip_cap_rx = Some(rx);
        self.clip_cap_started = Some(std::time::Instant::now());
        self.clip_cap_sequence = qimu_bridge::platform_bridge().clipboard_sequence_number();
        self.clip_cap_end_sequence = None;
        self.clip_cap_resume = resume;
        paste_log("capture_gate", "capture worker started");
        CaptureGate::Pending
    }

    /// The frame poll for the capture worker (called from
    /// the app update, next to paste_key): a landed outcome
    /// is stashed and its gesture replayed in the same call;
    /// a worker past the timeout is abandoned with the
    /// timeout line; a worker that died without sending is
    /// replayed with a synthetic error, so its gesture still
    /// ends in the honest failure line. While a capture is
    /// in flight the poll keeps frames coming, so the landing
    /// is prompt even with no user input.
    pub(crate) fn poll_clip_capture(&mut self, ctx: &egui::Context) {
        if self.clip_cap_rx.is_none() {
            return;
        }
        // Extract the (owned) receive result first, then
        // mutate the state fields — the disc_rx pattern.
        let recv = self.clip_cap_rx.as_ref().map(|rx| rx.try_recv());
        match recv {
            Some(Ok((outcome, end_sequence))) => {
                self.clip_cap_rx = None;
                self.clip_cap_started = None;
                self.clip_cap_end_sequence = end_sequence;
                let resume = self.clip_cap_resume.take();
                paste_log("poll", "capture landed; replaying gesture");
                self.clip_cap_outcome = Some(outcome);
                self.replay_clip_resume(resume);
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                let overdue = self
                    .clip_cap_started
                    .map(|t| t.elapsed() > CLIP_CAPTURE_TIMEOUT)
                    .unwrap_or(false);
                if overdue {
                    self.clip_cap_rx = None;
                    self.clip_cap_started = None;
                    self.clip_cap_resume = None;
                    self.clip_cap_sequence = None;
                    self.clip_cap_end_sequence = None;
                    paste_log("poll", "capture TIMEOUT after 8s; worker abandoned");
                    self.say(craft_i18n::fmt(
                        tr("从 {host} 取页超时，粘贴已取消（请确认 {host} 没有弹窗待处理后重试）"),
                        &[("host", "PowerPoint / WPS")],
                    ));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.clip_cap_rx = None;
                self.clip_cap_started = None;
                let resume = self.clip_cap_resume.take();
                paste_log("poll", "capture worker disconnected; replaying with error");
                self.clip_cap_outcome = Some(Err("捕获线程意外结束".to_string()));
                self.replay_clip_resume(resume);
            }
            None => {}
        }
    }

    /// Re-run the external entry a landed capture belongs
    /// to: its take chain consumes the stashed outcome at
    /// the gate and proceeds exactly as a synchronous take
    /// would have. A missing resume (no entry armed one)
    /// drops the outcome unconsumed — the next external
    /// gesture's gate hands it over then.
    fn replay_clip_resume(&mut self, resume: Option<ClipResume>) {
        match resume {
            Some(ClipResume::DispatchExternal) => self.paste_dispatch_external(),
            Some(ClipResume::PasteNew) => self.create_unit_from_paste(),
            None => {}
        }
    }

    /// The Failed arm's own voice (paste hardening
    /// 2026-12-02): clip_take's Failed sources report
    /// themselves, which bumps the toast nonce; a Failed
    /// that arrives with the nonce untouched said nothing,
    /// and the arm must not stay silent on its behalf (the
    /// old arms relied on that delegation, and any future
    /// silent Failed would have become a fully silent
    /// paste). `nonce_before` is the nonce the caller read
    /// immediately before its take.
    pub(crate) fn say_take_failed_if_silent(&mut self, nonce_before: u64) {
        if self.toast_nonce == nonce_before {
            paste_log("take_failed", "Failed arm fallback say (take had said nothing)");
            self.say(tr("粘贴失败：未能读取剪贴板内容"));
        }
    }

    /// Say why a paste found nothing, by capture-miss kind —
    /// called at the point every source has come up empty.
    /// Always through `say()` (paste diagnosis 2026-12-02):
    /// these lines used to be bare `msg` assignments, which
    /// show exactly once and then swallow every later Ctrl+V
    /// in silence. The blanket "PPT 剪贴板是空的" is no longer
    /// said on this path at all: with a miss kind in hand the
    /// honest line is the specific one, and a clipboard with
    /// truly nothing on it (nothing in-app, no host, no files)
    /// is exactly the NoHost case below.
    pub(crate) fn say_clip_miss(&mut self, miss: &ClipMiss) {
        match miss {
            // No host at all is running: the line names both
            // hosts (the WPS line's neutral style), never just
            // PowerPoint (batch10 merge, paste-fix REPORT §4).
            ClipMiss::NoHost => {
                let line = craft_i18n::fmt(
                    tr("{host} 未运行，取不回复制的页（请保持 {host} 打开后重试）"),
                    &[("host", "PowerPoint / WPS")],
                );
                // Paste log P8: said lines are mirrored
                // centrally inside say() (pastefix2b), so no
                // per-call mirror is kept here.
                self.say(line);
            }
            // A host ran but yielded nothing: name THAT host —
            // in a WPS-only session the line says WPS.
            ClipMiss::NoSlides(host) => {
                let line = craft_i18n::fmt(
                    tr("没有从 {host} 取到页面（请确认已在 {host} 中复制页面）"),
                    &[("host", qimu_bridge::host_display_name(host))],
                );
                self.say(line);
            }
            // The internal channel's own emptiness: name the
            // doors, not a host.
            ClipMiss::InAppEmpty => {
                self.say(tr("没有可粘贴的内容：先在启幕内复制页面，或通过「文件」菜单的「从 PowerPoint / WPS 粘贴」取回宿主中复制的页"));
            }
        }
    }
}

/// The S4 payload a landed capture stands as (line G7): the
/// landing's pages as (reference, entity) items in group
/// order, sourced at the landing's own page group — the same
/// list identity the canonical faces key a page group by
/// (`group:{group_id}`, content_detail/canonical.rs). Pure:
/// the App-side home below and the acceptance test both build
/// through here, so the tested shape IS the shipped shape.
pub(crate) fn captured_clip_items(
    landing: &qimu_core::import::PasteFragmentLanding,
    group_id: &str,
) -> (Vec<ClipItem>, ListId) {
    let mut pages: Vec<&qimu_core::import::PastedPage> = landing.pages.iter().collect();
    pages.sort_by_key(|p| p.position);
    let items = pages
        .iter()
        .map(|p| ClipItem {
            reference_id: p.reference_id.clone(),
            page_id: p.page_id.clone(),
        })
        .collect();
    (
        items,
        ListId::new(WorkspaceKind::UnitDetail, format!("group:{group_id}")),
    )
}

impl App {
    /// Home a captured fragment in the unified clipboard
    /// (line G7): the bytes land through the canonical paste
    /// kernel — shared entities by fingerprint, references in
    /// a fresh formal version's page group, one transaction
    /// (line
    /// SR1-d's `land_paste_fragment`) — and the landing then
    /// stands in the S4 Clipboard Manager as a Copy payload of
    /// page references, the one currency the canonical faces
    /// paste (spec §四). This replaces the legacy re-store
    /// into the legacy fragment archive: the capture's
    /// product no longer touches the legacy clipboard domain
    /// at all.
    ///
    /// Failure is log-only, deliberately: the in-flight
    /// gesture still holds the captured bytes and its own
    /// landing speaks for itself; a missing local library
    /// (a server-only session) simply leaves the unified
    /// clipboard without the capture payload — the same
    /// reach the legacy fragment had on canonical faces,
    /// which was none.
    fn land_captured_fragment(&mut self, bytes: &[u8]) {
        let Some(local) = self.local.clone() else {
            paste_log("clip_take", "capture home skipped: no local library");
            return;
        };
        match local.land_paste_fragment("剪贴板页面", bytes, None) {
            Ok(landing) => {
                let Some(group_id) =
                    local.paste_fragment_group_id(&landing.version_id, &landing.language)
                else {
                    paste_log("clip_take", "capture home failed: landing group not found");
                    return;
                };
                let (items, source) = captured_clip_items(&landing, &group_id);
                let n = items.len();
                self.page_ref.clipboard.set_copy(items, source);
                paste_log(
                    "clip_take",
                    &format!("capture homed in unified clipboard: {n} page refs"),
                );
            }
            Err(e) => {
                paste_log("clip_take", &format!("capture home failed: {e}"));
            }
        }
    }
}

/// Where a paste gesture lands, resolved from the current
/// page (paste plan §2.4). Moved here from the retired
/// legacy clipboard domain's plan.rs (phase 6 line R4,
/// ruling D3): the landing table now serves only the
/// external channel (the 文件 menu's 从 PowerPoint / WPS
/// 粘贴 and the keyboard fall-through in deck_bar/keys.rs)
/// — the canonical faces resolve their own landings inside
/// the unified service and never consult this table.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PasteLanding {
    Wall,
    Unit,
    DeckWall,
    LocalWall { from_all: bool },
}

impl App {
    /// The landing the current page offers a paste gesture,
    /// if any (paste plan §2.4). None = the page has no
    /// landing: the gesture is a silent no-op and never
    /// touches any clipboard at all.
    pub(crate) fn paste_landing(&self) -> Option<PasteLanding> {
        // A view slot covering the current page owns the
        // surface (the plan's matrix: the hosted #211 / #212
        // never take a paste) — the wall behind it is not a
        // landing either.
        if self.seq_thumbs_here() || self.notes_here() {
            return None;
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    // The block's own in-page deck views (its
                    // #211 / #212 faces) take no paste — only
                    // the detail's page wall does.
                    if st.deck_view != crate::unit_select::UnitDeckView::Detail {
                        return None;
                    }
                    Some(PasteLanding::Unit)
                }
                ContentFrame::Wall(_) => Some(PasteLanding::Wall),
            },
            Page::Index => None,
            Page::Showroom => {
                // The 104 slot over a deck owns the surface
                // (its rail folds back into the deck frame
                // on close); pasting behind it would fight
                // that fold-back.
                if self.normal_here() {
                    return None;
                }
                match self.showroom.stack.top() {
                    // The deck's page wall (phase 2): the
                    // fragment joins the working order.
                    SrFrame::Deck(_) => Some(PasteLanding::DeckWall),
                    SrFrame::Wall => match self.showroom.zone.as_str() {
                        // The 我的 wall: the fragment
                        // becomes a new local deck.
                        "library" => Some(PasteLanding::LocalWall { from_all: false }),
                        // The org wall follows 我的 (plan
                        // §3): same creation, the product
                        // homed in 我的 and the completion
                        // line names the destination. The
                        // restored 全部 wall keeps its own
                        // pre-convergence ruling (2026-11-30):
                        // the same landing, from_all naming
                        // the destination the same way.
                        "org" | "all" => Some(PasteLanding::LocalWall { from_all: true }),
                        // The other zones are read walls of
                        // other people's decks: no landing.
                        _ => None,
                    },
                }
            }
            _ => None,
        }
    }

    /// The file channel's landing table (clipboard
    /// arbitration 2026-12-02): whole-deck files from the
    /// clipboard land exactly as the internal entries'
    /// Empty arms have always landed them. No arm here
    /// consults or consumes a standing cut record: files
    /// are never a cut's payload (and the deferred-cut
    /// record itself retired with the legacy domain, line
    /// R4).
    pub(crate) fn paste_files_landing(
        &mut self,
        landing: PasteLanding,
        files: Vec<std::path::PathBuf>,
    ) {
        match landing {
            PasteLanding::Wall => {
                // The page wall's file paste runs the
                // per-page plan (user ruling 2026-12-02):
                // pasted decks land page by page, never
                // folded or adopted into earlier blocks.
                // A located insertion seam on the #30
                // wall names the landing folder (user
                // rulings 2026-12-11 / 2026-12-12: click
                // the seam to locate it, paste lands
                // there); without one, the wall's folder
                // filter stands as before.
                let folder = match self.page_ref.target.current() {
                    crate::page_ref_state::ActivationTarget::Seam(anchor)
                        if anchor.list.kind
                            == crate::page_ref_state::WorkspaceKind::ContentWall =>
                    {
                        if anchor.list.key.is_empty() {
                            None
                        } else {
                            Some(anchor.list.key.clone())
                        }
                    }
                    _ => self.content.folder_filter.clone(),
                };
                self.paste_import_files(files, folder, true);
            }
            PasteLanding::Unit | PasteLanding::DeckWall | PasteLanding::LocalWall { .. } => {
                self.say("整份 PPT 请到页面或索引页粘贴");
            }
        }
    }

    /// 从 PowerPoint / WPS 粘贴 (the 文件 menu entry): the
    /// EXPLICIT external channel (dual-channel separation
    /// 2026-12-02) — the user named the host as the source
    /// outright, so this gesture is the one that runs the
    /// bridge capture: it resolves the same landing Ctrl+V
    /// would, takes through clip_take_external (the capture,
    /// the seqfix guard and the honest failure arms all live
    /// there), and lands the captured pages where the
    /// landing table points. Since line R4 the internal
    /// fragment channel is gone, so there is no arbitration
    /// left to delegate from: this entry and the keyboard
    /// fall-through are the external channel's only doors.
    pub(crate) fn paste_dispatch_external(&mut self) {
        let Some(landing) = self.paste_landing() else {
            return;
        };
        if !self.need_identity_local("粘贴") {
            return;
        }
        paste_log(
            "paste_dispatch",
            &format!(
                "external landing={}",
                match landing {
                    PasteLanding::Wall => "Wall",
                    PasteLanding::Unit => "Unit",
                    PasteLanding::DeckWall => "DeckWall",
                    PasteLanding::LocalWall { .. } => "LocalWall",
                },
            ),
        );
        // Arm this gesture's resume, then take: if the take
        // starts a bridge capture, the poll replays this
        // entry when it lands and this pass ends at the
        // Pending arm.
        self.clip_cap_armed = Some(ClipResume::DispatchExternal);
        let nonce_before = self.toast_nonce;
        match self.clip_take_external() {
            ClipTake::Bytes(bytes) => match landing {
                PasteLanding::Wall => {
                    // Line R4: the fragment landing on the
                    // content wall retired with the legacy
                    // clipboard domain (ruling D3) — it
                    // minted legacy units the canonical wall
                    // never shows. The capture already homed
                    // the pages during the take
                    // (land_captured_fragment): they stand
                    // in the unified clipboard and in a fresh
                    // formal module in the local library.
                    if self.local.is_some() {
                        self.say("已从 PowerPoint / WPS 取回页面，已存入剪贴板");
                    } else {
                        self.say("粘贴失败：本地库不可用");
                    }
                }
                // The #31 old-face landing retired with its
                // face (line R3): every live Unit frame is
                // canonical, and the canonical face takes
                // paste through its own page-ref channel
                // (deck_bar/keys.rs) — this arm is inert.
                PasteLanding::Unit => {}
                PasteLanding::DeckWall => self.paste_into_deck_wall(&bytes),
                PasteLanding::LocalWall { from_all } => {
                    self.paste_create_local_deck(&bytes, from_all)
                }
            },
            ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
            // A capture is in flight: the poll replays this
            // entry when it lands.
            ClipTake::Pending => {}
            ClipTake::Empty(miss) => self.say_clip_miss(&miss),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The capture payload is built in group (position)
    /// order even if the landing hands its pages over
    /// unordered, and its source list is the landing group's
    /// own identity.
    #[test]
    fn captured_items_follow_group_order_and_name_the_group() {
        let landing = qimu_core::import::PasteFragmentLanding {
            module_id: "m".into(),
            version_id: "v".into(),
            language: "zh".into(),
            pages: vec![
                qimu_core::import::PastedPage {
                    page_id: "p2".into(),
                    reference_id: "r2".into(),
                    position: 7,
                },
                qimu_core::import::PastedPage {
                    page_id: "p1".into(),
                    reference_id: "r1".into(),
                    position: 3,
                },
            ],
        };
        let (items, source) = captured_clip_items(&landing, "g1");
        assert_eq!(
            items,
            vec![
                ClipItem {
                    reference_id: "r1".into(),
                    page_id: "p1".into(),
                },
                ClipItem {
                    reference_id: "r2".into(),
                    page_id: "p2".into(),
                },
            ]
        );
        assert_eq!(
            source,
            ListId::new(WorkspaceKind::UnitDetail, "group:g1".to_string())
        );
    }
}
