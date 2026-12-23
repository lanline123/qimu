//! Audience stage for the hosted DeckCraft player.
//!
//! User ruling 2026-12-23: stretch to fill, no bars. The guest
//! contain-fits the slide into `frame` (16:9 on a 16:10 screen left
//! top/bottom bars, and tinting those bars by the slide background
//! produced conspicuous white bands when the background was unset or
//! master-white under full-bleed artwork). The host therefore
//! stretches every guest shape painted inside `frame` onto the full
//! viewport, and inverse-maps pointer input from the viewport back
//! into `frame` so pen, laser, zoom, media and hyperlink hit testing
//! stay aligned with the stretched picture. Guest chrome painted
//! outside `frame` (the bottom tool bar) is neither stretched nor
//! input-mapped. Reading view, the all-slides grid, the ended screen
//! and blank screens keep the guest's own geometry.
use super::SlideApp;
use egui::{Color32, Pos2, Rect, Shape};
use std::time::{Duration, Instant};

/// Surround for thumbnail-fallback surfaces that have no slide
/// geometry to stretch (presenter fallback). Black, as before.
pub(crate) const FALLBACK: Color32 = Color32::BLACK;

/// First-frame reveal (user rulings 2026-12-23: the first
/// frame appearing only at the fullscreen switch flashed;
/// make it a smooth blur-to-clear transition — then, the
/// transition still flashing, a whole-chain frame audit).
/// The audit found the flash was not one step but a stack
/// of them, and this seat now removes each:
///
/// * The pending wait faded the blurred preview in over
///   its own average colour starting at alpha 0, so the
///   first presented frame was a flat average-colour slab
///   replacing the host page in one step. The matte is
///   now the host page's own panel colour and the picture
///   starts part-way in (`REVEAL_START_ALPHA`), so no
///   presented frame is a flat slab and the first step is
///   toward the slide, never sideways to a third colour.
/// * Both halves ran on wall clocks. The native fullscreen
///   resize, the guest's synchronous first render and the
///   adopt itself all stall presentation while the clock
///   keeps running, so the next presented frame jumped
///   most of the fade at once. `RevealClock` advances by
///   presented-frame time with the per-frame step clamped,
///   so a stall holds the picture instead of skipping it.
/// * At the landing the sharp guest replaced the matte
///   under a still-translucent blurred picture in one
///   frame. The stage now paints the matte as its own
///   layer over the guest with coefficients solved so the
///   composite at handover is pixel-identical to the
///   pending frame and only then crossfades to sharp.
/// * With no preview picture the guest faded in from
///   black — a black frame on the byte/index roads. It
///   now fades in from the same host panel colour.
/// * A ready preload adopted in the click frame had its
///   reveal cancelled by that very click's press event,
///   so the sharp guest painted windowed and then jumped
///   fullscreen with no transition at all. Input cancels
///   only after a reveal frame has actually presented.
pub(crate) const REVEAL_DURATION: Duration = Duration::from_millis(320);

/// Opacity the blurred picture (or, with no picture, the
/// guest) starts at over the host-colour matte: visible
/// from the first presented frame, never a flat slab,
/// never the full brightness step in one frame.
pub(crate) const REVEAL_START_ALPHA: f32 = 0.4;

/// Smoothstep: zero slope at both ends, so neither the
/// emergence nor the settle has an abrupt onset. (The
/// ease-out cubic it replaces put its steepest slope on
/// the very first presented frame.)
pub(crate) fn ease_smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Presented-frame clock for both reveal halves. Progress
/// advances by the time since the previous presented
/// frame, clamped to one slow frame: a native resize, a
/// heavy first render or any other presentation stall
/// holds the current picture and resumes from it, instead
/// of the wall clock skipping the fade while nothing was
/// on screen.
#[derive(Default)]
pub(crate) struct RevealClock {
    progress: f32,
    last: Option<Instant>,
}

impl RevealClock {
    /// Advance to this presented frame; returns eased
    /// progress. The first call is progress 0 exactly, so
    /// the first presented frame is the designed start
    /// picture, however long producing it took.
    pub(crate) fn advance(&mut self) -> f32 {
        let now = Instant::now();
        if let Some(last) = self.last {
            self.advance_dt((now - last).as_secs_f32());
        }
        self.last = Some(now);
        ease_smooth(self.progress)
    }

