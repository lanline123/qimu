//! 放映域：DeckCraft 控制会话（DcMode/DcControl/dc_watch）、放映编排、普通/演示者视图打开路径与讲稿同步。

use super::*;


// ================= DeckCraft handoff (present migration) ===============
// Design: ~/workspace/qimu-present-handoff/DESIGN.md. The showroom
// drill-down's three consumption views (play, reading, presenter)
// run in the DeckCraft desktop app; qimu only exports the deck
// (with notes), jumps, and takes the return. The control channel is
// DeckCraft's documented JSON-lines protocol (docs/control-protocol.md):
// one request object per line, one reply per line, `ok` + `result`/`error`.

/// Which DeckCraft view a jump asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DcMode {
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
    pub(super) fn uses_editor_view(self) -> bool {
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
    pub(super) fn is_show(self) -> bool {
        matches!(self, Self::Play | Self::Presenter)
    }
}

/// Events the DeckCraft watcher thread reports back to the UI thread.
pub(super) enum DcEvent {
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
pub(super) struct DcSession {
    pub(super) child: std::process::Child,
    pub(super) port: u16,
    /// DeckCraft's presenter_view flag before our jump, restored
    /// when the jump's show or session ends — on every exit path,
    /// via `dc_settle_presenter_flag` when the direct restore
    /// cannot run (B3). It is a persisted DeckCraft preference;
    /// our jump must not leak into the user's own use. None once
    /// settled.
    pub(super) presenter_before: Option<bool>,
    /// The disposable copy handed to DeckCraft for this jump.
    pub(super) file: std::path::PathBuf,
    pub(super) auto_quit: bool,
}

/// One JSON-lines control connection to a DeckCraft instance.
pub(super) struct DcControl {
    pub(super) reader: std::io::BufReader<std::net::TcpStream>,
    pub(super) writer: std::net::TcpStream,
    pub(super) next_id: u64,
}

impl DcControl {
    pub(super) fn connect(port: u16) -> std::io::Result<DcControl> {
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
    pub(super) fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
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
pub(super) fn dc_wait_ready(port: u16) -> Option<(DcControl, Value)> {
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
pub(super) fn dc_watch(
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

/// Built-in presenter state (prototype playDlg, A28). One deck,
/// flattened to (version_id, page) pairs like the showroom deck
/// view builds them; scripts align with the flattened pages.
pub(super) struct PresentState {
    pub(super) title: String,
    pub(super) pages: Vec<(String, usize)>,
    pub(super) scripts: Vec<String>,
    pub(super) cur: usize,
    pub(super) speaker: bool,
    pub(super) blackout: bool,
    pub(super) started: std::time::Instant,
}
impl App {
    /// Materialize a showroom deck for a DeckCraft jump (or for the
    /// system-app path): the export always carries the speaker
    /// scripts as PPTX notes (`include_notes`) — without them the
    /// DeckCraft presenter view has an empty notes pane (the design's
    /// §1.5 finding: the pre-handoff client never sent this flag, so
    /// exported decks had no notes). The file is a disposable copy
    /// under ~/.qimu/present/, named by item id + a content stamp so
    /// a same-title re-export never reads back a stale deck; older
    /// copies in the directory are swept (best effort — a copy still
    /// open in DeckCraft simply fails to delete on Windows).
    pub(super) fn export_for_present(&mut self, item_id: &str) -> Result<(std::path::PathBuf, i64), String> {
        let t0 = std::time::Instant::now();
        // Local-first (the discipline export_showroom_pptx and the
        // unit/index present paths already follow): a deck that
        // lives in the local library is assembled in-process, with
        // the notes carried the same way (assemble_showroom_deck's
        // include_notes). This road was missing here, and the
        // server-only export made 开始演示 / 演示者视图 dead on
        // every local deck: with no server holding the deck the
        // export failed, and present_via_deckcraft reads any
        // export failure as a refusal (returns true), so no
        // fallback ever ran. A local assembly failure falls back
        // to the server export below, unchanged (T1 discipline).
        let local_bytes = match &self.local {
            Some(local) => match local.assemble_showroom_deck(item_id, true) {
                Some(Ok(v)) => Some(v),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                    None
                }
                None => None,
            },
            None => None,
        };
        let (bytes, page_count) = match local_bytes {
            Some(v) => v,
            None => {
                let v = self.call(
                    "POST",
                    &format!("/v1/showroom/{item_id}/export"),
                    Some(json!({ "kind": "personal", "include_notes": true })),
                )?;
                let data = v
                    .get("data_base64")
                    .and_then(|x| x.as_str())
                    .ok_or("导出响应缺少稿件数据")?;
                (b64d(data)?, i(&v, "page_count"))
            }
        };
        let dir = qimu_home().join("present");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{item_id}-{}.pptx", dc_content_stamp(&bytes)));
        std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        // Audit2 E-L4: the sweep used to delete every other copy in
        // present/ — including the file the live DeckCraft session
        // is showing right now (its session record names it), which
        // an external reader re-reading by path would lose mid-show.
        let live_file = self.dc.as_ref().map(|sess| sess.file.clone());
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p != path
                    && live_file.as_deref() != Some(&p)
                    && p.extension().map(|x| x == "pptx").unwrap_or(false)
                {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        crate::perf_log(&format!(
            "show.byte export_for_present item={} deck_bytes={} ms={}",
            item_id,
            bytes.len(),
            t0.elapsed().as_millis()
        ));
        Ok((path, page_count))
    }

    /// The status line of a started hosted show, shared by
    /// the byte road (`start_hosted_show`) and the direct
    /// road (`start_hosted_show_direct`) so both report the
    /// start — and any load damage — in identical words.
    fn show_start_message(
        mode: DcMode,
        title: &str,
        arranged: bool,
        d: &hosted_show::DamageNote,
    ) -> String {
        let mut msg = match mode {
            DcMode::Play => format!("已开始演示：{title}"),
            DcMode::Presenter => {
                if arranged {
                    format!("已开始演示：{title}（演示者视图：演示者在主屏，观众画面在第二块屏幕）")
                } else {
                    format!("已开始演示：{title}（演示者视图）")
                }
            }
            DcMode::Normal | DcMode::Thumbnails | DcMode::Notes => unreachable!(),
        };
        let mut notes = Vec::new();
        if d.lost_slides > 0 {
            notes.push(format!("{} 页未能读取", d.lost_slides));
        }
        if d.damaged_media > 0 {
            notes.push(format!("{} 处媒体损坏", d.damaged_media));
        }
        if d.missing_fonts > 0 {
            notes.push(format!("{} 个字体不可用", d.missing_fonts));
        }
        if d.import_warnings > 0 {
            notes.push(format!("{} 条导入警告", d.import_warnings));
        }
        if !notes.is_empty() {
            msg += &format!("（注意：{}）", notes.join("、"));
        }
        msg
    }

    /// Start an in-process hosted show (T2, DeckCraft transplant
    /// strategy (b)) on deck bytes and make it the App's hosted
    /// guest: from the next frame the eframe App forwards logic /
    /// raw_input_hook / ui to it until its show ends. The display
    /// count is NOT injected (D1 final ruling, 2026-11-24 14:24:
    /// upstream Windows factory behavior — DeckCraft's own Windows
    /// build never injects it either — so Presenter View opens on
    /// a single screen too). Load damage is reported in the status
    /// message instead of degrading silently.
    pub(super) fn start_hosted_show(
        &mut self,
        title: &str,
        bytes: &[u8],
        mode: DcMode,
        from: usize,
    ) -> Result<(), String> {
        if mode.uses_editor_view() {
            return Err("普通视图使用内嵌编辑器；缩略图和备注视图需要 DeckCraft 桌面应用".into());
        }
        // The show slot (view slots phase 3): a new show
        // closes the old one — tear an occupied slot down
        // with the natural-end teardown before this start
        // proceeds. Normally the slot is already empty
        // (App::ui reaps a finished show before any start
        // can be issued); this keeps the replacement true
        // at the ownership point.
        self.close_show_slot();
        // Presenter dual-screen arrangement (ruling 2026-12-01,
        // completing 方案甲 of 2026-11-30): with a second display
        // connected, a Presenter start arranges the two screens
        // before the guest starts — the client's own window goes
        // to screen 2 (in DeckCraft's model the audience picture
        // is the host root viewport going fullscreen, so it lands
        // on that display) and the guest is told to open its
        // presenter window on screen 1, the primary display.
        // Play starts and single-display starts arrange nothing,
        // and a failed start rolls the move back immediately
        // (the restore on show end lives in App::ui's
        // hosted-end branch).
        let (arranged, presenter_pos) = if matches!(mode, DcMode::Presenter) {
            match self.presenter_arrange_screens() {
                Some(pos) => (true, Some(pos)),
                None => (false, None),
            }
        } else {
            (false, None)
        };
        let t0 = std::time::Instant::now();
        let show = match hosted_show::HostedShow::start(title, bytes, mode, from, None, presenter_pos) {
            Ok(show) => show,
            Err(e) => {
                if arranged {
                    self.presenter_restore_main_window();
                }
                return Err(e);
            }
        };
        crate::perf_log(&format!(
            "show.byte title={} deck_bytes={} load_ms={}",
            title,
            bytes.len(),
            t0.elapsed().as_millis()
        ));
        let d = show.damage;
        self.view_slots.show = Some(show);
        self.msg = Self::show_start_message(mode, title, arranged, &d);
        Ok(())
    }

    /// The direct road's hosted start (direct_show.rs; user
    /// ruling 2026-12-01 — the internal path drops PPTX
    /// entirely): build the deck's model from its page
    /// entities in the resident store and adopt it into a
    /// fresh guest. No assembled bytes, no file, no base64,
    /// no whole-deck parse anywhere on this path. The
    /// presenter dual-screen arrangement （屏1 演示者 /
    /// 屏2 观众） and its rollback, and the start message,
    /// are the byte road's own, shared verbatim.
    pub(super) fn start_hosted_show_direct(
        &mut self,
        title: &str,
        spec: &crate::direct_show::ShowDeckSpec,
        mode: DcMode,
        from: usize,
    ) -> Result<(), String> {
        if mode.uses_editor_view() {
            return Err("普通视图使用内嵌编辑器；缩略图和备注视图需要 DeckCraft 桌面应用".into());
        }
        let from = if spec.page_count() > 0 {
            from.min(spec.page_count() - 1)
        } else {
            0
        };
        let t0 = std::time::Instant::now();
        let (doc, build_damage) = self.show_models.build(spec)?;
        // The show slot (view slots phase 3): a new show
        // closes the old one first, exactly as on the byte
        // road's start (see start_hosted_show) — after the
        // build, so a build failure leaves an occupied
        // slot untouched.
        self.close_show_slot();
        let (arranged, presenter_pos) = if matches!(mode, DcMode::Presenter) {
            match self.presenter_arrange_screens() {
                Some(pos) => (true, Some(pos)),
                None => (false, None),
            }
        } else {
            (false, None)
        };
        let show = match hosted_show::HostedShow::start_direct(
            title,
            doc,
            build_damage,
            mode,
            from,
            None,
            presenter_pos,
        ) {
            Ok(show) => show,
            Err(e) => {
                if arranged {
                    self.presenter_restore_main_window();
                }
                return Err(e);
            }
        };
        let d = show.damage;
        self.view_slots.show = Some(show);
        self.msg = Self::show_start_message(mode, title, arranged, &d);
        crate::perf_log(&format!(
            "show.direct title={} pages={} total_ms={}",
            title,
            spec.page_count(),
            t0.elapsed().as_millis()
        ));
        Ok(())
    }

    /// Try the direct road for a resolved spec; the doors
    /// call this before their byte road. True = the show
    /// started (the door is done). False = run the byte
    /// road exactly as before. The gates, in order: the
    /// direct switch (default ON since the 2026-12-01
    /// ruling; only the `QIMU_DIRECT_SHOW=0` ops kill
    /// switch turns it off — see direct_show.rs), and a
    /// non-editor mode. The 「放映打开方式」 setting is
    /// NOT a gate here (view-slots demarcation, phase 3):
    /// its old engine condition was operative only for
    /// show modes — editor modes refuse below regardless —
    /// and a show start never routes by the setting any
    /// more. A build or start failure is NOT a refusal:
    /// it is counted, logged, and the byte road runs —
    /// whole-deck fallback, never a mix.
    pub(super) fn try_direct_show(
        &mut self,
        title: &str,
        spec: &crate::direct_show::ShowDeckSpec,
        mode: DcMode,
        from: usize,
    ) -> bool {
        if !crate::direct_show::direct_show_enabled() || mode.uses_editor_view() {
            return false;
        }
        match self.start_hosted_show_direct(title, spec, mode, from) {
            Ok(()) => true,
            Err(e) => {
                self.show_models.stats.fallbacks += 1;
                eprintln!("[qimu] 直构放映失败，回退字节路：{e}");
                crate::perf_log(&format!(
                    "show.fallback title={} pages={} err={e}",
                    title,
                    spec.page_count()
                ));
                false
            }
        }
    }

    /// Compose a direct spec for a multi-select page
    /// sequence (the Pages door): every selected page
    /// resolved to its entity, carrying the note the
    /// selection resolved for it — the composition
    /// `share_pages_bytes` assembles, stopped at the
    /// model. `None` when any page has no entity to
    /// resolve to: the byte road may still serve it from
    /// stored fragments or the REST fallback.
    pub(super) fn pages_deck_spec(
        &self,
        pages: &[ShowroomPage],
    ) -> Option<crate::direct_show::ShowDeckSpec> {
        let local = self.local.as_ref()?;
        let mut spec_pages = Vec::with_capacity(pages.len());
        let mut scripts = Vec::with_capacity(pages.len());
        for page in pages {
            spec_pages.push(local.page_spec_at(&page.version_id, page.slot)?);
            scripts.push(page.note.clone());
        }
        Some(crate::direct_show::ShowDeckSpec {
            pages: spec_pages,
            scripts,
            personalize: None,
        })
    }

    /// Presenter dual-screen arrangement (user ruling
    /// 2026-12-01; completes 方案甲 of 2026-11-30, which moved
    /// the main window but left the presenter window's landing
    /// to the OS): with at least two displays connected,
    /// screen 1 — the primary display — takes the Presenter
    /// View and screen 2 — the first non-primary display in
    /// winit's enumeration order — takes the audience picture.
    ///
    /// DeckCraft's window model defines the two windows but
    /// no placement for either (fork audit 2026-12-01: the
    /// audience is the host root viewport fullscreened in
    /// place, the presenter window is built with title + size
    /// only, and neither the library, nor DeckCraft's own app
    /// entry, nor its settings name a display for anything),
    /// so the host supplies the missing placement inside that
    /// model: this function moves the client's own window
    /// onto screen 2 (the guest's root-viewport fullscreen
    /// follows it there) and returns the point the guest must
    /// open its presenter window at, which the caller hands
    /// to `HostedShow` as a service (`Services::presenter_pos`
    /// in the fork).
    ///
    /// Returns `None` — and moves nothing — with fewer than
    /// two displays, no captured window handle, or no display
    /// distinct from the primary (mirrored outputs): the show
    /// still starts, both windows on the one screen (D1). A
    /// move actually made records the window's original
    /// physical outer position in `presenter_moved_from` for
    /// the end-of-show restore; a window already on screen 2
    /// is left where it is and needs no restore. The move is
    /// winit physical pixels, so mixed per-monitor scaling
    /// does not distort it; the returned presenter point is
    /// egui screen points — physical ÷ the primary display's
    /// scale factor, inset from its top-left corner — the
    /// unit `ViewportBuilder::with_position` speaks.
    pub(super) fn presenter_arrange_screens(&mut self) -> Option<egui::Pos2> {
        let window = self.winit_window.clone()?;
        let monitors: Vec<winit::monitor::MonitorHandle> = window.available_monitors().collect();
        if monitors.len() < 2 {
            return None;
        }
        // Displays are keyed by (position, size): eagerly typed
        // tuples, because an untyped closure over the monitors
        // leaves the position type ambiguous (E0282 — the
        // lesson the 方案甲 code recorded).
        let key = |m: &winit::monitor::MonitorHandle| {
            let p = m.position();
            let sz = m.size();
            (p.x, p.y, sz.width, sz.height)
        };
        // Screen 1: the primary display. winit names it
        // directly; the fallbacks are the display at the
        // physical origin (the virtual desktop's origin is the
        // primary display's top-left corner), then simply the
        // first display listed.
        let primary = window
            .primary_monitor()
            .filter(|pm| monitors.iter().any(|m| key(m) == key(pm)))
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.position().x == 0 && m.position().y == 0)
                    .cloned()
            })
            .or_else(|| monitors.first().cloned())?;
        let pkey = key(&primary);
        // Screen 2: the first display that is not screen 1.
        let second = monitors.iter().find(|m| key(m) != pkey).cloned()?;
        // Move the client's own window onto screen 2 unless it
        // is already there. "There" is its current display, or —
        // when winit cannot name one — the display holding its
        // outer top-left corner.
        let on_second = match window.current_monitor() {
            Some(cm) => key(&cm) == key(&second),
            None => window.outer_position().map_or(false, |o| {
                let p = second.position();
                let sz = second.size();
                o.x >= p.x && o.x < p.x + sz.width as i32 && o.y >= p.y && o.y < p.y + sz.height as i32
            }),
        };
        if !on_second {
            if let Ok(origin) = window.outer_position() {
                let tp = second.position();
                self.presenter_moved_from = Some((origin.x, origin.y));
                window.set_outer_position(winit::dpi::PhysicalPosition::new(tp.x, tp.y));
            }
        }
        // The presenter window's target point: the primary
        // display's top-left corner, inset so the window's
        // frame clears the screen corner, in egui screen
        // points (the primary display's own scale factor is
        // the divisor — the window is being sent to it).
        let scale = primary.scale_factor() as f32;
        let pp = primary.position();
        let inset = 40.0;
        Some(egui::pos2(pp.x as f32 / scale + inset, pp.y as f32 / scale + inset))
    }

    /// Undo a presenter dual-screen move: put the main window
    /// back at the physical position recorded by
    /// `presenter_arrange_screens`. No-op when no move is in
    /// effect. Called when the hosted show ends (App::ui's
    /// hosted-end branch — the guest has already exited fullscreen
    /// in its finish path) and when a Presenter start fails after
    /// moving, so the client never stays stranded on the audience
    /// display without a show.
    pub(super) fn presenter_restore_main_window(&mut self) {
        let Some((x, y)) = self.presenter_moved_from.take() else {
            return;
        };
        if let Some(window) = &self.winit_window {
            window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        }
    }

    /// Present a showroom item (T2). The export always carries the
    /// speaker scripts as PPTX notes (`include_notes`, see
    /// export_for_present) — without them the presenter view has an
    /// empty notes pane; permission refusals arrive as export
    /// errors, so a refused item never presents (contract §2.2,
    /// unchanged). The primary path is the in-process hosted show
    /// on the exported bytes. For show modes (Play / Presenter)
    /// that is also the last path inside the client (view-slots
    /// demarcation, phase 3): hosting failure returns false and
    /// the caller lands on the built-in presenter — the external
    /// DeckCraft jump behind this door serves only the editor
    /// modes' transitional routing, and the install prompt with
    /// it (ruling 2026-11-24). The hosted failure is always
    /// surfaced, never silent.
    pub(super) fn present_via_deckcraft(
        &mut self,
        item_id: &str,
        title: &str,
        mode: DcMode,
        from: usize,
    ) -> bool {
        // The direct road first (when its switch is on): a
        // local item resolves to its page entities and opens
        // with no export at all — no assembled file, no
        // re-parse. A spec resolution error is NOT surfaced
        // here: export_for_present below reproduces it on
        // the byte road, server fallback included, exactly
        // as before this road existed.
        let spec = self
            .local
            .as_ref()
            .and_then(|l| l.showroom_deck_spec(item_id, true));
        let spec_missing = spec.is_none();
        if let Some(Ok(spec)) = spec {
            if self.try_direct_show(title, &spec, mode, from) {
                return true;
            }
        }
        let (path, page_count) = match self.export_for_present(item_id) {
            Ok(v) => v,
            Err(e) => {
                // Stays `true` on purpose (audit2 E-N2 disposition):
                // an export refusal — no permission, takedown — is
                // a *refused* presentation, not a failed engine.
                // Returning false here would route a deck the user
                // may not present into the built-in presenter and
                // defeat the refusal (the permission-refusal
                // discipline: gates sit at the action point).
                self.msg = format!("演示失败：{e}");
                return true;
            }
        };
        // The temporary-cache road (temp_cache.rs, user ruling
        // 2026-12-01): a deck with NO local resolution at all —
        // the server-issued case — has just been materialized
        // as whole bytes by the export above. Split those bytes
        // into the local temporary page cache and direct-
        // construct from it, instead of running the byte road
        // on every open; a second open hits the cache. The
        // export's own refusal discipline is untouched (this
        // runs only after a successful export), and a split
        // failure leaves the byte road below exactly as it was.
        if spec_missing && self.temp_gates_open(mode) {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Some(spec) = self.temp_deck_spec(title, &bytes, mode) {
                    if self.try_direct_show(title, &spec, mode, from) {
                        return true;
                    }
                }
            }
        }
        self.open_deck_views_path(title, &path, page_count, mode, from)
    }

