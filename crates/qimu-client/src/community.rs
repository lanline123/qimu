//! The community bar: the sidebar's community foot (prototype
//! .sp-foot) — a small section title over three full-width icon
//! links, pinned to the sidebar's bottom edge on every page.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).

use super::*;

impl App {
    pub(super) fn sidebar_community_panel(&mut self, ui: &mut egui::Ui) {
        // Community foot (prototype .sp-foot): created
        // before the action panel so it hugs the sidebar's
        // bottom edge; the per-page actions stack above it.
        egui::Panel::bottom("sidebar_community")
            .frame(egui::Frame::NONE.fill(palette_color(PANEL_BG)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.min.y + 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 14,
                        top: 10,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        self.sidebar_community(ui);
                    });
            });
    }

    /// Sidebar community foot (prototype .sp-foot): a small
    /// section title over three full-width icon links, pinned to
    /// the sidebar's bottom edge on every page. The links open the
    /// project's public pages in the browser (the prototype's
    /// click was a placeholder toast; the client opens the real
    /// addresses the old bottom-bar cluster used).
    fn sidebar_community(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(tr("社区"))
                .size(10.5)
                .strong()
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        for (icon, label, url) in [
            (
                ChromeIcon::Doc,
                "帮助文档",
                "https://github.com/lanline123/qimu#readme",
            ),
            (
                ChromeIcon::Globe,
                "启幕 · 官网",
                "https://github.com/lanline123/qimu",
            ),
            (
                ChromeIcon::Link,
                "内容索引规范",
                "https://github.com/lanline123/qimu/blob/main/docs/产品规格.md",
            ),
        ] {
            self.community_link(ui, icon, label, url);
        }
    }

    /// One .sp-link row: 15px glyph + 12.5px label, muted at rest,
    /// accent on hover, the whole 28px row clickable.
    fn community_link(&mut self, ui: &mut egui::Ui, icon: ChromeIcon, label: &str, url: &str) {
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
        let hovered = resp.hovered();
        let text_color = if hovered {
            ACCENT
        } else {
            palette_color(TEXT_WEAK)
        };
        let glyph_color = if hovered {
            ACCENT
        } else {
            palette_color(ICON_TINT)
        };
        ChromeIcons.paint(
            ui,
            icon,
            egui::pos2(rect.min.x + 2.0 + 7.5, rect.center().y),
            15.0,
            glyph_color,
        );
        ui.painter().text(
            egui::pos2(rect.min.x + 2.0 + 15.0 + 9.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            tr(label),
            egui::FontId::proportional(12.5),
            text_color,
        );
        if resp.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}
