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

fn assemble_index_fallback(
    spec: &ShowDeckSpec,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Arc<deckcraft_model::Presentation>, BuildDamage), String> {
    let mut packages = Vec::with_capacity(spec.pages.len());
    for page in &spec.pages {
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        packages.push(qimu_core::pptx::Package::load(page.package()?)?);
    }
    let bytes = App::assemble_index_pages(&packages, &spec.scripts, cancelled)?;
    drop(packages);
    if cancelled() {
        return Err(crate::tr("放映已取消").into());
    }
    let loaded = deckcraft_engine::cmd::file::loaded_file("index.pptx", &bytes)
        .map_err(|e| e.to_string())?;
    let damage = BuildDamage {
        lost_slides: loaded.damaged.slides.len(),
        import_warnings: loaded.damaged.warnings.len(),
        damaged_media: loaded.damaged.media.len(),
        ..Default::default()
    };
    Ok((Arc::new(loaded.doc), damage))
}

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
        let mut index_snapshot = None;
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
                let (spec, snapshot) = App::local_index_show_spec(local, id, selection, cancelled)?;
                index_snapshot = Some(snapshot);
                Some(spec)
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
        let prepared = std::thread::scope(|scope| {
            let check = scope.spawn(|| {
                let t = Instant::now();
                let notice = crate::release_ui::check_show_spec(
                    &spec.pages,
                    spec.personalize.as_ref(),
                    cancelled,
                );
                (notice, t.elapsed().as_millis())
            });
            let mut preview_ms = 0;
            let mut preview_ready_ms = None;
            // Index playback resolves its starting offset on the UI thread.
            if index_snapshot.is_none() && !cancelled() && !models.deck_cached(&spec) {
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
                            on_preview((image, slide_size));
                        }
                    }
                }
            }
            let build_started = Instant::now();
            let built = models.build(&spec, cancelled);
            let mut build_ms = build_started.elapsed().as_millis();
            let (notice, check_ms) = check.join().expect("show preflight worker panicked");
            let prepared = notice.and_then(|notice| {
                // Only retry a failed model build after preflight accepted the
                // pages. Reuse the captured readers and notes, even if edited.
                let built = built.or_else(|error| {
                    if index_snapshot.is_none() || cancelled() {
                        return Err(error);
                    }
                    models.stats.fallbacks += 1;
                    crate::perf_log(&format!("show.index fallback={error}"));
                    let retry = Instant::now();
                    let result = assemble_index_fallback(&spec, cancelled);
                    build_ms += retry.elapsed().as_millis();
                    result
                });
                built.map(|(doc, build_damage)| PreparedShow {
                    doc,
                    build_damage,
                    notice,
                    started,
                    timings: ShowTimings {
                        read_ms,
                        check_ms,
                        build_ms,
                        preview_ms,
                        preview_ready_ms,
                    },
                })
            });
            prepared
        });
        let prepared = prepared?;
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
            index_snapshot,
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

/// Suppression latch left by an idle/minimized model
/// release (memory line 2026-12-23): the release drops the
/// standing preload, but the selection that fed it usually
/// still stands, so the very next bar frame would rebuild
/// the preload — and its cloned model store — and the
/// release would free nothing. The latch records the
/// released target and the library stamp at release time;
/// preload stays off for that exact target until the
/// selection changes or the stamp moves. Clicking play is
/// not gated by it: the cold spawn rebuilds on demand.
/// `stamp: None` means the stamp was unreadable at release
/// (store lock contended); then only a selection change
/// re-arms preload, never a guessed stamp comparison.
pub(crate) struct PreloadSuppressed {
    local: std::sync::Weak<local_store::LocalStore>,
    versions: Vec<(String, String)>,
    from: usize,
    stamp: Option<(u64, i64)>,
}

impl PreloadSuppressed {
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
    /// Which display the audience window covers (see
    /// `HostedShow::audience_monitor`); computed when the
    /// thumbnail first presents.
    audience_monitor: Option<usize>,
    /// The early first frame, once drawn: the start
    /// thumbnail opens instantly on the top layer, opaque
    /// and contain-fitted — no transition animation (user
    /// ruling 2026-12-23); the guest's sharp frame
    /// replaces it directly at landing. Inherited whole
    /// by a speculative retry.
    preview_texture: Option<egui::TextureHandle>,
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
    /// Whether a standing preload job (building or built)
    /// is pinning a cloned model store right now — the
    /// idle release's timer must run for it even when the
    /// main store itself is empty.
    pub(crate) fn preload_standing(&self) -> bool {
        self.show_preload.as_ref().is_some_and(|s| s.job.is_some())
    }

    /// Idle/minimized release of the resident show models:
    /// drop the standing preload WITHOUT harvesting it
    /// (harvest would absorb its clone straight back into
    /// the store being emptied — same frame, when the bar
    /// next runs under an overlay or a minimized window),
    /// leave the suppression latch for its target, then
    /// empty the main store. A still-running worker is
    /// cancelled by the drop.
    pub(crate) fn release_show_models(&mut self) {
        if let Some(slot) = self.show_preload.take() {
            let stamp = slot
                .local
                .upgrade()
                .and_then(|local| local.change_stamp());
            self.preload_suppressed = Some(PreloadSuppressed {
                local: slot.local,
                versions: slot.versions,
                from: slot.from,
                stamp,
            });
        }
        self.show_models.release_cached_models();
    }