    fn advance_dt(&mut self, dt: f32) {
        // One 30fps frame at most per presented frame.
        let dt = dt.clamp(0.0, 1.0 / 30.0);
        self.progress =
            (self.progress + dt / REVEAL_DURATION.as_secs_f32()).min(1.0);
    }

    pub(crate) fn done(&self) -> bool {
        self.progress >= 1.0
    }
}

/// Layer opacities for the landing crossfade. The pending
/// frame composites as `matte*(1-a) + blur*a`; the stage
/// paints guest, then matte at `m`, then blur at `b`.
/// Solving `(1-b)*(1-m) = e` with `b = a*(1-e)` makes the
/// composite `(1-e)*pending + e*guest` at every eased
/// progress `e`: identical to the pending frame at
/// handover (m = 1, b = a), pure guest at the end, and
/// no frame where the sharp picture steps in under a
/// translucent blur.
fn crossfade_layers(from_alpha: f32, eased: f32) -> (f32, f32) {
    let blur = from_alpha.clamp(0.0, 1.0) * (1.0 - eased.clamp(0.0, 1.0));
    let matte = if blur >= 1.0 {
        1.0
    } else {
        (1.0 - eased.clamp(0.0, 1.0) / (1.0 - blur)).clamp(0.0, 1.0)
    };
    (matte, blur)
}

/// The blurred first frame: the cached start thumbnail box-
/// averaged down to at most 192px a side, once, up front. The
/// LINEAR upscale to the fullscreen viewport is the blur — no
/// per-frame filtering, and the picture is already soft before
/// the crossfade starts, so the guest sharpening underneath
/// reads as focus arriving rather than a picture swap. A
/// thumbnail already that small is low-resolution enough as-is.
pub(crate) fn blurred_preview(image: &egui::ColorImage) -> egui::ColorImage {
    let [w, h] = image.size;
    let factor = w.div_ceil(192).max(h.div_ceil(192));
    if factor <= 1 || w == 0 || h == 0 {
        return image.clone();
    }
    let (nw, nh) = (w.div_ceil(factor).max(1), h.div_ceil(factor).max(1));
    let mut pixels = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in y * factor..((y + 1) * factor).min(h) {
                for sx in x * factor..((x + 1) * factor).min(w) {
                    if let Some(c) = image.pixels.get(sy * w + sx) {
                        for (a, v) in acc.iter_mut().zip(c.to_array()) {
                            *a += v as u32;
                        }
                        n += 1;
                    }
                }
            }
            let n = n.max(1);
            pixels.push(Color32::from_rgba_premultiplied(
                (acc[0] / n) as u8,
                (acc[1] / n) as u8,
                (acc[2] / n) as u8,
                (acc[3] / n) as u8,
            ));
        }
    }
    egui::ColorImage::new([nw, nh], pixels)
}

/// The reveal state machine, armed once per show at the first
/// stage draw and finished or cancelled exactly once. Any
/// input (the user is already driving the show), a slide
/// change, or the guest leaving the plain show surface
/// (reading / grid / blank / ended) cancels it in the same
/// frame — the overlay never ghosts over a different picture
/// and never defers input. Input counts only once a reveal
/// frame has presented: the press that launched the show
/// rides the same frame as a click-frame adoption and must
/// not cancel the reveal it launched.
#[derive(Default)]
enum Reveal {
    #[default]
    Pending,
    /// Blurred preview crossfading out over the guest,
    /// with the matte layer between them (see
    /// `crossfade_layers`). `from_alpha` is the opacity
    /// the pending wait had presented the picture at when
    /// the guest landed — the last presented value, not a
    /// wall-clock recomputation — or `REVEAL_START_ALPHA`
    /// when it was never presented (a ready preload
    /// adopted in the click frame). `matte` is the host
    /// panel colour the picture faded in over.
    Preview {
        texture: egui::TextureHandle,
        clock: RevealClock,
        from_alpha: f32,
        matte: Color32,
        slide: Option<usize>,
    },
    /// No preview picture: the guest fades in from the
    /// host panel colour, never from black.
    FadeIn {
        clock: RevealClock,
        matte: Color32,
        slide: Option<usize>,
    },
    Done,
}

