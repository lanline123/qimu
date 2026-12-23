//! Slide thumbnails and PDF page rendering: the thumbnail
//! state types, the PdfCraft page renderer, and the App
//! thumbnail channel methods.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

pub(super) enum ThumbState {
    Loading,
    Ready(egui::TextureHandle),
    /// Carries when the fetch failed (audit2 E-M2): a failure is
    /// retried after a bounded delay instead of pinning the card
    /// to its placeholder for the rest of the session.
    Failed(std::time::Instant),
}

/// Both caches account for decoded pixels. A single high-resolution
/// stage image can be much larger than an entire screen of thumbnails.
pub(super) type StageSlides = TextureCache<{ 64 << 20 }, 12>;
const THUMB_ENTRIES: usize = 2048;
pub(super) type ThumbCache = TextureCache<{ 96 << 20 }, THUMB_ENTRIES>;

/// One landed render: (session generation at spawn, cache
/// key, decoded premultiplied RGBA or failure). The
/// generation rides the payload so a result still in
/// flight across a session clear is drained and dropped
/// instead of resurrecting the previous identity's
/// textures into the cleared cache.
pub(super) type TexResult = (u64, String, Option<(u32, u32, Vec<u8>)>);

/// Deliver one render result on its bounded channel.
/// The repaint request goes BEFORE the send: the channel
/// is bounded (backpressure for decoded pixels), so a
/// send can block the worker until the UI drains, and
/// the UI only drains on a frame — requesting the frame
/// after the send deadlocks the wakeup exactly when the
/// queue is full and the app is otherwise idle.
fn send_tex(
    tx: &std::sync::mpsc::SyncSender<TexResult>,
    ctx: &Option<egui::Context>,
    gen: u64,
    key: String,
    decoded: Option<(u32, u32, Vec<u8>)>,
) {
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
    let _ = tx.send((gen, key, decoded));
}

/// Bounded LRU over the in-memory thumbnail textures
/// (`App.thumbs`, render-fix 2026-12-03). The map used to
/// grow without bound for the whole session — every card
/// ever viewed kept its decoded texture resident — and was
/// only emptied wholesale on sign-out / library close. It
/// now budgets DECODED BYTES (a Ready texture's w × h × 4)
/// plus a hard entry ceiling, evicting least recently used
/// first on insert, with two protections ranked above
/// strict LRU (the fix's terms: reference safety first):
/// Loading entries — a render job in flight for the key —
/// are never evicted, and a Ready hit touches its key, so
/// a texture on screen (re-asked every frame it is drawn)
/// ages out last. A handle the UI already cloned for the
/// current frame stays valid regardless: egui textures are
/// reference-counted, so an eviction can cost a re-decode,
/// never a broken frame. `get` / `insert` / `retain` /
/// `clear` keep the HashMap signatures the call sites
/// already use.
pub(super) struct TextureCache<const BYTES: usize, const ENTRIES: usize> {
    /// (state, recency tick, frame last seen on screen).
    /// The seen frame is set by touch() only — a Ready hit
    /// while drawing — never by insert, so a just-landed
    /// prefetch is evictable while the set actually on
    /// screen is protected from trim/insert eviction.
    map: std::collections::HashMap<String, (ThumbState, u64, Option<u64>)>,
    /// Recency clock (perf P3,
    /// 2026-12-19): touch() runs on every Ready hit of
    /// every visible card every frame, and the queue form
    /// scanned + memmoved an order vec that grows to the
    /// 2048-entry ceiling over a session — the visible
    /// cards, touched last, sat at the far end of every
    /// scan. A tick stamp is one hash lookup; eviction
    /// scans for the smallest eligible tick only on an
    /// insert that breaks a budget.
    clock: u64,
    /// Sum of decoded bytes over the Ready entries.
    bytes: usize,
    /// Frame counter, advanced once per logic frame by
    /// trim_inactive_views; seen-frame protection is
    /// measured against it.
    frame: u64,
    /// Byte ceiling left by a trim (settled Home /
    /// minimized): inserts enforce it until it is lifted
    /// (leaving Home, input activity, session clear), so
    /// results landing after the trim cannot refill the
    /// cache past the trimmed budget. The bool is whether
    /// the seen-on-screen set stays protected under this
    /// ceiling — false for a minimized trim, where
    /// nothing is on screen.
    ceiling: Option<(usize, bool)>,
}

fn thumb_state_bytes(state: &ThumbState) -> usize {
    match state {
        ThumbState::Ready(t) => {
            let [w, h] = t.size();
            w.saturating_mul(h).saturating_mul(4)
        }
        _ => 0,
    }
}

