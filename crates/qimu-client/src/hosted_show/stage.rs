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

/// First-frame reveal (user ruling 2026-12-23: the first frame
/// appearing only at the fullscreen switch flashed; make it a
/// smooth blur-to-clear transition instead). One duration and
/// easing for both halves of the seat: the pending wait fades
/// the blurred start preview in over its own average colour
/// (prepare.rs), and this stage crossfades that same blurred
/// picture out over the guest's true first frame. With no
/// preview picture the guest fades in from the show's black
/// matte over the same span. Long enough to read as a
/// transition, short enough never to delay the show.
pub(crate) const REVEAL_DURATION: Duration = Duration::from_millis(320);

/// Ease-out cubic: fast emergence, gentle settle, no overshoot.
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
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

/// The preview's average colour, opaque: the matte the pending
/// wait fades the blurred first frame in over, so a bright
/// slide emerges from near its own tone instead of dipping
/// through black at the fullscreen switch.
pub(crate) fn preview_matte(image: &egui::ColorImage) -> Color32 {
    let mut acc = [0u64; 4];
    for c in &image.pixels {
        for (a, v) in acc.iter_mut().zip(c.to_array()) {
            *a += v as u64;
        }
    }
    if acc[3] == 0 {
        return FALLBACK;
    }
    // Pixels are premultiplied; un-premultiply the average so a
    // partly transparent thumbnail does not darken the matte.
    let channel = |sum: u64| ((sum * 255 / acc[3]).min(255)) as u8;
    Color32::from_rgb(channel(acc[0]), channel(acc[1]), channel(acc[2]))
}

/// The reveal state machine, armed once per show at the first
/// stage draw and finished or cancelled exactly once. Any
/// input (the user is already driving the show), a slide
/// change, or the guest leaving the plain show surface
/// (reading / grid / blank / ended) cancels it in the same
/// frame — the overlay never ghosts over a different picture
/// and never defers input.
#[derive(Default)]
enum Reveal {
    #[default]
    Pending,
    /// Blurred preview crossfading out over the guest.
    /// `from_alpha` is the opacity the pending wait had
    /// already faded the picture to when the guest landed
    /// (1.0 when it was never presented, e.g. a ready preload
    /// adopted in the click frame), so the handover has no
    /// opacity step in either direction.
    Preview {
        texture: egui::TextureHandle,
        started: Instant,
        from_alpha: f32,
        slide: Option<usize>,
    },
    /// No preview picture: the guest fades in from black.
    FadeIn {
        started: Instant,
        slide: Option<usize>,
    },
    Done,
}

#[derive(Default)]
pub(super) struct AudienceStage {
    pub(super) preview: Option<egui::ColorImage>,
    /// Opacity the pending wait presented the preview at, when
    /// it did; `None` arms the reveal from fully opaque.
    pub(super) preview_from_alpha: Option<f32>,
    reveal: Reveal,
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
        // underneath in this same frame — the blurred preview
        // (or the black matte) covers the native fullscreen
        // resize and the first high-resolution upload, and
        // crossfades out over the sharp picture at identical
        // geometry: full viewport, stretch to fill, no
        // displacement. Input cancels the reveal outright;
        // it is never deferred behind the animation.
        // Presses only: releasing the very key or button that
        // launched the show must not cancel its reveal.
        let input = ui.input(|i| {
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
    /// handed over and its ratio proves it is this slide;
    /// otherwise arm the plain fade-in. A guest already off
    /// the plain show surface gets no reveal at all.
    fn arm_reveal(&mut self, app: &SlideApp, ui: &egui::Ui) {
        let preview = self.preview.take();
        let off_stage = app.show.as_ref().is_none_or(|show| {
            show.reading || show.ended || show.grid || show.blank_name().is_some()
        });
        if off_stage {
            self.reveal = Reveal::Done;
            return;
        }
        let slide = app.show_slide();
        if let Some(image) = preview {
            if let Some(active) = app.session.active() {
                let size = active.doc.slide_size;
                let ratio = image.size[0] as f64 / image.size[1].max(1) as f64;
                if (ratio - size.width / size.height).abs() < 0.005 {
                    let texture = ui.ctx().load_texture(
                        "show-start",
                        blurred_preview(&image),
                        egui::TextureOptions::LINEAR,
                    );
                    self.reveal = Reveal::Preview {
                        texture,
                        started: Instant::now(),
                        from_alpha: self.preview_from_alpha.unwrap_or(1.0).clamp(0.0, 1.0),
                        slide,
                    };
                    return;
                }
            }
        }
        self.reveal = Reveal::FadeIn {
            started: Instant::now(),
            slide,
        };
    }

    fn draw_reveal(&mut self, app: &SlideApp, ui: &egui::Ui, full: Rect) {
        let (started, slide) = match &self.reveal {
            Reveal::Preview {
                started, slide, ..
            } => (*started, *slide),
            Reveal::FadeIn { started, slide } => (*started, *slide),
            Reveal::Pending | Reveal::Done => return,
        };
        let off_stage = app.show.as_ref().is_none_or(|show| {
            show.reading || show.ended || show.grid || show.blank_name().is_some()
        });
        if off_stage || app.show_slide() != slide {
            self.reveal = Reveal::Done;
            return;
        }
        let elapsed = started.elapsed();
        if elapsed >= REVEAL_DURATION {
            self.reveal = Reveal::Done;
            return;
        }
        let eased = ease_out_cubic(elapsed.as_secs_f32() / REVEAL_DURATION.as_secs_f32());
        match &self.reveal {
            Reveal::Preview {
                texture,
                from_alpha,
                ..
            } => {
                // Crossfade + deblur in one: the blurred
                // picture thins out while the sharp guest
                // underneath takes over, same rect throughout.
                ui.painter().image(
                    texture.id(),
                    full,
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    Color32::WHITE.gamma_multiply(from_alpha * (1.0 - eased)),
                );
            }
            Reveal::FadeIn { .. } => {
                ui.painter()
                    .rect_filled(full, 0, Color32::BLACK.gamma_multiply(1.0 - eased));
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
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        let mut prev = 0.0;
        for step in 1..=20 {
            let eased = ease_out_cubic(step as f32 / 20.0);
            assert!(eased > prev, "easing must keep advancing");
            prev = eased;
        }
        // Ease-out: past halfway by the midpoint, so the
        // picture emerges quickly and settles gently.
        assert!(ease_out_cubic(0.5) > 0.5);
    }

    #[test]
    fn blurred_preview_downsamples_and_matte_averages() {
        // 384x216 half black, half white: downsampled to the
        // 192 cap with the split preserved, matte mid-grey.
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
        let matte = preview_matte(&blurred);
        assert!((matte.r() as i32 - 127).abs() <= 1, "matte {matte:?}");
        assert_eq!(matte.a(), 255);
        // Already small: returned as-is, still low-resolution.
        let small = egui::ColorImage::filled([160, 90], Color32::WHITE);
        assert_eq!(blurred_preview(&small).size, [160, 90]);
        assert_eq!(preview_matte(&small), Color32::WHITE);
    }
}
