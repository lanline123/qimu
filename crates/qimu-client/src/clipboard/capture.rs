//! 外部捕获探针：宿主剪贴板捕获的门控、轮询与恢复，take 仲裁的外部一侧。

use super::*;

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
pub(super) enum ClipTake {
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
pub(super) enum ClipResume {
    /// The 文件 menu's 从 PowerPoint / WPS 粘贴
    /// (clipboard.rs::paste_dispatch_external).
    DispatchExternal,
    /// 「粘贴 PPT 页新建」 (content.rs::create_unit_from_paste).
    PasteNew,
}

/// What the capture gate hands a paste gesture (paste
/// hardening 2026-12-02): either a finished worker's outcome
/// to interpret now, or word that a capture is in flight and
/// the gesture must stop (the poll resumes the recorded
/// gesture when it lands).
pub(super) enum CaptureGate {
    Outcome(Result<qimu_bridge::CaptureOutcome, String>),
    Pending,
}

/// How long a capture may run before the poll calls it: the
/// host is wedged (a modal dialog, a busy STA) and the paste
/// is cancelled with the timeout line. The worker thread is
/// left to its fate — a later paste starts a fresh one.
pub(super) const CLIP_CAPTURE_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(8);

/// Why the bridge capture missed, mirrored from the two miss
/// arms of `qimu_bridge::CaptureOutcome`.
pub(super) enum ClipMiss {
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
pub(super) fn probe_has_host_slides(probe: &qimu_bridge::ClipboardProbe) -> bool {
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
    /// The internal channel's take (dual-channel separation,
    /// technical review adopted 2026-12-02): the in-app
    /// fragment is the ONLY source this take knows — no
    /// system-clipboard sequence probe, no format probe, no
    /// bridge capture, no host attach. Zero bridge calls on
    /// this path: an in-app paste lands, or honestly reports
    /// the empty in-app clipboard, no matter what PowerPoint
    /// / WPS — or any other application — has done to the
    /// system clipboard since the copy. WHICH channel serves
    /// a gesture is decided one layer up, by the unified
    /// arbitration (paste_route below — user ruling
    /// 2026-12-02 14:42): this take is what the internal
    /// route runs, and it stays exactly this pure; the
    /// sequence counter and the format probe live in the
    /// arbitration, never in here.
    pub(crate) fn clip_take(&mut self) -> ClipTake {
        paste_log(
            "clip_take",
            &format!("entry (internal) ppt_clip={}", self.ppt_clip.is_some()),
        );
        if self.ppt_clip.is_some() {
            return self
                .clip_take_in_app()
                .unwrap_or(ClipTake::Empty(ClipMiss::InAppEmpty));
        }
        ClipTake::Empty(ClipMiss::InAppEmpty)
    }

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
                "entry (external) ppt_clip={} armed_resume={}",
                self.ppt_clip.is_some(),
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
                        self.clip_store(&bytes, qimu_bridge::host_display_name(&host), false, "host");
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
                // never the stale fragment — so with a readable
                // fragment on hand this fails honestly with the
                // same host-not-running line the Empty miss
                // produces at the caller; an unreadable fragment
                // keeps its own failure line; with no fragment at
                // all the Empty miss is preserved verbatim. The
                // sequence is NOT adopted either (freshfix
                // 2026-12-02): adopting would flatten the baseline
                // onto content that was never captured, and if a
                // host later comes up holding those very slides,
                // every subsequent paste would keep serving the
                // fragment without ever probing again. With the
                // baseline left stale, the next paste re-probes
                // and retries the capture.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    Some(ClipTake::Bytes(_))
                    | Some(ClipTake::Empty(_))
                    | Some(ClipTake::Pending) => {
                        self.say_clip_miss(&ClipMiss::NoHost);
                        ClipTake::Failed
                    }
                    None => ClipTake::Empty(ClipMiss::NoHost),
                }
            }
            Ok(qimu_bridge::CaptureOutcome::NoSlides(host)) => {
                paste_log("clip_take", &format!("capture outcome NoSlides host={host}; NOT serving in-app fragment, sequence not adopted"));
                // A host ran but yielded no slides for content
                // the user demonstrably copied (the sequence
                // moved). Serving the in-app fragment here would
                // silently paste stale pages (freshfix
                // 2026-12-02), so with a readable fragment on
                // hand this fails honestly with the same
                // no-slides line the Empty miss produces at the
                // caller; an unreadable fragment keeps its own
                // failure line; with no fragment at all the
                // Empty miss is preserved verbatim. The sequence
                // is not adopted, so the next paste retries the
                // capture.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    Some(ClipTake::Bytes(_))
                    | Some(ClipTake::Empty(_))
                    | Some(ClipTake::Pending) => {
                        self.say(craft_i18n::fmt(
                            tr("没有从 {host} 取到页面（请确认已在 {host} 中复制页面）"),
                            &[("host", qimu_bridge::host_display_name(&host))],
                        ));
                        ClipTake::Failed
                    }
                    None => ClipTake::Empty(ClipMiss::NoSlides(host)),
                }
            }
            Err(e) => {
                paste_log("clip_take", &format!("capture outcome Err: {e}; keeping sequence baseline, NOT serving in-app fragment"));
                // Do not adopt the changed sequence on a COM error: the next
                // paste retries host capture instead of masking a copied page.
                // And do not serve the in-app fragment either (freshfix
                // 2026-12-02): the user copied new pages and the capture
                // failed — silently pasting the old fragment made that
                // failure invisible. Fail with the capture error itself;
                // an unreadable fragment keeps its own failure line.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    _ => {
                        self.say(craft_i18n::fmt(
                            tr("读取 PowerPoint / WPS 剪贴板失败：{e}"),
                            &[("e", &e)],
                        ));
                        ClipTake::Failed
                    }
                }
            }
        }
    }

    /// Read the persisted in-app clipboard as a fallback only.
    /// None means there is no in-app clipboard; Some(Failed)
    /// means its badge exists but its fragment file is unreadable.
    fn clip_take_in_app(&mut self) -> Option<ClipTake> {
        if self.ppt_clip.is_none() {
            return None;
        }
        match std::fs::read(clip_fragment_path()) {
            Ok(bytes) => {
                paste_log(
                    "clip_take",
                    &format!("in-app fallback hit, {} bytes", bytes.len()),
                );
                Some(ClipTake::Bytes(bytes))
            }
            Err(e) => {
                paste_log("clip_take", &format!("in-app fallback read err: {e}"));
                self.say(format!("PPT 剪贴板内容读取失败（{e}），请重新复制"));
                Some(ClipTake::Failed)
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

    /// The throttled external half of the paste buttons'
    /// light (deck_bar.rs; clipboard arbitration
    /// 2026-12-02): the bridge's user32 format/owner probe,
    /// cached for one second so the render path leans on
    /// the clipboard lock at most once per second, and
    /// consulted only while no in-app fragment stands (the
    /// bar checks that side itself). No COM probe feeds
    /// this — the retired bridge_host_running stays
    /// retired; the probe is the same evidence the
    /// arbitration routes on, so the light and the gesture
    /// can disagree only within the cache's second.
    pub(crate) fn clip_probe_external(&mut self) -> bool {
        if let Some((at, hit)) = self.clip_probe_cache {
            if at.elapsed() < std::time::Duration::from_secs(1) {
                return hit;
            }
        }
        let probe = qimu_bridge::platform_bridge().clipboard_probe();
        let hit = probe_has_host_slides(&probe);
        self.clip_probe_cache = Some((std::time::Instant::now(), hit));
        hit
    }
}
