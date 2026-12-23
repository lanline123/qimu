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

/// Surround for thumbnail-fallback surfaces that have no slide
/// geometry to stretch (presenter fallback). Black, as before.
pub(crate) const FALLBACK: Color32 = Color32::BLACK;

#[derive(Default)]
pub(super) struct AudienceStage {
    pub(super) preview: Option<egui::ColorImage>,
    preview_texture: Option<egui::TextureHandle>,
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
        // Show the selected page during the native fullscreen resize,
        // before DeckCraft's first high-resolution upload. Never defer input.
        if let Some(image) = self.preview.take() {
            if let Some(active) = app.session.active() {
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
                    let texture =
                        ui.ctx()
                            .load_texture("show-start", image, egui::TextureOptions::LINEAR);
                    ui.painter().rect_filled(full, 0, Color32::BLACK);
                    // Stretch to fill, same as the live show.
                    ui.painter().image(
                        texture.id(),
                        full,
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
                "show.first_frame viewport={}x{} scale={} stretch={} render_ms={}",
                full.width(),
                full.height(),
                ui.ctx().pixels_per_point(),
                frame.is_some(),
                started.elapsed().as_millis()
            ));
        }
        let (Some(frame), Some(start), Some(show)) = (frame, start, &app.show) else {
            return;
        };
        if show.reading || show.ended || show.grid || show.blank_name().is_some() {
            return;
        }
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
}