impl<const BYTES: usize, const ENTRIES: usize> TextureCache<BYTES, ENTRIES> {
    pub(super) fn new() -> Self {
        Self {
            map: std::collections::HashMap::new(),
            clock: 0,
            bytes: 0,
            frame: 0,
            ceiling: None,
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<&ThumbState> {
        self.map.get(key).map(|(state, _, _)| state)
    }

    /// Mark `key` as most recently used and seen on screen
    /// this frame (Ready hits in thumb() / sub_thumb():
    /// the card being looked at must age out last, and a
    /// trim must not evict the visible set out from under
    /// the current screen).
    pub(super) fn touch(&mut self, key: &str) {
        self.clock += 1;
        if let Some((_, tick, seen)) = self.map.get_mut(key) {
            *tick = self.clock;
            *seen = Some(self.frame);
        }
    }

    /// Advance the frame counter (once per logic frame,
    /// from trim_inactive_views, which runs before the
    /// frame draws: entries touched while drawing the
    /// previous frame carry seen = frame - 1 here).
    pub(super) fn advance_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    pub(super) fn insert(&mut self, key: String, state: ThumbState) {
        let new_bytes = thumb_state_bytes(&state);
        self.clock += 1;
        let tick = self.clock;
        // A replacement keeps the old entry's seen frame:
        // a Loading row for a card on screen landing as
        // Ready is still that card.
        let seen = self.map.get(&key).and_then(|(_, _, seen)| *seen);
        if let Some((old, _, _)) = self.map.insert(key.clone(), (state, tick, seen)) {
            self.bytes -= thumb_state_bytes(&old);
        }
        self.bytes += new_bytes;
        let (budget, protect_seen) = match self.ceiling {
            Some((ceiling, protect_seen)) => (BYTES.min(ceiling), protect_seen),
            None => (BYTES, true),
        };
        self.evict(budget, Some(&key), protect_seen);
    }

    /// Trim to `budget` and leave it as the insert ceiling
    /// until lift_ceiling, so in-flight results landing
    /// afterwards cannot refill past it. `protect_seen`
    /// keeps the on-screen set (settled Home); a minimized
    /// trim passes false — nothing is on screen.
    pub(super) fn trim(&mut self, budget: usize, protect_seen: bool) {
        self.ceiling = Some((budget, protect_seen));
        self.evict(budget, None, protect_seen);
    }

    pub(super) fn lift_ceiling(&mut self) {
        self.ceiling = None;
    }

    /// Whether a landing of `bytes` may enter under the
    /// current ceiling. A single result larger than the
    /// whole ceiling (any stage render under a 0 ceiling)
    /// is refused at the drain: inserting it would keep
    /// it anyway under the just-inserted protection and
    /// silently undo the trim.
    pub(super) fn accepts_landing(&self, bytes: usize) -> bool {
        self.ceiling.is_none_or(|(ceiling, _)| bytes <= ceiling)
    }

    pub(super) fn remove(&mut self, key: &str) {
        if let Some((old, _, _)) = self.map.remove(key) {
            self.bytes -= thumb_state_bytes(&old);
        }
    }

    fn evict(&mut self, budget: usize, protect: Option<&str>, protect_seen: bool) {
        // Evict LRU-first until both budgets hold. The
        // just-inserted key, every Loading (in-flight)
        // entry and — when protect_seen — everything seen
        // on screen this or last frame are exempt; if
        // everything resident is exempt, the cache
        // overflows softly rather than dropping a render
        // someone is waiting for or a texture on screen.
        while self.bytes > budget || self.map.len() > ENTRIES {
            let frame = self.frame;
            let victim = self
                .map
                .iter()
                .filter(|(k, (state, _, seen))| {
                    Some(k.as_str()) != protect
                        && !matches!(state, ThumbState::Loading)
                        && !(protect_seen
                            && seen.is_some_and(|seen| seen.wrapping_add(1) >= frame))
                })
                .min_by_key(|(_, (_, tick, _))| *tick)
                .map(|(k, _)| k.clone());
            match victim {
                Some(v) => {
                    if let Some((old, _, _)) = self.map.remove(&v) {
                        self.bytes -= thumb_state_bytes(&old);
                    }
                    if ENTRIES == THUMB_ENTRIES {
                        THUMB_EVICTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                None => break,
            }
        }
    }

    pub(super) fn retain(
        &mut self,
        mut f: impl FnMut(&String, &mut ThumbState) -> bool,
    ) {
        self.map.retain(|k, (state, _, _)| f(k, state));
        self.bytes = self
            .map
            .values()
            .map(|(state, _, _)| thumb_state_bytes(state))
            .sum();
    }

    /// Session-reset wipe (sign-out / library close clears
    /// every cache): the deliberate empty-everything call,
    /// distinct from the per-insert LRU eviction above.
    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
        self.ceiling = None;
    }
}

/// Thumbnail pipeline counters (perf P3, 2026-12-19):
/// process totals the UI drain logs under QIMU_PERF_LOG
/// so a real-device run can read spawn / landing /
/// eviction / hit rates off client-perf.log instead of
/// guessing where a wall's time went. Relaxed atomics;
/// the hit counter is UI-thread only in practice.
pub(super) static THUMB_SPAWNS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(super) static THUMB_LAND_OK: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(super) static THUMB_LAND_FAIL: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(super) static THUMB_EVICTIONS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(super) static THUMB_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Premultiply unmultiplied RGBA in place on the worker
/// thread (perf P3, 2026-12-19): the UI drain used to run
/// `ColorImage::from_rgba_unmultiplied`, a per-pixel
/// conversion, over up to 8 landed thumbnails in one
/// frame (~0.5 Mpx each at 0.75 scale). The channel now
/// carries premultiplied pixels — the shape the stage
/// channel always had — and the UI side only copies them
/// into the texture. The conversion calls egui's own
/// `Color32::from_rgba_unmultiplied`, so the landed
/// pixels are bit-identical to the UI-side conversion;
/// fully opaque pixels (every slide render) are already
/// premultiplied and skip the call.
fn premultiply_rgba(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        if px[3] != 255 {
            let c = egui::Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]);
            px[0] = c.r();
            px[1] = c.g();
            px[2] = c.b();
            px[3] = c.a();
        }
    }
}

/// Decode a rendered thumbnail PNG to premultiplied RGBA
/// on the worker thread (perf line P2): the decode used to
/// run on the UI thread when the result landed, so a burst
/// of finished thumbnails cost one frame a whole batch of
/// PNG decodes. The thumb channel now carries the same
/// decoded payload shape the stage channel always had,
/// and the UI side only uploads the texture. A decode
/// failure reports None, which the receiver lands as the
/// usual bounded-retry Failed.
fn decode_png_rgba(bytes: Vec<u8>) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(&bytes).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut raw = rgba.into_raw();
    premultiply_rgba(&mut raw);
    Some((w, h, raw))
}

/// One bounded worker pool for every thumbnail / stage /
/// submission-preview render job (perf line P2). The three
/// request sites used to spawn a fresh OS thread per request
/// with no concurrency bound, and each render can itself fan
/// out to up to 8 rayon threads inside qimu-render — a wall
/// of cards could stack dozens of threads competing for the
/// same cores. Jobs now queue on one channel drained by
/// RENDER_WORKERS long-lived threads: at most that many
/// renders run at once and queued requests wait their turn
/// instead of each occupying a new thread.
type RenderJob = Box<dyn FnOnce() + Send + 'static>;

/// Concurrent render jobs (worker threads). Four leaves
/// headroom for the UI thread and the renderer's own inner
/// parallelism on modest machines while still filling a
/// wall of thumbnails promptly.
const RENDER_WORKERS: usize = 4;

fn render_pool() -> &'static std::sync::mpsc::Sender<RenderJob> {
    static POOL: std::sync::OnceLock<std::sync::mpsc::Sender<RenderJob>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<RenderJob>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..RENDER_WORKERS {
            let rx = rx.clone();
            std::thread::spawn(move || loop {
                let job = {
                    // Poison recovery, not worker death: a
                    // panicked job must never permanently
                    // shrink the pool (spawn_render already
                    // catch_unwinds jobs; this covers the
                    // lock itself).
                    let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv()
                };
                match job {
                    Ok(job) => job(),
                    Err(_) => break,
                }
            });
        }
        tx
    })
}

/// Supersede tokens for queued render jobs: each request for
/// a key registers a fresh token, and a job that reaches the
/// front of the queue with a token no longer registered for
/// its key was superseded while it waited (the entry failed
/// and was re-requested, or its cache row was evicted and
/// re-requested) — it drops without rendering, so the pool
/// never spends its bounded slots on results nobody is
/// waiting for anymore.
fn render_tokens(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, u64>> {
    static TOKENS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, u64>>,
    > = std::sync::OnceLock::new();
    TOKENS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn render_token_register(key: &str) -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let token = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // Poison recovery throughout: a poisoned token map
    // read as "not live" would drop every queued job
    // without a result and pin its entry at Loading.
    let mut m = render_tokens().lock().unwrap_or_else(|e| e.into_inner());
    m.insert(key.to_string(), token);
    token
}

fn render_token_live(key: &str, token: u64) -> bool {
    let m = render_tokens().lock().unwrap_or_else(|e| e.into_inner());
    m.get(key) == Some(&token)
}

fn render_token_clear(key: &str, token: u64) {
    let mut m = render_tokens().lock().unwrap_or_else(|e| e.into_inner());
    if m.get(key) == Some(&token) {
        m.remove(key);
    }
}

/// Enqueue one render job on the shared pool, superseding
/// any still-queued job for the same key. The job runs
/// under catch_unwind: a panic anywhere in it (the
/// decode/send tail outside each site's own catch, the
/// sub_thumb site that had none) must neither kill the
/// pool worker nor pin the entry at Loading — `on_panic`
/// delivers the ordinary failure shape (key, None) the
/// bounded retry already handles, and the token is
/// cleared either way. Boundary: if on_panic itself
/// panics (its send only fails silently on a closed
/// channel; the repaint request is the only other call)
/// the entry stays Loading until evicted/re-requested,
/// but the worker still survives.
fn spawn_render<F: FnOnce() + Send + 'static, G: FnOnce() + Send + 'static>(
    key: &str,
    job: F,
    on_panic: G,
) {
    THUMB_SPAWNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let token = render_token_register(key);
    let key = key.to_string();
    let _ = render_pool().send(Box::new(move || {
        if render_token_live(&key, token) {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(on_panic));
            }
        }
        render_token_clear(&key, token);
    }));
}

