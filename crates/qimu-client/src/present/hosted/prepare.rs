//! Bottom-bar playback. Only data crosses the worker boundary. The
//! native window, guest, audio and screen selection stay on the UI thread.
use super::*;
use crate::direct_show::{BuildDamage, ShowDeckSpec, ShowModelStore};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::Instant;

/// Startup segment timings (2026-12-23): read = resolve
/// versions/language + snapshot readers (package bytes are
/// lazy now), check = preflight, build = model build/parse,
/// preview = start-thumbnail decode. Carried to the adopt
/// seat so one `show.start` line in client-startup.log
/// names the slow segment on a real device, no env switch
/// needed; the same numbers ride the perf log when on.
#[derive(Default, Clone, Copy)]
pub(super) struct ShowTimings {
    pub(super) read_ms: u128,
    pub(super) check_ms: u128,
    pub(super) build_ms: u128,
    pub(super) preview_ms: u128,
}

pub(super) struct PreparedShow {
    pub(super) doc: Arc<deckcraft_model::Presentation>,
    pub(super) build_damage: BuildDamage,
    pub(super) notice: String,
    pub(super) started: Instant,
    pub(super) preview: Option<egui::ColorImage>,
    pub(super) timings: ShowTimings,
}

impl PreparedShow {
    pub(super) fn build(
        models: &mut ShowModelStore,
        spec: &ShowDeckSpec,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let started = Instant::now();
        let notice = crate::release_ui::check_show_spec(
            &spec.pages,
            spec.personalize.as_ref(),
            cancelled,
        )?;
        let check_ms = started.elapsed().as_millis();
        let (doc, build_damage) = models.build(spec, cancelled)?;
        Ok(Self {
            doc,
            build_damage,
            notice,
            started,
            preview: None,
            timings: ShowTimings {
                check_ms,
                build_ms: started.elapsed().as_millis() - check_ms,
                ..Default::default()
            },
        })
    }
}

struct BarShow {
    title: String,
    mode: DcMode,
    from: usize,
    source: Source,
}

enum Source {
    Pages {
        pages: Vec<ShowroomPage>,
        stored: Option<(Value, String)>,
    },
    Versions(Vec<(String, String)>),
    Index {
        id: String,
        selection: Value,
    },
}

struct Ready {
    prepared: PreparedShow,
    index_snapshot: Option<Value>,
}
type PreparedResult = Result<Option<Ready>, String>;

