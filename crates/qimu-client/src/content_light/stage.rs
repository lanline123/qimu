//! #105 大图舞台：全分辨率真实页渲染。

use super::*;

impl App {
    /// Render #406 stage slide (.big-slide): full-resolution real page
    /// rendered directly from the PPTX package (never reuses thumbnails).
    /// Returns true when the stage was double-clicked to launch live show.
    /// Renders the stage; returns (double-clicked → present,
    /// the stage's rect). The rect rides along for the
    /// drag-bind resolve pass: the stage is the drag's primary
    /// drop target (drag-bind design §2.4).
    pub(super) fn light_stage_ui(
        &mut self,
        ui: &mut egui::Ui,
        version: &Value,
        slot: usize,
        width: f32,
        eyebrow: &str,
        version_tag: &str,
        lang: Option<&str>,
    ) -> (bool, egui::Rect) {
        let h = width * 9.0 / 16.0;
        let version_id = s(version, "id");
        let target_px = (width * ui.ctx().pixels_per_point()).round().max(1280.0) as u32;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        let state = self.stage_slide_lang(&version_id, slot, target_px, lang);
        match state {
            ThumbState::Ready(tex) => {
                ui.painter().rect_filled(rect, 6.0, palette_color(PANEL_BG));
                let inner = rect.shrink(1.0);
                let ts = tex.size_vec2();
                let draw_rect = if ts.x > 0.0 && ts.y > 0.0 {
                    let scale = (inner.width() / ts.x).min(inner.height() / ts.y);
                    egui::Rect::from_center_size(inner.center(), ts * scale)
                } else {
                    inner
                };
                // The stage is a radius-6 panel (the rounded
                // ground above, the Inside stroke below); the
                // slide texture must wear the panel's inner arc
                // (5) or its square corners poke past the
                // panel's rounded corners (user report
                // 2026-11-30).
                paint_tex_rounded(
                    ui.painter(),
                    tex.id(),
                    draw_rect,
                    egui::CornerRadius::same(5),
                );
                ui.painter().rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
            }
            ThumbState::Loading => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "正在渲染真实页面…",
                    egui::FontId::new(13.5, egui::FontFamily::Proportional),
                    palette_color(TEXT_WEAK),
                );
            }
            ThumbState::Failed(_) => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                let inner = rect.shrink(24.0);
                let clip = painter.with_clip_rect(inner);
                let mut y = inner.min.y;
                if !eyebrow.is_empty() {
                    let g = clip.layout_no_wrap(
                        eyebrow.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    y += g.size().y + 8.0;
                    clip.galley(inner.min, g, palette_color(TEXT_FAINT));
                }
                let title = page_title(version, slot);
                if !title.is_empty() {
                    let title_size = (width * 0.032).clamp(20.0, 32.0);
                    let g = clip.layout(
                        title,
                        egui::FontId::new(title_size, egui::FontFamily::Proportional),
                        palette_color(TEXT_MAIN),
                        inner.width(),
                    );
                    let g_h = g.size().y;
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_MAIN));
                    y += g_h + 10.0;
                }
                let desc = page_desc(version, slot);
                if !desc.is_empty() && y < inner.max.y - 36.0 {
                    let g = clip.layout(
                        desc.clone(),
                        egui::FontId::new(14.5, egui::FontFamily::Proportional),
                        palette_color(TEXT_WEAK),
                        inner.width(),
                    );
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_WEAK));
                }
                let foot_h = 24.0;
                let rule_y = inner.max.y - foot_h - 8.0;
                if rule_y > inner.min.y + 40.0 {
                    painter.line_segment(
                        [
                            egui::pos2(inner.min.x, rule_y),
                            egui::pos2(inner.max.x, rule_y),
                        ],
                        egui::Stroke::new(1.0, palette_color(LINE_34)),
                    );
                }
                let foot_left = if desc.is_empty() {
                    format!("第 {} 页", slot + 1)
                } else {
                    desc
                };
                let fl = clip.layout_no_wrap(
                    foot_left,
                    egui::FontId::new(12.0, egui::FontFamily::Proportional),
                    palette_color(TEXT_FAINT),
                );
                clip.galley(
                    egui::pos2(inner.min.x, inner.max.y - fl.size().y),
                    fl,
                    palette_color(TEXT_FAINT),
                );
                if !version_tag.is_empty() {
                    let fr = clip.layout_no_wrap(
                        version_tag.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    clip.galley(
                        egui::pos2(inner.max.x - fr.size().x, inner.max.y - fr.size().y),
                        fr,
                        palette_color(TEXT_FAINT),
                    );
                }
            }
        }
        (
            resp.on_hover_text("真实页面预览 · ←/→ 翻页 · 双击进入放映")
                .double_clicked(),
            rect,
        )
    }
}
