//! DeckCraft 控制会话：`DcMode` / `DcControl` / `dc_watch` 与会话方法。

// ================= DeckCraft handoff (present migration) ===============
// Design: ~/workspace/qimu-present-handoff/DESIGN.md. The showroom
// drill-down's three consumption views (play, reading, presenter)
// run in the DeckCraft desktop app; qimu only exports the deck
// (with notes), jumps, and takes the return. The control channel is
// DeckCraft's documented JSON-lines protocol (docs/control-protocol.md):
// one request object per line, one reply per line, `ok` + `result`/`error`.

use crate::*;
use super::*;

/// Which DeckCraft view a jump asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DcMode {
    /// Full-screen slide show (`show.start {reading: false}`).
    Play,
    /// DeckCraft's editable Normal view (`ui.set {view: "normal"}`).
    Normal,
    /// Full-screen show + presenter window (`show.presenter {on: true}`).
    Presenter,
    /// DeckCraft's slide sorter (`ui.set {view: "sorter"}`).
    Thumbnails,
    /// DeckCraft's notes-page view (`ui.set {view: "notesPage"}`).
    Notes,
}

impl DcMode {
    pub(crate) fn uses_editor_view(self) -> bool {
        matches!(self, Self::Normal | Self::Thumbnails | Self::Notes)
    }

    /// A show mode (Play / Presenter): the two modes the
    /// show slot serves. Show starts are fenced by the
    /// view-slots demarcation (phase 3, ruling 2026-12-01
    /// 00:43 — the five views never jump external): they
    /// never read the 「放映打开方式」 setting and never
    /// fall back to an external jump; the editor modes
    /// keep their transitional routing until their own
    /// phases land.
    pub(crate) fn is_show(self) -> bool {
        matches!(self, Self::Play | Self::Presenter)
    }
}

/// Events the DeckCraft watcher thread reports back to the UI thread.
pub(crate) enum DcEvent {
    /// The show was observed running and then ended. Carries the
    /// watcher generation that observed it (audit2 E-M9: an event
    /// already queued when a newer jump superseded its session
    /// used to be applied to the NEW session — the poll side now
    /// drops events whose generation is no longer current).
    ShowEnded(u64),
    /// The control channel is dead (instance closed or crashed).
    Gone(u64),
}

/// The managed DeckCraft instance (one per client, never the user's
/// own DeckCraft if they run one separately).
pub(crate) struct DcSession {
    pub(crate) child: std::process::Child,
    pub(crate) port: u16,
    /// DeckCraft's presenter_view flag before our jump, restored
    /// when the jump's show or session ends — on every exit path,
    /// via `dc_settle_presenter_flag` when the direct restore
    /// cannot run (B3). It is a persisted DeckCraft preference;
    /// our jump must not leak into the user's own use. None once
    /// settled.
    pub(crate) presenter_before: Option<bool>,
    /// The disposable copy handed to DeckCraft for this jump.
    pub(crate) file: std::path::PathBuf,
    pub(crate) auto_quit: bool,
}

/// One JSON-lines control connection to a DeckCraft instance.
pub(crate) struct DcControl {
    pub(crate) reader: std::io::BufReader<std::net::TcpStream>,
    pub(crate) writer: std::net::TcpStream,
    pub(crate) next_id: u64,
}

impl DcControl {
    pub(crate) fn connect(port: u16) -> std::io::Result<DcControl> {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let stream =
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(600))?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(3)))?;
        let _ = stream.set_nodelay(true);
        let writer = stream.try_clone()?;
        Ok(DcControl {
            reader: std::io::BufReader::new(stream),
            writer,
            next_id: 0,
        })
    }

    /// Send one request and wait for the reply with the same id.
    /// Non-matching lines are skipped (the protocol keeps one reply
    /// per request; nothing unsolicited is expected).
    pub(crate) fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        use std::io::{BufRead, Write};
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({ "id": id, "method": method, "params": params });
        let mut line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .map_err(|e| format!("控制通道写入失败：{e}"))?;
        let mut buf = String::new();
        loop {
            buf.clear();
            let n = self
                .reader
                .read_line(&mut buf)
                .map_err(|e| format!("控制通道读取失败：{e}"))?;
            if n == 0 {
                return Err("控制通道已断开".into());
            }
            let v: Value = match serde_json::from_str(&buf) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if v.get("id").and_then(|x| x.as_i64()) != Some(id as i64) {
                continue;
            }
            return match v.get("ok").and_then(|x| x.as_bool()) {
                Some(true) => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                _ => Err(v
                    .get("error")
                    .and_then(|x| x.as_str())
                    .unwrap_or("控制命令被拒绝")
                    .to_string()),
            };
        }
    }
}