/// One rendered PDF page (PdfCraft / hayro raster), ready to upload as a
/// texture. `rgba` is unpremultiplied RGBA8 (full pages clear to white, so
/// hayro's premultiplied output is identical in practice).
pub(super) struct PdfImg {
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) rgba: Vec<u8>,
    pub(super) pages: usize,
}

/// In-client PDF attachment preview state. The downloaded bytes are kept so
/// page flips re-render locally without another download.
pub(super) struct PdfView {
    pub(super) att_id: String,
    pub(super) filename: String,
    pub(super) bytes: Option<std::sync::Arc<Vec<u8>>>,
    pub(super) page: usize,
    pub(super) pages: usize,
    pub(super) tex: Option<egui::TextureHandle>,
    pub(super) note: String,
    /// Generation of the latest render request (audit M3): a
    /// result arriving with an older generation is a page the
    /// user has already flipped away from.
    pub(super) seq: u64,
}

/// Render one page of a PDF with PdfCraft's rasterizer (off the UI thread).
pub(super) fn render_pdf_page(bytes: &std::sync::Arc<Vec<u8>>, page: usize) -> Result<PdfImg, String> {
    let mut renderer = pdfcraft_render::PageRenderer::new(
        bytes.clone(),
        pdfcraft_render::RenderConfig::default().on_screen(),
    );
    let pages = renderer.page_count();
    if pages == 0 {
        return Err("PDF 没有可渲染的页面".into());
    }
    let out = renderer.render(pdfcraft_render::RenderRequest {
        page: page.min(pages - 1),
        kind: pdfcraft_render::RequestKind::Pixels,
        tile: None,
        scale: 1.6,
        tag: 0,
        preview: false,
    });
    if let Some(e) = out.error {
        return Err(e);
    }
    let words = out.rgba.into_words();
    let mut rgba = Vec::with_capacity(words.len() * 4);
    for w in &words {
        rgba.extend_from_slice(&w.to_le_bytes());
    }
    Ok(PdfImg {
        w: out.width as usize,
        h: out.height as usize,
        rgba,
        pages,
    })
}

/// The slide aspect (width / height) the stage surfaces
/// fit by: the site-wide 16:9 (the standing caliber —
/// slides are drawn at their real aspect when known and
/// 16:9 is the default when not, user ruling 2026-11-24).
/// Neither stage surface's state carries a per-deck
/// aspect today, so both pass this; stage_fit itself is
/// aspect-generic, and stage_ui letterboxes the rendered
/// page at its true aspect inside the fitted rect, so a
/// non-16:9 page is never stretched either way.
pub(super) const STAGE_ASPECT: f32 = 16.0 / 9.0;

/// The stage fit rule, shared by the two large
/// single-page surfaces (the showroom normal view #216
/// and the unit view — one implementation, called by
/// both; the formula used to live as two verbatim
/// copies). Height-driven (user ruling 2026-12-01, the
/// height-driven plan): the page fills the stage
/// height `avail_h`, its width following from the slide
/// aspect; only when
/// that width exceeds the available width does the fit
/// fall back to width-driven, shrinking the height by
/// the same aspect. The result never exceeds the box
/// and never deforms the page; in the width-driven case
/// the leftover height is the caller's to center. (The
/// old formula's `img_h.max(240.0)` width floor is gone
/// with the ×0.8 cap it belonged to: under a
/// height-driven fit it would push the page taller than
/// the stage. Render resolution is floored separately,
/// in stage_ui's target_px.)
pub(super) fn stage_fit(avail_w: f32, avail_h: f32, aspect: f32) -> egui::Vec2 {
    let aspect = if aspect > 0.0 { aspect } else { STAGE_ASPECT };
    let avail_w = avail_w.max(0.0);
    let avail_h = avail_h.max(0.0);
    let w = avail_h * aspect;
    if w <= avail_w {
        egui::vec2(w, avail_h)
    } else {
        egui::vec2(avail_w, avail_w / aspect)
    }
}

impl App {
    /// Real slide thumbnail, resolved on a background thread: a
    /// version that lives in the local library is rendered
    /// in-process (transplant T0, local_render) and served from the
    /// shared deckcraft-v2 cache. A version the library does not
    /// hold paints nothing here — org content not yet landed is
    /// served by `presentation_thumb` (the canonical channel),
    /// never by the retired legacy version-thumb route.
    pub(super) fn thumb(&mut self, version_id: &str, page: usize) -> Option<egui::TextureHandle> {
        self.thumb_lang(version_id, page, None)
    }

