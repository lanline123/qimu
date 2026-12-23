//! Audience stage for the hosted DeckCraft player.
//!
//! User ruling 2026-12-23 (later): no forced stretch. The guest
//! contain-fits the slide into the viewport (16:9 on a 16:10
//! screen keeps its ratio with black bars top/bottom — never
//! tinted by the slide background, which produced conspicuous
//! white bands), pointer input reaches the guest unmapped, and
//! the first-frame thumbnail reveal uses the same contain-fit
//! rect so blur-to-clear has no displacement or deformation.
use super::SlideApp;
use egui::{Color32, Rect};
use std::time::{Duration, Instant};

/// Surround for thumbnail-fallback surfaces that have no slide
/// geometry to fit (presenter fallback). Black bars, as before.
pub(crate) const FALLBACK: Color32 = Color32::BLACK;

/// First-frame reveal (user ruling 2026-12-23, simplified
/// form): the bottom layer is untouched — no host-page
/// crossfade, no fade-in wait. The start thumbnail opens
/// instantly on the top layer, opaque and contain-
/// fitted (the pending wait presents it the moment it
/// exists; a ready preload arms it in the click frame),
/// and once the guest's sharp frame is underneath, the
/// blurred picture crossfades out over it: blur to clear,
/// one geometry throughout. With no thumbnail there is
/// no reveal at all — the guest simply appears.
pub(crate) const REVEAL_DURATION: Duration = Duration::from_millis(320);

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
    /// Opaque blurred thumbnail crossfading out over the
    /// guest's sharp frame: blur to clear.
    Preview {
        texture: egui::TextureHandle,
        clock: RevealClock,
        slide: Option<usize>,
    },
    Done,
}

#[derive(Default)]
pub(super) struct AudienceStage {
    pub(super) preview: Option<egui::ColorImage>,
    /// The pending wait already presented the thumbnail
    /// opaque on the top layer, so it is kept even if its
    /// ratio disagrees with the merged deck.
    pub(super) presented: bool,
    reveal: Reveal,
    /// A reveal frame has actually presented (not merely
    /// run in a discarded font-install pass).
    reveal_presented: bool,
    first_frame_logged: bool,
}

impl AudienceStage {
    /// Pointer input reaches the guest unmapped: with no
    /// stretch, viewport coordinates are guest coordinates.
    pub(super) fn map_input(&self, _app: &SlideApp, _raw: &mut egui::RawInput) {}

    pub(super) fn draw(&mut self, app: &mut SlideApp, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        let frame = app.session.active().and_then(|d| {
            let size = d.doc.slide_size;
            fitted(full, size.width as f32, size.height as f32)
        });
        // First-frame reveal (2026-12-23): arm it on the first
        // draw, then let the guest paint its true first frame
        // underneath in this same frame — the opaque
        // blurred thumbnail covers the native fullscreen resize
        // and the first high-resolution upload, and crossfade
        // out over the sharp picture at identical geometry:
        // the contain-fit rect, no displacement, no deformation.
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
        let started =
            (!self.first_frame_logged && crate::perf_enabled()).then(std::time::Instant::now);
        app.ui(ui);
        if let Some(started) = started.filter(|_| !ui.ctx().will_discard()) {
            self.first_frame_logged = true;
            crate::perf_log(&format!(
                "show.first_frame viewport={}x{} scale={} contain_fit={} render_ms={}",
                full.width(),
                full.height(),
                ui.ctx().pixels_per_point(),
                frame.is_some(),
                started.elapsed().as_millis()
            ));
        }
        // The reveal overlay paints in final viewport
        // geometry at the contain-fit rect, the same rect the
        // guest's sharp picture occupies.
        // This is the audience (root) viewport only; the
        // presenter window is a separate guest viewport and
        // its contain-fit thumbnails are untouched.
        self.draw_reveal(app, ui, full);
    }

    /// Arm the reveal from the start thumbnail when one was
    /// handed over and either it already presented opaque
    /// during the pending wait (the picture is on screen;
    /// dropping it for a ratio mismatch against the merged
    /// deck would flash whatever replaced it) or its ratio
    /// proves it is this slide. No thumbnail, no reveal:
    /// the guest simply appears (user ruling 2026-12-23,
    /// simplified form — bottom layer untouched).
    fn arm_reveal(&mut self, app: &SlideApp, ui: &egui::Ui) {
        let preview = self.preview.take();
        let presented = std::mem::take(&mut self.presented);
        let off_stage = app.show.as_ref().is_none_or(|show| {
            show.reading || show.ended || show.grid || show.blank_name().is_some()
        });
        if off_stage {
            self.reveal = Reveal::Done;
            return;
        }
        let slide = app.show_slide();
        if let Some(image) = preview {
            let ratio_ok = app.session.active().is_some_and(|active| {
                let size = active.doc.slide_size;
                let ratio = image.size[0] as f64 / image.size[1].max(1) as f64;
                size.height > 0.0 && (ratio - size.width / size.height).abs() < 0.005
            });
            if presented || ratio_ok {
                let texture = ui.ctx().load_texture(
                    "show-start",
                    blurred_preview(&image),
                    egui::TextureOptions::LINEAR,
                );
                self.reveal = Reveal::Preview {
                    texture,
                    clock: RevealClock::default(),
                    slide,
                };
                return;
            }
        }
        self.reveal = Reveal::Done;
    }

    fn draw_reveal(&mut self, app: &SlideApp, ui: &egui::Ui, full: Rect) {
        let slide = match &self.reveal {
            Reveal::Preview { slide, .. } => *slide,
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
        // presented; the opaque thumbnail still paints, so
        // even a presented discard reads as the thumbnail.
        let discarded = ui.ctx().will_discard();
        let eased = match &mut self.reveal {
            Reveal::Preview { clock, .. } => {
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
            Reveal::Preview { clock, .. } => clock.done(),
            Reveal::Pending | Reveal::Done => true,
        };
        if done && !discarded {
            self.reveal = Reveal::Done;
            return;
        }
        if let Reveal::Preview { texture, .. } = &self.reveal {
            // Opaque at handover, crossfading out over the
            // sharp guest at the same rect: blur to clear.
            let blur_alpha = 1.0 - eased;
            if blur_alpha > 0.0 {
                let size = texture.size_vec2();
                let rect = contain_rect(full, size.x, size.y);
                ui.painter().image(
                    texture.id(),
                    rect,
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    Color32::WHITE.gamma_multiply(blur_alpha),
                );
            }
        }
        ui.ctx().request_repaint();
    }
}

/// Centered contain-fit rect for a picture of `width`x`height`
/// inside `full`; the full rect itself when ratios match.
pub(crate) fn contain_rect(full: Rect, width: f32, height: f32) -> Rect {
    fitted(full, width, height).unwrap_or(full)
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
    fn contain_rect_keeps_ratio_with_bars() {
        // 16:9 picture on a 16:10 screen: full width, black
        // bars top/bottom, no deformation.
        let full = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2880.0, 1800.0));
        let rect = contain_rect(full, 192.0, 108.0);
        assert_eq!(rect.width(), full.width());
        assert_eq!(rect.top(), 90.0);
        assert_eq!(rect.bottom(), 1710.0);
        // Matching ratio fills exactly.
        assert_eq!(contain_rect(full, 2880.0, 1800.0), full);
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
