//! The standard card family: card frames, chips, the shared
//! tag row, the StdCard skeleton and the cover painters.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// ============================================================
/// 标准卡（std_card）：以 #7 索引总览卡为基准的全站共用墙卡
/// （用户 2026-11-30 定名）。构成三段——缩略图（封面）+ 名字
/// + 标签行；本体是 App::std_card（规格 StdCard），骨架
/// standard_card_v、帧 card_frame、封面槽 std_card_cover、
/// 标签行 card_tag_row 都在本节一处定义。#6 / #7 / #10 /
/// #11 与演示厅各区墙都调用这一张。列表形态（回收站、审批
/// 队列）走 std_list_card，不属于标准卡。
/// ============================================================

/// The one standard card: a raised dark surface over the --bg
/// canvas, a 1.5px --line hairline as the only finish (user
/// ruling 2026-11-27: card borders are a constant 1.5px in
/// every state), 6px radius
/// (the final tightening layer puts .std-card and every panel-class
/// surface at 6px), NO shadow (the final .std-card rule sets
/// box-shadow:none) — cover-first layout. Inner margin follows the
/// prototype's .show-body padding (11px top / 12px sides / 12px bottom).
pub(super) fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(palette_color(CARD_BG))
        .stroke(egui::Stroke::new(1.5, palette_color(CARD_BORDER)))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 11,
            bottom: 12,
        })
        .shadow(egui::epaint::Shadow {
            offset: [0, 0],
            blur: 0,
            spread: 0,
            color: egui::Color32::TRANSPARENT,
        })
}

/// Index entry (PPT) card variant: the same 6px card tier as every
/// other card under the prototype's tightening layer; kept as a
/// named variant for its call site.
pub(super) fn card_frame_square() -> egui::Frame {
    card_frame().corner_radius(egui::CornerRadius::same(6))
}

/// Small tinted pill for statuses (version policy, excerpt, version no).
/// Painted manually with an exact-size allocation: a Frame here inherits
/// whatever layout surrounds it and stretches/wraps unpredictably.
pub(super) fn chip(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    // Badge geometry (prototype .badge, final cascade): 11px text,
    // 2px/7px padding, 4px radius (tightening layer).
    let font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = egui::vec2(galley.size().x + 14.0, 20.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, palette_color(bg));
    painter.galley(
        egui::pos2(rect.min.x + 7.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
}

/// The tag row of the unified picture card (user ruling
/// 2026-11-28: the three walls' cards are one card — thumbnail
/// on top, the name in the middle, tags at the bottom). The
/// page-count chip leads, the caller's status chips follow, in
/// the one shared construction and the chip vocabulary the
/// content wall and the index overview already use — no wall
/// improvises its own bottom row any more.
pub(super) fn card_tag_row(ui: &mut egui::Ui, pages: Option<i64>, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        if let Some(n) = pages {
            if n > 0 {
                chip(
                    ui,
                    &format!("{n} 页"),
                    palette_color(CHIP_GRAY_FG),
                    CHIP_GRAY_BG,
                );
            }
        }
        add(ui);
    });
}

/// The 全部 wall's source marker (user ruling 2026-11-30):
/// merged entries carry their owning zone's label in `_src`,
/// and each zone card's tag row leads its caller chips with
/// it, so a card on the merged wall says where it lives
/// （公共 / 我的 / 分享 / 群组）. Zone walls never stamp
/// `_src`, so this is a no-op there. The chip rides the tag
/// row only — the content area grows no zone heading.
pub(super) fn src_zone_chip(ui: &mut egui::Ui, item: &Value) {
    let label = s(item, "_src");
    if !label.is_empty() {
        chip(ui, &label, palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
    }
}

/// StdCard (A1): the one card skeleton — cover slot, title, badge
/// row, meta row (below the dashed rule), sub row, action row. The
/// caller fills the slots in order inside the closure. `selected`
/// draws the accent outline (the prototype's selected state).
pub(super) fn standard_card<R>(
    ui: &mut egui::Ui,
    selected: bool,
    scope: Option<egui::Color32>,
    flush: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    standard_card_v(ui, selected, scope, flush, CardVariant::Normal, add)
}

/// Card variants (the prototype's .std-card modifiers): `Mine`
/// is the 「我维护」 fill (--mine-bg); `Rejected` is the rose
/// frame a rejected card wears until it is opened. Stroke
/// priority: selected > rejected > scope colour. Every state
/// stroke is 1.5 wide (user ruling 2026-11-27, superseding
/// the 2026-11-26 session's 1.0 figure): state shows in the
/// stroke COLOUR only, never the width — egui Frame
/// geometry counts the stroke, so a wider selected stroke
/// shifted every neighbouring card by the difference.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CardVariant {
    Normal,
    Mine,
    Rejected,
}