#[derive(Default)]
pub(super) struct AudienceStage {
    pub(super) preview: Option<egui::ColorImage>,
    /// The pending wait's last presented (opacity, matte),
    /// when it presented the picture; `None` arms the
    /// reveal from `REVEAL_START_ALPHA` over the host
    /// panel colour captured at arm time.
    pub(super) presented: Option<(f32, Color32)>,
    reveal: Reveal,
    /// A reveal frame has actually presented (not merely
    /// run in a discarded font-install pass).
    reveal_presented: bool,
    first_frame_logged: bool,
    /// Last drawn (full viewport, guest contain-fit frame), for
    /// inverse-mapping pointer input before the guest sees it.
    geometry: Option<(Rect, Rect)>,
}

impl AudienceStage {
    /// Inverse-map pointer positions from the stretched viewport into
    /// the guest's contain-fit frame. Runs in the raw-input hook so
    /// the guest's pointer state is built from mapped positions.
    pub(super) fn map_input(&self, app: &SlideApp, raw: &mut egui::RawInput) {
        let Some((full, frame)) = self.geometry else {
            return;
        };
        let Some(show) = &app.show else {
            return;
        };
        if show.reading || show.ended || show.grid || show.blank_name().is_some() {
            return;
        }
        // The guest tool bar lives outside the frame at the bottom
        // left; pointers over it must reach its buttons unmapped.
        let bar_w = 520.0f32.min((full.width() - 32.0).max(32.0));
        let bar = Rect::from_min_size(
            egui::pos2(full.min.x + 16.0, full.max.y - 50.0),
            egui::vec2(bar_w, 34.0),
        );
        let map = |p: Pos2| {
            if bar.contains(p) || !full.contains(p) {
                p
            } else {
                unmap_pos(full, frame, p)
            }
        };
        for event in &mut raw.events {
            match event {
                egui::Event::PointerMoved(p) => *p = map(*p),
                egui::Event::PointerButton { pos, .. } => *pos = map(*pos),
                egui::Event::Touch { pos, .. } => *pos = map(*pos),
                _ => {}
            }
        }
    }