/// Wait for a freshly launched DeckCraft to answer `ui.inspect` on
/// its control port (bounded ~12s). Returns the connection plus the
/// first inspect payload.
pub(crate) fn dc_wait_ready(port: u16) -> Option<(DcControl, Value)> {
    for _ in 0..48 {
        if let Ok(mut ctl) = DcControl::connect(port) {
            if let Ok(v) = ctl.call("ui.inspect", json!({})) {
                return Some((ctl, v));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    None
}

/// Watcher thread (auto-quit sessions only): polls `ui.inspect`
/// every ~1.2s. Once a show has been seen running, its end is
/// reported exactly once; five consecutive channel failures mean
/// the instance is gone. The generation counter kills watchers from
/// superseded sessions.
pub(crate) fn dc_watch(
    port: u16,
    gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    my_gen: u64,
    tx: std::sync::mpsc::Sender<DcEvent>,
) {
    let mut ctl: Option<DcControl> = None;
    let mut seen_showing = false;
    let mut sent_end = false;
    let mut errors = 0usize;
    loop {
        if gen.load(std::sync::atomic::Ordering::SeqCst) != my_gen {
            return;
        }
        if ctl.is_none() {
            ctl = DcControl::connect(port).ok();
        }
        let res = match &mut ctl {
            Some(c) => c.call("ui.inspect", json!({})),
            None => Err("connect".into()),
        };
        match res {
            Ok(v) => {
                errors = 0;
                let showing = v.get("showing").map(|s| !s.is_null()).unwrap_or(false);
                if showing {
                    seen_showing = true;
                } else if seen_showing && !sent_end {
                    sent_end = true;
                    let _ = tx.send(DcEvent::ShowEnded(my_gen));
                }
            }
            Err(_) => {
                ctl = None;
                errors += 1;
                if errors >= 5 {
                    let _ = tx.send(DcEvent::Gone(my_gen));
                    return;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
    }
}

impl App {
    /// Orchestrate one jump into the managed DeckCraft instance
    /// (design §2.3): reuse the instance when its control channel
    /// answers, otherwise launch it with `--control` on a free port;
    /// if the channel never comes up, degrade to a plain
    /// `deckcraft --show` launch and say so (Presenter refuses
    /// the degradation instead — the plain launch cannot set the
    /// presenter flag, B2). Editor views use
    /// `app.open` → `ui.set` → slide selection → `ui.focus`; shows
    /// set the presenter flag, then use `show.start`. The presenter
    /// flag is explicit because it is a persisted DeckCraft preference.
    /// Returns true when DeckCraft actually took the show
    /// (managed jump or the degraded plain launch); false when it
    /// could not be started at all — the doors above use this to
    /// hand the deck to the caller's own fallback (audit2 E-N2).
    pub(crate) fn dc_jump(&mut self, path: &std::path::Path, title: &str, mode: DcMode, from: usize) -> bool {
        let Some(bin) = deckcraft_app_path() else {
            self.msg = "未检测到 DeckCraft 桌面应用：播放、普通视图和演示者视图由 DeckCraft 提供，请先安装 DeckCraft 后再试".into();
            return false;
        };
        // Reuse probe: a fresh connection + inspect on the managed port.
        let mut live: Option<(DcControl, Value)> = None;
        if let Some(sess) = &mut self.dc {
            if let Ok(mut ctl) = DcControl::connect(sess.port) {
                if let Ok(v) = ctl.call("ui.inspect", json!({})) {
                    // B3: a presenter-flag restore an earlier
                    // session could not deliver is owed to this
                    // instance — pay it before this jump reads or
                    // sets the flag, and the value it restores is
                    // this jump's true "before".
                    if let Some(owed) = self.dc_presenter_pending_restore {
                        if ctl
                            .call(
                                "command",
                                json!({ "command": "show.presenter", "params": { "on": owed } }),
                            )
                            .is_ok()
                        {
                            self.dc_presenter_pending_restore = None;
                            sess.presenter_before = Some(owed);
                        }
                    }
                    if sess.presenter_before.is_none() {
                        sess.presenter_before = v
                            .get("ui")
                            // UiState is #[serde(rename_all = "camelCase")]:
                            // the wire key is presenterView; keep the
                            // snake_case spelling as a fallback.
                            .and_then(|u| {
                                u.get("presenterView").or_else(|| u.get("presenter_view"))
                            })
                            .and_then(|x| x.as_bool());
                    }
                    sess.file = path.to_path_buf();
                    sess.auto_quit = self.dc_auto_quit;
                    live = Some((ctl, v));
                }
            }
            if live.is_none() {
                // B3: the old session's flag bookkeeping settles
                // before its record goes away.
                self.dc_settle_presenter_flag();
                self.dc_forget(false);
            }
        }
        if live.is_none() {
            let Some(port) = dc_free_port() else {
                self.msg = "无法分配本地控制端口".into();
                return false;
            };
            let child = match std::process::Command::new(&bin)
                .arg("--control")
                .arg(port.to_string())
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    self.msg = format!("无法启动 DeckCraft：{e}");
                    return false;
                }
            };
            match dc_wait_ready(port) {
                Some((mut ctl, v)) => {
                    // B3: pay any presenter-flag restore an earlier
                    // session owed before this jump reads or sets
                    // the flag; the paid value is this jump's true
                    // "before".
                    let mut presenter_before = None;
                    if let Some(owed) = self.dc_presenter_pending_restore {
                        if ctl
                            .call(
                                "command",
                                json!({ "command": "show.presenter", "params": { "on": owed } }),
                            )
                            .is_ok()
                        {
                            self.dc_presenter_pending_restore = None;
                            presenter_before = Some(owed);
                        }
                    }
                    if presenter_before.is_none() {
                        presenter_before = v
                            .get("ui")
                            // UiState is #[serde(rename_all = "camelCase")]:
                            // the wire key is presenterView; keep the
                            // snake_case spelling as a fallback.
                            .and_then(|u| u.get("presenterView").or_else(|| u.get("presenter_view")))
                            .and_then(|x| x.as_bool());
                    }
                    self.dc = Some(DcSession {
                        child,
                        port,
                        presenter_before,
                        file: path.to_path_buf(),
                        auto_quit: self.dc_auto_quit,
                    });
                    live = Some((ctl, v));
                }
                None => {
                    if mode.uses_editor_view() {
                        self.msg = "DeckCraft 控制通道不可用，无法打开普通、缩略图或备注视图".into();
                        return false;
                    }
                    if matches!(mode, DcMode::Presenter) {
                        // B2: the degraded plain launch runs
                        // outside the control protocol, so it
                        // cannot set the presenter flag — starting
                        // it would silently turn the requested
                        // presenter view into a plain audience
                        // show. Refuse the degradation instead:
                        // the doors above fall back on false
                        // (showroom decks land in the built-in
                        // presenter, which has a speaker view) or
                        // surface this message.
                        let mut child = child;
                        let _ = child.kill();
                        let _ = child.wait();
                        self.msg = "DeckCraft 控制通道不可用：降级打开无法开启演示者视图，本次未打开".into();
                        return false;
                    }
                    // The channel never answered (e.g. the port was
                    // taken and DeckCraft only logged the failed
                    // bind): drop our instance and degrade to the
                    // plain command-line show.
                    let mut child = child;
                    let _ = child.kill();
                    let _ = child.wait();
                    return match std::process::Command::new(&bin)
                        .arg("--show")
                        .arg(path)
                        .spawn()
                    {
                        Ok(_) => {
                            self.msg = "已以降级模式在 DeckCraft 打开演示（控制通道不可用）".into();
                            true
                        }
                        Err(e) => {
                            self.msg = format!("无法启动 DeckCraft：{e}");
                            false
                        }
                    };
                }
            }
        }
        let (mut ctl, _inspect) = live.unwrap();
        let port = self.dc.as_ref().map(|s| s.port).unwrap_or(0);
        let run = (|| -> Result<(), String> {
            ctl.call(
                "app.open",
                json!({ "path": path.to_string_lossy().into_owned() }),
            )?;
            match mode {
                DcMode::Play => {
                    ctl.call(
                        "command",
                        json!({ "command": "show.presenter", "params": { "on": false } }),
                    )?;
                }
                DcMode::Presenter => {
                    ctl.call(
                        "command",
                        json!({ "command": "show.presenter", "params": { "on": true } }),
                    )?;
                }
                DcMode::Normal => {
                    ctl.call("ui.set", json!({ "view": "normal" }))?;
                }
                DcMode::Thumbnails => {
                    ctl.call("ui.set", json!({ "view": "sorter" }))?;
                }
                DcMode::Notes => {
                    ctl.call("ui.set", json!({ "view": "notesPage" }))?;
                }
            }
            if mode.uses_editor_view() {
                ctl.call(
                    "command",
                    json!({ "command": "slide.selectSlides", "params": { "indices": [from] } }),
                )?;
            } else {
                ctl.call("show.start", json!({ "from": from, "reading": false }))?;
            }
            let _ = ctl.call("ui.focus", json!({}));
            Ok(())
        })();
        let started = match run {
            Ok(()) => {
                self.msg = match mode {
                    DcMode::Play => format!("已在 DeckCraft 开始演示：{title}"),
                    DcMode::Normal => format!("已在 DeckCraft 打开普通视图：{title}"),
                    DcMode::Presenter => format!(
                        "已在 DeckCraft 开始演示：{title}（演示者视图已开启：观众画面在 DeckCraft 主窗口，演示者窗另行打开）"
                    ),
                    DcMode::Thumbnails => format!("已在 DeckCraft 打开缩略视图：{title}"),
                    DcMode::Notes => format!("已在 DeckCraft 打开备注视图：{title}"),
                };
                // A fresh watcher for this jump (auto-quit sessions
                // only); bumping the generation retires any watcher
                // from an earlier session.
                if self.dc_auto_quit && !mode.uses_editor_view() {
                    let gen = self
                        .dc_gen
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                        + 1;
                    let gen_arc = self.dc_gen.clone();
                    let tx = self.dc_tx.clone();
                    std::thread::spawn(move || dc_watch(port, gen_arc, gen, tx));
                }
                true
            }
            Err(e) => {
                // B3: the run may already have set the presenter
                // flag (show modes set it before show.start) —
                // restore the found value on this same connection
                // before reporting the failure, and mark the
                // session settled; if even that call fails, the
                // value is owed to the next connection instead.
                if matches!(mode, DcMode::Play | DcMode::Presenter) {
                    if let Some(prev) = self.dc.as_ref().and_then(|s| s.presenter_before) {
                        let restored = ctl
                            .call(
                                "command",
                                json!({ "command": "show.presenter", "params": { "on": prev } }),
                            )
                            .is_ok();
                        if let Some(sess) = &mut self.dc {
                            sess.presenter_before = None;
                        }
                        if !restored {
                            self.dc_presenter_pending_restore = Some(prev);
                        }
                    }
                }
                self.msg = format!("DeckCraft 跳转失败：{e}");
                false
            }
        };
        started
    }

    /// B3: deliver one presenter-flag restore over a fresh
    /// control connection. False when the value could not be
    /// delivered (channel dead or the command refused).
    pub(crate) fn dc_try_restore_presenter(port: u16, prev: bool) -> bool {
        match DcControl::connect(port) {
            Ok(mut ctl) => ctl
                .call(
                    "command",
                    json!({ "command": "show.presenter", "params": { "on": prev } }),
                )
                .is_ok(),
            Err(_) => false,
        }
    }

    /// B3: settle the managed session's presenter flag: restore
    /// the value the jump found, so our jump never leaks into the
    /// user's own DeckCraft use. When the channel cannot deliver
    /// the restore, the value is recorded as owed in
    /// `dc_presenter_pending_restore` and the next successful
    /// dc_jump connection pays it before anything else. The
    /// session is marked settled either way, so no exit path
    /// restores twice. Called on every path that ends a session
    /// or its show: auto-quit off at show end, channel Gone,
    /// child exit, and a superseded session in dc_jump.
    pub(crate) fn dc_settle_presenter_flag(&mut self) {
        let Some((port, prev)) = self
            .dc
            .as_ref()
            .and_then(|s| s.presenter_before.map(|p| (s.port, p)))
        else {
            return;
        };
        if let Some(sess) = &mut self.dc {
            sess.presenter_before = None;
        }
        if !Self::dc_try_restore_presenter(port, prev) {
            self.dc_presenter_pending_restore = Some(prev);
        }
    }

    /// Drop the managed-session record (retires its watcher via the
    /// generation counter). The DeckCraft process itself is left
    /// alone unless `kill` is set — dropping the Child handle does
    /// not kill it.
    pub(crate) fn dc_forget(&mut self, kill: bool) {
        self.dc_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(mut sess) = self.dc.take() {
            if kill {
                let _ = sess.child.kill();
            }
        }
    }

    /// Drain watcher events and child-exit bookkeeping; called once
    /// per frame from `eframe::App::ui` (next to the other channel
    /// drains). On show end with auto-quit on, the presenter flag is
    /// restored first, then `app.quit` closes DeckCraft gracefully —
    /// the frame stack underneath was never touched, so the user is
    /// back on the deck frame they left.
    pub(crate) fn dc_poll(&mut self) {
        while let Ok(ev) = self.dc_rx.try_recv() {
            match ev {
                DcEvent::ShowEnded(gen) => {
                    // Audit2 E-M9: a queued event from a superseded
                    // session must not restore flags on, or quit,
                    // the session that replaced it.
                    if gen != self.dc_gen.load(std::sync::atomic::Ordering::SeqCst) {
                        continue;
                    }
                    let auto = self.dc.as_ref().map(|s| s.auto_quit).unwrap_or(false);
                    if auto {
                        if let Some(sess) = &self.dc {
                            if let Ok(mut ctl) = DcControl::connect(sess.port) {
                                if let Some(prev) = sess.presenter_before {
                                    let _ = ctl.call(
                                        "command",
                                        json!({ "command": "show.presenter", "params": { "on": prev } }),
                                    );
                                }
                                let _ = ctl.call("app.quit", json!({}));
                            } else if sess.presenter_before.is_some() {
                                // B3: the channel is already dead,
                                // so the restore cannot be delivered
                                // here — it is owed to the next
                                // connection instead of leaking.
                                self.dc_presenter_pending_restore = sess.presenter_before;
                            }
                        }
                        self.dc_forget(false);
                    } else if self.dc.is_some() {
                        // B3: the show ended; the flag our jump set
                        // must not leak into the user's own
                        // DeckCraft use just because auto-quit is
                        // off. The session record stays (DeckCraft
                        // still holds the deck), with the flag
                        // settled.
                        self.dc_settle_presenter_flag();
                    }
                }
                DcEvent::Gone(gen) => {
                    if gen != self.dc_gen.load(std::sync::atomic::Ordering::SeqCst) {
                        continue;
                    }
                    let dead = match &self.dc {
                        Some(sess) => DcControl::connect(sess.port).is_err(),
                        None => false,
                    };
                    if dead {
                        // B3: settle the flag before the record
                        // goes away (the channel is dead, so this
                        // records the value as owed).
                        self.dc_settle_presenter_flag();
                        self.dc_forget(false);
                    }
                }
            }
        }
        let exited = match &mut self.dc {
            Some(sess) => matches!(sess.child.try_wait(), Ok(Some(_))),
            None => false,
        };
        if exited {
            // B3: same settlement as the Gone path — the process
            // is gone, so the restore is recorded as owed.
            self.dc_settle_presenter_flag();
            self.dc_forget(false);
        }
    }
}