    /// THE unified view opener (views unification, user ruling
    /// 2026-11-25): the bottom-bar views — 播放 / 普通视图 /
    /// 演示者视图 — are one action, "open an index", and every
    /// object kind resolves to deck bytes + a title and lands
    /// here (a single page is a one-page index, a content block a
    /// multi-page index, an index an index of blocks, a showroom
    /// deck a published index, a history version a frozen page
    /// sequence). The three views are only this entry's mode
    /// parameter. `start_hosted_show` is the one show engine; the
    /// external DeckCraft jump is the next fallback. A non-default
    /// 设置「放映打开方式」pre-empts that order at the top of
    /// this entry (and of its path-fed twin): the chosen engine
    /// takes the open outright, with its own failure reporting.
    /// Show modes (Play / Presenter) are excepted since the
    /// view-slots demarcation (phase 3, ruling 2026-12-01
    /// 00:43): they delegate to open_show_views at the top and
    /// never reach the pre-emption or the jump — the setting
    /// and the external fallback below now serve only the
    /// editor modes' transitional routing, until phases 2 / 4
    /// retire those branches with their kinds' slot paths.
    /// When NEITHER
    /// engine could start the show this returns false (audit2
    /// E-N2 disposition): showroom callers then fall back to the
    /// built-in presenter, and the doors without a fallback wired
    /// (units, indexes) surface the reason left in `msg` — the
    /// hosted failure is always surfaced, never silent. The
    /// showroom path's discipline is preserved exactly: the start
    /// page is clamped to the deck.
    pub(super) fn open_deck_views(
        &mut self,
        title: &str,
        bytes: &[u8],
        page_count: i64,
        mode: DcMode,
        from: usize,
    ) -> bool {
        let from = if page_count > 0 {
            from.min(page_count as usize - 1)
        } else {
            0
        };
        if mode.is_show() {
            return self.open_show_views(title, bytes, mode, from);
        }
        // 设置「放映打开方式」routes the open before the default
        // engine order below runs (ruling 2026-11-25): DeckCraft
        // jumps as the primary path, PowerPoint takes the bytes
        // through the bridge. Both report their own failures and
        // never fall through to here.
        if self.present_engine == PresentEngine::DeckCraft {
            let dir = qimu_home().join("present");
            let path = dir.join(format!("open-{}.pptx", dc_content_stamp64(bytes)));
            if let Err(e) =
                std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, bytes))
            {
                self.msg = format!("DeckCraft 打开失败：写出演示副本失败：{e}");
                return true;
            }
            return self.open_via_deckcraft_primary(&path, title, mode, from);
        }
        if self.present_engine == PresentEngine::PowerPoint {
            return self.open_via_powerpoint(title, bytes, mode, from);
        }
        let hosted_err = match self.start_hosted_show(title, bytes, mode, from) {
            Ok(()) => return true,
            Err(e) => e,
        };
        if deckcraft_app_path().is_none() {
            self.msg = format!(
                "进程内放映不可用（{hosted_err}），且未检测到 DeckCraft 桌面应用：请先安装 DeckCraft 后再试"
            );
            return false;
        }
        // The jump needs a file: materialize a disposable copy
        // under the same present/ directory the showroom export
        // uses (its sweep collects these too), named by the
        // full-width content stamp so a re-open never reads back
        // a stale deck (audit2 E-N3).
        let dir = qimu_home().join("present");
        let path = dir.join(format!("open-{}.pptx", dc_content_stamp64(bytes)));
        if let Err(e) = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, bytes))
        {
            self.msg = format!("进程内放映不可用（{hosted_err}）；写出 DeckCraft 副本失败：{e}");
            return false;
        }
        let jumped = self.dc_jump(&path, title, mode, from);
        if jumped && self.msg.contains("已在 DeckCraft") {
            self.msg = format!("进程内放映不可用（{hosted_err}），已改用 DeckCraft 打开");
        }
        jumped
    }

    /// The path-fed door of the unified opener: the showroom
    /// resolver already materialized its deck (export_for_present
    /// — the pinned export, swept and stamped there), so the jump
    /// reuses that file instead of writing a second copy. Show
    /// modes delegate to open_show_views_path at the top (the
    /// phase-3 demarcation), exactly as in the byte-fed door.
    pub(super) fn open_deck_views_path(
        &mut self,
        title: &str,
        path: &std::path::Path,
        page_count: i64,
        mode: DcMode,
        from: usize,
    ) -> bool {
        let from = if page_count > 0 {
            from.min(page_count as usize - 1)
        } else {
            0
        };
        if mode.is_show() {
            return self.open_show_views_path(title, path, mode, from);
        }
        // 设置「放映打开方式」routes the open first (ruling
        // 2026-11-25), exactly as in the byte-fed door: the jump
        // reuses this door's already-materialized export file;
        // PowerPoint reads the bytes and re-stamps them into the
        // cache directory inside open_via_powerpoint. Show modes
        // never reach this (the demarcation fence above).
        if self.present_engine == PresentEngine::DeckCraft {
            return self.open_via_deckcraft_primary(path, title, mode, from);
        }
        if self.present_engine == PresentEngine::PowerPoint {
            return match std::fs::read(path) {
                Ok(bytes) => self.open_via_powerpoint(title, &bytes, mode, from),
                Err(e) => {
                    self.msg = format!("PowerPoint 打开失败：读取导出稿失败：{e}");
                    true
                }
            };
        }
        let hosted_err = match std::fs::read(path) {
            Ok(bytes) => match self.start_hosted_show(title, &bytes, mode, from) {
                Ok(()) => return true,
                Err(e) => e,
            },
            Err(e) => format!("读取导出稿失败：{e}"),
        };
        if deckcraft_app_path().is_none() {
            self.msg = format!(
                "进程内放映不可用（{hosted_err}），且未检测到 DeckCraft 桌面应用：请先安装 DeckCraft 后再试"
            );
            return false;
        }
        let jumped = self.dc_jump(path, title, mode, from);
        if jumped && self.msg.contains("已在 DeckCraft") {
            self.msg = format!("进程内放映不可用（{hosted_err}），已改用 DeckCraft 打开");
        }
        jumped
    }

    /// The show modes' door of the unified opener (view
    /// slots phase 3 — the demarcation, ruling 2026-12-01
    /// 00:43): Play / Presenter run the in-process hosted
    /// show and nothing else. No 「放映打开方式」 read, no
    /// external jump fallback. When hosting cannot start,
    /// the failure is surfaced in `msg` and false is
    /// returned: the showroom door's caller then lands on
    /// the built-in presenter (in-process, its standing
    /// fallback), and the doors without a fallback wired
    /// surface the reason — the failure is never silent
    /// and never leaves the client.
    pub(super) fn open_show_views(
        &mut self,
        title: &str,
        bytes: &[u8],
        mode: DcMode,
        from: usize,
    ) -> bool {
        match self.start_hosted_show(title, bytes, mode, from) {
            Ok(()) => true,
            Err(e) => {
                self.msg = format!("进程内放映不可用（{e}）");
                false
            }
        }
    }

    /// The path-fed twin of open_show_views: the showroom
    /// resolver already materialized its deck (the pinned
    /// export), so the bytes are read back for the hosted
    /// start — the direct road and the temporary-cache
    /// road have already run before this door is reached.
    pub(super) fn open_show_views_path(
        &mut self,
        title: &str,
        path: &std::path::Path,
        mode: DcMode,
        from: usize,
    ) -> bool {
        match std::fs::read(path) {
            Ok(bytes) => self.open_show_views(title, &bytes, mode, from),
            Err(e) => {
                self.msg = format!("进程内放映不可用（读取导出稿失败：{e}）");
                false
            }
        }
    }

    /// Resolve ONE content-block version — current or a clicked
    /// history version — to deck bytes and open it in the views
    /// (views unification, user ruling 2026-11-25). The version
    /// named by the caller is the version opened: a history
    /// version never falls back to the rendition's latest. The
    /// local library assembles it from its page-reference
    /// sequence with the DB scripts as notes
    /// (`assemble_version_deck`); a version this library does not
    /// hold falls back to the REST fragment, with the scripts the
    /// detail payload already carries written back in-process —
    /// script saves update the DB only, so a bare fragment could
    /// otherwise present stale notes.
    pub(super) fn present_unit_version(
        &mut self,
        title: &str,
        version: &Value,
        mode: DcMode,
        from: usize,
    ) -> bool {
        self.present_unit_version_impl(title, version, mode, from, None)
    }

    pub(super) fn present_unit_page_version(
        &mut self,
        title: &str,
        version: &Value,
        mode: DcMode,
        page: usize,
    ) -> bool {
        self.present_unit_version_impl(title, version, mode, page, Some(page))
    }

    pub(super) fn load_unit_version_deck(&mut self, version: &Value) -> Result<(Vec<u8>, i64), String> {
        let version_id = s(version, "id");
        let local_outcome = self
            .local
            .as_ref()
            .and_then(|l| l.assemble_version_deck(&version_id));
        match local_outcome {
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(e),
            None => {
                let resp = self
                    .call_work(
                        "GET",
                        &format!("/v1/versions/{version_id}/fragment"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                let data = resp
                    .get("data_base64")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| "片段响应缺少数据".to_string())?;
                let raw = b64d(data).map_err(|_| "片段数据损坏".to_string())?;
                let scripts: Vec<String> = version
                    .get("scripts")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|t| t.as_str().unwrap_or("").to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let bytes = if scripts.iter().any(|t| !t.is_empty()) {
                    match qimu_core::pptx::Package::load(&raw) {
                        Ok(mut pkg) => {
                            for (slot, script) in scripts.iter().enumerate() {
                                if !script.is_empty() {
                                    qimu_core::pptx::set_notes_text(&mut pkg, slot, script);
                                }
                            }
                            pkg.to_bytes().unwrap_or(raw)
                        }
                        Err(_) => raw,
                    }
                } else {
                    raw
                };
                Ok((bytes, i(version, "page_count")))
            }
        }
    }

    pub(super) fn present_unit_version_impl(
        &mut self,
        title: &str,
        version: &Value,
        mode: DcMode,
        from: usize,
        only_page: Option<usize>,
    ) -> bool {
        // The direct road first (when its switch is on): a
        // version this library holds resolves to its page
        // entities — the whole version, or the single page
        // reduced from the same spec. A resolution error is
        // the byte road's own refusal, surfaced identically;
        // an out-of-range single page falls through to the
        // byte road, whose split produces the canonical
        // error.
        let version_id = s(version, "id");
        let spec = self
            .local
            .as_ref()
            .and_then(|l| l.version_deck_spec(&version_id));
        let spec_missing = spec.is_none();
        match spec {
            Some(Ok(spec)) => {
                let attempt = match only_page {
                    Some(page) => spec.single_page(page).map(|single| {
                        (single, format!("{title} · 第 {} 页", from + 1), 0)
                    }),
                    None => Some((spec, title.to_string(), from)),
                };
                if let Some((spec, title_d, from_d)) = attempt {
                    if self.try_direct_show(&title_d, &spec, mode, from_d) {
                        return true;
                    }
                }
            }
            Some(Err(e)) => {
                self.msg = format!("演示失败：{e}");
                return true;
            }
            None => {}
        }
        let (mut bytes, mut page_count) = match self.load_unit_version_deck(version) {
            Ok(v) => v,
            Err(e) => {
                self.msg = format!("演示失败：{e}");
                return true;
            }
        };
        // The temporary-cache road (temp_cache.rs, user ruling
        // 2026-12-01): a version this library does not hold
        // arrived as whole bytes (the REST fragment above, its
        // scripts already written into the bytes by the load).
        // Split the bytes into the temporary page cache and
        // direct-construct — the whole version, or the single
        // page reduced from the cached spec, in the same shape
        // as the local direct attempt above. A split failure
        // (or an out-of-range page) falls through to the byte
        // road below, unchanged.
        if spec_missing {
            if let Some(spec) = self.temp_deck_spec(title, &bytes, mode) {
                let attempt = match only_page {
                    Some(page) => spec.single_page(page).map(|single| {
                        (single, format!("{title} · 第 {} 页", from + 1), 0)
                    }),
                    None => Some((spec, title.to_string(), from)),
                };
                if let Some((spec, title_d, from_d)) = attempt {
                    if self.try_direct_show(&title_d, &spec, mode, from_d) {
                        return true;
                    }
                }
            }
        }
        if let Some(page) = only_page {
            let pkg = match qimu_core::pptx::Package::load(&bytes) {
                Ok(pkg) => pkg,
                Err(e) => {
                    self.msg = format!("演示失败：无法读取单页：{e}");
                    return true;
                }
            };
            let single = match qimu_core::pptx::split_one(&pkg, page) {
                Ok(single) => single,
                Err(e) => {
                    self.msg = format!("演示失败：无法提取第 {} 页：{e}", page + 1);
                    return true;
                }
            };
            bytes = match single.to_bytes() {
                Ok(bytes) => bytes,
                Err(e) => {
                    self.msg = format!("演示失败：无法生成单页稿件：{e}");
                    return true;
                }
            };
            page_count = 1;
        }
        let title = if only_page.is_some() {
            format!("{title} · 第 {} 页", from + 1)
        } else {
            title.to_string()
        };
        self.open_deck_views(&title, &bytes, page_count, mode, from)
    }

    pub(super) fn open_embedded_unit_normal(
        &mut self,
        unit_id: &str,
        title: &str,
        version: &Value,
        from: usize,
        single_page: bool,
    ) {
        // Replacing an open view that holds unsaved edits is
        // a silent drop — refuse and let its guard speak.
        if self.view_slots.unit.is_some() && self.normal_view_blocks_navigation() {
            return;
        }
        let (mut bytes, mut page_count) = match self.load_unit_version_deck(version) {
            Ok(v) => v,
            Err(e) => {
                self.msg = format!("打开内容块视图失败：{e}");
                return;
            }
        };
        let mut title = title.to_string();
        let mut from = from;
        // The picked page's slot in the version (single-page
        // openings zero `from` for the one-slide session below;
        // the slot survives here for the view's titles/scripts).
        let single_slot = from;
        if single_page {
            let pkg = match qimu_core::pptx::Package::load(&bytes) {
                Ok(pkg) => pkg,
                Err(e) => {
                    self.msg = format!("打开内容块视图失败：无法读取单页：{e}");
                    return;
                }
            };
            let single = match qimu_core::pptx::split_one(&pkg, from) {
                Ok(single) => single,
                Err(e) => {
                    self.msg = format!("打开内容块视图失败：无法提取第 {} 页：{e}", from + 1);
                    return;
                }
            };
            bytes = match single.to_bytes() {
                Ok(bytes) => bytes,
                Err(e) => {
                    self.msg = format!("打开内容块视图失败：无法生成单页稿件：{e}");
                    return;
                }
            };
            title = format!("{title} · 第 {} 页", from + 1);
            page_count = 1;
            from = 0;
        }
        let from = if page_count > 0 {
            from.min(page_count as usize - 1)
        } else {
            0
        };
        match hosted_show::NormalEditCore::start(&title, &bytes, from) {
            Ok(core) => {
                let damage = core.damage;
                let count = core.slide_count();
                // Per-session-slide titles and scripts from
                // the version payload (the deck bytes carry
                // the same scripts as notes — the load paths
                // write them in — so the two agree at open).
                let mut titles: Vec<String> = Vec::new();
                let mut scripts: Vec<String> = Vec::new();
                if single_page {
                    titles.push(
                        version["pages"]
                            .get(single_slot)
                            .map(|p| s(p, "title"))
                            .unwrap_or_default(),
                    );
                    scripts.push(
                        version["scripts"]
                            .get(single_slot)
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    );
                } else {
                    if let Some(pages) = version.get("pages").and_then(|p| p.as_array()) {
                        titles = pages.iter().map(|p| s(p, "title")).collect();
                    }
                    if let Some(arr) = version.get("scripts").and_then(|x| x.as_array()) {
                        scripts = arr
                            .iter()
                            .map(|x| x.as_str().unwrap_or("").to_string())
                            .collect();
                    }
                }
                titles.resize(count, String::new());
                scripts.resize(count, String::new());
                let status = s(version, "status");
                self.view_slots.unit = Some(UnitNormalState {
                    home: self.page,
                    unit_id: unit_id.to_string(),
                    title: title.clone(),
                    version_id: s(version, "id"),
                    semver: s(version, "semver"),
                    status: if status.is_empty() {
                        "normal".to_string()
                    } else {
                        status
                    },
                    rendition_id: s(version, "rendition_id"),
                    single_page,
                    core,
                    order: (0..count).collect(),
                    selected: from,
                    rail_w: 150.0,
                    notes_h: 132.0,
                    titles,
                    scripts_base: scripts.clone(),
                    scripts,
                    note_edit: None,
                    note_edit_page: 0,
                    note_edit_focus: false,
                    page_press: None,
                    page_drag: None,
                    preview: None,
                    preview_rx: None,
                    dirty_since: None,
                    save_as_open: false,
                    bump: 1,
                    save_note: String::new(),
                    close_confirm: false,
                    close_after_save: false,
                    close_request: false,
                });
                self.msg = format!("已打开内容块视图：{title}");
                if damage.lost_slides > 0 || damage.import_warnings > 0 {
                    self.msg.push_str(&format!(
                        "（{} 页读取失败，{} 条导入警告）",
                        damage.lost_slides, damage.import_warnings
                    ));
                }
            }
            Err(e) => self.msg = format!("打开内容块视图失败：{e}"),
        }
    }

    pub(super) fn discard_embedded_normal(&mut self) {
        if self.view_slots.unit.take().is_some() {
            if let Some(ctx) = &self.egui_ctx {
                hosted_show::HostedShow::restore_host_ui(ctx);
            }
        }
    }

    /// Close the unit normal view (Esc / the bottom bar's
    /// back / the 普通视图 toggle all land here). The order is
    /// the site-wide fold-back discipline: an open notes
    /// editor takes the key first (cancel the edit, keep the
    /// view — the #406/#216 rule); then, with unsaved edits,
    /// the view does NOT close — it raises its confirm strip
    /// instead of silently discarding the session, which is
    /// what the embedded editor did until this convergence.
    /// A clean view closes exactly as before.
    pub(super) fn close_embedded_normal(&mut self) {
        let guard = match &mut self.view_slots.unit {
            None => return,
            Some(st) => {
                if st.note_edit.is_some() {
                    st.note_edit = None;
                    return;
                }
                if st.view_dirty() {
                    // Idempotent: repeated close attempts
                    // while the strip is up just re-raise it —
                    // the only ways out are the strip's own
                    // buttons (or a save, which clears the
                    // dirty state this reads).
                    st.close_confirm = true;
                    true
                } else {
                    false
                }
            }
        };
        if guard {
            self.msg = "内容块视图有未保存的编辑".into();
            return;
        }
        self.discard_embedded_normal();
        self.msg = "已返回内容页".into();
    }

    /// Navigation guard for the unit view's unsaved work:
    /// true when the open view holds edits (or an uncommitted
    /// notes buffer) — the caller (page navigation, opening
    /// another block, closing the drill-down) must not tear
    /// the view down, so it aborts and lets the view's close
    /// guard speak. A clean view never blocks.
    pub(super) fn normal_view_blocks_navigation(&mut self) -> bool {
        let busy = self
            .view_slots
            .unit
            .as_ref()
            .is_some_and(|st| st.view_dirty() || st.note_edit.is_some());
        if busy {
            self.close_embedded_normal();
        }
        busy
    }

    /// Resolve one index to deck bytes and open it in the views.
    /// The local library assembles in-process without registering an
    /// export; an organization-side index takes the REST export path.
    pub(super) fn present_index_id_views(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
        mode: DcMode,
        from: usize,
    ) -> bool {
        let title = if name.is_empty() {
            "索引".to_string()
        } else {
            name.to_string()
        };
        // The direct road first (when its switch is on): a
        // local index resolves to its page entities and
        // opens with no assembly. The refusal verdicts are
        // the byte road's own, surfaced identically.
        let spec = self
            .local
            .as_ref()
            .and_then(|l| l.index_deck_spec(index_id, branch));
        let spec_missing = spec.is_none();
        match spec {
            Some(Ok(spec)) => {
                if self.try_direct_show(&title, &spec, mode, from) {
                    return true;
                }
            }
            Some(Err(e)) => {
                self.msg = format!("演示失败：{e}");
                return true;
            }
            None => {}
        }
        let local_outcome = self
            .local
            .as_ref()
            .and_then(|l| l.assemble_index_deck(index_id, branch));
        let (bytes, page_count) = match local_outcome {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                self.msg = format!("演示失败：{e}");
                return true;
            }
            None => {
                let resp = match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{index_id}/export"),
                    Some(json!({
                        "branch": branch,
                        "kind": "personal",
                        "include_notes": true,
                    })),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        self.msg = format!("演示失败：{e}");
                        return true;
                    }
                };
                let Some(data) = resp.get("data_base64").and_then(|x| x.as_str()) else {
                    self.msg = "演示失败：导出响应缺少稿件数据".into();
                    return true;
                };
                let Ok(bytes) = b64d(data) else {
                    self.msg = "演示失败：导出数据损坏".into();
                    return true;
                };
                (bytes, i(&resp, "page_count"))
            }
        };
        // The temporary-cache road (temp_cache.rs, user ruling
        // 2026-12-01): an index with no local resolution was
        // served as whole bytes (the server export above).
        // Split them into the temporary page cache and direct-
        // construct; a split failure leaves the byte road
        // below exactly as it was.
        if spec_missing {
            if let Some(spec) = self.temp_deck_spec(&title, &bytes, mode) {
                if self.try_direct_show(&title, &spec, mode, from) {
                    return true;
                }
            }
        }
        self.open_deck_views(&title, &bytes, page_count, mode, from)
    }

    pub(super) fn open_bar_view(&mut self, ui: &mut egui::Ui, target: &BarViewTarget, mode: DcMode) {
        if mode == DcMode::Notes {
            // The 备注视图 is a native slot now (view slots,
            // phase 2): any legacy route that still names the
            // mode lands on the native #212 slot — it never
            // reaches the hosted / external chain below (the
            // five views never jump out, user ruling
            // 2026-12-01).
            self.open_notes_view(ui, target);
            return;
        }
        // The native sequence thumbnails view (#211
        // convergence) is replaced by any other bar view
        // opening over the same ground: every combination
        // except the three native thumbnails openers below
        // folds it away first.
        let native_thumbs = mode == DcMode::Thumbnails
            && matches!(
                target,
                BarViewTarget::Index { .. }
                    | BarViewTarget::Pages { .. }
                    | BarViewTarget::Unit { .. }
            );
        if !native_thumbs {
            self.view_slots.thumbnails = None;
        }
        match target {
            BarViewTarget::Showroom { item, pages, from } => {
                let (item, pages, from) = (item.clone(), pages.clone(), *from);
                let id = s(&item, "id");
                let title = s(&item, "title");
                if !self.present_via_deckcraft(&id, &title, mode, from) {
                    match mode {
                        DcMode::Notes => {
                            // Unreachable: the mode is delegated
                            // to the native notes slot at the top
                            // of this function.
                        }
                        DcMode::Thumbnails => {
                            // The views are pages now (user
                            // ruling 2026-11-30): thumbnails is
                            // the deck page itself (#211). (Notes
                            // never reaches this match — it is
                            // the native slot, delegated at the
                            // top of this function.)
                            self.open_showroom_deck(&item);
                            if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                                st.selected_page = Some(from);
                            }
                        }
                        DcMode::Normal => self.present_showroom(&id, &title),
                        DcMode::Play | DcMode::Presenter => {
                            // The built-in fallback honours the
                            // mode (2026-11-30): Presenter starts
                            // with the speaker view on — it used
                            // to land on the plain show, identical
                            // to Play, and the speaker view had
                            // to be switched on by hand inside.
                            self.start_presentation(
                                ui,
                                &item,
                                &pages,
                                matches!(mode, DcMode::Presenter),
                            )
                        }
                    }
                }
            }
            BarViewTarget::Index {
                index_id,
                branch,
                name,
                from,
            } => {
                if mode == DcMode::Thumbnails {
                    // The index chain's thumbnails are the
                    // native #211 page now (user ruling
                    // 2026-11-30), not the hosted sorter.
                    self.open_index_thumbs(index_id, branch, name);
                } else {
                    self.present_index_id_views(index_id, branch, name, mode, *from);
                }
            }
            BarViewTarget::Unit {
                unit_id,
                title,
                version,
                from,
                single_page,
            } => {
                if mode == DcMode::Thumbnails {
                    // Wall-context units only (the #101
                    // detail's own native view pre-empts this
                    // arm whenever its frame is on top): the
                    // native #211 wall of the version's pages.
                    self.open_unit_thumbs(
                        unit_id,
                        title,
                        version,
                        *single_page,
                        *from,
                    );
                } else if *single_page {
                    self.present_unit_page_version(title, version, mode, *from);
                } else {
                    self.present_unit_version(title, version, mode, *from);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                let (title, pages) = (title.clone(), pages.clone());
                if mode == DcMode::Thumbnails {
                    // A multi-select sequence's thumbnails
                    // are the native #211 wall of the
                    // selection itself (user ruling
                    // 2026-11-30).
                    self.open_pages_thumbs(&title, &pages);
                    return;
                }
                // The direct road composes the same
                // temporary index from the pages' entities
                // (when its switch is on): each selected
                // page with the note the selection resolved
                // for it, no assembly.
                if let Some(spec) = self.pages_deck_spec(&pages) {
                    if self.try_direct_show(&title, &spec, mode, 0) {
                        return;
                    }
                }
                match self.share_pages_bytes(&pages) {
                    Ok(bytes) => {
                        self.open_deck_views(&title, &bytes, pages.len() as i64, mode, 0);
                    }
                    Err(e) => {
                        self.msg = format!("演示失败：{e}");
                    }
                }
            }
        }
    }

    /// Present an already-local deck file (offline cached decks).
    /// Same order as the showroom path: the in-process hosted show
    /// on the file's bytes first, the external DeckCraft jump as
    /// fallback. Returns false when neither could take it — the
    /// caller then opens the file in the system app, as before T2.
    /// This is a file-open door, not a view: its jump fallback
    /// is the T2 chain and stays. The 设置「放映打开方式」used
    /// to route this door too (ruling 2026-11-25); that routing
    /// is removed by the view-slots demarcation (phase 3): the
    /// setting no longer routes any show start.
    pub(super) fn present_local_via_deckcraft(&mut self, path: &std::path::Path, title: &str) -> bool {
        let hosted_err = match std::fs::read(path) {
            Ok(bytes) => match self.start_hosted_show(title, &bytes, DcMode::Play, 0) {
                Ok(()) => return true,
                Err(e) => e,
            },
            Err(e) => format!("读取本地稿失败：{e}"),
        };
        if deckcraft_app_path().is_none() {
            return false;
        }
        // Audit2 E-N2: the jump's own verdict decides — a failed
        // jump now really reaches the caller's system-app fallback
        // instead of being reported as a successful presentation.
        let jumped = self.dc_jump(path, title, DcMode::Play, 0);
        if jumped && self.msg.contains("已在 DeckCraft") {
            self.msg = format!("进程内放映不可用（{hosted_err}），已改用 DeckCraft 打开");
        }
        jumped
    }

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
    pub(super) fn dc_jump(&mut self, path: &std::path::Path, title: &str, mode: DcMode, from: usize) -> bool {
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
    pub(super) fn dc_try_restore_presenter(port: u16, prev: bool) -> bool {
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
    pub(super) fn dc_settle_presenter_flag(&mut self) {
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
    pub(super) fn dc_forget(&mut self, kill: bool) {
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
    pub(super) fn dc_poll(&mut self) {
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

    /// 用系统应用打开 (§3.17/场景 38): materialize the deck and open
    /// it in the system presentation app. Secondary entry — the
    /// primary presentation path jumps into DeckCraft
    /// (present_via_deckcraft); this stays for PowerPoint/WPS, and
    /// now shares the notes-carrying export with the jump path.
    pub(super) fn present_showroom(&mut self, item_id: &str, title: &str) {
        match self.export_for_present(item_id) {
            Ok((path, _)) => match spawn_open(&path) {
                Ok(_) => self.msg = format!("已打开演示：{title}（系统默认演示应用）"),
                Err(e) => self.msg = format!("演示文件已生成（{}），打开失败：{e}", path.display()),
            },
            Err(e) => self.msg = format!("演示失败：{e}"),
        }
    }

    /// Build the 备注视图 payload (prototype presentDlg,
    /// #212) for a showroom deck: a full-page stream of the
    /// deck's pages, each page's script editable in place.
    /// The save base (full per-version scripts) comes from
    /// the same payloads the deck's pages were resolved
    /// from, in the deck loader's own order: the item
    /// itself, the offline cache bundle, then the source
    /// index detail. Builds WITHOUT touching the notes slot
    /// (the slot discipline: prepare first — a failed build
    /// returns None and the open view, if any, stays exactly
    /// as it was).
    pub(super) fn build_deck_notes(
        &mut self,
        item: &Value,
        pages: &[ShowroomPage],
    ) -> Option<SrPresentState> {
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".into();
            return None;
        }
        let mut scripts = version_scripts_map(item);
        let mut titles = showroom_page_titles(item);
        let uncovered = |scripts: &std::collections::HashMap<String, Vec<String>>| {
            pages.iter().any(|p| !scripts.contains_key(&p.version_id))
        };
        if uncovered(&scripts) || titles.len() < pages.len() {
            if let Some(v) = self.cached_index_detail(&s(item, "id")) {
                for (k, arr) in version_scripts_map(&v) {
                    scripts.entry(k).or_insert(arr);
                }
                if titles.len() < pages.len() {
                    let t = showroom_page_titles(&v);
                    if t.len() > titles.len() {
                        titles = t;
                    }
                }
            }
        }
        if uncovered(&scripts) || titles.len() < pages.len() {
            let src = s(item, "source_index_id");
            if !src.is_empty() {
                if let Ok(v) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    for (k, arr) in version_scripts_map(&v) {
                        scripts.entry(k).or_insert(arr);
                    }
                    if titles.len() < pages.len() {
                        let t = showroom_page_titles(&v);
                        if t.len() > titles.len() {
                            titles = t;
                        }
                    }
                }
            }
        }
        titles.resize(pages.len(), String::new());
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let title = s(item, "title");
        Some(SrPresentState {
            item: item.clone(),
            pages: pages.to_vec(),
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            script_on: true,
            saved_once: false,
            home: Page::Showroom,
            host: NotesHost::Deck,
            title,
            view_key: format!("deck:{}", s(item, "id")),
        })
    }

    /// Open the 备注视图 for the deck on top of the showroom
    /// stack (the chain's own entries: the deck's segctl,
    /// the 普通视图's switch, a parked bar request): the
    /// deck frame stays beneath untouched — the slot renders
    /// over it and closing the slot restores it exactly
    /// (drill standard: 浮层关闭回发起帧、状态恢复）.
    pub(super) fn open_deck_notes(&mut self) {
        let (item, pages) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (d.item.clone(), d.pages.clone()),
            _ => return,
        };
        if let Some(st) = self.build_deck_notes(&item, &pages) {
            self.install_notes_slot(st);
        }
    }

    /// Build the 备注视图 payload for an index target (the
    /// #7 overview's selected index, or #7c): the page
    /// sequence is showroom_pages over the index detail
    /// payload — the pinned-version flattening the share /
    /// multi-play resolutions use — and the save base is
    /// version_scripts_map over the same payload (the data
    /// layer already eats this shape; what phase 2 adds is
    /// the entry). The payload is the open detail frame's
    /// own when it already shows this index on this branch
    /// (no refetch of what the user is looking at — the
    /// thumbnails builder's discipline); otherwise it is
    /// the detail's own GET. Builds WITHOUT touching the
    /// notes slot.
    pub(super) fn build_index_notes(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
    ) -> Option<SrPresentState> {
        let branch = if branch.is_empty() {
            "main".to_string()
        } else {
            branch.to_string()
        };
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d)
                if d.index_id == index_id
                    && (if d.branch.is_empty() {
                        "main".to_string()
                    } else {
                        d.branch.clone()
                    }) == branch =>
            {
                d.detail.clone()
            }
            _ => match self.call_work(
                "GET",
                &format!(
                    "/v1/indexes/{index_id}?branch={}",
                    query_component(&branch)
                ),
                None,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("打开索引失败：{e}");
                    return None;
                }
            },
        };
        let pages = showroom_pages(&detail);
        if pages.is_empty() {
            self.msg = "该索引暂无可查看的页面".into();
            return None;
        }
        let scripts = version_scripts_map(&detail);
        let mut titles = showroom_page_titles(&detail);
        titles.resize(pages.len(), String::new());
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let mut title = s(&detail["index"], "name");
        if title.is_empty() {
            title = name.to_string();
        }
        if title.is_empty() {
            title = "索引".to_string();
        }
        Some(SrPresentState {
            item: detail,
            pages,
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            script_on: true,
            saved_once: false,
            home: Page::Index,
            host: NotesHost::Index,
            title,
            view_key: format!("index:{index_id}:{branch}"),
        })
    }

    /// Build the 备注视图 payload for a multi-select
    /// temporary sequence (a Pages target): the flattened
    /// pages ARE the selection — taken over as the target
    /// resolution built them, never re-resolved. The save
    /// base and the row titles come from the version
    /// payloads the client already holds (held_ctx — the
    /// thumbnails view's context collection, the same
    /// per-version extraction version_scripts_map
    /// performs): a page whose version is not held stays
    /// read-only in its row, exactly the uncovered rule of
    /// the deck chain. Builds WITHOUT touching the notes
    /// slot.
    pub(super) fn build_pages_notes(
        &self,
        title: &str,
        pages: &[ShowroomPage],
    ) -> SrPresentState {
        let ctx = self.held_ctx(pages);
        let mut scripts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (_, version) in ctx.values() {
            let vid = s(version, "id");
            if vid.is_empty() || scripts.contains_key(&vid) {
                continue;
            }
            let total = i(version, "page_count").max(0) as usize;
            let mut arr: Vec<String> = version["scripts"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            arr.resize(total, String::new());
            scripts.insert(vid, arr);
        }
        let titles = pages
            .iter()
            .map(|p| {
                ctx.get(&p.version_id)
                    .and_then(|(_, v)| v["pages"].get(p.slot))
                    .map(|pg| s(pg, "title"))
                    .unwrap_or_default()
            })
            .collect();
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        SrPresentState {
            item: json!({ "title": title }),
            pages: pages.to_vec(),
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            script_on: true,
            saved_once: false,
            home: self.page,
            host: NotesHost::Plain,
            title: title.to_string(),
            view_key: format!("pages:{title}"),
        }
    }

    /// Build the 备注视图 payload for a wall-context Unit
    /// target (#7c's one picked entry, the #6 wall's one
    /// picked block, a wall's single picked page): the
    /// version's pages in order via version_pages; a
    /// single-page target is a one-row view. The save base
    /// is the version's own scripts array — the thumbnails
    /// builder's construction. Builds WITHOUT touching the
    /// notes slot.
    pub(super) fn build_unit_notes(
        &self,
        title: &str,
        version: &Value,
        single_page: bool,
        from: usize,
    ) -> SrPresentState {
        let version_id = s(version, "id");
        let pages = if single_page {
            let note = version["scripts"]
                .get(from)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            vec![ShowroomPage {
                version_id: version_id.clone(),
                slot: from,
                note,
            }]
        } else {
            version_pages(version)
        };
        let total = i(version, "page_count").max(0) as usize;
        let mut arr: Vec<String> = version["scripts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        arr.resize(total, String::new());
        let mut scripts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if !version_id.is_empty() {
            scripts.insert(version_id.clone(), arr);
        }
        let titles = pages
            .iter()
            .map(|p| {
                version["pages"]
                    .get(p.slot)
                    .map(|pg| s(pg, "title"))
                    .unwrap_or_default()
            })
            .collect();
        let edits = pages.iter().map(|p| p.note.clone()).collect();
        let view_key = if single_page {
            format!("unit:{version_id}@{from}")
        } else {
            format!("unit:{version_id}")
        };
        SrPresentState {
            item: version.clone(),
            pages,
            titles,
            scripts,
            edits,
            editing: None,
            edit_focus: false,
            edit_failed: None,
            note_tracks: std::collections::HashMap::new(),
            page_press: None,
            page_drag: None,
            script_on: true,
            saved_once: false,
            home: self.page,
            host: NotesHost::Plain,
            title: title.to_string(),
            view_key,
        }
    }

    /// Install a freshly built 备注视图 payload into the
    /// notes slot (view slots, phase 2): re-opening the
    /// object already open is a no-op — the live view and
    /// its open editor stay exactly as they are. Otherwise
    /// the old opening closes first under the close-old
    /// discipline (settle_notes_slot): its uncommitted edit
    /// commits, then it folds back into its host; a save
    /// that fails no longer keeps the old view — the
    /// unfiled draft is stashed into the view-recovery
    /// area and the new view opens (user ruling
    /// 2026-12-01 13:17, superseding the evaluation's R2
    /// blocking branch). A stashed draft for the incoming
    /// object itself lands back on the fresh payload
    /// before it installs (restore_notes_recovery). The
    /// thumbnails slot on the same home page folds away
    /// too — the two whole-page views never stack.
    pub(super) fn install_notes_slot(&mut self, st: SrPresentState) {
        if let Some(old) = &self.view_slots.notes {
            let same = old.view_key == st.view_key
                && old.pages.len() == st.pages.len()
                && old
                    .pages
                    .iter()
                    .zip(st.pages.iter())
                    .all(|(a, b)| a.version_id == b.version_id && a.slot == b.slot);
            if same {
                return;
            }
        }
        if !self.settle_notes_slot() {
            return;
        }
        if self
            .view_slots
            .thumbnails
            .as_ref()
            .is_some_and(|t| t.home == st.home)
        {
            self.view_slots.thumbnails = None;
        }
        let mut st = st;
        self.restore_notes_recovery(&mut st);
        self.view_slots.notes = Some(st);
    }

    /// Settle one notes opening's uncommitted edits (the
    /// close-old commit discipline): an open editor commits
    /// through commit_present_row — the official track's
    /// full scripts PUT, the mine track's local KV — and a
    /// row left in the failed state retries once. Returns
    /// false when a save still did not file: the caller
    /// keeps the old view open and does not open the new
    /// one (R2).
    fn settle_notes_state(&mut self, st: &mut SrPresentState) -> bool {
        if let Some(idx) = st.editing {
            self.commit_present_row(st, idx);
        }
        if st.editing.is_some() {
            return false;
        }
        if let Some(idx) = st.edit_failed {
            self.commit_present_row(st, idx);
        }
        st.edit_failed.is_none()
    }

    /// Close the notes slot's current opening under the
    /// close-old discipline: settle it, fold it back into
    /// its host, drop it. On a settle failure the unfiled
    /// draft is stashed into the view-recovery area and
    /// the close proceeds — the new view opens anyway
    /// (user ruling 2026-12-01 13:17). Only when the
    /// stash itself cannot be written is the opening
    /// restored untouched with false coming back: a draft
    /// that cannot even be stashed is never dropped.
    fn settle_notes_slot(&mut self) -> bool {
        let Some(mut st) = self.view_slots.notes.take() else {
            return true;
        };
        if self.settle_notes_state(&mut st) {
            self.fold_notes_back(&st);
            true
        } else if self.stash_notes_recovery(&st) {
            self.fold_notes_back(&st);
            self.msg = "上一视图的草稿保存失败，已另存待恢复".into();
            true
        } else {
            self.view_slots.notes = Some(st);
            false
        }
    }

    /// The notes opening's unsaved rows, as recovery
    /// records: the rows a failed settle could not file —
    /// the open editor's row and a row already carrying a
    /// failed commit — whose buffer differs from the text
    /// the row shows (its saved side, present_row_shown).
    /// Each record keys its page by identity (version id
    /// + slot) and remembers its track, so a restore can
    /// land the text on the right page of a fresh payload
    /// and file it through the right channel.
    fn unsaved_notes_rows(&self, st: &SrPresentState) -> Vec<Value> {
        let mut idxs: Vec<usize> = Vec::new();
        if let Some(idx) = st.editing {
            idxs.push(idx);
        }
        if let Some(idx) = st.edit_failed {
            if !idxs.contains(&idx) {
                idxs.push(idx);
            }
        }
        let org_on = self.org_attached();
        let mut rows = Vec::new();
        for idx in idxs {
            let Some(page) = st.pages.get(idx) else {
                continue;
            };
            let text = st.edits.get(idx).cloned().unwrap_or_default();
            if text == present_row_shown(st, idx, org_on) {
                continue;
            }
            let mine = org_on
                && st
                    .note_tracks
                    .get(&(page.version_id.clone(), page.slot))
                    .is_some_and(|t| t.mine);
            rows.push(json!({
                "version_id": page.version_id,
                "slot": page.slot,
                "mine": mine,
                "text": text,
            }));
        }
        rows
    }

    /// Stash a notes opening's unfiled rows into the
    /// view-recovery area (view_slots.rs), keyed by the
    /// opening's view_key — the slot's own identity
    /// (deck:{id} / index:{id}:{branch} / pages:{title} /
    /// unit:{version}). False when there is nothing
    /// unsaved or the file could not be written.
    fn stash_notes_recovery(&self, st: &SrPresentState) -> bool {
        let rows = self.unsaved_notes_rows(st);
        if rows.is_empty() {
            return false;
        }
        stash_view_recovery(
            "notes",
            &json!({
                "kind": "notes",
                "key": st.view_key,
                "title": st.title,
                "saved_at": view_recovery_now(),
                "rows": rows,
            }),
        )
    }

    /// Land a stashed notes draft on a freshly built
    /// opening of the same object (install_notes_slot,
    /// after the old opening settled): each recovered row
    /// finds its page by identity, takes its buffer back,
    /// and gets one commit attempt through the standing
    /// path — the failure that stashed it was usually
    /// transient, so most drafts simply file here. A row
    /// whose page is gone from the new payload cannot
    /// land; if no row lands, the file stays where it is
    /// (identity mismatch — unrestored, undeleted). A row
    /// that still does not file keeps the failure-
    /// retention state (its buffer plus edit_failed); a
    /// further row left unfiled without that mark is
    /// stashed again under the same identity, so its
    /// text is never the one thing lost.
    fn restore_notes_recovery(&mut self, st: &mut SrPresentState) {
        let Some((path, body)) = find_view_recovery("notes", &st.view_key) else {
            return;
        };
        let Some(rows) = body.get("rows").and_then(Value::as_array) else {
            return;
        };
        let mut landed: Vec<usize> = Vec::new();
        for row in rows {
            let vid = s(row, "version_id");
            let slot = row.get("slot").and_then(Value::as_u64).unwrap_or(0) as usize;
            let Some(idx) = st
                .pages
                .iter()
                .position(|p| p.version_id == vid && p.slot == slot)
            else {
                continue;
            };
            if row.get("mine").and_then(Value::as_bool).unwrap_or(false) {
                // The commit decides the track off this
                // map: seed it, so a personal text can
                // never file into the official scripts.
                st.note_tracks
                    .entry((vid.clone(), slot))
                    .or_insert_with(|| {
                        let my = load_my_note(&vid, slot);
                        PresentNoteTrack {
                            mine: true,
                            my_note: my,
                        }
                    });
            }
            if idx < st.edits.len() {
                st.edits[idx] = s(row, "text");
            }
            self.commit_present_row(st, idx);
            landed.push(idx);
        }
        if landed.is_empty() {
            return;
        }
        let mut unfiled: Vec<Value> = Vec::new();
        for &idx in &landed {
            if st.edit_failed == Some(idx) {
                continue;
            }
            let Some(page) = st.pages.get(idx) else {
                continue;
            };
            let mine = st
                .note_tracks
                .get(&(page.version_id.clone(), page.slot))
                .is_some_and(|t| t.mine);
            if mine {
                continue;
            }
            if st.edits.get(idx) != Some(&page.note) {
                unfiled.push(json!({
                    "version_id": page.version_id,
                    "slot": page.slot,
                    "mine": false,
                    "text": st.edits.get(idx).cloned().unwrap_or_default(),
                }));
            }
        }
        if !unfiled.is_empty() {
            stash_view_recovery(
                "notes",
                &json!({
                    "kind": "notes",
                    "key": st.view_key,
                    "title": st.title,
                    "saved_at": view_recovery_now(),
                    "rows": unfiled,
                }),
            );
        }
        let _ = std::fs::remove_file(&path);
        self.msg = "已恢复上次未保存的草稿".into();
    }

    /// Drop the notes slot's opening outright (an explicit
    /// close, or the deck-delete cleanup): the open editor
    /// still gets its commit attempt on the way out — the
    /// frame era dropped it silently — but the close itself
    /// is not gated on the save: the user asked to leave,
    /// and a failed save has already reported itself
    /// through the status line.
    pub(super) fn drop_notes_slot(&mut self) {
        if let Some(mut st) = self.view_slots.notes.take() {
            let _ = self.settle_notes_state(&mut st);
            self.fold_notes_back(&st);
        }
    }

    /// The 备注视图 is open AND its home is the current page
    /// (the scoping the badge, the lit bar button and the
    /// back chain all share — the seq_thumbs discipline).
    pub(super) fn notes_here(&self) -> bool {
        self.view_slots
            .notes
            .as_ref()
            .is_some_and(|st| st.home == self.page)
    }

    /// Fold the notes view away (back / Esc / a replacing
    /// bar view). Returns true when one was open on the
    /// current page and is now closed.
    pub(super) fn close_notes_view(&mut self) -> bool {
        if self.notes_here() {
            self.drop_notes_slot();
            true
        } else {
            false
        }
    }

    /// Fold a closing notes opening back into its host: a
    /// deck host takes the scripts and any working order
    /// into its frame (identity-checked — a deck that is no
    /// longer on top keeps nothing), an index host writes
    /// the saved scripts into the open detail frame's
    /// payload so the detail the user returns to reads them
    /// without a reload, a plain host has nothing to fold
    /// into (its saves already went straight to the store).
    fn fold_notes_back(&mut self, st: &SrPresentState) {
        match st.host {
            NotesHost::Deck => {
                let deck_id = s(&st.item, "id");
                self.sync_present_notes(&deck_id, st.pages.clone());
            }
            NotesHost::Index => {
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    let index_id = s(&st.item["index"], "id");
                    if !index_id.is_empty() && d.index_id == index_id {
                        for entry in d
                            .detail
                            .get_mut("resolved_entries")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            let version = &mut entry["resolved"];
                            let vid = s(version, "id");
                            let Some(arr) = version
                                .get_mut("scripts")
                                .and_then(Value::as_array_mut)
                            else {
                                continue;
                            };
                            for page in
                                st.pages.iter().filter(|p| p.version_id == vid)
                            {
                                if let Some(cell) = arr.get_mut(page.slot) {
                                    *cell = json!(page.note);
                                }
                            }
                        }
                    }
                }
            }
            NotesHost::Plain => {}
        }
    }


    /// The 备注视图 body: replaces the home page's body
    /// while the view is open (the workspace dispatch checks
    /// notes_here first). A Light above it renders instead
    /// of the rows, the seq_thumbs substitution pattern;
    /// the state rides out of the slot for the render and
    /// back in after, the frame take-out idiom.
    pub(super) fn notes_body(&mut self, ui: &mut egui::Ui) {
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| {
                        self.light_ui(ui, light)
                    })
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut st) = self.view_slots.notes.take() else {
            return;
        };
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01) — showroom_present's
        // header already assumes that frame's top padding;
        // this mount used to ride the raw panel with none
        // of it, flush on all four sides.
        body_frame().show(ui, |ui| self.showroom_present(ui, &mut st));
        self.view_slots.notes = Some(st);
    }

    /// Commit one page's edited script （就地保存）: write the
    /// page's slot into its version's full scripts array and PUT
    /// it through the exact path the unit detail's scripts
    /// editor uses — saving never bumps a version. A failed save
    /// keeps the buffer text (the next focus loss retries) and
    /// reports through the status line.
    pub(super) fn save_present_script(&mut self, st: &mut SrPresentState, idx: usize) {
        let Some(page) = st.pages.get(idx) else { return };
        let new_text = st.edits.get(idx).cloned().unwrap_or_default();
        if new_text == page.note {
            return;
        }
        let (vid, slot) = (page.version_id.clone(), page.slot);
        let Some(scripts) = st.scripts.get_mut(&vid) else {
            return;
        };
        if scripts.len() <= slot {
            scripts.resize(slot + 1, String::new());
        }
        scripts[slot] = new_text.clone();
        let payload = scripts.clone();
        match self.call_work(
            "PUT",
            &format!("/v1/versions/{vid}/scripts"),
            Some(json!({ "scripts": payload })),
        ) {
            Ok(_) => {
                st.pages[idx].note = new_text;
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
        }
    }

    /// Fold a closed 讲稿视图's state back into the deck frame
    /// it covered, so the detail the user returns to is current
    /// without a reload. The scripts fold back by page identity
    /// (version + slot), not by position: the rows can be
    /// reordered with the restored 前移/后移 buttons, so position
    /// no longer identifies a page (with an untouched order the
    /// identity fold is the old positional fold, page for page).
    /// When the closed order differs from the deck's pinned
    /// order, it also lands as the deck frame's WORKING order —
    /// the one reorder mechanism the wall drag uses
    /// (DeckState.reorder): the wall renders it, the detail
    /// toolbar offers the save-as / discard bar, and leaving
    /// the deck with it unsaved is guarded exactly like a
    /// wall-drag reorder. A net-zero rearrangement folds no
    /// order and leaves any earlier working order untouched.
    /// The fold is identity-checked (the notes-slot era): it
    /// lands only when the deck frame on top IS the deck the
    /// view was opened over — a view outliving its deck (the
    /// slot survives page switches) folds into nothing.
    pub(super) fn sync_present_notes(
        &mut self,
        deck_id: &str,
        pages: Vec<ShowroomPage>,
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") != deck_id {
                return;
            }
            for page in &pages {
                if let Some(dp) = d
                    .pages
                    .iter_mut()
                    .find(|p| p.version_id == page.version_id && p.slot == page.slot)
                {
                    dp.note = page.note.clone();
                }
            }
            let changed = pages.len() != d.pages.len()
                || pages
                    .iter()
                    .zip(d.pages.iter())
                    .any(|(a, b)| a.version_id != b.version_id || a.slot != b.slot);
            if changed {
                d.reorder = Some(pages);
                d.saved_copy = None;
            }
        }
    }

    /// Commit one row's open note editor by its track (the
    /// notes convergence, user ruling 2026-11-30): the mine
    /// track writes only the local KV (an empty buffer
    /// deletes the personal note, the #406 save_my_note
    /// rule) and always closes; the official track goes
    /// through save_present_script, and a save that did not
    /// file (a failure) keeps the editor open with its
    /// buffer and marks the row in `edit_failed` — the #406
    /// failure discipline. A filed commit closes the editor.
    fn commit_present_row(&mut self, st: &mut SrPresentState, idx: usize) {
        let Some(page) = st.pages.get(idx) else {
            return;
        };
        let (vid, slot) = (page.version_id.clone(), page.slot);
        let mine = self.org_attached()
            && st
                .note_tracks
                .get(&(vid.clone(), slot))
                .is_some_and(|t| t.mine);
        if mine {
            let text = st.edits.get(idx).cloned().unwrap_or_default();
            store_my_note(&vid, slot, &text);
            let entry = st
                .note_tracks
                .entry((vid, slot))
                .or_insert(PresentNoteTrack {
                    mine: true,
                    my_note: None,
                });
            entry.my_note = if text.is_empty() { None } else { Some(text) };
            if st.editing == Some(idx) {
                st.editing = None;
            }
        } else {
            self.save_present_script(st, idx);
            let filed = st
                .pages
                .get(idx)
                .is_some_and(|p| st.edits.get(idx) == Some(&p.note));
            if filed {
                if st.editing == Some(idx) {
                    st.editing = None;
                }
                if st.edit_failed == Some(idx) {
                    st.edit_failed = None;
                }
            } else {
                st.edit_failed = Some(idx);
            }
        }
    }

    /// The 讲稿视图 (prototype presentDlg): a full-page stream —
    /// one row per page, the rendered slide on the left and
    /// its notes column on the right, at the layout the cleanup
    /// ruling set (title-only header, the slide at the
    /// prototype notes-row share 0.55 / 1.55 of the row). The
    /// right column is the note box alone (row layout
    /// ruling 2026-12-01): the box is the column's only frame
    /// and stands as tall as the slide; inside it the row's
    /// meta — page number, page title, the 前移/后移 icon
    /// buttons — rides as the box's first row, on one line,
    /// and the note body fills what the box's header rows
    /// leave. The note
    /// box carries the site-standard note discipline merged
    /// from #406 (notes convergence, user ruling 2026-11-30):
    /// a display state and an edit state, a double-click on
    /// the box opens the editor, Esc cancels, focus loss
    /// commits in place (never a version bump), a failed
    /// save keeps the editor and its buffer, and in org mode
    /// the box is dual-track — the official script read-only,
    /// a personal note stored only on this machine. Rows
    /// reorder two ways that coexist: the 前移/后移 icon
    /// buttons and a long-press drag armed on the slide or
    /// on the notes area (the #211 wall's
    /// gate, seam and ghost); either way the parallel arrays
    /// permute together, each page keeps its title, its edit
    /// buffer and its identity-keyed track, and the new
    /// order folds into the deck frame's working order when
    /// this page closes (see sync_present_notes) — never an
    /// immediate write to the pinned order.
    pub(super) fn showroom_present(&mut self, ui: &mut egui::Ui, st: &mut SrPresentState) {
        // Layout cleanup (user ruling 2026-11-30): no
        // breadcrumb row above the title, no header buttons
        // (the bottom fixed bar carries them), no meta
        // small-print line under the title. The header is the
        // std_title (cards.rs, user ruling 2026-12-01): the
        // name alone straight onto the body frame's top
        // padding, no self-added space above it. script_on
        // keeps its open-time value (true) — the notes are
        // the page. The deck host renders the item itself
        // through std_title (the double-click rename rides
        // the deck channel, as on #211); the other hosts
        // render the same title row in its display form —
        // their rename lives on their own pages (#7c's title
        // bar), never a second channel here.
        if st.host == NotesHost::Deck {
            self.std_title(ui, &mut st.item, |_app, _ui| {});
        } else {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(std_title_text(&st.title)));
            });
        }
        if st.pages.is_empty() {
            // The empty state's gap takes the std_title B
            // segment's add_space (15), not the old 12 — the
            // title-to-content distance is the definition's
            // 5 + 15 on this page too (normalized 2026-12-01).
            ui.add_space(15.0);
            ui.label(
                egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        // B segment (title -> first row) = 20, composed the
        // #211 way (user ruling 2026-11-30): item_spacing 5 +
        // this add_space(15), trailing item_spacing zeroed
        // before the scroll area below.
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let org_on = self.org_attached();
        // Row outcomes, collected during the render and
        // applied after the scroll area (the frame's standing
        // pattern: a commit's index addresses the pre-move
        // order, and a move permutes the very arrays the rows
        // render from).
        let mut save_idx: Option<usize> = None;
        // S5: the page whose script edit Esc cancelled this
        // frame, if any — handled after the scroll area, next
        // to the focus-loss save it pre-empts.
        let mut cancel_idx: Option<usize> = None;
        // A note box double-clicked this frame: its editor
        // opens after the scroll area (opening seeds the
        // buffer, which the render above must not see move).
        let mut open_idx: Option<usize> = None;
        // A dual-track toggle click: (page identity, mine).
        let mut track_flip: Option<((String, usize), bool)> = None;
        // A reorder collected this frame — a 前移/后移 click
        // or a drag drop: (from, insertion seam) in the
        // pre-move sequence. Both channels share this one
        // application path below.
        let mut page_move: Option<(usize, usize)> = None;
        // Drag surfaces collected during the row render: the
        // slides (press surface) and the full rows (seam
        // geometry), in display order.
        let mut img_rects: Vec<(usize, egui::Rect)> = Vec::new();
        // The notes columns (the drag's second press surface,
        // row layout ruling 2026-11-30): a long press on a
        // row's notes area arms that row's drag exactly as a
        // press on its slide does.
        let mut note_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut row_rects: Vec<(usize, egui::Rect)> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt(("showroom-present", st.view_key.as_str()))
            .show(ui, |ui| {
                let total = st.pages.len();
                for idx in 0..total {
                    let (vid, slot) = (
                        st.pages[idx].version_id.clone(),
                        st.pages[idx].slot,
                    );
                    let title = st.titles.get(idx).cloned().unwrap_or_default();
                    let covered = st.scripts.contains_key(&vid);
                    // Dual-track state for this page identity,
                    // loaded lazily on first render (org mode
                    // only — outside it the box is the one
                    // official note, edited as before). An
                    // existing personal note makes its track
                    // the default (the #406 derivation).
                    let (track_mine, track_my) = if org_on {
                        let t = st
                            .note_tracks
                            .entry((vid.clone(), slot))
                            .or_insert_with(|| {
                                let my = load_my_note(&vid, slot);
                                PresentNoteTrack {
                                    mine: my.is_some(),
                                    my_note: my,
                                }
                            });
                        (t.mine, t.my_note.clone())
                    } else {
                        (false, None)
                    };
                    let mine_track = org_on && track_mine;
                    let shown = present_row_shown(st, idx, org_on);
                    let row_editable = if org_on { mine_track } else { covered };
                    let is_editing = st.editing == Some(idx);
                    let row = ui.horizontal_top(|ui| {
                        let avail = ui.available_width();
                        let gap = 14.0;
                        let slide_w = if st.script_on {
                            // Row thumbnail caliber (user
                            // feedback 2026-11-30: the 0.40
                            // share still rendered too tall):
                            // the prototype's per-page notes
                            // row (deck-notes-row) grids its
                            // slide at .55fr against the note
                            // box's 1fr — a 0.55 / 1.55 share
                            // of the post-gap row, 16:9 — and
                            // the note box beside it matches
                            // its height. (The presentDlg
                            // stream's 1.7fr big-slide is a
                            // stage rendering, not a
                            // thumbnail; its 1.7 / 2.7 share
                            // was this row's stage-sized
                            // pre-cleanup caliber.)
                            // Entry-card floor (user ruling
                            // 2026-12-01, corrected the same
                            // day): the row stands at least as
                            // tall as an index-detail entry
                            // card (20.1.1) actually renders at
                            // this width. The first pass floored
                            // at the card's 238 guarantee (220
                            // content floor + 9 + 9 frame), but
                            // with a one-row cover the card
                            // composes taller -- 288 once its
                            // cover column maxes out -- and the
                            // row follows the composed height.
                            // The card's own chain, replayed on
                            // this row's avail (index.rs, the
                            // entry card): the painted card
                            // loses 24 of frame margins and 3
                            // of stroke ring; the cover column
                            // is half of what remains past the
                            // 16 column gap, clamped to
                            // 240..480; a lone page's tile
                            // spans the column at 9 / 16 (the
                            // tile allocation in thumbs.rs);
                            // the content floor is 220 and the
                            // frame adds 9 + 9. (The index page
                            // measures its body width outside
                            // its scroll area, this row inside
                            // its own -- at most a scroll bar's
                            // width of difference, worth under
                            // 5px of height where the chain is
                            // sloped and nothing where it is
                            // clamped.)
                            let card_inner = (avail - 24.0 - 3.0).max(0.0);
                            let cover_w =
                                ((card_inner - 16.0) / 2.0).clamp(240.0, 480.0);
                            let entry_card_h =
                                18.0 + (cover_w * 9.0 / 16.0).max(220.0);
                            ((avail - gap) * (0.55 / 1.55))
                                .max(200.0)
                                // The floor is applied to the
                                // width, converted back through
                                // the 9 / 16 ratio, so the slide
                                // keeps its exact shape and the
                                // note box keeps the slide's
                                // height; the note column absorbs
                                // the difference (its own 160
                                // floor below still applies).
                                .max(entry_card_h * 16.0 / 9.0)
                        } else {
                            avail
                        };
                        let img_h = slide_w * 9.0 / 16.0;
                        // The left column is the slide alone
                        // (row layout ruling 2026-11-30): the
                        // caption row that rode under it —
                        // page title, page number and the move
                        // buttons — moved into the notes
                        // column on the right, so this column
                        // stands exactly as tall as the slide,
                        // and the row with it.
                        let col = ui.allocate_ui(
                            egui::vec2(slide_w, img_h),
                            |ui| {
                                self.thumb_ui(ui, &vid, slot, slide_w);
                            },
                        );
                        // The drag's press surface on this
                        // side: the slide itself. The notes
                        // column opposite is the second
                        // surface (see note_rects below).
                        img_rects.push((
                            idx,
                            egui::Rect::from_min_size(
                                col.response.rect.min,
                                egui::vec2(slide_w, img_h),
                            ),
                        ));
                        if st.script_on {
                            let note_w = (avail - gap - slide_w).max(160.0);
                            let mut box_rect: Option<egui::Rect> = None;
                            // The in-box track toggle's union
                            // rect (org mode), captured while
                            // the frame renders so the hit layer
                            // below can carve it out (the #406
                            // placement discipline).
                            let mut toggle_rect: Option<egui::Rect> = None;
                            // The in-box meta row's rect,
                            // captured the same way: the hit
                            // layer's header band ends below
                            // it (and below the toggle), so
                            // the row's buttons stay
                            // clickable.
                            let mut meta_rect: Option<egui::Rect> = None;
                            let note_col = ui.allocate_ui(egui::vec2(note_w, img_h), |ui| {
                                ui.with_layout(
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                    // The note box is the
                                    // column's only frame (row
                                    // layout ruling 2026-12-01):
                                    // it fills the column's whole
                                    // height — the slide's
                                    // height — and the row's meta
                                    // rides inside it as its
                                    // first row, in the user's
                                    // order on one line: page
                                    // number, page title, the
                                    // move buttons. The note
                                    // body below takes what the
                                    // box's header rows leave.
                                    let box_h = ui.available_height();
                                    let frame = egui::Frame::NONE
                                        .fill(palette_color(HOVER_BG))
                                        // Radius 6 (was 12 — pulled back
                                        // into the site radius scale
                                        // 0/2/4/6; user ruling 2026-11-30).
                                        .corner_radius(egui::CornerRadius::same(6))
                                        .inner_margin(egui::Margin {
                                            left: 14,
                                            right: 14,
                                            top: 12,
                                            bottom: 12,
                                        })
                                        .show(ui, |ui| {
                                            ui.set_min_width(note_w - 28.0);
                                            // The box fills the
                                            // column's height
                                            // (frame margins 12 + 12
                                            // come off the content
                                            // height).
                                            ui.set_min_height(
                                                (box_h - 24.0).max(0.0),
                                            );
                                            // The meta row — the
                                            // box's first row, on
                                            // one line: the page
                                            // number, then the
                                            // page title (12px,
                                            // faint / weak, the
                                            // stack's own forms;
                                            // an empty title
                                            // takes no space),
                                            // then the 前移 / 后移
                                            // icon buttons — the
                                            // icon system's one
                                            // plain arrow —
                                            // ChromeIcon::Back —
                                            // turned a quarter
                                            // turn up / down, in
                                            // the bar buttons'
                                            // box and three-state
                                            // style (see
                                            // row_move_button).
                                            // The position
                                            // disables and the
                                            // live-drag guard are
                                            // the retired text
                                            // buttons' own: a
                                            // click collected
                                            // while a row drag is
                                            // live belongs to the
                                            // drag, never to a
                                            // button (the #216
                                            // rail's guard).
                                            let meta_row = ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "第 {} 页",
                                                        idx + 1
                                                    ))
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                                if !title.is_empty() {
                                                    ui.add_space(6.0);
                                                    // The title is cut to
                                                    // the width the two
                                                    // move buttons leave
                                                    // (notes-overflow fix,
                                                    // user ruling
                                                    // 2026-12-01, plan A):
                                                    // the unbounded label
                                                    // here pushed the
                                                    // buttons out of the
                                                    // box on long titles.
                                                    // The full title
                                                    // rides the hover.
                                                    let title_w = (ui.available_width()
                                                        - 8.0
                                                        - 24.0
                                                        - 2.0 * ui.spacing().item_spacing.x
                                                        - 24.0)
                                                        .max(0.0);
                                                    // Left-anchored like the
                                                    // page-number label before
                                                    // it: add_sized would
                                                    // center a short title
                                                    // inside this box (its
                                                    // built-in layout is
                                                    // centered_and_justified),
                                                    // so the title would drift
                                                    // away from the number by
                                                    // an amount that depends
                                                    // on the title's length.
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(title_w, 24.0),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(&title)
                                                                        .size(12.0)
                                                                        .color(palette_color(TEXT_WEAK)),
                                                                )
                                                                .truncate(),
                                                            );
                                                        },
                                                    )
                                                    .response
                                                    .on_hover_text(&title);
                                                }
                                                ui.add_space(8.0);
                                                if row_move_button(
                                                    ui,
                                                    idx > 0,
                                                    "前移",
                                                    std::f32::consts::FRAC_PI_2,
                                                ) && st.page_drag.is_none()
                                                {
                                                    page_move = Some((idx, idx - 1));
                                                }
                                                if row_move_button(
                                                    ui,
                                                    idx + 1 < total,
                                                    "后移",
                                                    -std::f32::consts::FRAC_PI_2,
                                                ) && st.page_drag.is_none()
                                                {
                                                    page_move = Some((idx, idx + 2));
                                                }
                                            });
                                            meta_rect = Some(meta_row.response.rect);
                                            ui.add_space(6.0);
                                            if org_on {
                                                // Dual-track toggle at
                                                // the right end of the
                                                // box's own top row
                                                // (the #406 placement,
                                                // merged 2026-11-30);
                                                // disabled while this
                                                // row's editor is open,
                                                // as in #406.
                                                ui.horizontal(|ui| {
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add_enabled_ui(!is_editing, |ui| {
                                                                let mine_resp = ui
                                                                    .selectable_label(
                                                                        track_mine,
                                                                        tr("我的备注"),
                                                                    );
                                                                if mine_resp.clicked() {
                                                                    track_flip = Some((
                                                                        (vid.clone(), slot),
                                                                        true,
                                                                    ));
                                                                }
                                                                let official_resp = ui
                                                                    .selectable_label(
                                                                        !track_mine,
                                                                        tr("官方备注"),
                                                                    );
                                                                if official_resp.clicked() {
                                                                    track_flip = Some((
                                                                        (vid.clone(), slot),
                                                                        false,
                                                                    ));
                                                                }
                                                                toggle_rect = Some(
                                                                    mine_resp
                                                                        .rect
                                                                        .union(official_resp.rect),
                                                                );
                                                            });
                                                        },
                                                    );
                                                });
                                                ui.add_space(6.0);
                                            }
                                            // The body region (notes-overflow fix, user
                                            // ruling 2026-12-01, plan A): everything below
                                            // the header band lives in a scroll area whose
                                            // height is what the band leaves of the box —
                                            // measured here, not estimated, so the meta
                                            // row (30) and, in org mode, the toggle row
                                            // (30) are accounted exactly, and the hint
                                            // line below rides inside the same budget. A
                                            // long note scrolls inside its box; the box
                                            // itself never grows past the slide height.
                                            // Drag scrolling stays at the egui
                                            // default (touch only), so mouse drags
                                            // here belong to the long-press row drag
                                            // and to text selection, never to the
                                            // body scroll (the wheel still scrolls).
                                            // The salt is per page, so rows never
                                            // share a scroll state.
                                            let body_h = ui.available_height().max(0.0);
                                            let edit_rows =
                                                ((body_h / 19.0).floor() as usize).clamp(2, 5);
                                            egui::ScrollArea::vertical()
                                                .id_salt(("note-body-212", vid.as_str(), slot))
                                                .max_height(body_h)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                if is_editing {
                                                    let resp = ui.add(
                                                        egui::TextEdit::multiline(
                                                            &mut st.edits[idx],
                                                        )
                                                        .desired_width(ui.available_width())
                                                        .desired_rows(edit_rows)
                                                        .frame(egui::Frame::NONE)
                                                        .hint_text("暂无讲稿"),
                                                    );
                                                    if st.edit_focus {
                                                        resp.request_focus();
                                                        st.edit_focus = false;
                                                    }
                                                    // S5: Esc while this
                                                    // editor holds focus
                                                    // cancels the edit —
                                                    // the site-wide
                                                    // edit-surface rule
                                                    // (#406's note edit,
                                                    // the unit detail's
                                                    // meta edits). The
                                                    // global back key is
                                                    // focus-gated and
                                                    // never sees this Esc,
                                                    // so the frame takes
                                                    // it itself: surrender
                                                    // focus and let the
                                                    // cancel handling
                                                    // below restore the
                                                    // buffer; the
                                                    // focus-loss save the
                                                    // surrender sets up is
                                                    // suppressed there.
                                                    if resp.has_focus()
                                                        && ui.input(|i| {
                                                            i.key_pressed(egui::Key::Escape)
                                                        })
                                                    {
                                                        cancel_idx = Some(idx);
                                                        resp.surrender_focus();
                                                    }
                                                    if resp.lost_focus() {
                                                        save_idx = Some(idx);
                                                    }
                                                } else {
                                                    // Display state (the
                                                    // standard box's form):
                                                    // the note as weak
                                                    // text; the editor
                                                    // exists only while
                                                    // the row is being
                                                    // edited.
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(if shown.is_empty() {
                                                                "这一页暂无备注。"
                                                            } else {
                                                                &shown
                                                            })
                                                            .size(13.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                if mine_track && track_my.is_none() {
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                        )
                                                        .size(11.5)
                                                        .color(palette_color(TEXT_FAINT)),
                                                    );
                                                }
                                            });
                                        });
                                    box_rect = Some(frame.response.rect);
                                },
                                );
                            });
                            note_rects.push((idx, note_col.response.rect));
                            if !is_editing {
                                // Note-body hit layer (the
                                // #406 discipline, merged
                                // 2026-11-30): laid over the
                                // frame's rect below its
                                // header band, so the padding
                                // ring and blank space are live
                                // too — a double-click on the
                                // body opens the editor, a
                                // single click deliberately
                                // does nothing. The header
                                // band — the meta row with its
                                // buttons and, in org mode,
                                // the track toggle under it —
                                // is carved out whole, so its
                                // controls stay clickable and
                                // a double-click on them never
                                // opens the editor. Click/hover
                                // senses only — drags fall
                                // through to the page
                                // ScrollArea.
                                if let Some(full_rect) = box_rect {
                                    let mut hit_rects: Vec<egui::Rect> = Vec::new();
                                    // The header band — the
                                    // meta row and, under it,
                                    // the track toggle — is
                                    // carved out as one band
                                    // across the box's top; the
                                    // hit layer is the note
                                    // body below it.
                                    let header_bottom = [
                                        meta_rect.map(|r| r.max.y),
                                        toggle_rect.map(|r| r.max.y),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .fold(full_rect.min.y, |a: f32, b: f32| a.max(b));
                                    let body_rect = egui::Rect::from_min_max(
                                        egui::pos2(full_rect.min.x, header_bottom),
                                        full_rect.max,
                                    );
                                    if body_rect.height() > 0.0 {
                                        hit_rects.push(body_rect);
                                    }
                                    for (part, hit_rect) in hit_rects.iter().enumerate() {
                                        let box_resp = ui.interact(
                                            *hit_rect,
                                            ui.scope_id().with((
                                                "note_box_212",
                                                vid.as_str(),
                                                slot,
                                                part,
                                            )),
                                            if row_editable {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if row_editable {
                                            if box_resp.double_clicked() {
                                                open_idx = Some(idx);
                                            }
                                            let _ = box_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("双击编辑备注");
                                        } else if org_on {
                                            let _ = box_resp.on_hover_text(
                                                "官方备注只读；要记录个人备注，请切换到「我的备注」。",
                                            );
                                        } else {
                                            let _ = box_resp.on_hover_text(
                                                "此版本讲稿数据不完整，备注只读。",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    });
                    row_rects.push((idx, row.response.rect));
                    ui.add_space(16.0);
                }
                // Row drag resolution (user ruling 2026-11-30):
                // the #211 wall's long-press discipline in one
                // column — the raw-pointer pattern the #216
                // rail uses, run against the slide and
                // notes-column rects collected above. While a drag is armed, the
                // insertion seam paints across the indicated
                // row boundary and the dragged slide floats as
                // the ghost; the release collects the drop as
                // a page_move, so the drag and the buttons
                // share the one application path below. The
                // seam is the first row whose vertical center
                // the pointer has not passed — the wall's
                // insertion seam in its vertical-list form.
                let seam_of = |pos: egui::Pos2| -> usize {
                    for (i, r) in &row_rects {
                        if pos.y < r.center().y {
                            return *i;
                        }
                    }
                    row_rects.len()
                };
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let primary_down = ui.input(|i| i.pointer.primary_down());
                let primary_released = ui.input(|i| i.pointer.primary_released());
                let now = ui.input(|i| i.time);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    st.page_press = None;
                    st.page_drag = None;
                }
                if let Some(pos) = pointer {
                    if primary_down && st.page_drag.is_none() {
                        if st.page_press.is_none()
                            && ui.input(|i| i.pointer.primary_pressed())
                        {
                            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                                // A press starts on either
                                // surface: the slide, or the
                                // row's notes column (row
                                // layout ruling 2026-11-30 —
                                // the notes area is a press
                                // surface too). The one
                                // exception: the notes column
                                // of the row whose editor is
                                // open never arms — its
                                // gestures belong to the
                                // edit; that row's slide
                                // still arms, as before.
                                let on_slide = img_rects
                                    .iter()
                                    .find(|(_, r)| r.contains(origin))
                                    .map(|(idx, _)| *idx);
                                let on_notes = note_rects
                                    .iter()
                                    .find(|(idx, r)| {
                                        r.contains(origin) && st.editing != Some(*idx)
                                    })
                                    .map(|(idx, _)| *idx);
                                if let Some(idx) = on_slide.or(on_notes) {
                                    st.page_press = Some(PagePress {
                                        slot: idx,
                                        gate: LongPressGate::start(now, origin),
                                    });
                                }
                            }
                        }
                        let mut cancel = false;
                        let mut arm = None;
                        if let Some(press) = &mut st.page_press {
                            match press.gate.update(ui.ctx()) {
                                LongPressStep::Keep => {}
                                LongPressStep::Cancel => cancel = true,
                                LongPressStep::Arm => arm = Some(press.slot),
                            }
                        }
                        if cancel {
                            st.page_press = None;
                        }
                        if let Some(slot) = arm {
                            // An open note editor commits
                            // before the order moves under it
                            // (its row index is positional) —
                            // the #216 rail's rule, collected
                            // here and applied below.
                            if save_idx.is_none() {
                                save_idx = st.editing;
                            }
                            st.page_drag = Some(slot);
                        }
                    }
                    if let Some(from) = st.page_drag {
                        let target = seam_of(pos);
                        let painter = ui.painter();
                        if let Some((_, r)) = row_rects.get(target) {
                            painter.hline(
                                r.x_range(),
                                r.top() - 4.0,
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        } else if let Some((_, r)) = row_rects.last() {
                            painter.hline(
                                r.x_range(),
                                r.bottom() + 4.0,
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        }
                        if let Some(page) = st.pages.get(from) {
                            let (gvid, gslot) = (page.version_id.clone(), page.slot);
                            let gw = img_rects
                                .iter()
                                .find(|(i, _)| *i == from)
                                .map(|(_, r)| r.width())
                                .unwrap_or(200.0);
                            let ghost = egui::Rect::from_min_size(
                                pos - egui::vec2(gw / 2.0, 10.0),
                                egui::vec2(gw, gw * 9.0 / 16.0),
                            );
                            if let Some(tex) = self.thumb(&gvid, gslot) {
                                painter.image(
                                    tex.id(),
                                    ghost,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                                );
                            } else {
                                painter
                                    .rect_filled(ghost, 0.0, palette_color(HOVER_BG));
                            }
                            painter.rect_stroke(
                                ghost,
                                0.0,
                                egui::Stroke::new(1.5, ACCENT),
                                egui::StrokeKind::Middle,
                            );
                        }
                    }
                    if primary_released {
                        if let Some(from) = st.page_drag.take() {
                            let target = seam_of(pos);
                            if page_move.is_none() {
                                page_move = Some((from, target));
                            }
                        }
                        st.page_press = None;
                    }
                } else if !primary_down {
                    st.page_press = None;
                    st.page_drag = None;
                }
            });
        // S5: an Esc-cancelled edit restores its buffer from
        // the row's shown text and never reaches the save
        // path — Esc means the edit did not happen. The
        // editor closes with it, and a recorded save failure
        // for the row is moot once its buffer is restored.
        if let Some(idx) = cancel_idx {
            if save_idx == Some(idx) {
                save_idx = None;
            }
            if idx < st.edits.len() {
                st.edits[idx] = present_row_shown(st, idx, org_on);
            }
            if st.editing == Some(idx) {
                st.editing = None;
            }
            if st.edit_failed == Some(idx) {
                st.edit_failed = None;
            }
        }
        if let Some(idx) = save_idx {
            self.commit_present_row(st, idx);
        }
        // A dual-track toggle flip lands in the identity-keyed
        // track map; the row's shown text re-derives from it
        // next frame.
        if let Some(((fvid, fslot), mine)) = track_flip {
            let entry = st
                .note_tracks
                .entry((fvid.clone(), fslot))
                .or_insert_with(|| {
                    let my = load_my_note(&fvid, fslot);
                    PresentNoteTrack {
                        mine: my.is_some(),
                        my_note: my,
                    }
                });
            entry.mine = mine;
        }
        // Opening a row's editor: another row's open editor
        // commits first (the #216 page-switch rule), then the
        // buffer seeds from the row's shown text — unless the
        // row carries a failed commit's buffer on the same
        // track, which re-entering must show, not overwrite
        // (the failure-retention discipline; edit_failed only
        // ever records official-track failures, and the mine
        // track never re-seeds from it).
        if let Some(idx) = open_idx {
            if let Some(cur) = st.editing {
                if cur != idx {
                    self.commit_present_row(st, cur);
                }
            }
            if st.editing != Some(idx) && idx < st.pages.len() {
                let mine_now = org_on
                    && st
                        .note_tracks
                        .get(&(
                            st.pages[idx].version_id.clone(),
                            st.pages[idx].slot,
                        ))
                        .is_some_and(|t| t.mine);
                let keep_failed = st.edit_failed == Some(idx) && !mine_now;
                if !keep_failed && idx < st.edits.len() {
                    st.edits[idx] = present_row_shown(st, idx, org_on);
                }
                st.edit_failed = None;
                st.editing = Some(idx);
                st.edit_focus = true;
            }
        }
        // Apply a collected reorder AFTER any note commit
        // (the commit's index addresses the pre-move order).
        // An editor still open over the move closes first —
        // its row index is positional; its buffer permutes
        // with its page below, and a failed commit's buffer
        // survives the close through edit_failed (above).
        if let Some((from, seam)) = page_move {
            if let Some(cur) = st.editing {
                self.commit_present_row(st, cur);
                st.editing = None;
            }
            fn move_one<T>(v: &mut Vec<T>, from: usize, seam: usize) {
                if from >= v.len() {
                    return;
                }
                let x = v.remove(from);
                let mut at = seam;
                if at > from {
                    at -= 1;
                }
                at = at.min(v.len());
                v.insert(at, x);
            }
            move_one(&mut st.pages, from, seam);
            move_one(&mut st.edits, from, seam);
            move_one(&mut st.titles, from, seam);
        }
    }

    /// Playback uses the same DeckCraft thumbnails as the detail page until
    /// the DeckCraft playback view is connected.
    pub(super) fn start_present_from_deck(&mut self, ui: &egui::Ui) {
        let SrFrame::Deck(deck) = self.showroom.stack.top() else {
            return;
        };
        let item = deck.item.clone();
        let pages = deck.pages.clone();
        self.start_presentation(ui, &item, &pages, false);
    }

    pub(super) fn start_presentation(
        &mut self,
        ui: &egui::Ui,
        detail: &Value,
        deck: &[ShowroomPage],
        speaker: bool,
    ) {
        if deck.is_empty() {
            self.msg = "没有可放映的页面".into();
            return;
        }
        let (pages, scripts): (Vec<_>, Vec<_>) = deck
            .iter()
            .map(|page| ((page.version_id.clone(), page.slot), page.note.clone()))
            .unzip();
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        self.overlays.push(Overlay::Present(PresentState {
            title: s(detail, "title"),
            pages,
            scripts,
            cur: 0,
            speaker,
            blackout: false,
            started: std::time::Instant::now(),
        }));
    }

    pub(super) fn end_present(&mut self, ui: &egui::Ui) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }

    pub(super) fn present_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut p: PresentState,
    ) -> Option<Overlay> {
        if p.pages.is_empty() {
            self.end_present(ui);
            return None;
        }
        // Navigation input: → / ↓ / Space / Enter advance, ← / ↑
        // go back, wheel too; B toggles the blackout.
        let (fwd, back, black) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowRight)
                    || i.key_pressed(egui::Key::ArrowDown)
                    || i.key_pressed(egui::Key::Space)
                    || i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::B),
            )
        });
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if fwd || wheel < -10.0 {
            p.cur = (p.cur + 1).min(p.pages.len() - 1);
        }
        if back || wheel > 10.0 {
            p.cur = p.cur.saturating_sub(1);
        }
        if black {
            p.blackout = !p.blackout;
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));

        let mut exit = false;
        let mut toggle_speaker = false;
        let mut toggle_black = false;
        egui::Area::new(egui::Id::new("presenter"))
            .fixed_pos(screen.min)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                let painter = ui.painter();
                // A28 stage black (prototype value, an intentional
                // exception to the app token set).
                let stage_bg = egui::Color32::from_rgb(0x0B, 0x0D, 0x0C);
                painter.rect_filled(rect, 0.0, stage_bg);
                let top_h = if p.speaker { 40.0 } else { 0.0 };
                let rail_w = if p.speaker { 300.0 } else { 0.0 };
                let stage = egui::Rect::from_min_max(
                    egui::pos2(rect.min.x, rect.min.y + top_h),
                    egui::pos2(rect.max.x - rail_w, rect.max.y),
                );
                if !p.blackout {
                    let (vid, page) = &p.pages[p.cur];
                    if let Some(tex) = self.thumb(vid, *page) {
                        let ts = tex.size_vec2();
                        if ts.x > 0.0 && ts.y > 0.0 {
                            let scale = (stage.width() / ts.x).min(stage.height() / ts.y);
                            let r = egui::Rect::from_center_size(stage.center(), ts * scale);
                            painter.image(
                                tex.id(),
                                r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        }
                    }
                }
                // Progress: a thin accent line along the bottom.
                let frac = (p.cur + 1) as f32 / p.pages.len() as f32;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x, rect.max.y - 3.0),
                        egui::pos2(rect.min.x + rect.width() * frac, rect.max.y),
                    ),
                    0.0,
                    ACCENT,
                );
                if p.speaker {
                    // Speaker top bar: title / timer / position.
                    let secs = p.started.elapsed().as_secs();
                    let bar_text = format!(
                        "{}    {:02}:{:02}    {} / {}",
                        p.title,
                        secs / 60,
                        secs % 60,
                        p.cur + 1,
                        p.pages.len()
                    );
                    let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let g = painter.layout_no_wrap(bar_text, font, egui::Color32::from_gray(220));
                    painter.galley(
                        egui::pos2(rect.min.x + 16.0, rect.min.y + 12.0),
                        g,
                        egui::Color32::from_gray(220),
                    );
                    // Right rail: next page preview + this page's
                    // speaker notes.
                    let rail = egui::Rect::from_min_max(
                        egui::pos2(rect.max.x - rail_w, rect.min.y + top_h),
                        rect.max,
                    );
                    painter.rect_filled(rail, 0.0, egui::Color32::from_rgb(0x14, 0x17, 0x16));
                    let mut y = rail.min.y + 14.0;
                    let small = egui::FontId::new(11.5, egui::FontFamily::Proportional);
                    let gray = egui::Color32::from_gray(160);
                    let g = painter.layout_no_wrap(tr("下一页").to_string(), small.clone(), gray);
                    painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                    y += 22.0;
                    if p.cur + 1 < p.pages.len() {
                        let (nvid, npage) = &p.pages[p.cur + 1];
                        if let Some(tex) = self.thumb(nvid, *npage) {
                            let w = rail.width() - 28.0;
                            let h = w * tex.size_vec2().y / tex.size_vec2().x.max(1.0);
                            let r = egui::Rect::from_min_size(
                                egui::pos2(rail.min.x + 14.0, y),
                                egui::vec2(w, h),
                            );
                            painter.image(
                                tex.id(),
                                r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                            y += h + 14.0;
                        }
                    } else {
                        let g = painter.layout_no_wrap(
                            tr("（最后一页）").to_string(),
                            small.clone(),
                            gray,
                        );
                        painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                        y += 22.0;
                    }
                    let g = painter.layout_no_wrap(tr("讲稿").to_string(), small.clone(), gray);
                    painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                    y += 22.0;
                    let script = p.scripts.get(p.cur).cloned().unwrap_or_default();
                    let body_font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                    let g = painter.layout(
                        if script.is_empty() {
                            tr("（本页无讲稿）").to_string()
                        } else {
                            script
                        },
                        body_font,
                        egui::Color32::from_gray(225),
                        rail.width() - 28.0,
                    );
                    painter.galley(
                        egui::pos2(rail.min.x + 14.0, y),
                        g,
                        egui::Color32::from_gray(225),
                    );
                }
                if resp.clicked() && !p.speaker {
                    p.cur = (p.cur + 1).min(p.pages.len() - 1);
                }
                resp.context_menu(|ui| {
                    if ui
                        .button(if p.blackout {
                            tr("黑屏 ✓")
                        } else {
                            tr("黑屏")
                        })
                        .clicked()
                    {
                        toggle_black = true;
                        ui.close();
                    }
                    if ui
                        .button(if p.speaker {
                            tr("演讲者视图 ✓")
                        } else {
                            tr("演讲者视图")
                        })
                        .clicked()
                    {
                        toggle_speaker = true;
                        ui.close();
                    }
                    if ui.button(tr("结束放映")).clicked() {
                        exit = true;
                        ui.close();
                    }
                });
            });
        if toggle_black {
            p.blackout = !p.blackout;
        }
        if toggle_speaker {
            p.speaker = !p.speaker;
        }
        if exit {
            self.end_present(ui);
            return None;
        }
        Some(Overlay::Present(p))
    }

}