    pub(super) fn draw(&mut self, app: &mut SlideApp, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        let frame = app.session.active().and_then(|d| {
            let size = d.doc.slide_size;
            fitted(full, size.width as f32, size.height as f32)
        });
        self.geometry = frame.map(|frame| (full, frame));
        // First-frame reveal (2026-12-23): arm it on the first
        // draw, then let the guest paint its true first frame
        // underneath in this same frame — the matte and
        // blurred preview cover the native fullscreen resize
        // and the first high-resolution upload, and crossfade
        // out over the sharp picture at identical geometry:
        // full viewport, stretch to fill, no displacement.
        // Input cancels the reveal outright once a reveal
        // frame has presented; it is never deferred behind
        // the animation. Presses only, and never the press
        // that launched the show: a ready preload adopted in
        // the click frame (or a synchronous byte-road start)
        // carries that press in this frame's events, and the
        // guest's font-install discard pass replays it — the
        // old code cancelled the reveal before its first
        // presented frame on exactly the fastest path,
        // painting the sharp guest windowed and then jumping
        // fullscreen bare.
        let input = self.reveal_presented
            && ui.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key { pressed: true, .. }
                            | egui::Event::PointerButton { pressed: true, .. }
                            | egui::Event::MouseWheel { .. }
                    )
                })
            });
        if input {
            self.reveal = Reveal::Done;
            self.preview = None;
        } else if matches!(self.reveal, Reveal::Pending) {
            self.arm_reveal(app, ui);
        }
        let layer = ui.layer_id();
        let start = frame.map(|_| {
            ui.ctx()
                .graphics(|g| g.get(layer).map_or(0, |list| list.next_idx().0))
        });
        let started =
            (!self.first_frame_logged && crate::perf_enabled()).then(std::time::Instant::now);
        app.ui(ui);
        if let Some(started) = started.filter(|_| !ui.ctx().will_discard()) {
            self.first_frame_logged = true;
            crate::perf_log(&format!(
                "show.first_frame viewport={}x{} scale={} stretch={} render_ms={}",
                full.width(),
                full.height(),
                ui.ctx().pixels_per_point(),
                frame.is_some(),
                started.elapsed().as_millis()
            ));
        }
        if let (Some(frame), Some(start), Some(show)) = (frame, start, &app.show) {
            if !(show.reading || show.ended || show.grid || show.blank_name().is_some()) {
                // Stretch every guest shape painted inside the contain-fit
                // frame onto the full viewport: slide texture, transitions,
                // videos, overlays, pen ink and the laser dot. Shapes outside
                // the frame (black backplate, tool bar, hints) stay put, so
                // chrome keeps its size and place. If the guest's paint
                // contract changes, contained shapes simply stop matching and
                // the show falls back to contain-fit with black bars.
                ui.ctx().graphics_mut(|g| {
                    let Some(list) = g.get_mut(layer) else { return };
                    let end = list.next_idx().0;
                    for idx in start..end {
                        list.mutate_shape(egui::layers::ShapeIdx(idx), |entry| {
                            stretch_shape(&mut entry.shape, frame, full);
                        });
                    }
                });
            }
        }
        // The reveal overlay paints after the stretch pass, in
        // final viewport geometry, so it is never itself
        // stretched: preview and guest share the full rect.
        // This is the audience (root) viewport only; the
        // presenter window is a separate guest viewport and
        // its contain-fit thumbnails are untouched.
        self.draw_reveal(app, ui, full);
    }

    /// Arm the reveal from the start preview when one was
    /// handed over and either it already presented during
    /// the pending wait (the picture is on screen; dropping
    /// it for a ratio mismatch against the merged deck
    /// would flash whatever replaced it) or its ratio
    /// proves it is this slide. Otherwise arm the plain
    /// fade-in. A guest already off the plain show surface
    /// gets no reveal at all. The matte is captured here,
    /// before the guest's first `ui` installs its own
    /// visuals: the host panel colour is the colour of the
    /// page the user was just looking at.
    fn arm_reveal(&mut self, app: &SlideApp, ui: &egui::Ui) {
        let preview = self.preview.take();
        let presented = self.presented.take();
        let off_stage = app.show.as_ref().is_none_or(|show| {
            show.reading || show.ended || show.grid || show.blank_name().is_some()
        });
        if off_stage {
            self.reveal = Reveal::Done;
            return;
        }
        let slide = app.show_slide();
        let host_matte = ui.visuals().panel_fill;
        if let Some(image) = preview {
            let ratio_ok = app.session.active().is_some_and(|active| {
                let size = active.doc.slide_size;
                let ratio = image.size[0] as f64 / image.size[1].max(1) as f64;
                size.height > 0.0 && (ratio - size.width / size.height).abs() < 0.005
            });
            if presented.is_some() || ratio_ok {
                let texture = ui.ctx().load_texture(
                    "show-start",
                    blurred_preview(&image),
                    egui::TextureOptions::LINEAR,
                );
                let (from_alpha, matte) =
                    presented.unwrap_or((REVEAL_START_ALPHA, host_matte));
                self.reveal = Reveal::Preview {
                    texture,
                    clock: RevealClock::default(),
                    from_alpha: from_alpha.clamp(0.0, 1.0),
                    matte,
                    slide,
                };
                return;
            }
        }
        self.reveal = Reveal::FadeIn {
            clock: RevealClock::default(),
            matte: presented.map_or(host_matte, |(_, matte)| matte),
            slide,
        };
    }

    fn draw_reveal(&mut self, app: &SlideApp, ui: &egui::Ui, full: Rect) {
        let slide = match &self.reveal {
            Reveal::Preview { slide, .. } => *slide,
            Reveal::FadeIn { slide, .. } => *slide,
            Reveal::Pending | Reveal::Done => return,
        };
        let off_stage = app.show.as_ref().is_none_or(|show| {
            show.reading || show.ended || show.grid || show.blank_name().is_some()
        });
        if off_stage || app.show_slide() != slide {
            self.reveal = Reveal::Done;
            return;
        }
        // The guest's first pass installs its fonts and
        // requests a discard, painting nothing. That pass
        // must neither advance the clock nor count as
        // presented; the overlay still paints (matte-first,
        // so even a presented discard would read as the
        // designed start picture, not as clear colour).
        let discarded = ui.ctx().will_discard();
        let eased = match &mut self.reveal {
            Reveal::Preview { clock, .. } | Reveal::FadeIn { clock, .. } => {
                if discarded {
                    ease_smooth(clock.progress)
                } else {
                    clock.advance()
                }
            }
            Reveal::Pending | Reveal::Done => return,
        };
        if !discarded {
            self.reveal_presented = true;
        }
        let done = match &self.reveal {
            Reveal::Preview { clock, .. } | Reveal::FadeIn { clock, .. } => {
                clock.done()
            }
            Reveal::Pending | Reveal::Done => true,
        };
        if done && !discarded {
            // Eased progress 1: the guest alone is the
            // picture; painting zero-alpha layers over it
            // would be the same frame with extra work.
            self.reveal = Reveal::Done;
            return;
        }
        match &self.reveal {
            Reveal::Preview {
                texture,
                from_alpha,
                matte,
                ..
            } => {
                // Matte layer, then blurred picture, at the
                // solved opacities: the composite starts
                // pixel-identical to the pending frame and
                // crossfades to the sharp guest, same rect
                // throughout — deblur with no underlayer step.
                let (matte_alpha, blur_alpha) =
                    crossfade_layers(*from_alpha, eased);
                if matte_alpha > 0.0 {
                    ui.painter().rect_filled(
                        full,
                        0,
                        matte.gamma_multiply(matte_alpha),
                    );
                }
                if blur_alpha > 0.0 {
                    ui.painter().image(
                        texture.id(),
                        full,
                        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        Color32::WHITE.gamma_multiply(blur_alpha),
                    );
                }
            }
            Reveal::FadeIn { matte, .. } => {
                // The guest emerges from the host panel
                // colour, starting part-way in like the
                // blurred picture does — no black frame.
                let alpha = (1.0 - REVEAL_START_ALPHA) * (1.0 - eased);
                if alpha > 0.0 {
                    ui.painter()
                        .rect_filled(full, 0, matte.gamma_multiply(alpha));
                }
            }
            Reveal::Pending | Reveal::Done => return,
        }
        ui.ctx().request_repaint();
    }
}