    pub(crate) fn preload_module_show(
        &mut self,
        ctx: &egui::Context,
        target: Option<(String, Vec<(String, String)>, usize)>,
    ) {
        // No selection at all is a selection change: it
        // re-arms preload past the suppression latch. A
        // present-but-filtered target (minimized, a show
        // pending, direct road off) is not — the latch
        // must survive minimization, or restoring the
        // window rebuilds what minimizing just freed.
        if target.is_none() {
            self.preload_suppressed = None;
        }
        let Some((title, versions, from)) = target.filter(|(_, v, _)| {
            crate::direct_show::direct_show_enabled()
                && self.pending_show.is_none()
                && !ctx.input(|i| i.viewport().minimized.unwrap_or(false))
                && !v.is_empty()
                && v.len() <= 8
        }) else {
            self.harvest_preload();
            return;
        };
        let Some(local) = self.local.clone() else {
            self.harvest_preload();
            return;
        };
        let local = &local;
        // Decide under the latch borrow, act after it ends.
        enum Latch {
            Stay,
            StayRecheck,
            Rearm,
        }
        let latch = self.preload_suppressed.as_ref().map(|latch| {
            if !latch.matches(local, &versions, from) {
                Latch::Rearm
            } else {
                match latch.stamp {
                    // Stamp unreadable at release: only a
                    // selection change re-arms (handled
                    // above and by the mismatch arm).
                    None => Latch::Stay,
                    Some(stamp) if local.change_stamp() == Some(stamp) => Latch::Stay,
                    Some(_) if local.change_stamp().is_none() => Latch::StayRecheck,
                    Some(_) => Latch::Rearm,
                }
            }
        });
        match latch {
            Some(Latch::Stay) => return,
            Some(Latch::StayRecheck) => {
                // Cannot tell yet whether the stamp moved;
                // stay suppressed and re-check shortly
                // instead of rebuilding on a guess.
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Some(Latch::Rearm) => self.preload_suppressed = None,
            None => {}
        }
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
                    // Harvest, not a landing: the clone may
                    // predate the main store's deck, so its
                    // L2 must not evict a newer one.
                    self.show_models.absorb(models, false);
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
                            // Fresh only on a successful
                            // landing; a failed build's clone
                            // is a harvest and must not evict
                            // the main store's newer deck.
                            let fresh = result.is_ok();
                            self.show_models.absorb(models, fresh);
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
        // The show opens in its own new fullscreen window;
        // the main window is completely untouched (user
        // ruling 2026-12-23). While preparation runs this
        // poll draws nothing until the start thumbnail
        // exists, then presents it opaque in the audience
        // window. Escape (either window) cancels the wait;
        // cancelling drops the pending, the audience window
        // closes by not being drawn, and the main window
        // is exactly as it was.
        // The receiver belongs only to this opening. A cancelled worker
        // cannot start playback, even after an immediate retry.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            ctx.request_repaint();
            return PendingPoll::Waiting;
        }
        let result = match pending.rx.try_recv() {
            Ok((models, result)) => {
                let fresh = result.is_ok();
                self.show_models.absorb(models, fresh);
                result
            }
            Err(mpsc::TryRecvError::Empty) => {
                // Still loading. Present the early first
                // frame the moment it exists; until then
                // leave the host page up.
                if pending.preview_texture.is_none() {
                    if let Ok((image, _slide_size)) = pending.preview_rx.try_recv() {
                        pending.preview_texture = Some(ctx.load_texture(
                            "show-first-frame",
                            image,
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
                if !pending.preview_frame_logged {
                    pending.preview_frame_logged = true;
                    crate::perf_log(&format!(
                        "show.preview_frame ms_since_click={}",
                        pending.queued_at.elapsed().as_millis()
                    ));
                }
                // The thumbnail opens instantly in the new
                // audience window: opaque, contain-fitted
                // with black bars (no forced stretch, user
                // ruling 2026-12-23), no fade-in. It holds until the
                // guest lands in the same window and
                // replaces it directly. Escape or the
                // window's close request cancels the wait.
                if pending.audience_monitor.is_none() {
                    pending.audience_monitor = self.audience_monitor_index(
                        matches!(pending.request.mode, DcMode::Presenter),
                    );
                }
                let mut cancel = false;
                ctx.show_viewport_immediate(
                    crate::hosted_show::audience_viewport_id(),
                    crate::hosted_show::audience_builder(pending.audience_monitor),
                    |ui, _| {
                        cancel = ui.input(|i| {
                            i.viewport().close_requested()
                                || i.key_pressed(egui::Key::Escape)
                        });
                        let full = ui.max_rect();
                        ui.painter().rect_filled(full, 0.0, egui::Color32::BLACK);
                        let size = texture.size_vec2();
                        let rect = crate::hosted_show::contain_rect(full, size.x, size.y);
                        ui.painter().image(
                            texture.id(),
                            rect,
                            egui::Rect::from_min_max(
                                egui::Pos2::ZERO,
                                egui::pos2(1.0, 1.0),
                            ),
                            egui::Color32::WHITE,
                        );
                    },
                );
                if cancel {
                    ctx.request_repaint();
                    return PendingPoll::Waiting;
                }
                self.pending_show = Some(pending);
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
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
                    next.audience_monitor = pending.audience_monitor;
                    next.preview_texture = pending.preview_texture.take();
                    next.preview_frame_logged = pending.preview_frame_logged;
                    next.queued_at = pending.queued_at;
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
            let adopt_ms = self.adopt_prepared_show(
                &request.title,
                ready.prepared,
                request.mode,
                from,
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
            audience_monitor: None,
            preview_texture: None,
            preview_frame_logged: false,
            preview_rx,
            queued_at: Instant::now(),
        })
    }
}