impl BarShow {
    fn prepare(
        &self,
        local: &local_store::LocalStore,
        models: &mut ShowModelStore,
        speculative: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> PreparedResult {
        let started = Instant::now();
        let spec = match &self.source {
            Source::Pages {
                stored: Some((item, language)),
                ..
            } => local
                .showroom_deck_spec(&s(item, "id"), language, true, cancelled)
                .transpose()?,
            Source::Pages { pages, .. } => local.selected_show_spec(pages, cancelled),
            Source::Versions(versions) => {
                Some(local.module_show_spec(versions, None, speculative, cancelled)?)
            }
            Source::Index { id, selection } => {
                // Pinned, frozen and historical index snapshots must go through
                // the exact same resolver as export. Skip the base64 round-trip.
                let (bytes, _, snapshot) =
                    App::local_index_deck(local, id, selection, cancelled)?;
                let read_ms = started.elapsed().as_millis();
                let notice = crate::release_ui::check_show(&bytes, None, cancelled)?;
                let check_ms = started.elapsed().as_millis() - read_ms;
                if cancelled() {
                    return Ok(None);
                }
                let loaded = deckcraft_engine::cmd::file::loaded_file("index.pptx", &bytes)
                    .map_err(|e| e.to_string())?;
                let build_damage = BuildDamage {
                    lost_slides: loaded.damaged.slides.len(),
                    import_warnings: loaded.damaged.warnings.len(),
                    damaged_media: loaded.damaged.media.len(),
                    ..Default::default()
                };
                let prepared = PreparedShow {
                    doc: Arc::new(loaded.doc),
                    build_damage,
                    notice,
                    started,
                    preview: None,
                    timings: ShowTimings {
                        read_ms,
                        check_ms,
                        build_ms: started.elapsed().as_millis() - read_ms - check_ms,
                        preview_ms: 0,
                    },
                };
                return Ok(Some(Ready {
                    prepared,
                    index_snapshot: Some(snapshot),
                }));
            }
        };
        // A cancelled spec read reports as "no spec" on some
        // roads; never let that read as a fallback request.
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        let Some(spec) = spec else { return Ok(None) };
        let read_ms = started.elapsed().as_millis();
        let mut prepared = PreparedShow::build(models, &spec, cancelled)?;
        prepared.timings.read_ms = read_ms;
        // The speculative budgets bound package bytes, not the
        // decoded media they expand to; drop an oversized
        // prefetch instead of holding it until the click (the
        // explicit launch then retries without the limit).
        if speculative
            && prepared
                .doc
                .media
                .iter()
                .map(|m| m.data.len())
                .sum::<usize>()
                > 128 << 20
        {
            return Err("show preload media budget".into());
        }
        let from = clamp_start_page(self.from, spec.page_count());
        // Never reveal a later animation step, a media poster or
        // unsubstituted customer fields while the renderer starts.
        if spec.personalize.is_none()
            && prepared.build_damage.lost_slides == 0
            && prepared
                .doc
                .slides
                .get(from)
                .is_some_and(|s| s.animations.is_empty() && s.transition.is_none())
            && deckcraft_ui_egui::media::slide_media(&prepared.doc, from).is_empty()
            && !prepared
                .doc
                .media
                .iter()
                .any(|m| m.content_type.eq_ignore_ascii_case("image/gif"))
        {
            let preview_started = Instant::now();
            prepared.preview = spec
                .pages
                .get(from)
                .and_then(|page| crate::local_render::cached_show_preview(page, local));
            prepared.timings.preview_ms = preview_started.elapsed().as_millis();
        }
        crate::perf_log(&format!(
            "show.prepare pages={} read_ms={} check_ms={} build_ms={} preview_ms={} total_ms={} speculative={}",
            spec.page_count(),
            prepared.timings.read_ms,
            prepared.timings.check_ms,
            prepared.timings.build_ms,
            prepared.timings.preview_ms,
            started.elapsed().as_millis(),
            speculative
        ));
        Ok(Some(Ready {
            prepared,
            index_snapshot: None,
        }))
    }

    fn fallback(&self, app: &mut App, ui: Option<&egui::Ui>) {
        let result = match &self.source {
            Source::Pages {
                pages,
                stored: Some((item, _)),
            } => {
                if !app.present_exported_deck(&s(item, "id"), &self.title, self.mode, self.from) {
                    if let Some(ui) = ui {
                        app.start_presentation(
                            ui,
                            item,
                            pages,
                            self.mode == DcMode::Presenter,
                            self.from,
                        );
                    }
                }
                return;
            }
            Source::Pages {
                pages,
                stored: None,
            } => app
                .share_pages_bytes(pages)
                .map(|b| (b, pages.len() as i64)),
            Source::Versions(versions) => {
                let fetch = |id: &str, lang: &str| {
                    app.local
                        .as_ref()
                        .and_then(|l| {
                            l.assemble_product_material_deck_lang(
                                "module_version",
                                id,
                                (!lang.is_empty()).then_some(lang),
                            )
                        })
                        .ok_or_else(|| tr("本地库未打开，无法演示").to_string())?
                };
                if let [(id, lang)] = versions.as_slice() {
                    fetch(id, lang)
                } else {
                    let ids = versions
                        .iter()
                        .map(|(id, _)| id.clone())
                        .collect::<Vec<_>>();
                    let mut count = 0;
                    let mut iter = versions.iter();
                    crate::share_bytes::versions_deck_bytes(
                        &ids,
                        tr("没有可演示的页面").to_string(),
                        |id| {
                            let (_, lang) = iter.next().ok_or(crate::tr("缺少模块语言"))?;
                            let (bytes, n) = fetch(id, lang)?;
                            count += n;
                            Ok(bytes)
                        },
                    )
                    .map(|bytes| (bytes, count))
                }
            }
            Source::Index { id, .. } => {
                // The byte road the direct kill switch promises
                // every door: assemble (or fetch) the index deck
                // and start from the same snapshot offset.
                match app.canonical_index_deck_with_snapshot(id) {
                    Ok((bytes, count, snapshot)) => {
                        if let Some(from) =
                            app.index_show_start(&snapshot, count.max(0) as usize)
                        {
                            app.open_deck_views(&self.title, &bytes, count, self.mode, from);
                        }
                    }
                    Err(e) => app.say(craft_i18n::fmt(
                        tr("演示失败：{e}"),
                        &[("e", &e.to_string())],
                    )),
                }
                return;
            }
        };
        match result {
            Ok((bytes, count)) => {
                app.open_deck_views(&self.title, &bytes, count, self.mode, self.from);
            }
            Err(e) => app.say(craft_i18n::fmt(
                tr("演示失败：{e}"),
                &[("e", &e.to_string())],
            )),
        }
    }
}

/// A single debounced local selection. Reuse requires the same library,
/// database revision, ordered versions, languages and starting slide.
pub(crate) struct ShowPreload {
    local: std::sync::Weak<local_store::LocalStore>,
    stamp: (u64, i64),
    versions: Vec<(String, String)>,
    from: usize,
    due: Instant,
    job: Option<PendingShow>,
}

impl ShowPreload {
    fn matches(
        &self,
        local: &Arc<local_store::LocalStore>,
        versions: &[(String, String)],
        from: usize,
    ) -> bool {
        self.local.as_ptr() == Arc::as_ptr(local) && self.from == from && self.versions == versions
    }
}

pub(crate) struct PendingShow {
    speculative: bool,
    /// The click adopted a standing preload (vs a cold spawn
    /// at click time); logged on the show.start line.
    preload_hit: bool,
    /// Click instant for the queue segment; a preload's spawn
    /// instant would count idle browsing time as queueing.
    queued_at: Instant,
    request: Arc<BarShow>,
    /// The pending wait already took the window fullscreen
    /// (black, no loading UI — user ruling 2026-12-23); the
    /// landing must hand fullscreen back when no show adopts.
    entered_fullscreen: bool,
    cancelled: Arc<AtomicBool>,
    rx: mpsc::Receiver<(ShowModelStore, PreparedResult)>,
}

impl Drop for PendingShow {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl App {
    pub(crate) fn preload_module_show(
        &mut self,
        ctx: &egui::Context,
        target: Option<(String, Vec<(String, String)>, usize)>,
    ) {
        let Some((title, versions, from)) = target.filter(|(_, v, _)| {
            crate::direct_show::direct_show_enabled()
                && self.pending_show.is_none()
                && !v.is_empty()
                && v.len() <= 8
        }) else {
            self.harvest_preload();
            return;
        };
        let Some(local) = self.local.as_ref() else {
            self.harvest_preload();
            return;
        };
        let now = Instant::now();
        if let Some(slot) = self
            .show_preload
            .as_mut()
            .filter(|s| s.matches(local, &versions, from))
        {
            if slot.job.is_some() {
                return;
            }
            if now < slot.due {
                ctx.request_repaint_after(slot.due - now);
                return;
            }
            let Some(stamp) = local.change_stamp() else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            };
            slot.stamp = stamp;
            let request = BarShow {
                title,
                source: Source::Versions(versions),
                mode: DcMode::Play,
                from,
            };
            match PendingShow::spawn(
                local.clone(),
                request,
                self.show_models.clone(),
                ctx.clone(),
                true,
            ) {
                Ok(job) => slot.job = Some(job),
                // Do not retry a failing spawn every frame.
                Err(_) => {
                    slot.due = now + std::time::Duration::from_secs(1);
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                }
            }
            return;
        }
        // 200ms settle (was 450, 2026-12-23): select-then-play
        // inside the old window always missed the preload and
        // paid the cold async path the preload exists to hide.
        // Still long enough that click-through browsing does
        // not spawn a build per card.
        let delay = std::time::Duration::from_millis(200);
        let weak = Arc::downgrade(local);
        self.harvest_preload();
        self.show_preload = Some(ShowPreload {
            versions,
            from,
            local: weak,
            due: now + delay,
            stamp: (0, 0),
            job: None,
        });
        ctx.request_repaint_after(delay);
    }