pub(super) fn standard_card_v<R>(
    ui: &mut egui::Ui,
    selected: bool,
    scope: Option<egui::Color32>,
    flush: bool,
    variant: CardVariant,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let mut frame = card_frame();
    if variant == CardVariant::Mine {
        frame = frame.fill(palette_color(MINE_BG));
    }
    if flush {
        frame = frame.inner_margin(0);
    }
    if selected {
        frame = frame.stroke(egui::Stroke::new(1.5, ACCENT));
    } else if variant == CardVariant::Rejected {
        frame = frame.stroke(egui::Stroke::new(1.5, palette_color(ROSE)));
    } else if let Some(color) = scope {
        frame = frame.stroke(egui::Stroke::new(1.5, color));
    }
    frame.show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), add)
            .inner
    })
}

pub(super) fn std_list_card(ui: &mut egui::Ui, selected: bool, add: impl FnOnce(&mut egui::Ui)) {
    standard_card(ui, selected, None, false, add);
}

/// The one body height of the unified picture card (user
/// ruling 2026-11-28): every wall's card is cover + this much
/// body — title line, tag row, and the frame's padding. The
/// index overview's long-standing value; the content wall's
/// larger allowance and the showroom's zero both converge here.
pub(super) const CARD_BODY_H: f32 = 74.0;

/// 标准卡的规格（用户 2026-11-30 定名「标准卡」，代码名
/// std_card）：以 #7 索引总览卡为基准的全站共用墙卡。
pub(super) struct StdCard<'a> {
    pub(super) width: f32,
    pub(super) min_height: f32,
    pub(super) title: &'a str,
    pub(super) cover: &'a str,
    pub(super) selected: bool,
    pub(super) scope: Option<egui::Color32>,
    pub(super) variant: CardVariant,
}

/// The meta slot of a StdCard: content below the dashed rule.
pub(super) fn std_list_card_meta(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    dashed_rule(ui);
    add(ui);
}

/// The one rounded-texture painter (user report 2026-11-30:
/// on most cards the slide image's square corners sat on top of
/// the card's rounded corners, eating the top-left / top-right
/// arcs). `Painter::image` can only paint a square-cornered
/// quad, so a texture laid flush inside a rounded card always
/// pokes its corners over the frame drawn beneath it; egui's
/// own image widget solves this with a textured RectShape
/// (paint_texture_at), and this helper is that same shape,
/// shared by every flush cover / tile painter in the client —
/// no site hand-rolls its own mesh.
pub(super) fn paint_tex_rounded(
    painter: &egui::Painter,
    tex: egui::TextureId,
    rect: egui::Rect,
    corner_radius: egui::CornerRadius,
) {
    painter.add(
        egui::epaint::RectShape::filled(rect, corner_radius, egui::Color32::WHITE)
            .with_texture(
                tex,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            ),
    );
}

/// Corner radii of an image laid flush against the top of a
/// radius-6 card: the card's inner arc is 6 - 1.5 (the constant
/// stroke width) = 4.5, and CornerRadius stores u8, so the
/// value is 5 — at the 1.5 inset below its arc stays inside the
/// stroke's inner edge everywhere (a 4 would poke ~0.15px into
/// the stroke band at the diagonals). The bottom corners stay
/// square: the cover's bottom edge is interior, it meets the
/// card body, not the frame.
pub(super) const COVER_TOP_RADIUS: egui::CornerRadius = egui::CornerRadius {
    nw: 5,
    ne: 5,
    sw: 0,
    se: 0,
};

/// The rect a flush-top image is painted into: the allocated
/// cover rect pulled in by the card's 1.5 stroke on the three
/// sides that touch the frame, so the image never paints over
/// the border line in any state (normal / selected / rejected —
/// the stroke only ever changes colour, never width). The
/// bottom side is not inset: no frame line runs there.
pub(super) fn cover_top_rect(rect: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(rect.min.x + 1.5, rect.min.y + 1.5),
        egui::pos2(rect.max.x - 1.5, rect.max.y),
    )
}

