//! 托管放映编排：待放映稿导出、各视图打开路径与直达放映。

use crate::*;
use super::*;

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
    pub(crate) fn export_for_present(&mut self, item_id: &str) -> Result<(std::path::PathBuf, i64), String> {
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
        let local_sourced = local_bytes.is_some();
        let (bytes, page_count) = match local_bytes {
            Some(v) => v,
            None => {
                // P4 sync whitelist: the hosted-present deck
                // acquisition (local assembly above first, this
                // server export as fallback) — the present
                // family consumes the bytes inline to launch;
                // audited with the share family in the P4
                // report.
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
        // The export gate, local road only (PPTX exits
        // audit): the materialized file is what DeckCraft
        // opens, and the local assembly above never passed
        // the gate the ordinary export sits behind. The
        // server road's bytes already passed the server's
        // own export funnel, so they are not re-judged
        // here. A refusal is this function's ordinary
        // Err — present_via_deckcraft reads any export
        // failure as a refusal and no file is written,
        // which is exactly this road's established failure
        // behaviour (no new silent path, no partial file).
        if local_sourced {
            qimu_core::pptx::check_exportable(&bytes)?;
        }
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
                    format!("已开始演示：{title}（演示者视图：观众画面在主屏，演示者在第二块屏幕）")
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
    pub(crate) fn start_hosted_show(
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
        // Presenter dual-screen arrangement (user ruling
        // 2026-12-01, screen swap): with a second display
        // connected, a Presenter start asks the guest to open
        // its presenter window on screen 2 — the client's own
        // window is never moved, so in DeckCraft's model the
        // audience picture (the host root viewport going
        // fullscreen in place) stays on the main screen.
        // Play starts and single-display starts arrange
        // nothing; with nothing moved there is nothing to
        // roll back when a start fails.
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
    /// presenter dual-screen arrangement （主屏 观众 /
    /// 屏2 演示者） and the start message are the byte
    /// road's own, shared verbatim.
    pub(crate) fn start_hosted_show_direct(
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
    pub(crate) fn try_direct_show(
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
    pub(crate) fn pages_deck_spec(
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
    /// 2026-12-01, screen swap — supersedes the same day's
    /// earlier division and 方案甲 of 2026-11-30): with at
    /// least two displays connected, screen 2 — the first
    /// non-primary display in winit's enumeration order —
    /// takes the Presenter View, and the audience picture
    /// stays on the main screen.
    ///
    /// DeckCraft's window model defines the two windows but
    /// no placement for either (fork audit 2026-12-01: the
    /// audience is the host root viewport fullscreened in
    /// place, the presenter window is built with title + size
    /// only, and neither the library, nor DeckCraft's own app
    /// entry, nor its settings name a display for anything),
    /// so the host supplies the missing placement inside that
    /// model: the client's own window is NOT moved — the
    /// guest's root-viewport fullscreen happens in place, on
    /// the main screen — and this function only returns the
    /// point the guest must open its presenter window at,
    /// which the caller hands to `HostedShow` as a service
    /// (`Services::presenter_pos` in the fork). The earlier
    /// arrangement moved the main window onto the other
    /// display for the show and restored it afterwards; that
    /// whole move/restore mechanism is gone — nothing is
    /// moved, so nothing needs restoring, neither at show
    /// end nor when a start fails.
    ///
    /// Returns `None` — and the presenter window keeps the
    /// OS default placement — with fewer than two displays,
    /// no captured window handle, or no display distinct from
    /// the primary (mirrored outputs): the show still starts,
    /// both windows on the one screen (D1). The returned
    /// point is egui screen points — physical ÷ screen 2's
    /// own scale factor, inset from its top-left corner — the
    /// unit `ViewportBuilder::with_position` speaks.
    pub(crate) fn presenter_arrange_screens(&mut self) -> Option<egui::Pos2> {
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
        // The presenter window's target point: screen 2's
        // top-left corner, inset so the window's frame clears
        // the screen corner, in egui screen points (screen
        // 2's own scale factor is the divisor — the window is
        // being sent to it).
        let scale = second.scale_factor() as f32;
        let sp = second.position();
        let inset = 40.0;
        Some(egui::pos2(sp.x as f32 / scale + inset, sp.y as f32 / scale + inset))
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
    pub(crate) fn present_via_deckcraft(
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
    pub(crate) fn open_deck_views(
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
    pub(crate) fn open_deck_views_path(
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
    pub(crate) fn open_show_views(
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
    pub(crate) fn open_show_views_path(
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
    pub(crate) fn present_unit_version(
        &mut self,
        title: &str,
        version: &Value,
        mode: DcMode,
        from: usize,
    ) -> bool {
        self.present_unit_version_impl(title, version, mode, from, None)
    }

    pub(crate) fn present_unit_page_version(
        &mut self,
        title: &str,
        version: &Value,
        mode: DcMode,
        page: usize,
    ) -> bool {
        self.present_unit_version_impl(title, version, mode, page, Some(page))
    }

    /// P4 sync whitelist: the version-deck acquisition of
    /// the present/share family (local assembly first, the
    /// Work fragment leg as fallback, the payload's scripts
    /// written back). Its worker twin is produce.rs's
    /// `version_deck`, audited leg-for-leg equivalent at P4
    /// (2026-12-03) — keep the two in sync.
    pub(crate) fn load_unit_version_deck(&mut self, version: &Value) -> Result<(Vec<u8>, i64), String> {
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

    pub(crate) fn present_unit_version_impl(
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

    /// Resolve one index to deck bytes and open it in the views.
    /// The local library assembles in-process without registering an
    /// export; an organization-side index takes the REST export path.
    pub(crate) fn present_index_id_views(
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

    pub(crate) fn open_bar_view(&mut self, ui: &mut egui::Ui, target: &BarViewTarget, mode: DcMode) {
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
    pub(crate) fn present_local_via_deckcraft(&mut self, path: &std::path::Path, title: &str) -> bool {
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

    /// 用系统应用打开 (§3.17/场景 38): materialize the deck and open
    /// it in the system presentation app. Secondary entry — the
    /// primary presentation path jumps into DeckCraft
    /// (present_via_deckcraft); this stays for PowerPoint/WPS, and
    /// now shares the notes-carrying export with the jump path.
    pub(crate) fn present_showroom(&mut self, item_id: &str, title: &str) {
        match self.export_for_present(item_id) {
            Ok((path, _)) => match spawn_open(&path) {
                Ok(_) => self.msg = format!("已打开演示：{title}（系统默认演示应用）"),
                Err(e) => self.msg = format!("演示文件已生成（{}），打开失败：{e}", path.display()),
            },
            Err(e) => self.msg = format!("演示失败：{e}"),
        }
    }
}