    pub(crate) fn prepare_bar_show(
        &mut self,
        ui: &egui::Ui,
        title: String,
        pages: Vec<ShowroomPage>,
        mode: DcMode,
        from: usize,
        stored: Option<(Value, String)>,
    ) {
        self.start_bar_job(
            BarShow {
                title,
                mode,
                from,
                source: Source::Pages { pages, stored },
            },
            Some(ui),
        );
    }

    pub(crate) fn queue_module_show(
        &mut self,
        title: String,
        versions: Vec<(String, String)>,
        mode: DcMode,
        from: usize,
    ) {
        self.start_bar_job(
            BarShow {
                title,
                mode,
                from,
                source: Source::Versions(versions),
            },
            None,
        );
    }

    pub(crate) fn queue_index_show(
        &mut self,
        title: String,
        id: String,
        selection: Value,
        mode: DcMode,
    ) {
        self.start_bar_job(
            BarShow {
                title,
                mode,
                from: 0,
                source: Source::Index { id, selection },
            },
            None,
        );
    }

    /// Drop the standing preload, keeping any model store its
    /// worker already finished building: L1/L2 entries are
    /// content-addressed, so they stay valid for the next
    /// launch even when this preload's deck no longer matches
    /// (stamp moved, target changed, another door launched).
    /// Discarding them made the click rebuild from cold
    /// (2026-12-23). A still-running worker is cancelled by
    /// the drop, as before.
    pub(crate) fn harvest_preload(&mut self) {
        let slot = self.show_preload.take();
        self.harvest_slot(slot);
    }