// Same centered contain fit as DeckCraft. Matching displays need no work.
fn fitted(full: Rect, width: f32, height: f32) -> Option<Rect> {
    if !full.is_positive()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
    {
        return None;
    }
    let size = egui::vec2(width.max(1.0), height.max(1.0));
    let scale = (full.width() / size.x).min(full.height() / size.y);
    let slide = Rect::from_center_size(full.center(), size * scale);
    ((full.width() - slide.width()).max(full.height() - slide.height()) > 0.01).then_some(slide)
}

fn map_pos(frame: Rect, full: Rect, p: Pos2) -> Pos2 {
    egui::pos2(
        full.min.x + (p.x - frame.min.x) * full.width() / frame.width(),
        full.min.y + (p.y - frame.min.y) * full.height() / frame.height(),
    )
}

fn unmap_pos(full: Rect, frame: Rect, p: Pos2) -> Pos2 {
    egui::pos2(
        frame.min.x + (p.x - full.min.x) * frame.width() / full.width(),
        frame.min.y + (p.y - full.min.y) * frame.height() / full.height(),
    )
}

fn map_rect(frame: Rect, full: Rect, r: Rect) -> Rect {
    Rect::from_min_max(map_pos(frame, full, r.min), map_pos(frame, full, r.max))
}

fn contained(frame: Rect, r: Rect) -> bool {
    frame.expand(1.0).contains_rect(r)
}

fn points_rect(points: &[Pos2]) -> Option<Rect> {
    let mut iter = points.iter();
    let first = *iter.next()?;
    Some(iter.fold(Rect::from_min_max(first, first), |r, p| r.union(Rect::from_min_max(*p, *p))))
}

