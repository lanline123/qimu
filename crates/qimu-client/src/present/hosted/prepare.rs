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
    /// Prepare-start to early first frame sent, when one
    /// was (the start thumbnail presented while the rest
    /// still loads). `check_ms` and `build_ms` overlap
    /// since 2026-12-23, so the segments no longer sum to
    /// the wall time; queue_ms stays the click-to-landing
    /// wall.
    pub(super) preview_ready_ms: Option<u128>,
}

/// The early first frame: the start page's cached
/// thumbnail plus its slide size (the ratio gate), sent
/// to the UI thread as soon as the minimal load proves
/// the picture is the slide that will open, while the
/// remaining pages keep loading behind it.
pub(super) type EarlyPreview = (egui::ColorImage, (f64, f64));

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
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, String> {
        let started = Instant::now();
        // Preflight and model build are independent reads
        // of the same packages (the lazy page bytes load
        // once, shared through their OnceLock), so they run
        // concurrently instead of back to back
        // (2026-12-23 load speedup). Error precedence is
        // unchanged: a preflight refusal still reports
        // first, exactly as the serial order did.
        let (notice, check_ms, built, build_ms) = std::thread::scope(|scope| {
            let check = scope.spawn(|| {
                let t = Instant::now();
                let notice = crate::release_ui::check_show_spec(
                    &spec.pages,
                    spec.personalize.as_ref(),
                    cancelled,
                );
                (notice, t.elapsed().as_millis())
            });
            let t = Instant::now();
            let built = models.build(spec, cancelled);
            let build_ms = t.elapsed().as_millis();
            let (notice, check_ms) = check.join().expect("show preflight worker panicked");
            (notice, check_ms, built, build_ms)
        });
        let notice = notice?;
        let (doc, build_damage) = built?;
        Ok(Self {
            doc,
            build_damage,
            notice,
            started,
            preview: None,
            timings: ShowTimings {
                check_ms,
                build_ms,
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
        cancelled: &(dyn Fn() -> bool + Sync),
        on_preview: &dyn Fn(EarlyPreview),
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
                // Preflight and whole-deck parse read the
                // same assembled bytes independently; overlap
                // them (2026-12-23 load speedup). The index
                // road has no page fragments, so it also has
                // no early first frame: the host page stays
                // up until the parse lands.
                let (notice, check_ms, loaded, build_ms) = std::thread::scope(|scope| {
                    let check = scope.spawn(|| {
                        let t = Instant::now();
                        let notice = crate::release_ui::check_show(&bytes, None, cancelled);
                        (notice, t.elapsed().as_millis())
                    });
                    let t = Instant::now();
                    let loaded = deckcraft_engine::cmd::file::loaded_file("index.pptx", &bytes)
                        .map_err(|e| e.to_string());
                    let build_ms = t.elapsed().as_millis();
                    let (notice, check_ms) =
                        check.join().expect("show preflight worker panicked");
                    (notice, check_ms, loaded, build_ms)
                });
                let notice = notice?;
                if cancelled() {
                    return Ok(None);
                }
                let loaded = loaded?;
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
                        build_ms,
                        preview_ms: 0,
                        preview_ready_ms: None,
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
        let from = clamp_start_page(self.from, spec.page_count());
        // First frame first (user ruling 2026-12-23): as
        // soon as the minimal load — the fragments up to
        // the start page, which the build reuses from L1 —
        // proves the cached start thumbnail is the slide
        // that will open, send it to the UI thread to
        // present fullscreen while preflight, the remaining
        // pages and the merge keep loading behind it. No
        // thumbnail, an unsafe start slide, or an L2 hit
        // (landing imminent) sends nothing and the host
        // page simply stays up until adoption. A
        // speculative preload sends too: the picture waits
        // in the channel and presents the frame the click
        // adopts the still-loading preload.
        // Preflight overlaps the gate and the build alike:
        // it reads the same packages independently (the
        // lazy page bytes load once, shared through their
        // OnceLock), and its refusal still reports first,
        // exactly as the serial order did.
        let (prepared, early_preview) = std::thread::scope(|scope| {
            let check = scope.spawn(|| {
                let t = Instant::now();
                let notice = crate::release_ui::check_show_spec(
                    &spec.pages,
                    spec.personalize.as_ref(),
                    cancelled,
                );
                (notice, t.elapsed().as_millis())
            });
            let mut early_preview: Option<egui::ColorImage> = None;
            let mut preview_ms = 0;
            let mut preview_ready_ms = None;
            if !cancelled() && !models.deck_cached(&spec) {
                if let Some(slide_size) =
                    models.start_preview_slide_size(&spec, from, cancelled)
                {
                    let preview_started = Instant::now();
                    let image = spec
                        .pages
                        .get(from)
                        .and_then(|page| crate::local_render::cached_show_preview(page, local));
                    preview_ms = preview_started.elapsed().as_millis();
                    if let Some(image) = image {
                        let ratio = image.size[0] as f64 / image.size[1].max(1) as f64;
                        if slide_size.1 > 0.0
                            && (ratio - slide_size.0 / slide_size.1).abs() < 0.005
                        {
                            preview_ready_ms = Some(started.elapsed().as_millis());
                            on_preview((image.clone(), slide_size));
                            early_preview = Some(image);
                        }
                    }
                }
            }
            let build_started = Instant::now();
            let built = models.build(&spec, cancelled);
            let build_ms = build_started.elapsed().as_millis();
            let (notice, check_ms) = check.join().expect("show preflight worker panicked");
            let prepared = notice.and_then(|notice| {
                built.map(|(doc, build_damage)| PreparedShow {
                    doc,
                    build_damage,
                    notice,
                    started,
                    preview: None,
                    timings: ShowTimings {
                        read_ms,
                        check_ms,
                        build_ms,
                        preview_ms,
                        preview_ready_ms,
                    },
                })
            });
            (prepared, early_preview)
        });
        let mut prepared = prepared?;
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
        // The early first frame, when sent, is also the
        // adopted show's start preview: the same picture
        // carries over the guest's first render with no
        // second decode and no visual step.
        if let Some(image) = early_preview {
            prepared.preview = Some(image);
        // Never reveal a later animation step, a media poster or
        // unsubstituted customer fields while the renderer starts.
        } else if spec.personalize.is_none()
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
            prepared.timings.preview_ms += preview_started.elapsed().as_millis();
        }
        crate::perf_log(&format!(
            "show.prepare pages={} read_ms={} check_ms={} build_ms={} preview_ms={} preview_ready_ms={} total_ms={} speculative={}",
            spec.page_count(),
            prepared.timings.read_ms,
            prepared.timings.check_ms,
            prepared.timings.build_ms,
            prepared.timings.preview_ms,
            prepared
                .timings
                .preview_ready_ms
                .map(|v| v as i128)
                .unwrap_or(-1),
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
    /// The early first frame already took the window
    /// fullscreen (user ruling 2026-12-23, superseding the
    /// black wait: no fullscreen and no black before the
    /// first frame is ready — the host page stays up).
    /// Only set when this wait sent the fullscreen
    /// command; a window the user already had fullscreen
    /// is never taken over or handed back. The landing
    /// must return the window when no show adopts.
    entered_fullscreen: bool,
    /// The presented early first frame, once drawn. The
    /// texture is the downsampled (blurred) picture: it
    /// fades in over the host page's own panel colour
    /// (`preview_matte`, captured from the host visuals
    /// before any guest installs its own), starting
    /// part-way in, and the stage later crossfades the
    /// same picture out over the guest's sharp frame with
    /// the matte as its own layer, so the landing frame
    /// composites identically to the last pending frame
    /// (user rulings 2026-12-23, blur-to-clear reveal and
    /// the whole-chain flash audit that followed it).
    preview_texture: Option<egui::TextureHandle>,
    preview_matte: egui::Color32,
    /// Presented-frame fade-in clock plus the opacity the
    /// last presented frame actually showed. The clock
    /// clamps per-frame steps, so the native fullscreen
    /// resize stalling presentation holds the picture
    /// instead of the fade skipping ahead unseen; the
    /// stored opacity is what the landing hands the stage,
    /// never a wall-clock recomputation. Inherited whole
    /// by a speculative retry, like the picture itself, so
    /// neither restarts.
    preview_clock: crate::hosted_show::RevealClock,
    preview_alpha: Option<f32>,
    preview_frame_logged: bool,
    cancelled: Arc<AtomicBool>,
    rx: mpsc::Receiver<(ShowModelStore, PreparedResult)>,
    preview_rx: mpsc::Receiver<EarlyPreview>,
}

/// What one `poll_bar_show` frame did, for the host's
/// frame routing: `Waiting` renders the host page as it
/// was (no loading UI, no black), `Presented` drew the
/// early first frame fullscreen and owns the frame,
/// `Landed` finished preparation — the caller draws the
/// adopted show in this same frame, or the host page
/// when the landing adopted none.
pub(crate) enum PendingPoll {
    Waiting,
    Presented,
    Landed,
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

    pub(crate) fn poll_bar_show(&mut self, ui: &mut egui::Ui) -> PendingPoll {
        let Some(mut pending) = self.pending_show.take() else {
            return PendingPoll::Waiting;
        };
        let ctx = ui.ctx().clone();
        // No black screen, no loading UI (user ruling
        // 2026-12-23, superseding the fullscreen-black
        // wait): while preparation runs, this poll draws
        // nothing and the host page renders exactly as it
        // was; the window switches to fullscreen only in
        // the frame the first picture — the early start
        // thumbnail, or the adopted guest itself — is
        // drawn. Escape cancels the wait throughout.
        // Presenter mode shares this seat: the audience
        // window is this root window, so it likewise keeps
        // the host page until the first frame, and the
        // presenter window opens at adoption as before.
        // The receiver belongs only to this opening. A cancelled worker
        // cannot start playback, even after an immediate retry.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if pending.entered_fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            ctx.request_repaint();
            return PendingPoll::Waiting;
        }
        let result = match pending.rx.try_recv() {
            Ok((models, result)) => {
                self.show_models.absorb(models);
                result
            }
            Err(mpsc::TryRecvError::Empty) => {
                // Still loading. Present the early first
                // frame the moment it exists; until then
                // leave the host page up.
                if pending.preview_texture.is_none() {
                    if let Ok((image, _slide_size)) = pending.preview_rx.try_recv() {
                        // Downsampled once, here: the LINEAR
                        // upscale is the blur the reveal later
                        // sharpens out of. The matte is the
                        // host page's panel colour — the page
                        // the user is looking at this frame —
                        // captured while host visuals are
                        // still installed, so the first
                        // presented frame steps from the host
                        // page toward the slide and never to a
                        // flat third colour.
                        let blurred = crate::hosted_show::blurred_preview(&image);
                        pending.preview_matte = ui.visuals().panel_fill;
                        pending.preview_texture = Some(ctx.load_texture(
                            "show-first-frame",
                            blurred,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                let Some(texture) = pending.preview_texture.clone() else {
                    self.pending_show = Some(pending);
                    // The worker repaints on preview and on
                    // landing; the slow beat only guards a
                    // lost wakeup and keeps host animation
                    // alive under the frozen input.
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    return PendingPoll::Waiting;
                };
                // The fullscreen command goes out only
                // after a picture frame has presented: the
                // compositor then holds that frame (stretched)
                // through the native resize instead of the
                // host page or the desktop, and the resize
                // stall cannot skip the fade because the
                // clock advances by presented frames. One
                // frame of delay, no visible cost.
                if pending.preview_alpha.is_some()
                    && !pending.entered_fullscreen
                    && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    pending.entered_fullscreen = true;
                }
                if !pending.preview_frame_logged {
                    pending.preview_frame_logged = true;
                    crate::perf_log(&format!(
                        "show.preview_frame ms_since_click={}",
                        pending.queued_at.elapsed().as_millis()
                    ));
                }
                // Fade the blurred first frame in over the
                // host panel colour, starting part-way in:
                // no flat slab frame, no full brightness
                // step, and the landing hands this exact
                // presented opacity to the stage reveal.
                let eased = pending.preview_clock.advance();
                let alpha = crate::hosted_show::REVEAL_START_ALPHA
                    + (1.0 - crate::hosted_show::REVEAL_START_ALPHA) * eased;
                pending.preview_alpha = Some(alpha);
                let full = ui.max_rect();
                ui.painter().rect_filled(full, 0, pending.preview_matte);
                // Stretch to fill, same as the live show and
                // the reveal overlay: one geometry throughout.
                ui.painter().image(
                    texture.id(),
                    full,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE.gamma_multiply(alpha),
                );
                let fading = !pending.preview_clock.done();
                self.pending_show = Some(pending);
                if fading {
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                return PendingPoll::Presented;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(crate::tr("放映准备线程已退出").into()),
        };
        ctx.request_repaint();
        self.finish_pending(pending, result, Some(ui));
        PendingPoll::Landed
    }

    /// Land a finished preparation: adopt, retry a speculative
    /// failure without its budgets, or fall back whole-deck.
    /// Shared by the pending poll and the click frame's
    /// ready-preload fast path, so both land identically.
    fn finish_pending(
        &mut self,
        mut pending: PendingShow,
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
                // The retry inherits a presented first frame
                // whole — picture and fullscreen ownership —
                // so a speculative failure behind the picture
                // never flashes the host page or the desktop.
                // Without a presented frame the host page
                // simply stays up through the retry.
                if let Some(next) = self.pending_show.as_mut() {
                    next.entered_fullscreen = pending.entered_fullscreen;
                    next.preview_texture = pending.preview_texture.take();
                    next.preview_matte = pending.preview_matte;
                    next.preview_clock = std::mem::take(&mut pending.preview_clock);
                    next.preview_alpha = pending.preview_alpha;
                    next.preview_frame_logged = pending.preview_frame_logged;
                    next.queued_at = pending.queued_at;
                } else if pending.entered_fullscreen && self.view_slots.show.is_none() {
                    if let Some(ctx) = &self.egui_ctx {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    }
                }
                return;
            }
        }
        let queue_ms = pending.queued_at.elapsed().as_millis();
        let preload_hit = pending.preload_hit;
        // The reveal handover: the last presented first
        // frame's (opacity, matte), so the stage crossfade
        // starts from exactly the frame on screen (None
        // when it was never presented — a ready preload
        // adopted in the click frame arms the reveal from
        // its start opacity instead).
        let presented = pending.presented();
        let entered_fullscreen = pending.entered_fullscreen;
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
            let adopt_ms = self.adopt_prepared_show(
                &request.title,
                ready.prepared,
                request.mode,
                from,
                presented,
                entered_fullscreen,
            )?;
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
                        "show.start pages={pages} preload={} queue_ms={queue_ms} read_ms={} check_ms={} build_ms={} preview_ms={} preview_ready_ms={} adopt_ms={adopt_ms}",
                        if preload_hit { "hit" } else { "miss" },
                        t.read_ms, t.check_ms, t.build_ms, t.preview_ms,
                        t.preview_ready_ms.map(|v| v as i128).unwrap_or(-1)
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
        // The early first frame took fullscreen before any
        // show existed; if the landing (or its fallback)
        // adopted no show, give the window back instead of
        // stranding it fullscreen on a stale picture.
        if pending.entered_fullscreen && self.view_slots.show.is_none() {
            if let Some(ctx) = &self.egui_ctx {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
    }
}

impl PendingShow {
    /// The last presented first frame's (opacity, matte),
    /// when it has presented. Handed to the stage reveal
    /// at the landing so the crossfade to the sharp guest
    /// frame continues from exactly that frame.
    fn presented(&self) -> Option<(f32, egui::Color32)> {
        self.preview_alpha.map(|alpha| (alpha, self.preview_matte))
    }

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
        let (preview_tx, preview_rx) = mpsc::channel();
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
                let on_preview = |preview: EarlyPreview| {
                    if !stop.load(Ordering::Relaxed) {
                        let _ = preview_tx.send(preview);
                        ctx.request_repaint();
                    }
                };
                let result =
                    work.prepare(&local, &mut models, speculative, &cancelled, &on_preview);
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
            preview_texture: None,
            preview_matte: egui::Color32::BLACK,
            preview_clock: crate::hosted_show::RevealClock::default(),
            preview_alpha: None,
            preview_frame_logged: false,
            preview_rx,
            queued_at: Instant::now(),
        })
    }
}
