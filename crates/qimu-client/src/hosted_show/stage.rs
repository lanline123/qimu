//! Audience matte for the hosted DeckCraft player. Never resize the
//! viewport or texture to hide an aspect mismatch: pen and media hit
//! testing must use exactly the rectangle the player rendered.
use super::SlideApp;
use deckcraft_model::{resolve, Fill, Presentation};
use egui::{Color32, Rect, Shape};

/// Matte used when the page edge colour cannot be established.
/// This is the pre-2026-12-23 behaviour: the guest's own black
/// backplate showed through the aspect-mismatch bars.
pub(crate) const FALLBACK: Color32 = Color32::BLACK;

#[derive(Default)]
pub(super) struct AudienceStage {
    // A hosted show is read-only and owns exactly one document.
    background: Option<(usize, Color32)>,
    pub(super) preview: Option<egui::ColorImage>,
    preview_texture: Option<egui::TextureHandle>,
    first_frame_logged: bool,
}

impl AudienceStage {
    pub(super) fn draw(&mut self, app: &mut SlideApp, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        let frame = app.session.active().and_then(|d| {
            let size = d.doc.slide_size;
            fitted(full, size.width as f32, size.height as f32)
        });
        // Show the selected page during the native fullscreen resize,
        // before DeckCraft's first high-resolution upload. Never defer input.
        if let Some(image) = self.preview.take() {
            if let (Some(active), Some(index)) = (app.session.active(), app.show_slide()) {
                let size = active.doc.slide_size;
                let ratio = image.size[0] as f64 / image.size[1].max(1) as f64;
                let input = ui.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Key { .. }
                                | egui::Event::PointerButton { .. }
                                | egui::Event::MouseWheel { .. }
                        )
                    })
                });
                if !input && (ratio - size.width / size.height).abs() < 0.005 {
                    let color = slide_background(&active.doc, index).unwrap_or(FALLBACK);
                    let texture =
                        ui.ctx()
                            .load_texture("show-start", image, egui::TextureOptions::LINEAR);
                    ui.painter().rect_filled(full, 0, color);
                    ui.painter().image(
                        texture.id(),
                        frame.unwrap_or(full),
                        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    self.preview_texture = Some(texture);
                    ui.ctx().request_repaint();
                    return;
                }
            }
        }
        self.preview_texture = None;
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
                "show.first_frame viewport={}x{} scale={} matte={} render_ms={}",
                full.width(),
                full.height(),
                ui.ctx().pixels_per_point(),
                frame.is_some(),
                started.elapsed().as_millis()
            ));
        }
        let (Some(frame), Some(start), Some(show), Some(active)) =
            (frame, start, &app.show, app.session.active())
        else {
            return;
        };
        if show.reading || show.ended || show.grid || show.blank_name().is_some() {
            return;
        }
        let index = show.state.slide;
        let color = match self.background {
            Some((last, color)) if last == index => color,
            _ => {
                let color = slide_background(&active.doc, index).unwrap_or(FALLBACK);
                self.background = Some((index, color));
                color
            }
        };
        // The pinned guest draws one full black backplate before its
        // slide, transitions, videos, ink and controls. Change only this
        // plate in place. Painting strips on top would cover controls.
        // Leave the guest untouched if its paint contract changes.
        ui.ctx().graphics_mut(|g| {
            let Some(list) = g.get_mut(layer) else { return };
            let offset = list.all_entries().skip(start).position(|entry| {
                matches!(&entry.shape, Shape::Rect(r) if r.rect == full && r.fill == Color32::BLACK)
            });
            if let Some(offset) = offset {
                list.mutate_shape(egui::layers::ShapeIdx(start + offset), |entry| {
                    entry.shape = Shape::Vec(vec![
                        Shape::rect_filled(full, 0, color),
                        // Keep black behind transitions, just inside the texture edge.
                        Shape::rect_filled(frame, 0, Color32::BLACK),
                    ]);
                });
            }
        });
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

fn slide_background(doc: &Presentation, index: usize) -> Option<Color32> {
    let slide = doc.slides.get(index)?;
    let ctx = resolve::Ctx::for_slide(doc, slide)?;
    let (fill, placeholder) = resolve::background(&ctx, Some(slide));
    // Only an explicit solid fill is evidence for the colour at the
    // page edge. `Fill::None` merely means no background was set, and
    // a gradient/picture/pattern has no single edge colour: decks
    // routinely leave the background unset or white and paint a
    // full-bleed template over it, so guessing white there turned
    // the aspect-mismatch bars into conspicuous white bands
    // (user report 2026-12-23). Undetected edges keep the previous
    // black matte.
    let Fill::Solid { color } = &fill else {
        return None;
    };
    let c = ctx.color(color, placeholder);
    // DeckCraft composites translucent background fills over white.
    let matte =
        Color32::WHITE.lerp_to_gamma(Color32::from_rgb(c.r, c.g, c.b), f32::from(c.a) / 255.0);
    matte_color(matte)
}

/// A white or near-white solid background is not evidence that the
/// visible page edge is white either: master backgrounds commonly
/// resolve to theme white underneath full-bleed artwork. Tinting the
/// bars white is exactly the reported defect, so near-white also
/// falls back to the previous black matte. Clearly coloured or dark
/// solid backgrounds still get a seamless matte.
fn matte_color(color: Color32) -> Option<Color32> {
    let [r, g, b, _] = color.to_array();
    (r.min(g).min(b) < 232).then_some(color)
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
    fn white_backgrounds_keep_the_black_matte() {
        // Regression (2026-12-23): white/near-white backgrounds made
        // the top/bottom bars white against full-bleed artwork.
        assert_eq!(matte_color(Color32::WHITE), None);
        assert_eq!(matte_color(Color32::from_rgb(245, 246, 248)), None);
        let navy = Color32::from_rgb(18, 38, 84);
        assert_eq!(matte_color(navy), Some(navy));
        assert_eq!(FALLBACK, Color32::BLACK);
    }
}