    /// thumb with the canonical language group named (the
    /// #105 rail's other-language module cards): the cache
    /// key carries the language, and the local leg resolves
    /// the page inside that group through the canonical
    /// thumbnail channel — never the preference group's
    /// page at the same slot, and never the server's legacy
    /// thumb route, which cannot name a group. None follows
    /// the global content-language preference, and the key
    /// carries that preference too (thumb-lang fix
    /// 2026-12-13): the bare `{version_id}:{page}` key let a
    /// slot cached under the old preference answer after a
    /// language switch, so #31 painted the old group's
    /// page 0 beside the new group's page 1 and version
    /// covers never moved. The preference snapshot taken
    /// here is also what the render job resolves under, so
    /// an in-flight render lands under the key its pixels
    /// were resolved for, never the switched-to language's.
    pub(super) fn thumb_lang(
        &mut self,
        version_id: &str,
        page: usize,
        lang: Option<&str>,
    ) -> Option<egui::TextureHandle> {
        if version_id.is_empty() {
            return None;
        }
        let lang = match lang {
            Some(lang) => lang.to_string(),
            None => self.pref_lang(),
        };
        let key = format!("{version_id}:{lang}:{page}");
        match self.thumbs.get(&key) {
            Some(ThumbState::Ready(t)) => {
                let t = t.clone();
                THUMB_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                // LRU recency (render-fix 2026-12-03): a card
                // on screen re-asks every frame, so touching
                // keeps the visible set resident longest.
                self.thumbs.touch(&key);
                Some(t)
            }
            Some(ThumbState::Loading) => None,
            Some(ThumbState::Failed(at))
                if at.elapsed() < std::time::Duration::from_secs(30) =>
            {
                None
            }
            _ => {
                self.thumbs.insert(key.clone(), ThumbState::Loading);
                let tx = self.thumb_tx.clone();
                // Transplant T0: the in-process render is the
                // only leg — a version that is not local (org
                // content not yet landed) resolves through
                // `presentation_thumb`, never a server fetch
                // of the legacy version thumb.
                let local = self.local.clone();
                let version_id = version_id.to_string();
                let job_key = key.clone();
                let gen = self.session_gen;
                let ctx = self.egui_ctx.clone();
                let on_panic = {
                    let (tx, ctx, key) = (tx.clone(), ctx.clone(), key.clone());
                    move || send_tex(&tx, &ctx, gen, key, None)
                };
                spawn_render(&job_key, move || {
                    // Audit2 E-M2: the whole fetch runs under
                    // catch_unwind — a panic in here (a poisoned
                    // store lock inside the render path, a renderer
                    // edge) used to kill the worker silently and
                    // pin the card at Loading forever. A panic now
                    // reports as an ordinary failure, which the
                    // bounded retry in thumb() re-attempts.
                    let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || -> Option<Vec<u8>> {
                            if let Some(local) = &local {
                                // Resolve under the language the
                                // key names (the caller's group,
                                // or the preference snapshot) —
                                // module_version_page walks the
                                // unified fallback chain from it,
                                // the same resolution the standing
                                // thumb's None leg ran, but pinned
                                // to spawn time so a mid-flight
                                // preference switch cannot land
                                // new-language pixels under the
                                // old key. An empty snapshot
                                // (no preference known yet) keeps
                                // the store's own preference read.
                                let lang = (!lang.is_empty()).then_some(lang.as_str());
                                if let Some(bytes) = local_render::module_page_thumb(
                                    local,
                                    &version_id,
                                    page,
                                    lang,
                                ) {
                                    return Some(bytes);
                                }
                            }
                            None
                        },
                    ));
                    // Perf P2: decode on this worker thread —
                    // the channel carries decoded RGBA now, so
                    // the UI thread only uploads the texture.
                    // A decode failure lands as None, the same
                    // failure shape the receiver's bounded
                    // retry already handles.
                    let decoded = work.unwrap_or(None).and_then(decode_png_rgba);
                    send_tex(&tx, &ctx, gen, key, decoded);
                }, on_panic);
                None
            }
        }
    }

    /// A product cover image's texture (product cover
    /// image, user ruling 2026-12-13): cover_ref
    /// `img:<blob_hash>` names a local image file in the
    /// blob store, decoded off the UI thread through the
    /// same cache + channel as slide thumbnails — the key
    /// carries the content hash, so a replaced image is a
    /// new key and the old texture ages out by LRU. The
    /// decode downscales to at most 960px on the long
    /// side (cover slots never paint larger); an image
    /// whose header claims an absurd pixel count fails
    /// into the bounded-retry Failed shape instead of
    /// decoding. No language rides the key: a product
    /// image does not follow the content-language
    /// preference.
    pub(super) fn product_image_thumb(
        &mut self,
        hash: &str,
    ) -> Option<egui::TextureHandle> {
        if hash.is_empty() {
            return None;
        }
        let key = format!("pdimg:{hash}");
        match self.thumbs.get(&key) {
            Some(ThumbState::Ready(t)) => {
                let t = t.clone();
                self.thumbs.touch(&key);
                Some(t)
            }
            Some(ThumbState::Loading) => None,
            Some(ThumbState::Failed(at))
                if at.elapsed() < std::time::Duration::from_secs(30) =>
            {
                None
            }
            _ => {
                self.thumbs.insert(key.clone(), ThumbState::Loading);
                let tx = self.thumb_tx.clone();
                let local = self.local.clone();
                let hash = hash.to_string();
                let job_key = key.clone();
                let gen = self.session_gen;
                let ctx = self.egui_ctx.clone();
                let on_panic = {
                    let (tx, ctx, key) = (tx.clone(), ctx.clone(), key.clone());
                    move || send_tex(&tx, &ctx, gen, key, None)
                };
                spawn_render(&job_key, move || {
                    let work = std::panic::catch_unwind(
                        std::panic::AssertUnwindSafe(
                            || -> Option<(u32, u32, Vec<u8>)> {
                                let local = local.as_ref()?;
                                let bytes = local.file_get(&hash).ok()?;
                                let reader = image::ImageReader::new(
                                    std::io::Cursor::new(&bytes),
                                )
                                .with_guessed_format()
                                .ok()?;
                                let (w, h) = reader.into_dimensions().ok()?;
                                if (w as u64) * (h as u64) > 100_000_000 {
                                    return None;
                                }
                                let img = image::load_from_memory(&bytes).ok()?;
                                let img = img.thumbnail(960, 960);
                                let rgba = img.into_rgba8();
                                let (w, h) = rgba.dimensions();
                                // Same premultiplied channel
                                // shape as decode_png_rgba
                                // (perf P3): a cover image may
                                // carry real alpha, so the
                                // conversion runs here, not
                                // on the UI drain.
                                let mut raw = rgba.into_raw();
                                premultiply_rgba(&mut raw);
                                Some((w, h, raw))
                            },
                        ),
                    );
                    let decoded = work.unwrap_or(None);
                    send_tex(&tx, &ctx, gen, key, decoded);
                }, on_panic);
                None
            }
        }
    }

    /// One page of a canonical presentation as a thumbnail,
    /// resolved on a background thread (line WU): the
    /// presentation channel's server thumb — the item is
    /// addressed by its showroom id and `page` indexes the
    /// presentation's flattened page sequence, so the cover
    /// is page 0. Unlike `thumb`, there is no in-process leg:
    /// a presentation's anchor lives in the organization's
    /// store (a pending or published item is not local
    /// stock), and the server resolves it through the same
    /// unified chain the detail door serves, gated by the
    /// channel's read gate. The texture cache and the
    /// bounded-retry failure shape are `thumb`'s own.
    pub(super) fn presentation_thumb(
        &mut self,
        item_id: &str,
        page: usize,
        lang: &str,
    ) -> Option<egui::TextureHandle> {
        if item_id.is_empty() {
            return None;
        }
        // Zero-access gate (Q2 audit 2026-12-19): this is
        // a server fetch driven by painting a card — the
        // org-floor cards that survive a failed startup
        // validation would otherwise knock (and re-knock
        // on the 30 s retry) while not logged in. No live
        // named session, no fetch, and no
        // Loading entry either, so the first paint after
        // login fetches at once.
        if !self.org_attached() {
            return None;
        }
        // The language rides the key: the same flattened
        // slot paints a different page under a deck's
        // language switch than under the preference.
        let key = format!("presentation:{item_id}:{lang}:{page}");
        match self.thumbs.get(&key) {
            Some(ThumbState::Ready(t)) => {
                let t = t.clone();
                self.thumbs.touch(&key);
                Some(t)
            }
            Some(ThumbState::Loading) => None,
            Some(ThumbState::Failed(at))
                if at.elapsed() < std::time::Duration::from_secs(30) =>
            {
                None
            }
            _ => {
                self.thumbs.insert(key.clone(), ThumbState::Loading);
                let (server, token, tx) = (
                    self.server.clone(),
                    self.token.clone(),
                    self.thumb_tx.clone(),
                );
                let url = format!(
                    "{server}{}",
                    crate::canon_present::presentation_thumb_path(item_id, page, lang)
                );
                let job_key = key.clone();
                let gen = self.session_gen;
                let ctx = self.egui_ctx.clone();
                let on_panic = {
                    let (tx, ctx, key) = (tx.clone(), ctx.clone(), key.clone());
                    move || send_tex(&tx, &ctx, gen, key, None)
                };
                spawn_render(&job_key, move || {
                    // Any failure — transport, business error,
                    // undecodable payload — reports an empty
                    // result, the failure shape the receiver's
                    // bounded retry already handles (thumb's
                    // own posture).
                    let work = std::panic::catch_unwind(
                        std::panic::AssertUnwindSafe(|| -> Option<Vec<u8>> {
                            let mut req = thumb_agent().get(&url);
                            if let Some(t) = &token {
                                req =
                                    req.set("Authorization", &format!("Bearer {t}"));
                            }
                            req.call()
                                .ok()
                                .and_then(|r| r.into_json::<Value>().ok())
                                .and_then(|v| {
                                    v.get("image_base64")
                                        .and_then(|x| x.as_str())
                                        .map(str::to_string)
                                })
                                .and_then(|s| b64d(&s).ok())
                        }),
                    );
                    let decoded = work.unwrap_or(None).and_then(decode_png_rgba);
                    send_tex(&tx, &ctx, gen, key, decoded);
                }, on_panic);
                None
            }
        }
    }

    /// The stage key's content-hash segment, memoized
    /// against the local library's change stamp (perf P3,
    /// 2026-12-19). stage_slide_lang runs every frame a
    /// stage surface is drawn (the normal view, the light
    /// stage, its neighbour prefetches), and resolving the
    /// hash used to walk `module_version_page` on the UI
    /// thread each time: the store lock plus three queries,
    /// one of them listing every page of the version's
    /// language group. The stamp is the wall list caches'
    /// own invalidation key (perf batch 2026-12-12) — it
    /// moves on any write through this connection and on
    /// any other client's commit — so a memo hit proves
    /// the hash is still the one a fresh resolution would
    /// return, language fallback included (a preference
    /// write is a write). A moved stamp re-resolves once;
    /// unchanged content re-derives the same hash, hence
    /// the same stage key and a Ready hit, never a flash.
    /// No stamp (no library, or the store lock contended
    /// this instant) resolves directly, exactly as before.
    fn stage_content_hash(
        &mut self,
        version_id: &str,
        page: usize,
        lang: Option<&str>,
    ) -> Option<String> {
        let resolve = |app: &Self| {
            app.local
                .as_ref()
                .and_then(|l| l.version_fragment_hash(version_id, page, lang))
                .filter(|h| !h.is_empty())
        };
        let Some(stamp) = self.local_change_stamp() else {
            return resolve(self);
        };
        if self.stage_hash_memo_stamp != Some(stamp) {
            self.stage_hash_memo.clear();
            self.stage_hash_memo_stamp = Some(stamp);
        }
        let memo_key = format!("{version_id}\u{1}{}\u{1}{page}", lang.unwrap_or(""));
        if let Some(hit) = self.stage_hash_memo.get(&memo_key) {
            return hit.clone();
        }
        let hash = resolve(self);
        // Bound the memo inside one stamp epoch: a long
        // flip through thousands of pages must not pin one
        // row per page (the stage cache itself caps at 48).
        if self.stage_hash_memo.len() >= 512 {
            self.stage_hash_memo.clear();
        }
        self.stage_hash_memo.insert(memo_key, hash.clone());
        hash
    }

    /// Full-resolution real slide stage texture for #406 (never reuses
    /// the 0.75x thumbnail cache). Renders directly from the PPTX package
    /// in a background worker at `target_px_w` (bucketed to 256px steps).
    pub(super) fn stage_slide(
        &mut self,
        version_id: &str,
        page: usize,
        target_px_w: u32,
    ) -> ThumbState {
        self.stage_slide_lang(version_id, page, target_px_w, None)
    }

    /// stage_slide with the canonical language group named
    /// (the #105 rail's group switch): the cache key
    /// carries the language and the local leg renders that
    /// group's page. The local render is the only leg —
    /// the retired bundle/server fragment fallbacks are
    /// gone, so a version the library does not hold stages
    /// nothing. None follows the global content-language
    /// preference, snapshotted here exactly as thumb_lang
    /// does (lang-residual line 2026-12-14): the bare
    /// None leg used to resolve through the LOCAL store's
    /// language, which lags the preference while logged
    /// in (the preference lives on the org store), so the
    /// normal view's stage painted the old group's page —
    /// or blank past its end — beside a rail already on
    /// the new group. An empty preference snapshot keeps
    /// the store's own read.
    pub(super) fn stage_slide_lang(
        &mut self,
        version_id: &str,
        page: usize,
        target_px_w: u32,
        lang: Option<&str>,
    ) -> ThumbState {
        if version_id.is_empty() {
            return ThumbState::Failed(std::time::Instant::now());
        }
        let pref_snapshot;
        let lang = match lang {
            Some(lang) => Some(lang),
            None => {
                pref_snapshot = self.pref_lang();
                (!pref_snapshot.is_empty()).then_some(pref_snapshot.as_str())
            }
        };
        let bucket_px = (target_px_w.div_ceil(256) * 256).clamp(1280, 2560);
        // Content-version segment (render-fix 2026-12-03):
        // for a version in the local library the key carries
        // the page's content hash, so a lookup can only
        // ever hit pixels of the exact content it asked for.
        // An overwrite save keeps the version id but lands a
        // new fragment under a new hash — post-save lookups
        // compute keys no pre-save render can collide with,
        // landed or still in flight, which also closes the
        // old residual window: a pre-save render still in
        // flight at save time used to land after the
        // post-save purge and refill its slot with stale
        // pixels; it now lands under the old content's key,
        // a slot no lookup will ever compute again (the LRU
        // ages it out). The purge in full_editor stays — its
        // `stage:{vid}:` prefix still matches — as a second
        // belt. Versions not in the local library keep the
        // bare key, exactly as before.
        let key = match self.stage_content_hash(version_id, page, lang) {
            Some(h) => match lang {
                Some(lang) => format!("stage:{version_id}:{h}:{lang}:{page}:{bucket_px}"),
                None => format!("stage:{version_id}:{h}:{page}:{bucket_px}"),
            },
            None => match lang {
                Some(lang) => format!("stage:{version_id}:{lang}:{page}:{bucket_px}"),
                None => format!("stage:{version_id}:{page}:{bucket_px}"),
            },
        };
        match self.stage_slides.get(&key) {
            Some(ThumbState::Ready(t)) => {
                let t = t.clone();
                // LRU recency (perf P2): the page on screen
                // ages out of the stage cache last.
                self.stage_slides.touch(&key);
                ThumbState::Ready(t)
            }
            Some(ThumbState::Loading) => ThumbState::Loading,
            Some(ThumbState::Failed(at)) if at.elapsed() < std::time::Duration::from_secs(30) => {
                ThumbState::Failed(*at)
            }
            _ => {
                self.stage_slides.insert(key.clone(), ThumbState::Loading);
                let tx = self.stage_tx.clone();
                let local = self.local.clone();
                let version_id = version_id.to_string();
                let lang = lang.map(str::to_string);
                let ctx = self.egui_ctx.clone();
                let job_key = key.clone();
                let gen = self.session_gen;
                let on_panic = {
                    let (tx, ctx, key) = (tx.clone(), ctx.clone(), key.clone());
                    move || send_tex(&tx, &ctx, gen, key, None)
                };
                spawn_render(&job_key, move || {
                    let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || -> Option<(u32, u32, Vec<u8>)> {
                            if let Some(local) = &local {
                                if let Some(img) = local_render::local_stage_image_lang(
                                    local,
                                    &version_id,
                                    page,
                                    bucket_px,
                                    lang.as_deref(),
                                ) {
                                    return Some(img);
                                }
                            }
                            None
                        },
                    ));
                    send_tex(&tx, &ctx, gen, key, work.unwrap_or(None));
                }, on_panic);
                ThumbState::Loading
            }
        }
    }

    pub(super) fn thumb_ui(&mut self, ui: &mut egui::Ui, version_id: &str, page: usize, width: f32) {
        self.thumb_ui_lang(ui, version_id, page, width, None)
    }

    /// thumb_ui in a named language group (the page
    /// table's own group, ShowroomPage.lang): the notes
    /// rows paint the group their slot addresses, never
    /// the preference's same-numbered slot.
    pub(super) fn thumb_ui_lang(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        lang: Option<&str>,
    ) {
        let h = width * 9.0 / 16.0;
        if let Some(tex) = self.thumb_lang(version_id, page, lang) {
            ui.image((tex.id(), egui::vec2(width, h)));
        } else {
            ui.allocate_ui(egui::vec2(width, h), |ui| {
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(width, h));
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(tr("第 {n} 页"), &[("n", &(page + 1).to_string())]))
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        });
                    });
            });
        }
    }

    /// Full-resolution stage image for the large
    /// single-page surfaces (the showroom normal view's
    /// stage, the single-page preview): the #406 rule — a
    /// large view renders through stage_slide (bucketed to
    /// [1280, 2560] px from the package), never the 0.75x
    /// thumbnail cache thumb_ui serves (user report
    /// 2026-11-30: the normal view's large image was the
    /// thumbnail, upscaled). While the stage render is in
    /// flight — or if it fails — the thumbnail stands in,
    /// so the surface is never blank; the full render
    /// replaces it the frame it lands. Allocates exactly
    /// `size` (the caller's stage_fit result); the page is
    /// letterboxed into that rect at its own aspect, so
    /// callers overlaying an interact on the stage rect
    /// are unaffected and the page is never stretched.
    pub(super) fn stage_ui(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        size: egui::Vec2,
    ) {
        self.stage_ui_lang(ui, version_id, page, size, None)
    }

    /// stage_ui in a named language group (the page
    /// table's own group): stage and its thumbnail
    /// stand-in both resolve there.
    pub(super) fn stage_ui_lang(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        size: egui::Vec2,
        lang: Option<&str>,
    ) {
        let target_px =
            (size.x * ui.ctx().pixels_per_point()).round().max(1280.0) as u32;
        match self.stage_slide_lang(version_id, page, target_px, lang) {
            ThumbState::Ready(tex) => {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let ts = tex.size_vec2();
                let draw_rect = if ts.x > 0.0 && ts.y > 0.0 {
                    let scale = (rect.width() / ts.x).min(rect.height() / ts.y);
                    egui::Rect::from_center_size(rect.center(), ts * scale)
                } else {
                    rect
                };
                ui.painter().image(
                    tex.id(),
                    draw_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            _ => {
                // The thumbnail stands in, letterboxed into
                // the same fitted rect: thumb_ui's fixed
                // 16:9 allocation would hand back a
                // different rect whenever the fit's aspect
                // is not 16:9, and its stretch-to-fill
                // would deform a non-16:9 page.
                if let Some(tex) = self.thumb_lang(version_id, page, lang) {
                    let (rect, _) =
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    let ts = tex.size_vec2();
                    let draw_rect = if ts.x > 0.0 && ts.y > 0.0 {
                        let scale = (rect.width() / ts.x).min(rect.height() / ts.y);
                        egui::Rect::from_center_size(rect.center(), ts * scale)
                    } else {
                        rect
                    };
                    ui.painter().image(
                        tex.id(),
                        draw_rect,
                        egui::Rect::from_min_max(
                            egui::pos2(0.0, 0.0),
                            egui::pos2(1.0, 1.0),
                        ),
                        egui::Color32::WHITE,
                    );
                } else {
                    ui.allocate_ui(size, |ui| {
                        egui::Frame::NONE
                            .fill(palette_color(HOVER_BG))
                            .show(ui, |ui| {
                                ui.set_min_size(size);
                                ui.centered_and_justified(|ui| {
                                    ui.label(
                                        egui::RichText::new(craft_i18n::fmt(
                                            tr("第 {n} 页"),
                                            &[("n", &(page + 1).to_string())],
                                        ))
                                        .color(palette_color(TEXT_WEAK)),
                                    );
                                });
                            });
                    });
                }
            }
        }
    }

    /// Thumbnail for one page of a staged submission fragment
    /// (F1 review preview): the same worker/channel machinery as
    /// `thumb`, keyed by fragment hash; the worker fetches the
    /// fragment bytes from the submission's own staging zone
    /// (GET /v1/submissions/:id/files/:hash) and renders them
    /// in-process, so the preview shows the package's pages —
    /// never a library version's. Once the submission is decided
    /// its staging is cleared (F5) and pages simply stay
    /// unrendered.
    pub(super) fn sub_thumb(
        &mut self,
        sub_id: &str,
        hash: &str,
        page: usize,
    ) -> Option<egui::TextureHandle> {
        if hash.is_empty() {
            return None;
        }
        // Zero-access gate, same seat as presentation_thumb.
        if !self.org_attached() {
            return None;
        }
        let key = format!("sub:{hash}:{page}");
        match self.thumbs.get(&key) {
            Some(ThumbState::Ready(t)) => {
                let t = t.clone();
                // LRU recency, same rule as thumb().
                self.thumbs.touch(&key);
                Some(t)
            }
            Some(_) => None,
            None => {
                self.thumbs.insert(key.clone(), ThumbState::Loading);
                let (server, token, tx) = (
                    self.server.clone(),
                    self.token.clone(),
                    self.thumb_tx.clone(),
                );
                let url = format!("{server}/v1/submissions/{sub_id}/files/{hash}");
                let dir = cache_dir()
                    .join("subprev")
                    .join(hash.chars().take(16).collect::<String>());
                let job_key = key.clone();
                let gen = self.session_gen;
                let ctx = self.egui_ctx.clone();
                let on_panic = {
                    let (tx, ctx, key) = (tx.clone(), ctx.clone(), key.clone());
                    move || send_tex(&tx, &ctx, gen, key, None)
                };
                spawn_render(&job_key, move || {
                    let mut req = ureq::get(&url);
                    if let Some(t) = &token {
                        req = req.set("Authorization", &format!("Bearer {t}"));
                    }
                    let out = req
                        .call()
                        .ok()
                        .and_then(|r| r.into_json::<Value>().ok())
                        .and_then(|v| {
                            v.get("data_base64")
                                .and_then(|x| x.as_str())
                                .map(str::to_string)
                        })
                        .and_then(|b64| b64d(&b64).ok())
                        .and_then(|frag| local_render::cached_thumb(&frag, &dir, page))
                        // Perf P2: same decode-on-worker rule
                        // as `thumb` — the channel carries
                        // decoded RGBA, never PNG bytes.
                        .and_then(decode_png_rgba);
                    send_tex(&tx, &ctx, gen, key, out);
                }, on_panic);
                None
            }
        }
    }

    pub(super) fn sub_thumb_ui(
        &mut self,
        ui: &mut egui::Ui,
        sub_id: &str,
        hash: &str,
        page: usize,
        width: f32,
    ) {
        let h = width * 9.0 / 16.0;
        if let Some(tex) = self.sub_thumb(sub_id, hash, page) {
            ui.image((tex.id(), egui::vec2(width, h)));
        } else {
            ui.allocate_ui(egui::vec2(width, h), |ui| {
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(width, h));
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(tr("第 {n} 页"), &[("n", &(page + 1).to_string())]))
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        });
                    });
            });
        }
    }

    pub(super) fn thumb_response(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        current: bool,
    ) -> egui::Response {
        self.thumb_response_impl(
            ui,
            version_id,
            page,
            width,
            current,
            false,
            None,
            true,
            false,
            None,
            None,
        )
    }

    /// thumb_response with a missing-counterpart alert frame
    /// (user order 2026-12-03, the deck-wall twin of the
    /// #20.1.1 entry-card rule): under a whole-deck language
    /// switch, a page that stayed in its original language
    /// because no usable counterpart exists wears the 缺译
    /// orange (CHIP_ORANGE_FG) as its tile frame, so the
    /// missing page reads at card level and not only in the
    /// caption row's chip. The alert stroke is the current
    /// stroke's twin — same 1.5 width, same seat — and
    /// selection still outranks it: a selected tile keeps
    /// the ACCENT frame, and the orange returns when the
    /// selection moves on. Sole caller: the deck detail
    /// page wall via showroom_page_thumbnail.
    pub(super) fn thumb_response_alert(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        current: bool,
        alert: bool,
        presentation: Option<(&str, usize, &str)>,
        lang: Option<&str>,
    ) -> egui::Response {
        self.thumb_response_impl(
            ui,
            version_id,
            page,
            width,
            current,
            false,
            None,
            true,
            alert,
            presentation,
            lang,
        )
    }

    /// thumb_response with the slide-art placeholder (visual
    /// pass 2026-11-26, T2): while a page has no rendered
    /// thumbnail yet, the prototype never shows a bare flat
    /// block — its thumbs ARE slide art (kicker + title over a
    /// tinted ground, the form `slide_cover` already paints
    /// for card covers). #101's wall / history / kid-cover
    /// call sites (via thumb_response_art_framed) pass the
    /// page's kicker and title; every
    /// other caller keeps the plain fill through
    /// thumb_response. Every art call site sits flush at the
    /// top of a radius-6 / 1.5-stroke frame (the #101 thumb
    /// frames, the #406 binding-picker cards), so the art
    /// variant always paints its image and ground on the
    /// frame's inner arc (flush_top).
    pub(super) fn thumb_response_art(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        current: bool,
        eyebrow: &str,
        title: &str,
    ) -> egui::Response {
        self.thumb_response_impl(
            ui,
            version_id,
            page,
            width,
            current,
            true,
            Some((eyebrow, title)),
            true,
            false,
            None,
            None,
        )
    }

    /// thumb_response_art for tiles that sit inside a 1.5-stroke
    /// frame which already owns the border in every state — the
    /// #101 detail page wall and the kid covers: their frames
    /// rest LINE_34 and turn ACCENT when selected. (The native
    /// thumbnails faces — the 100 slot wall and 31.2 — left
    /// this framed form in the 2026-12-04 convergence: they
    /// draw the deck page wall's bare tile instead, see
    /// page_tile_captioned in showroom.rs.) The impl's hover-only stroke is an extra
    /// border that pops in around the thumbnail on hover, which
    /// the user ruled unwanted on #101 (report 2026-11-30), so
    /// this variant passes outline=false. Every call site passed
    /// current=false anyway, so the only stroke dropped is the
    /// hover one; flush-top art painting is unchanged.
    pub(super) fn thumb_response_art_framed(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        eyebrow: &str,
        title: &str,
    ) -> egui::Response {
        self.thumb_response_impl(
            ui,
            version_id,
            page,
            width,
            false,
            true,
            Some((eyebrow, title)),
            false,
            false,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn thumb_response_impl(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        page: usize,
        width: f32,
        current: bool,
        flush_top: bool,
        art: Option<(&str, &str)>,
        outline: bool,
        alert: bool,
        presentation: Option<(&str, usize, &str)>,
        lang: Option<&str>,
    ) -> egui::Response {
        // Every tile allocates the full 16:9 height. (The
        // shorter fit-box variant the native 100 wall used
        // until 2026-12-04 is retired: the user ruled the
        // deck detail page wall's full-height tile THE
        // standard and all thumbnails faces converge on it,
        // so no caller shortens the box any more.)
        let h = width * 9.0 / 16.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        // Bare tiles (outline && !flush_top): the painted image
        // leaves the outer 1.5px band of the allocation empty in
        // EVERY state, and the current outline below is drawn
        // inside that band — the wall cards' frame geometry at
        // tile scale (cover_top_rect insets a card's cover clear
        // of its frame stroke the same way). The overlay this
        // replaces centred the 1.5 stroke on the full-bleed
        // image's own edge: the inner half of the line lay on
        // arbitrary slide art and washed out against photos and
        // mid-tone edges, which is why a selected #211 tile read
        // faint in the dark theme while a selected #6 card —
        // same ACCENT, same 1.5 — read clearly (user report
        // 2026-11-30). The allocation, the response and every
        // drag rect stay exactly as they were; selection still
        // changes the stroke colour only. outline=false callers
        // (the #101 version-card strips) keep the full-bleed
        // paint they were ruled to have.
        let tile_rect = if outline && !flush_top {
            rect.shrink(1.5)
        } else {
            rect
        };
        // An unlanded canonical demo's tile paints through
        // the presentation channel (item id, flattened
        // page, language); every other tile reads the
        // local version's thumbnail.
        let tex = match presentation {
            Some((item_id, flat, lang)) => self.presentation_thumb(item_id, flat, lang),
            // The page table's own group when the caller
            // names one (ShowroomPage.lang); None follows
            // the preference, the standing rule.
            None => self.thumb_lang(version_id, page, lang),
        };
        if let Some(tex) = tex {
            if flush_top {
                // Flush at the top of a radius-6 / 1.5-stroke
                // frame: the square Painter::image quad covered
                // the frame's rounded top corners (user report
                // 2026-11-30) — paint the texture on the frame's
                // inner arc instead, clear of its stroke.
                paint_tex_rounded(
                    ui.painter(),
                    tex.id(),
                    cover_top_rect(rect),
                    COVER_TOP_RADIUS,
                );
            } else {
                ui.painter().image(
                    tex.id(),
                    tile_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        } else if let Some((eyebrow, title)) = art {
            // Slide-art placeholder, painted in slide_cover's
            // language (same ground, same 8px inset, eyebrow
            // over title) so a wall of not-yet-rendered pages
            // reads as art, not as flat gray blocks.
            let painter = ui.painter();
            let arect = rect;
            if flush_top {
                // Same inner-arc ground as the rendered texture,
                // so the placeholder and the thumbnail that
                // replaces it wear one corner geometry.
                painter.rect_filled(
                    cover_top_rect(rect),
                    COVER_TOP_RADIUS,
                    palette_color(HOVER_BG),
                );
            } else {
                painter.rect_filled(rect, 0.0, palette_color(HOVER_BG));
            }
            let inner = arect.shrink(8.0);
            let text_painter = painter.with_clip_rect(inner);
            let mut title_y = inner.min.y;
            let mut title_bottom = title_y;
            if !eyebrow.is_empty() {
                let g = text_painter.layout_no_wrap(
                    eyebrow.to_string(),
                    egui::FontId::new(9.0, egui::FontFamily::Proportional),
                    palette_color(TEXT_FAINT),
                );
                text_painter.galley(inner.min, g, palette_color(TEXT_FAINT));
                title_y += 14.0;
                title_bottom = title_y;
            }
            if !title.is_empty() {
                let g = text_painter.layout(
                    title.to_string(),
                    egui::FontId::new(12.0, egui::FontFamily::Proportional),
                    palette_color(TEXT_MAIN),
                    inner.width(),
                );
                title_bottom = title_y + g.size().y;
                text_painter.galley(
                    egui::pos2(inner.min.x, title_y),
                    g,
                    palette_color(TEXT_MAIN),
                );
            }
            if arect.height() >= 72.0 {
                let line_y = (arect.max.y - 24.0).max(title_bottom + 8.0);
                if line_y < arect.max.y - 10.0 {
                    painter.line_segment(
                        [
                            egui::pos2(inner.min.x, line_y),
                            egui::pos2(inner.max.x, line_y),
                        ],
                        egui::Stroke::new(
                            1.5,
                            palette_color(TEXT_FAINT).gamma_multiply(0.35),
                        ),
                    );
                }
            }
        } else if flush_top {
            ui.painter().rect_filled(
                cover_top_rect(rect),
                COVER_TOP_RADIUS,
                palette_color(HOVER_BG),
            );
        } else {
            ui.painter().rect_filled(tile_rect, 0.0, palette_color(HOVER_BG));
        }
        // The current / hover outlines hug the painted image:
        // on a flush tile that is the inset, top-rounded rect,
        // not the square allocation, or the outline would cross
        // the rounded corners it is meant to trace. Callers
        // whose thumbnails wear no line in any state (the #101
        // version-card strips, user rulings 2026-11-30) pass
        // outline=false and skip both strokes entirely. On a
        // bare tile the current stroke sits INSIDE the
        // allocation, in the band the inset image vacates, so
        // the whole 1.5px rests on the uniform surface behind
        // the tile (the page canvas on the #211 wall, the card
        // fill in the notes rows) — never on the slide art.
        // The hover stroke keeps its centred form: with the
        // image inset it no longer touches the art either.
        if outline {
            let (outline_rect, outline_radius) = if flush_top {
                (cover_top_rect(rect), COVER_TOP_RADIUS)
            } else {
                (rect, egui::CornerRadius::ZERO)
            };
            if current {
                let stroke_kind = if flush_top {
                    egui::StrokeKind::Middle
                } else {
                    egui::StrokeKind::Inside
                };
                ui.painter().rect_stroke(
                    outline_rect,
                    outline_radius,
                    egui::Stroke::new(1.5, ACCENT),
                    stroke_kind,
                );
            } else if alert {
                // The missing-counterpart alert (thumb_response_
                // alert): the current stroke's seat and width
                // in the 缺译 orange — colour only, so the
                // tile never shifts; it yields to the ACCENT
                // stroke while the tile is selected (the
                // current branch above) and takes precedence
                // over the hover line below while it stands.
                let stroke_kind = if flush_top {
                    egui::StrokeKind::Middle
                } else {
                    egui::StrokeKind::Inside
                };
                ui.painter().rect_stroke(
                    outline_rect,
                    outline_radius,
                    egui::Stroke::new(1.5, CHIP_ORANGE_FG),
                    stroke_kind,
                );
            } else if resp.hovered() {
                // hover outline sits in the selected-fill tier (#2E2F36),
                // not the text gray — a #9E9E9E stroke reads as a bright
                // white line against the dark panels.
                ui.painter().rect_stroke(
                    outline_rect,
                    outline_radius,
                    egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                    egui::StrokeKind::Middle,
                );
            }
        }
        // Q7: a Tab-focused tile wears the shared focus
        // ring outside its state outline — current / alert
        // / hover strokes keep their seat and width.
        paint_focus_ring(ui, &resp, 6.0);
        resp
    }
}

impl App {
    /// Let brief trips through Home reuse the previous view. A settled
    /// Home screen needs only its recent thumbnails. Never evict a live
    /// show's models or disrupt an editor, pending job or in-flight image.
    pub(super) fn trim_inactive_views(&mut self, ctx: &egui::Context) {
        use std::time::{Duration, Instant};
        self.thumbs.advance_frame();
        self.stage_slides.advance_frame();
        let playing = self.view_slots.show.is_some() || self.pending_show.is_some();
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        // Show models + standing preload share ONE release
        // rule: 30 s idle, or immediately when minimized.
        // A quick replay still hits the whole-deck cache;
        // after the pause the preload clone goes too (with
        // its suppression latch — release_show_models), or
        // it would pin the very models being freed and
        // rebuild them next frame. The timer also runs
        // when only the preload clone holds models and the
        // main store is empty.
        if playing || (!self.show_models.has_cached_models() && !self.preload_standing()) {
            self.show_idle_since = None;
        } else {
            let since = self.show_idle_since.get_or_insert_with(Instant::now);
            let remaining = Duration::from_secs(30).saturating_sub(since.elapsed());
            if minimized || remaining.is_zero() {
                self.release_show_models();
                self.show_idle_since = None;
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        // Texture trim is Home/minimized only, and textures
        // only: it no longer releases models/preload early
        // at 8 s — that fought the 30 s replay rule above.
        if playing || (!minimized && (!self.overlays.is_empty() || self.page != Page::Home)) {
            self.cache_trim_at = None;
            self.cache_trim_done = false;
            self.thumbs.lift_ceiling();
            self.stage_slides.lift_ceiling();
            return;
        }
        if !self.overlays.is_empty() {
            // Minimized under an overlay: leave textures and
            // any standing ceiling as they are (the overlay
            // may be an editor); models already released
            // above, preload dropped with them, so no
            // harvest can absorb them back this frame.
            return;
        }
        // Input activity means the Home screen is in use:
        // lift a standing ceiling and restart the idle
        // clock, so trimming only lands on a settled,
        // untouched Home — and even then the seen-on-screen
        // set is protected, so a visible wall larger than
        // the trim budget is never evicted under itself.
        let active = !minimized && ctx.input(|i| !i.events.is_empty());
        if self.cache_trim_done {
            if active {
                self.cache_trim_done = false;
                self.cache_trim_at = Some(Instant::now());
                self.thumbs.lift_ceiling();
                self.stage_slides.lift_ceiling();
                ctx.request_repaint_after(Duration::from_secs(8));
            }
            return;
        }
        if !minimized {
            if active {
                self.cache_trim_at = Some(Instant::now());
                ctx.request_repaint_after(Duration::from_secs(8));
                return;
            }
            let since = self.cache_trim_at.get_or_insert_with(Instant::now);
            let remaining = Duration::from_secs(8).saturating_sub(since.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return;
            }
        }
        self.cache_trim_done = true;
        self.thumbs.trim(24 << 20, !minimized);
        self.stage_slides.trim(0, !minimized);
    }
}

#[cfg(test)]
mod texture_budget_tests {
    use super::*;

    fn texture(ctx: &egui::Context, side: usize) -> ThumbState {
        ThumbState::Ready(ctx.load_texture(
            "budget",
            egui::ColorImage::filled([side, side], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        ))
    }

    #[test]
    fn replacement_evicts_oldest_pixels_but_not_loading_jobs() {
        let ctx = egui::Context::default();
        let mut cache = TextureCache::<32, 8>::new();
        cache.insert("pending".into(), ThumbState::Loading);
        cache.insert("a".into(), texture(&ctx, 2));
        cache.insert("b".into(), texture(&ctx, 2));
        cache.touch("a");
        cache.insert("c".into(), ThumbState::Loading);
        cache.insert("c".into(), texture(&ctx, 2));
        assert!(cache.get("a").is_some() && cache.get("b").is_none());
        assert_eq!(cache.bytes, 32);
        // "a" was seen on screen this frame: protected
        // until two frames pass without a touch.
        cache.advance_frame();
        cache.advance_frame();
        cache.insert("huge".into(), texture(&ctx, 4));
        assert_eq!(cache.bytes, 64);
        cache.trim(0, true);
        assert_eq!(cache.bytes, 0);
        assert!(matches!(cache.get("pending"), Some(ThumbState::Loading)));
        // The trim ceiling refuses refill landings until lifted.
        assert!(!cache.accepts_landing(16));
        cache.lift_ceiling();
        assert!(cache.accepts_landing(16));
    }
}