    fn harvest_slot(&mut self, slot: Option<ShowPreload>) {
        if let Some(mut slot) = slot {
            if let Some(job) = slot.job.take() {
                if let Ok((models, _)) = job.rx.try_recv() {
                    self.show_models.absorb(models);
                }
            }
        }
    }

    fn start_bar_job(&mut self, request: BarShow, ui: Option<&egui::Ui>) {
        if self.pending_show.is_some() || !request.mode.is_show() || self.view_slots.show.is_some()
        {
            return;
        }
        // A standing module preload belongs to the bar target
        // it was built for; a Pages/Index launch must not keep
        // it (and its worker) alive through the show.
        if !matches!(request.source, Source::Versions(_)) {
            self.harvest_preload();
        }
        if !crate::direct_show::direct_show_enabled() || self.local.is_none() {
            request.fallback(self, ui);
            return;
        }
        let Some(local) = self.local.clone() else {
            self.say(tr("本地库未打开，无法演示"));
            return;
        };
        let Some(ctx) = self.egui_ctx.clone() else {
            return;
        };
        let mut preload_miss = "none";
        if let (Some(mut slot), Source::Versions(versions)) =
            (self.show_preload.take(), &request.source)
        {
            if slot.matches(&local, versions, request.from)
                && local.change_stamp() == Some(slot.stamp)
            {
                if let Some(mut pending) = slot.job.take() {
                    // The worker builds the same read-only model in both modes.
                    pending.request = Arc::new(request);
                    pending.preload_hit = true;
                    pending.queued_at = Instant::now();
                    // A finished preload adopts in the click
                    // frame itself: routing it through the
                    // loading screen cost a whole extra frame
                    // (poll next frame, guest the frame after)
                    // even when everything was already built —
                    // slower than the pre-async synchronous
                    // start it replaced (2026-12-23).
                    match pending.rx.try_recv() {
                        Ok((models, result)) => {
                            self.show_models.absorb(models);
                            crate::perf_log("show.preload matched ready");
                            self.finish_pending(pending, result, ui);
                        }
                        Err(mpsc::TryRecvError::Empty) => {
                            crate::perf_log("show.preload matched waiting");
                            self.pending_show = Some(pending);
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            self.finish_pending(
                                pending,
                                Err(crate::tr("放映准备线程已退出").into()),
                                ui,
                            );
                        }
                    }
                    ctx.request_repaint();
                    return;
                }
                preload_miss = "not_spawned";
            } else if slot.matches(&local, versions, request.from) {
                preload_miss = "stamp_changed";
                self.harvest_slot(Some(slot));
            } else {
                preload_miss = "target_changed";
                self.harvest_slot(Some(slot));
            }
        }
        crate::perf_log(&format!("show.click preload_miss={preload_miss}"));
        match PendingShow::spawn(local, request, self.show_models.clone(), ctx.clone(), false) {
            Ok(pending) => self.pending_show = Some(pending),
            Err(e) => self.say(craft_i18n::fmt(
                tr("演示失败：{e}"),
                &[("e", &e.to_string())],
            )),
        }
        ctx.request_repaint();
    }

    pub(crate) fn poll_bar_show(&mut self, ui: &mut egui::Ui) {
        let Some(mut pending) = self.pending_show.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        // No loading screen (user ruling 2026-12-23): the click
        // goes straight to a fullscreen black frame and the
        // first slide replaces it when preparation lands. No
        // spinner, no text, no cancel button; Escape still
        // cancels the wait. Presenter mode shares this seat, so
        // its audience window behaves identically.
        if !pending.entered_fullscreen
            && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            pending.entered_fullscreen = true;
        }
        ui.painter()
            .rect_filled(ui.max_rect(), 0, egui::Color32::BLACK);
        // The receiver belongs only to this opening. A cancelled worker
        // cannot start playback, even after an immediate retry.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if pending.entered_fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            ctx.request_repaint();
            return;
        }
        let result = match pending.rx.try_recv() {
            Ok((models, result)) => {
                self.show_models.absorb(models);
                result
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_show = Some(pending);
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(crate::tr("放映准备线程已退出").into()),
        };
        ctx.request_repaint();
        self.finish_pending(pending, result, Some(ui));
    }

