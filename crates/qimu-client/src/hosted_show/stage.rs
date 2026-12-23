//! Audience stage for the hosted DeckCraft player.
//!
//! User rulings 2026-12-23: no forced stretch — the guest
//! contain-fits the slide into the viewport (16:9 on a 16:10
//! screen keeps its ratio with black bars top/bottom, never
//! tinted by the slide background, which produced conspicuous
//! white bands) and pointer input reaches the guest unmapped.
//! No transition animation either: the pending wait opens the
//! start thumbnail instantly in the audience window, and once
//! the guest's sharp frame is ready it replaces the thumbnail
//! directly, in one step.
use super::SlideApp;
use egui::{Color32, Rect};

/// Surround for thumbnail-fallback surfaces that have no slide
/// geometry to fit (presenter fallback). Black bars, as before.
pub(crate) const FALLBACK: Color32 = Color32::BLACK;

#[derive(Default)]
pub(super) struct AudienceStage {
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
}