/// Stretch one guest shape from the contain-fit frame onto the full
/// viewport, but only when the shape lies inside the frame. Text
/// glyphs cannot stretch; their anchor moves so labels stay aligned
/// with the stretched picture.
fn stretch_shape(shape: &mut Shape, frame: Rect, full: Rect) {
    match shape {
        Shape::Noop => {}
        Shape::Vec(shapes) => {
            for shape in shapes {
                stretch_shape(shape, frame, full);
            }
        }
        Shape::Rect(r) => {
            if contained(frame, r.rect) {
                r.rect = map_rect(frame, full, r.rect);
            }
        }
        Shape::Circle(c) => {
            if frame.expand(1.0).contains(c.center) {
                c.center = map_pos(frame, full, c.center);
                c.radius *= full.height() / frame.height();
            }
        }
        Shape::Ellipse(e) => {
            if frame.expand(1.0).contains(e.center) {
                e.center = map_pos(frame, full, e.center);
                e.radius.x *= full.width() / frame.width();
                e.radius.y *= full.height() / frame.height();
            }
        }
        Shape::LineSegment { points, .. } => {
            if points_rect(points).is_some_and(|r| contained(frame, r)) {
                for p in points {
                    *p = map_pos(frame, full, *p);
                }
            }
        }
        Shape::Path(path) => {
            if points_rect(&path.points).is_some_and(|r| contained(frame, r)) {
                for p in &mut path.points {
                    *p = map_pos(frame, full, *p);
                }
            }
        }
        Shape::QuadraticBezier(b) => {
            if points_rect(&b.points).is_some_and(|r| contained(frame, r)) {
                for p in &mut b.points {
                    *p = map_pos(frame, full, *p);
                }
            }
        }
        Shape::CubicBezier(b) => {
            if points_rect(&b.points).is_some_and(|r| contained(frame, r)) {
                for p in &mut b.points {
                    *p = map_pos(frame, full, *p);
                }
            }
        }
        Shape::Text(t) => {
            if frame.expand(1.0).contains(t.pos) {
                t.pos = map_pos(frame, full, t.pos);
            }
        }
        Shape::Band(band) => {
            let points: Vec<Pos2> = band
                .points
                .iter()
                .flat_map(|p| [egui::pos2(p.x, p.y.min), egui::pos2(p.x, p.y.max)])
                .collect();
            if points_rect(&points).is_some_and(|r| contained(frame, r)) {
                for p in &mut band.points {
                    let min = map_pos(frame, full, egui::pos2(p.x, p.y.min));
                    let max = map_pos(frame, full, egui::pos2(p.x, p.y.max));
                    p.x = min.x;
                    p.y.min = min.y;
                    p.y.max = max.y;
                }
            }
        }
        Shape::Mesh(mesh) => {
            let points: Vec<Pos2> = mesh.vertices.iter().map(|v| v.pos).collect();
            if points_rect(&points).is_some_and(|r| contained(frame, r)) {
                for v in &mut std::sync::Arc::make_mut(mesh).vertices {
                    v.pos = map_pos(frame, full, v.pos);
                }
            }
        }
        Shape::Callback(cb) => {
            if contained(frame, cb.rect) {
                cb.rect = map_rect(frame, full, cb.rect);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widescreen_slides_on_laptop_and_projector() {
        let laptop = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2880.0, 1800.0));
        let picture = fitted(laptop, 960.0, 540.0).unwrap();
        assert_eq!(picture.top(), 90.0);
        assert_eq!(picture.bottom(), 1710.0);
        assert_eq!(picture.width(), laptop.width());
        assert!(fitted(picture, 960.0, 540.0).is_none());
        let classic = fitted(picture, 720.0, 540.0).unwrap();
        assert_eq!(classic.left(), 360.0);
        assert_eq!(classic.center(), picture.center());
        assert!(fitted(laptop, f32::NAN, 540.0).is_none());
    }

    #[test]
    fn stretch_fills_the_viewport_and_input_maps_back() {
        // 16:9 slide on a 16:10 screen: frame has top/bottom bars,
        // stretched corners land on the viewport corners, and pointer
        // positions inverse-map to the guest frame.
        let full = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2880.0, 1800.0));
        let frame = fitted(full, 960.0, 540.0).unwrap();
        assert_eq!(map_pos(frame, full, frame.min), full.min);
        assert_eq!(map_pos(frame, full, frame.max), full.max);
        assert_eq!(unmap_pos(full, frame, full.min), frame.min);
        assert_eq!(unmap_pos(full, frame, full.max), frame.max);
        assert_eq!(map_rect(frame, full, frame), full);

        // A shape inside the frame stretches; the tool bar below the
        // frame does not move.
        let mut slide = Shape::rect_filled(frame, 0, Color32::WHITE);
        stretch_shape(&mut slide, frame, full);
        let Shape::Rect(r) = slide else { panic!("rect") };
        assert_eq!(r.rect, full);
        let bar = Rect::from_min_size(egui::pos2(16.0, 1750.0), egui::vec2(520.0, 34.0));
        let mut bar_shape = Shape::rect_filled(bar, 0, Color32::BLACK);
        stretch_shape(&mut bar_shape, frame, full);
        let Shape::Rect(r) = bar_shape else { panic!("rect") };
        assert_eq!(r.rect, bar);
    }

    #[test]
    fn reveal_easing_is_monotonic_with_fixed_endpoints() {
        assert_eq!(ease_smooth(0.0), 0.0);
        assert_eq!(ease_smooth(1.0), 1.0);
        assert_eq!(ease_smooth(-1.0), 0.0);
        assert_eq!(ease_smooth(2.0), 1.0);
        let mut prev = 0.0;
        for step in 1..=20 {
            let eased = ease_smooth(step as f32 / 20.0);
            assert!(eased > prev, "easing must keep advancing");
            prev = eased;
        }
        // Zero slope at the ends: the first and last steps
        // are the gentlest, so emergence and settle have no
        // abrupt onset.
        assert!(ease_smooth(0.05) < ease_smooth(0.55) - ease_smooth(0.5));
        assert!(1.0 - ease_smooth(0.95) < ease_smooth(0.55) - ease_smooth(0.5));
    }

    #[test]
    fn reveal_clock_clamps_presentation_stalls() {
        let mut clock = RevealClock::default();
        assert_eq!(clock.advance(), 0.0, "first presented frame is progress 0");
        // A 500ms stall (native resize, heavy first render)
        // advances at most one slow frame, not the whole
        // fade: the picture holds and resumes.
        clock.advance_dt(0.5);
        assert!(clock.progress <= (1.0 / 30.0) / REVEAL_DURATION.as_secs_f32() + 1e-6);
        assert!(!clock.done());
        // Ordinary frames still complete the fade.
        for _ in 0..30 {
            clock.advance_dt(1.0 / 60.0);
        }
        assert!(clock.done());
    }

    #[test]
    fn crossfade_layers_match_the_pending_frame_at_handover() {
        for from_alpha in [REVEAL_START_ALPHA, 0.7, 1.0] {
            // Handover: matte opaque, blur at its presented
            // opacity — composite identical to the pending
            // frame, guest fully covered.
            let (matte, blur) = crossfade_layers(from_alpha, 0.0);
            assert_eq!(matte, 1.0);
            assert_eq!(blur, from_alpha);
            // End: both layers gone, pure guest.
            let (matte, blur) = crossfade_layers(from_alpha, 1.0);
            assert_eq!(matte, 0.0);
            assert_eq!(blur, 0.0);
            // Throughout: composite coefficients are
            // (1-e)*pending + e*guest exactly.
            for step in 0..=10 {
                let e = step as f32 / 10.0;
                let (m, b) = crossfade_layers(from_alpha, e);
                let guest = (1.0 - b) * (1.0 - m);
                let blur_c = b;
                let matte_c = (1.0 - b) * m;
                assert!((guest - e).abs() < 1e-5, "guest coeff {guest} vs {e}");
                assert!((blur_c - (1.0 - e) * from_alpha).abs() < 1e-5);
                assert!((matte_c - (1.0 - e) * (1.0 - from_alpha)).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn blurred_preview_downsamples() {
        // 384x216 half black, half white: downsampled to the
        // 192 cap with the split preserved.
        let mut pixels = Vec::with_capacity(384 * 216);
        for _y in 0..216 {
            for x in 0..384 {
                pixels.push(if x < 192 {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                });
            }
        }
        let image = egui::ColorImage::new([384, 216], pixels);
        let blurred = blurred_preview(&image);
        assert_eq!(blurred.size, [192, 108]);
        assert_eq!(blurred.pixels[0], Color32::BLACK);
        assert_eq!(blurred.pixels[191], Color32::WHITE);
        // Already small: returned as-is, still low-resolution.
        let small = egui::ColorImage::filled([160, 90], Color32::WHITE);
        assert_eq!(blurred_preview(&small).size, [160, 90]);
    }
}