    /// Land a finished preparation: adopt, retry a speculative
    /// failure without its budgets, or fall back whole-deck.
    /// Shared by the loading-screen poll and the click frame's
    /// ready-preload fast path, so both land identically.
    fn finish_pending(
        &mut self,
        pending: PendingShow,
        result: PreparedResult,
        ui: Option<&egui::Ui>,
    ) {
        let request = pending.request.clone();
        // A prefetch budget or transient lookup failure must never
        // constrain an explicit launch. Retry without speculative limits.
        if pending.speculative && result.is_err() {
            if let Source::Versions(versions) = &request.source {
                crate::perf_log("show.preload speculative_failed retry");
                self.queue_module_show(
                    request.title.clone(),
                    versions.clone(),
                    request.mode,
                    request.from,
                );
                // The retry inherits the black fullscreen wait;
                // exiting and re-entering would flash the desktop.
                if pending.entered_fullscreen {
                    if let Some(next) = self.pending_show.as_mut() {
                        next.entered_fullscreen = true;
                    } else if self.view_slots.show.is_none() {
                        if let Some(ctx) = &self.egui_ctx {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                        }
                    }
                }
                return;
            }
        }
        let queue_ms = pending.queued_at.elapsed().as_millis();
        let preload_hit = pending.preload_hit;
        let mut adopted: Option<(usize, ShowTimings, u128)> = None;
        let result = result.and_then(|ready| {
            let Some(ready) = ready else { return Ok(false) };
            let pages = ready.prepared.doc.slides.len();
            let timings = ready.prepared.timings;
            let from = if let Some(snapshot) = ready.index_snapshot {
                let Some(from) = self.index_show_start(&snapshot, pages) else {
                    return Ok(true);
                };
                from
            } else {
                request.from
            };
            let adopt_ms =
                self.adopt_prepared_show(&request.title, ready.prepared, request.mode, from)?;
            adopted = Some((pages, timings, adopt_ms));
            Ok(true)
        });
        match result {
            Ok(true) => {
                if let Some((pages, t, adopt_ms)) = adopted {
                    // One always-on line per show start (the
                    // startup log rotates at 1MB): the segment
                    // split a real-device report can be read
                    // from without an env switch. First-frame
                    // render rides the perf log (show.first_frame).
                    startup_log(&format!(
                        "show.start pages={pages} preload={} queue_ms={queue_ms} read_ms={} check_ms={} build_ms={} preview_ms={} adopt_ms={adopt_ms}",
                        if preload_hit { "hit" } else { "miss" },
                        t.read_ms, t.check_ms, t.build_ms, t.preview_ms
                    ));
                }
            }
            Err(e) if matches!(request.source, Source::Index { .. }) => {
                self.say(craft_i18n::fmt(
                    tr("演示失败：{e}"),
                    &[("e", &e.to_string())],
                ));
            }
            Err(e) => {
                self.show_models.stats.fallbacks += 1;
                startup_log(&format!("{} {e}", tr("放映准备失败，正在尝试兼容模式")));
                request.fallback(self, ui);
            }
            Ok(false) => request.fallback(self, ui),
        }
        // The black wait took fullscreen before any show existed;
        // if the landing (or its fallback) adopted no show, give
        // the window back instead of stranding it fullscreen.
        if pending.entered_fullscreen && self.view_slots.show.is_none() {
            if let Some(ctx) = &self.egui_ctx {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
    }
}

impl PendingShow {
    fn spawn(
        local: Arc<local_store::LocalStore>,
        request: BarShow,
        mut models: ShowModelStore,
        ctx: egui::Context,
        speculative: bool,
    ) -> std::io::Result<Self> {
        let request = Arc::new(request);
        let work = request.clone();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        // tr() reads a thread-local UI-language flag; carry the
        // UI thread's value over or worker errors always read
        // as Chinese under an English UI.
        let english_ui = crate::workspace_controls::ENGLISH_UI.get();
        std::thread::Builder::new()
            .name("prepare-show".into())
            .spawn(move || {
                crate::workspace_controls::ENGLISH_UI.set(english_ui);
                let cancelled = || stop.load(Ordering::Relaxed);
                // Overlap the first installed-font catalog scan with I/O.
                deckcraft_fonts::FontDb::global().scan_in_background();
                let result = work.prepare(&local, &mut models, speculative, &cancelled);
                if !cancelled() {
                    let _ = tx.send((models, result));
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            request,
            cancelled,
            rx,
            speculative,
            preload_hit: false,
            entered_fullscreen: false,
            queued_at: Instant::now(),
        })
    }
}