/// One of a #212 row's two reorder buttons （前移 / 后移）,
/// as an icon button (row layout ruling 2026-11-30: the
/// text buttons retired with the slide's caption row).
/// The glyph is the icon system's one plain arrow —
/// ChromeIcon::Back, a shaft-and-head arrow — turned a
/// quarter turn around the box centre: +90° reads as an
/// up arrow （前移）, −90° as a down arrow （后移）; no new
/// glyph is drawn. The button itself is the fixed bars'
/// own construction — the same craft-ui IconButton at
/// 24×24 with a 14px glyph, styled by bar_button_style
/// (grey when it cannot be clicked, accent outline at
/// rest), wrapped in the same enabled scope the tool
/// slots use, so the position-disabled form is the bars'
/// disabled form. The label doubles as tooltip (shown
/// disabled too) and accessibility name.
fn row_move_button(ui: &mut egui::Ui, enabled: bool, label: &str, angle: f32) -> bool {
    let style = bar_button_style(enabled, None);
    let resp = ui
        .add_enabled_ui(enabled, |ui| {
            craft_ui::buttons::IconButton::new(label, egui::vec2(24.0, 24.0), &style).show(
                ui,
                |ui, rect, icon_tint| {
                    ChromeIcon::Back
                        .image(14.0, icon_tint)
                        .rotate(angle, egui::Vec2::splat(0.5))
                        .paint_at(
                            ui,
                            egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
                        );
                },
            )
        })
        .inner;
    resp.on_hover_text(label).on_disabled_hover_text(label).clicked()
}

/// The text one 讲稿视图 row's note box displays (the #406
/// dual-track derivation, merged into #212 by the notes
/// convergence, user ruling 2026-11-30): in org mode on the
/// mine track, the personal note — or the official script
/// as its not-yet-saved base; everywhere else the official
/// script itself.
fn present_row_shown(st: &SrPresentState, idx: usize, org_on: bool) -> String {
    let Some(page) = st.pages.get(idx) else {
        return String::new();
    };
    if org_on {
        if let Some(t) = st
            .note_tracks
            .get(&(page.version_id.clone(), page.slot))
        {
            if t.mine {
                return t.my_note.clone().unwrap_or_else(|| page.note.clone());
            }
        }
    }
    page.note.clone()
}