/// SlideCover (A2): a slide's face — the real page thumbnail when
/// one is available, otherwise the prototype's drawn slide (colour
/// block + eyebrow + title + foot row), at card scale.
pub(super) fn slide_cover(
    ui: &mut egui::Ui,
    tex: Option<egui::TextureHandle>,
    eyebrow: &str,
    title: &str,
    foot: &str,
    width: f32,
) {
    let h = width * 9.0 / 16.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
    let painter = ui.painter();
    if let Some(tex) = tex {
        painter.image(
            tex.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        return;
    }
    painter.rect_filled(rect, 4.0, palette_color(HOVER_BG));
    let inner = rect.shrink(8.0);
    let eyebrow_font = egui::FontId::new(9.0, egui::FontFamily::Proportional);
    let g = painter.layout_no_wrap(eyebrow.to_string(), eyebrow_font, palette_color(TEXT_FAINT));
    painter.galley(
        egui::pos2(inner.min.x, inner.min.y),
        g,
        palette_color(TEXT_FAINT),
    );
    let title_font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let g = painter.layout(
        title.to_string(),
        title_font,
        palette_color(TEXT_MAIN),
        inner.width(),
    );
    painter.galley(
        egui::pos2(inner.min.x, inner.min.y + 14.0),
        g,
        palette_color(TEXT_MAIN),
    );
    if !foot.is_empty() {
        let foot_font = egui::FontId::new(9.0, egui::FontFamily::Proportional);
        let g = painter.layout_no_wrap(foot.to_string(), foot_font, palette_color(TEXT_FAINT));
        painter.galley(
            egui::pos2(inner.min.x, inner.max.y - g.size().y),
            g,
            palette_color(TEXT_FAINT),
        );
    }
}

impl App {
    /// The unified card's flush cover slot (user report
    /// 2026-11-30: the cover image's square corners covered the
    /// card's rounded top corners). The cover tops a radius-6 /
    /// 1.5-stroke card with no margin, so the image — and the
    /// placeholder ground shown before it renders — is painted
    /// through the shared rounded painter, inset clear of the
    /// stroke on the three frame sides (`cover_top_rect` +
    /// `COVER_TOP_RADIUS`). A ready thumbnail paints the rounded
    /// texture; an unrendered cover keeps thumb_ui's centred
    /// page label on the same rounded ground; an empty cover is
    /// the plain rounded ground (slide_cover's empty art). This
    /// slot is the only flush use of the two older painters:
    /// slide_cover's remaining call sites are the inset 84px
    /// faces in the trash / review rows, thumb_ui's are
    /// standalone previews — neither touches a card's corners.
    pub(super) fn std_card_cover(&mut self, ui: &mut egui::Ui, cover: &str, width: f32) {
        let h = width * 9.0 / 16.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
        let inner = cover_top_rect(rect);
        let painter = ui.painter();
        if !cover.is_empty() {
            if let Some(tex) = self.thumb(cover, 0) {
                paint_tex_rounded(painter, tex.id(), inner, COVER_TOP_RADIUS);
                return;
            }
        }
        painter.rect_filled(inner, COVER_TOP_RADIUS, palette_color(HOVER_BG));
        if !cover.is_empty() {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let g = painter.layout_no_wrap(
                format!("第 {} 页", 1),
                font,
                palette_color(TEXT_WEAK),
            );
            painter.galley(
                egui::pos2(
                    inner.center().x - g.size().x / 2.0,
                    inner.center().y - g.size().y / 2.0,
                ),
                g,
                palette_color(TEXT_WEAK),
            );
        }
    }

    /// 标准卡本体：封面 + 标题 + 标签行三段构成，body 闭包
    /// 填标签行及各面自己的附加行（口径见本节首的定名注）。
    pub(super) fn std_card(
        &mut self,
        ui: &mut egui::Ui,
        card: StdCard<'_>,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> egui::InnerResponse<egui::Rect> {
        standard_card_v(ui, card.selected, card.scope, true, card.variant, |ui| {
            ui.set_width(card.width);
            ui.set_min_height(card.min_height);
            ui.spacing_mut().item_spacing.y = 0.0;
            let cover_rect = ui
                .allocate_ui(egui::vec2(card.width, card.width * 9.0 / 16.0), |ui| {
                    self.std_card_cover(ui, card.cover, card.width);
                })
                .response
                .rect;
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 11,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(card.title).strong().size(13.0))
                            .truncate(),
                    );
                    body(self, ui);
                });
            cover_rect
        })
    }
}
