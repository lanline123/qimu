//! The standard card family: card frames, chips, the shared
//! tag row, the StdCard skeleton and the cover painters.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// ============================================================
/// 标准卡（std_card）：以索引总览（20）卡为基准的全站共用
/// 墙卡（用户 2026-11-30 定名）。构成三段——缩略图（封面）+
/// 名字 + 标签行；本体是 App::std_card（规格 StdCard），骨
/// 架 standard_card_v、帧 card_frame、封面槽 std_card_cover、
/// 标签行 card_tag_row 都在本节一处定义。模块墙（30）/ 索
/// 引（20）/ 演示（10）/ 产品（40）/ 回收站（91）与演示厅各
/// 区墙都调用这一张。列表形态（审批队列）走 std_list_card，
/// 不属于标准卡。
/// ============================================================

/// ============================================================
/// 统一卡片样式令牌（card style tokens, line UV, user ruling
/// 2026-12-06 21:55: 「卡片采用统一的样式」）: the geometry
/// every card in the client shares — one corner radius, one
/// stroke width, the accent as the one selected-state colour,
/// one grid gap. The walls' standard card below is built from
/// them; the drill-in faces' cards stand in
/// the same values by hand where a face's standing caliber
/// fixes its own surface pairing (the #31 face: PANEL_BG fill
/// / LINE_34 border / 10px padding — its old face's values,
/// reconciled with these tokens in line UV's report: radius,
/// stroke width and the selected colour are the tokens';
/// the surface pairing and padding are the old face's).
/// ============================================================

/// The one card corner radius (the standard card's 6px).
pub(super) const CARD_RADIUS: u8 = 6;
/// The one card stroke width (user ruling 2026-11-27: a
/// constant 1.5px in every state — state shows in the stroke
/// COLOUR only, never the width).
pub(super) const CARD_STROKE_W: f32 = 1.5;
/// The one card grid gap: 12px between cards, both axes —
/// the walls' grid spacing and the drill faces' row gap.
pub(super) const CARD_GRID_GAP: f32 = 12.0;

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
        .stroke(egui::Stroke::new(CARD_STROKE_W, palette_color(CARD_BORDER)))
        .corner_radius(egui::CornerRadius::same(CARD_RADIUS))
        .inner_margin(CARD_PADDING)
        .shadow(egui::epaint::Shadow {
            offset: [0, 0],
            blur: 0,
            spread: 0,
            color: egui::Color32::TRANSPARENT,
        })
}

/// Hand-drawn dashed rounded-rect border (the old #31 face's
/// helper, carried into the card family by line UV): the
/// prototype's draft cards carry a DASHED border, and egui
/// frame strokes cannot dash, so a dashed card's frame keeps
/// a transparent stroke of the SAME width (identical
/// geometry) and the dashes are painted over its rect
/// afterwards — dashed_rule's segment technique carried
/// around a rounded path (5px on, 3.5px off). `width` is the
/// border width: cards pass CARD_STROKE_W (user ruling
/// 2026-11-27: card borders are a constant 1.5px in every
/// state).
pub(super) fn dashed_card_border(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    color: egui::Color32,
    width: f32,
) {
    let rect = rect.shrink(width * 0.5);
    let rad = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let (min, max) = (rect.min, rect.max);
    let mut path: Vec<egui::Pos2> = Vec::new();
    // Clockwise from the top edge's left end: straight,
    // corner arc, straight, … closing back at the start.
    path.push(egui::pos2(min.x + rad, min.y));
    path.push(egui::pos2(max.x - rad, min.y));
    let corners = [
        (
            egui::pos2(max.x - rad, min.y + rad),
            -std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(max.x - rad, max.y - rad), 0.0),
        (
            egui::pos2(min.x + rad, max.y - rad),
            std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(min.x + rad, min.y + rad), std::f32::consts::PI),
    ];
    let straights = [
        egui::pos2(max.x, max.y - rad),
        egui::pos2(min.x + rad, max.y),
        egui::pos2(min.x, min.y + rad),
        egui::pos2(min.x + rad, min.y),
    ];
    for (idx, (c, a0)) in corners.iter().enumerate() {
        for k in 1..=6 {
            let a = a0 + (k as f32) * (std::f32::consts::FRAC_PI_2 / 6.0);
            path.push(*c + egui::vec2(rad * a.cos(), rad * a.sin()));
        }
        path.push(straights[idx]);
    }
    let stroke = egui::Stroke::new(width, color);
    let period = 8.5f32;
    let mut phase = 0.0f32;
    for w in 0..path.len() {
        let a = path[w];
        let b = path[(w + 1) % path.len()];
        let seg = b - a;
        let len = seg.length();
        if len <= 0.0 {
            continue;
        }
        let dir = seg / len;
        let mut t = 0.0f32;
        while t < len {
            let cyc = (phase + t) % period;
            let step = if cyc < 5.0 {
                (5.0 - cyc).min(len - t)
            } else {
                (period - cyc).min(len - t)
            };
            if cyc < 5.0 && step > 0.0 {
                painter.line_segment([a + dir * t, a + dir * (t + step)], stroke);
            }
            t += step.max(0.01);
        }
        phase = (phase + len) % period;
    }
}

/// 剪切态样式（用户裁定 2026-12-21 11:33：「剪切了，
/// 对应的文件夹、卡片应该有个样式的改变，代表这个被
/// 剪切了」；我方新增，资源管理器惯例）：被剪对象整卡
/// 变淡＋虚线边框待移动，全站一处数值、各面不自创。
/// 变淡走与拖拽 armed wash 同一技法（APP_BG 洗色盖
/// 卡）：0.55 洗色后封面/文字约剩 45% 可见度——变淡
/// 但可辨认。虚线框在洗色之后重画，1.5px 口径不变；
/// 选中时虚线走选中色 ACCENT（选中与剪切可叠加辨认：
/// 选中色＋虚线＋变淡同在），未选中走 TEXT_WEAK（比
/// 常态边框 CARD_BORDER 亮一档，虚线才读得出）。非标
/// 准卡面（条目卡、LAN 待保存行、最近行）调同一
/// helper，只传自己的圆角。是否呈剪切态由各面查剪贴
/// 板唯一真相（ClipboardManager::is_cut），本座位只
/// 负责画，不存状态。
pub(super) fn paint_cut_state(ui: &egui::Ui, rect: egui::Rect, radius: f32, selected: bool) {
    ui.painter().rect_filled(
        rect,
        radius,
        palette_color(APP_BG).gamma_multiply(0.55),
    );
    dashed_card_border(
        ui.painter(),
        rect,
        radius,
        if selected {
            ACCENT
        } else {
            palette_color(TEXT_WEAK)
        },
        CARD_STROKE_W,
    );
}

/// Small tinted pill for statuses (version policy, excerpt, version no).
/// Painted manually with an exact-size allocation: a Frame here inherits
/// whatever layout surrounds it and stretches/wraps unpredictably.
pub(super) fn chip(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    chip_with_sense(ui, text, fg, bg, egui::Sense::hover());
}

/// Interactive chips share the same geometry as the other card tags.
pub(super) fn chip_with_sense(
    ui: &mut egui::Ui,
    text: &str,
    fg: egui::Color32,
    bg: egui::Color32,
    sense: egui::Sense,
) -> egui::Response {
    // Badge geometry (prototype .badge, final cascade): 11px text,
    // 2px/7px padding, 4px radius (tightening layer).
    let font = egui::FontId::new(CARD_CHIP_FONT, egui::FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = egui::vec2(galley.size().x + 2.0 * CARD_CHIP_PAD, CARD_CHIP_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    painter.rect_filled(rect, CARD_CHIP_RADIUS, palette_color(bg));
    if sense.senses_click() && response.hovered() {
        painter.rect_stroke(rect, CARD_CHIP_RADIUS, egui::Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
    }
    painter.galley(
        egui::pos2(rect.min.x + CARD_CHIP_PAD, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    response
}

/// The standard card's four merged tags (user ruling
/// 2026-12-06 23:08): the card's bottom text runs in four
/// fixed segments — title, the tag row, the dashed rule,
/// the info row — and 草稿 / 语言 / 页数 / 缺译 live
/// TOGETHER in the tag row, in this order, as chips. They
/// are never again scattered over a face's summary text
/// line, its title or its info row: a face fills the fields
/// it has data for and an unfilled field draws nothing.
/// The two switches are the component's own and default
/// ON; a face whose caliber hides a tag turns its switch
/// off (the #30 module wall: no 页数 and no 草稿 tag —
/// its 语言 and 缺译 tags ride as usual).
#[derive(Clone)]
pub(super) struct CardTags {
    pub version: String,
    /// 在用 version number wears the accent fill (#31 echo).
    pub version_accent: bool,
    pub empty: bool,
    /// 草稿: the version the card presents is a draft (on
    /// the #30 wall: the cover stands on the draft cover,
    /// or the module holds drafts with no formal at all).
    pub draft: bool,
    /// 语言: the presented language, carried as the
    /// language CODE the face's data already carries
    /// (the wall resolutions carry the code). The chip
    /// never paints the code: `card_tags` renders it
    /// through `lang_display_name`, the site-wide name
    /// helper (user ruling 2026-12-07 01:16 — a language
    /// wears its name, localized by the UI language).
    pub language: String,
    /// 页数: the presented page count; drawn only when
    /// > 0, as the row has always drawn it.
    pub pages: Option<i64>,
    /// 多语言条目 (line VF, the #31 version cards): one
    /// (language, page count) pair per language group of
    /// the version the card presents, in the caller's
    /// stable language order. When non-empty, the pairs
    /// take the 语言 / 页数 seats of the row — a version's
    /// languages are many, and the single language/count
    /// pair cannot carry them; the single `language` /
    /// `pages` fields then stay empty. A pair's count is
    /// None while the caller's count read has not landed
    /// for that group: the language chip then stands
    /// alone, as the old overview printed the code alone.
    pub lang_pages: Vec<(String, Option<i64>)>,
    /// Render a separate 缺译 chip after the actual language(s).
    pub missing: bool,
    /// Component switch for the 草稿 tag (default on;
    /// the #30 wall turns it off).
    pub show_draft: bool,
    /// Component switch for the 页数 tag (default on;
    /// the #30 wall turns it off).
    pub show_pages: bool,
}

impl Default for CardTags {
    fn default() -> Self {
        CardTags {
            version: String::new(),
            version_accent: false,
            empty: false,
            draft: false,
            language: String::new(),
            pages: None,
            lang_pages: Vec::new(),
            missing: false,
            show_draft: true,
            show_pages: true,
        }
    }
}

/// Use the same normalized language identity for covers and every entry.
pub(super) fn card_lang_code(raw: &str) -> String {
    lang_code_of(raw).trim().to_ascii_lowercase().replace('_', "-")
}

pub(super) fn language_falls_back(actual: &str, requested: &str) -> bool {
    !actual.trim().is_empty() && !requested.trim().is_empty()
        && card_lang_code(actual) != card_lang_code(requested)
}

/// Check the entire composition, including entries after a matching cover.
pub(super) fn fallback_languages(entries: &[Value], requested: &str) -> Vec<String> {
    let want = card_lang_code(requested);
    let mut languages = Vec::new();
    if !want.is_empty() {
        for entry in entries {
            let Some(raw) = entry["language"].as_str() else { continue };
            let code = card_lang_code(raw);
            if !code.is_empty() && code != want && !languages.contains(&code) {
                languages.push(code);
            }
        }
    }
    languages
}

pub(super) fn version_chip(ui: &mut egui::Ui, label: &str, clickable: bool) -> bool {
    let label = label.trim();
    if label.is_empty() { return false; }
    let response = chip_with_sense(ui, label, palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG,
        if clickable { egui::Sense::click() } else { egui::Sense::hover() });
    clickable && response.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr("历史版本")).clicked()
}

impl CardTags {
    pub(super) fn for_showroom(row: &Value, requested: &str) -> Self {
        // No canon_entries field = facts not carried (org row):
        // not evidence of an empty page set.
        match row["canon_entries"].as_array() {
            Some(entries) => Self::for_entries(entries, requested),
            None => Self::default(),
        }
    }

    pub(super) fn for_entries(entries: &[Value], requested: &str) -> Self {
        if entries.is_empty() {
            return Self { empty: true, ..Self::default() };
        }
        Self::from_fallbacks(fallback_languages(entries, requested))
    }

    pub(super) fn from_fallbacks(languages: Vec<String>) -> Self {
        Self {
            missing: !languages.is_empty(),
            lang_pages: languages.into_iter().map(|lang| (lang, None)).collect(),
            ..Self::default()
        }
    }

    // The standing card and the drag preview consume this same ordered list.
    pub(super) fn visit(&self, mut draw: impl FnMut(String, egui::Color32, egui::Color32)) {
        let neutral = palette_color(CHIP_GRAY_FG);
        let warning = palette_color(CHIP_ORANGE_FG);
        if !self.version.trim().is_empty() {
            if self.version_accent {
                draw(self.version.clone(), egui::Color32::WHITE, ACCENT);
            } else {
                draw(self.version.clone(), neutral, CHIP_GRAY_BG);
            }
        }
        if self.draft && self.show_draft {
            draw(tr("草稿").into(), warning, CHIP_ORANGE_BG);
        }
        let page_label = |n: i64| craft_i18n::fmt(tr("{n} 页"), &[("n", &n.to_string())]);
        for (lang, count) in &self.lang_pages {
            if lang.is_empty() || *count == Some(0) { continue; }
            draw(lang_display_name(lang), neutral, CHIP_GRAY_BG);
            if let Some(n) = count.filter(|n| self.show_pages && *n > 0) {
                draw(page_label(n), neutral, CHIP_GRAY_BG);
            }
        }
        if self.lang_pages.is_empty() && !self.language.is_empty() && !self.empty {
            draw(lang_display_name(&self.language), neutral, CHIP_GRAY_BG);
        }
        if let Some(n) = self.pages.filter(|n| self.show_pages && *n > 0) {
            draw(page_label(n), neutral, CHIP_GRAY_BG);
        }
        if self.empty {
            draw(tr("暂无页面").into(), neutral, CHIP_GRAY_BG);
        } else if self.missing {
            draw(tr("缺译").into(), warning, CHIP_ORANGE_BG);
        }
    }
}

pub(super) fn card_tags(ui: &mut egui::Ui, tags: &CardTags) {
    tags.visit(|text, fg, bg| chip(ui, &text, fg, bg));
}

/// The tag row of the unified picture card (user ruling
/// 2026-11-28: the three walls' cards are one card — thumbnail
/// on top, the name in the middle, tags at the bottom; the
/// four-tag merge of user ruling 2026-12-06 23:08 above).
/// The four merged tags lead in their fixed order, the
/// caller's own chips （复核标， zone, folder, status…)
/// follow, in the one shared construction — no wall
/// improvises its own bottom row any more.
pub(super) fn card_tag_row(ui: &mut egui::Ui, tags: &CardTags, add: impl FnOnce(&mut egui::Ui)) {
    card_tag_row_with_link(ui, tags, "", add);
}

/// A version link occupies the same leading slot as a static version tag.
/// Returning the click keeps navigation outside the shared paint code.
pub(super) fn card_tag_row_with_link(
    ui: &mut egui::Ui,
    tags: &CardTags,
    link: &str,
    add: impl FnOnce(&mut egui::Ui),
) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(CARD_TAG_GAP, 5.0);
        let clicked = version_chip(ui, link, true);
        card_tags(ui, tags);
        add(ui);
        clicked
    }).inner
}

/// The 全部 wall's source marker (user ruling 2026-11-30):
/// merged entries carry their owning zone's label in `_src`,
/// and each zone card's tag row leads its caller chips with
/// it, so a card on the merged wall says where it lives
/// （公共 / 我的 / 分享 / 群组）. Zone walls never stamp
/// `_src`, so this is a no-op there. The chip rides the tag
/// row only — the content area grows no zone heading. The
/// stored label stays the Chinese zone literal (written at
/// merge time); translation happens here, at read time, so
/// the four zone labels render in the UI language while any
/// other value passes through `tr`'s fallback unchanged.
pub(super) fn src_zone_chip(ui: &mut egui::Ui, item: &Value) {
    let label = s(item, "_src");
    if !label.is_empty() {
        chip(ui, tr(&label), palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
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
    /// Drafts keep the same geometry. StdCard paints their dashed outline last.
    Draft,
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
        frame = frame.stroke(egui::Stroke::new(CARD_STROKE_W, ACCENT));
    } else if variant == CardVariant::Rejected {
        frame = frame.stroke(egui::Stroke::new(CARD_STROKE_W, palette_color(ROSE)));
    } else if let Some(color) = scope {
        frame = frame.stroke(egui::Stroke::new(CARD_STROKE_W, color));
    }
    if variant == CardVariant::Draft {
        // Over the selected stroke too: a selected draft
        // wears ACCENT dashes, painted by the caller —
        // the frame's own stroke only ever stands aside.
        frame = frame.stroke(egui::Stroke::new(
            CARD_STROKE_W,
            egui::Color32::TRANSPARENT,
        ));
    }
    frame.show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), add)
            .inner
    })
}

pub(super) fn std_list_card(
    ui: &mut egui::Ui,
    selected: bool,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::InnerResponse<()> {
    standard_card(ui, selected, None, false, add)
}

/// The one body height of the unified picture card (user
/// ruling 2026-11-28): every wall's card is cover + this much
/// body — title line, tag row, and the frame's padding. The
/// index overview's long-standing value; the content wall's
/// larger allowance and the showroom's zero both converge here.
const CARD_BODY_H: f32 = 74.0;
pub(super) const CARD_GAP: f32 = 12.0;
pub(super) const CARD_MIN_WIDTH: f32 = 280.0;
pub(super) const CARD_CHIP_HEIGHT: f32 = 20.0;
pub(super) const CARD_TAG_GAP: f32 = 8.0;
pub(super) const CARD_CHIP_FONT: f32 = 11.0;
pub(super) const CARD_CHIP_PAD: f32 = 7.0;
pub(super) const CARD_CHIP_RADIUS: f32 = 4.0;
pub(super) const CARD_TITLE_SIZE: f32 = 13.0;
const CARD_PADDING: egui::Margin = egui::Margin { left: 12, right: 12, top: 11, bottom: 12 };

pub(super) fn card_height(width: f32) -> f32 {
    let inset = 2.0 * CARD_STROKE_W;
    (width - inset).max(1.0) * 9.0 / 16.0 + CARD_BODY_H + inset
}

pub(super) fn card_grid(available: f32) -> (usize, f32) {
    showroom_columns_for_width(available, CARD_MIN_WIDTH)
}

/// 标准卡的规格（用户 2026-11-30 定名「标准卡」，代码名
/// std_card）：以索引总览（20）卡为基准的全站共用墙卡。
pub(super) struct StdCard<'a> {
    pub(super) width: f32,
    pub(super) title: &'a str,
    pub(super) cover: &'a str,
    /// Which page of the cover version the cover slot
    /// paints. Wall cards name a version and show its first
    /// page (0); the #105 rail cards name one specific page
    /// of a version — the bound page itself — so they pass
    /// its slot.
    pub(super) cover_page: usize,
    /// The language group the cover page belongs to, when
    /// the cover version is a canonical multi-language
    /// bundle and the card names a page outside the
    /// presentation group (the #105 rail's other-language
    /// modules): the cover resolves inside that group
    /// instead of the preference chain. None = the
    /// standing resolution every wall card uses.
    pub(super) cover_lang: Option<&'a str>,
    /// The canonical presentation (showroom item id) the
    /// cover paints when the cover version is not in the
    /// local library — an org demo not yet landed: its
    /// first flattened page through `presentation_thumb`.
    /// None = the local cover version is the only source
    /// (every non-showroom wall, and landed demos).
    pub(super) cover_presentation: Option<&'a str>,
    pub(super) selected: bool,
    pub(super) scope: Option<egui::Color32>,
    pub(super) variant: CardVariant,
    /// 剪切态（用户裁定 2026-12-21）：本卡正躺在剪切
    /// 载荷里——整卡变淡＋虚线框（paint_cut_state）。
    /// 调用方渲染时查 ClipboardManager::is_cut 现填，
    /// 不缓存；无剪切来源的面（回收站等）恒 false。
    pub(super) cut: bool,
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
    paint_tex_rounded_tinted(painter, tex, rect, corner_radius, egui::Color32::WHITE);
}

/// paint_tex_rounded with a tint (drag-float batch,
/// 2026-12-21): the RectShape fill IS the texture tint, so
/// a translucent tint genuinely fades the cover pixels —
/// the same mechanism paint_page_drag_ghost's alpha-205
/// `Painter::image` tint rides, in the rounded form. This
/// is how the drag float reaches its ~0.72 opacity on the
/// cover; `Ui::set_opacity` is NOT used (it would mutate
/// the caller's shared Ui and leak into whatever the wall
/// paints next on it).
pub(super) fn paint_tex_rounded_tinted(
    painter: &egui::Painter,
    tex: egui::TextureId,
    rect: egui::Rect,
    corner_radius: egui::CornerRadius,
    tint: egui::Color32,
) {
    paint_tex_rounded_uv_tinted(
        painter,
        tex,
        rect,
        corner_radius,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

/// A palette colour at `opacity` (drag-float batch): the
/// per-colour alpha half of the float's fading — fills,
/// strokes and text galleys all paint through this, the
/// cover texture through paint_tex_rounded_tinted's tint,
/// so the whole card fades as one without touching the
/// caller's Ui opacity. gamma_multiply on a premultiplied
/// colour scales rgb and alpha together, which is exactly
/// a fade toward transparent (the armed/cut wash's own
/// technique, one seat over).
pub(super) fn faded(color: egui::Color32, opacity: f32) -> egui::Color32 {
    color.gamma_multiply(opacity.clamp(0.0, 1.0))
}

/// paint_tex_rounded with a named UV window (the product
/// cover image's cover-crop: the image fills the 16:9
/// slot centred, cropped, never stretched).
pub(super) fn paint_tex_rounded_uv(
    painter: &egui::Painter,
    tex: egui::TextureId,
    rect: egui::Rect,
    corner_radius: egui::CornerRadius,
    uv: egui::Rect,
) {
    paint_tex_rounded_uv_tinted(painter, tex, rect, corner_radius, uv, egui::Color32::WHITE);
}

/// paint_tex_rounded_uv with a tint (see
/// paint_tex_rounded_tinted): the one textured-RectShape
/// construction, tinted or not.
pub(super) fn paint_tex_rounded_uv_tinted(
    painter: &egui::Painter,
    tex: egui::TextureId,
    rect: egui::Rect,
    corner_radius: egui::CornerRadius,
    uv: egui::Rect,
    tint: egui::Color32,
) {
    painter.add(
        egui::epaint::RectShape::filled(rect, corner_radius, tint).with_texture(tex, uv),
    );
}

/// The centred cover-crop UV window for painting a
/// `tex_w`×`tex_h` image into `rect` without stretching:
/// the axis that would overflow is cropped symmetrically.
pub(super) fn cover_crop_uv(tex_w: f32, tex_h: f32, rect: egui::Rect) -> egui::Rect {
    if tex_w <= 0.0 || tex_h <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let tex_aspect = tex_w / tex_h;
    let rect_aspect = rect.width() / rect.height();
    if tex_aspect > rect_aspect {
        let keep = rect_aspect / tex_aspect;
        let x0 = (1.0 - keep) / 2.0;
        egui::Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + keep, 1.0))
    } else {
        let keep = tex_aspect / rect_aspect;
        let y0 = (1.0 - keep) / 2.0;
        egui::Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, y0 + keep))
    }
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
    /// faces in the review rows, thumb_ui's are
    /// standalone previews — neither touches a card's corners.
    /// `page` is the cover version's page the slot shows
    /// (StdCard::cover_page): the texture read and the
    /// placeholder's page label both follow it.
    pub(super) fn std_card_cover(
        &mut self,
        ui: &mut egui::Ui,
        cover: &str,
        page: usize,
        width: f32,
    ) {
        self.std_card_cover_lang(ui, cover, page, width, None, None)
    }

    /// std_card_cover with the cover page's language group
    /// named (StdCard::cover_lang): a canonical bundle's
    /// non-presentation group page paints its own pixels,
    /// never the preference group's page at the same slot.
    /// `presentation` (StdCard::cover_presentation) names
    /// the canonical presentation an unlanded org demo's
    /// cover paints through when the cover version is not
    /// local stock: the presentation's flattened page
    /// `page` (the wall cover is page 0).
    pub(super) fn std_card_cover_lang(
        &mut self,
        ui: &mut egui::Ui,
        cover: &str,
        page: usize,
        width: f32,
        lang: Option<&str>,
        presentation: Option<&str>,
    ) {
        let h = width * 9.0 / 16.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
        // Reserve layout for every card, but only request textures for
        // the visible rows and one row ahead/behind the viewport.
        if !ui.clip_rect().expand(h + CARD_BODY_H).intersects(rect) { return; }
        self.paint_std_cover_at(ui, rect, cover, page, lang, presentation, 1.0, None);
    }

    /// The cover slot painted into a caller-named rect, no
    /// allocation (drag-float batch, 2026-12-21): the one
    /// texture path behind std_card_cover_lang, extracted
    /// so the drag float (drag.rs `paint_drag_float`) can
    /// paint the very same cover — presentation thumb,
    /// `img:` product image cover-cropped, version thumb,
    /// placeholder ground + page label — at the pointer,
    /// at `opacity`, without a second texture logic. `rect`
    /// is the whole cover slot (the frame-flush rect); the
    /// stroke inset (cover_top_rect) is applied here, as
    /// the allocated form always did. No viewport culling:
    /// the allocated form culls before calling; a float
    /// must paint wherever the pointer stands.
    /// `placeholder_title`: when no cover texture stands
    /// and the cover names nothing (empty cover) the placeholder
    /// ground carries this title centred instead of
    /// standing blank — the float's no-empty-frame rule;
    /// the standing card passes None and keeps its plain
    /// ground / page label exactly as before.
    pub(super) fn paint_std_cover_at(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        cover: &str,
        page: usize,
        lang: Option<&str>,
        presentation: Option<&str>,
        opacity: f32,
        placeholder_title: Option<&str>,
    ) {
        let inner = cover_top_rect(rect);
        let painter = ui.painter();
        let tint = faded(egui::Color32::WHITE, opacity);
        if let Some(item_id) = presentation {
            let lang = self.pref_lang();
            if let Some(tex) = self.presentation_thumb(item_id, page, &lang) {
                paint_tex_rounded_tinted(painter, tex.id(), inner, COVER_TOP_RADIUS, tint);
                return;
            }
        } else if let Some(hash) = cover.strip_prefix("img:") {
            // A product cover image (cover_ref `img:<hash>`,
            // user ruling 2026-12-13): a local image file,
            // cover-cropped into the slot, language-neutral
            // — never the version thumbnail channel, never
            // a page label while it decodes.
            if let Some(tex) = self.product_image_thumb(hash) {
                let [tw, th] = tex.size();
                let uv = cover_crop_uv(tw as f32, th as f32, inner);
                paint_tex_rounded_uv_tinted(
                    painter,
                    tex.id(),
                    inner,
                    COVER_TOP_RADIUS,
                    uv,
                    tint,
                );
                return;
            }
            painter.rect_filled(
                inner,
                COVER_TOP_RADIUS,
                faded(palette_color(HOVER_BG), opacity),
            );
            return;
        } else if !cover.is_empty() {
            if let Some(tex) = self.thumb_lang(cover, page, lang) {
                paint_tex_rounded_tinted(painter, tex.id(), inner, COVER_TOP_RADIUS, tint);
                return;
            }
        }
        painter.rect_filled(
            inner,
            COVER_TOP_RADIUS,
            faded(palette_color(HOVER_BG), opacity),
        );
        if cover.is_empty() {
            if let Some(title) = placeholder_title {
                if !title.is_empty() {
                    let color = faded(palette_color(TEXT_WEAK), opacity);
                    let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let g = painter.layout(
                        title.to_string(),
                        font,
                        color,
                        (inner.width() - 24.0).max(24.0),
                    );
                    let pos = egui::pos2(
                        inner.center().x - g.size().x / 2.0,
                        inner.center().y - g.size().y / 2.0,
                    );
                    painter
                        .with_clip_rect(painter.clip_rect().intersect(inner))
                        .galley(pos, g, color);
                }
            }
        } else if !cover.is_empty() {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let page_no = (page + 1).to_string();
            let color = faded(palette_color(TEXT_WEAK), opacity);
            let g = painter.layout_no_wrap(
                craft_i18n::fmt(tr("第 {n} 页"), &[("n", page_no.as_str())]),
                font,
                color,
            );
            painter.galley(
                egui::pos2(
                    inner.center().x - g.size().x / 2.0,
                    inner.center().y - g.size().y / 2.0,
                ),
                g,
                color,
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
        let draft = card.variant == CardVariant::Draft;
        let cut = card.cut;
        let selected = card.selected;
        // StdCard::width is the card's OUTER width (user
        // reports 2026-12-22: #30's seam drifted left
        // 3px per column and every card narrowed while a
        // drag stood armed). egui Frame geometry counts
        // the stroke on both sides, so content sized at
        // card.width made the painted card card.width+3
        // wide: walls synthesizing slot rects at
        // card.width pitch (#30) anchored their seam on
        // rects drifting from the painted cards, and the
        // armed-drag slot child Ui (max_rect = the slot)
        // squeezed the stroke back out, narrowing every
        // card by 3px for the drag's whole life. Content
        // takes width minus the stroke footprint, so the
        // painted card, its slot and its seam geometry
        // all read the one declared width.
        let content_w = (card.width - 2.0 * CARD_STROKE_W).max(1.0);
        let resp = standard_card_v(ui, card.selected, card.scope, true, card.variant, |ui| {
            ui.set_width(content_w);
            ui.set_min_height(card_height(card.width) - 2.0 * CARD_STROKE_W);
            ui.spacing_mut().item_spacing.y = 0.0;
            let cover_rect = ui
                .allocate_ui(egui::vec2(content_w, content_w * 9.0 / 16.0), |ui| {
                    self.std_card_cover_lang(
                        ui,
                        card.cover,
                        card.cover_page,
                        content_w,
                        card.cover_lang,
                        card.cover_presentation,
                    );
                })
                .response
                .rect;
            egui::Frame::NONE
                .inner_margin(CARD_PADDING)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(CARD_TAG_GAP, 5.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(card.title).strong().size(CARD_TITLE_SIZE))
                            .truncate(),
                    );
                    body(self, ui);
                });
            cover_rect
        });
        let rect = resp.response.rect;
        if !selected && !draft && !cut && matches!(card.variant, CardVariant::Normal | CardVariant::Mine)
            && card.scope.is_none() && ui.rect_contains_pointer(rect)
        {
            ui.painter().rect_stroke(rect, CARD_RADIUS as f32,
                egui::Stroke::new(CARD_STROKE_W, ACCENT.gamma_multiply(0.65)),
                egui::StrokeKind::Inside);
        }
        if cut {
            paint_cut_state(ui, rect, CARD_RADIUS as f32, selected);
        }
        if draft {
            dashed_card_border(ui.painter(), rect, CARD_RADIUS as f32,
                if selected { ACCENT } else { palette_color(CHIP_ORANGE_FG) }, CARD_STROKE_W);
        }
        resp
    }
}

/// ============================================================
/// 标准卡手势（std card gestures）：卡片是一个标准状态
/// （用户裁定 2026-12-06 21:42／21:44）——单击只出选中
/// 信号、双击才出下钻信号，语义收在标准卡组件一处；
/// 各墙只消费信号，不再各自解读原始点击。
/// ============================================================

/// The standard card's gesture signals (user rulings
/// 2026-12-06 21:42 and 21:44): a card is a standard
/// state — one click raises the SELECT signal and
/// nothing more, a double click raises the OPEN
/// (drill-in) signal, and the reading lives here, in
/// the card component, exactly once. A double click's
/// second press is also a plain click to egui, so on
/// the opening frame both signals stand; walls consume
/// OPEN first (the standing `if open … else if select …`
/// chain), which is what keeps a drill from landing as
/// a bare selection change where a wall gives its open
/// a condition of its own. `response` rides along for
/// everything the two signals do not carry: drag start,
/// hover, the context menu.
pub(super) struct CardSignals {
    /// 单击：只选中。
    pub select: bool,
    /// 双击：进入下钻页。键盘镜像（Q7，2026-12-19）：卡片
    /// 持有键盘焦点时 Enter 与双击同义（下钻），Space 与
    /// 单击同义（选中，egui 的 clicked 已含键盘激活）。
    pub open: bool,
    /// 本帧的 open 来自键盘 Enter（而非双击）：无下钻落点
    /// 的面（回收站）据此把 Enter 落为选中，不吞键。
    pub enter: bool,
    /// The raw response the signals were read off.
    pub response: egui::Response,
}

/// The keyboard-open verdict (Q7): Enter opens only the
/// card that holds keyboard focus — an Enter meant for a
/// text field or a button elsewhere never drills a card
/// behind it.
pub(super) fn card_enter_open(focused: bool, enter_pressed: bool) -> bool {
    focused && enter_pressed
}

/// The focus ring's rect (Q7): the card rect grown by a
/// fixed band so the ring stands clear of the card's own
/// 1.5px state border (selected / rejected / scope) —
/// focus is a second, outer signal and never recolours
/// or rewidths the state border itself.
pub(super) fn focus_ring_rect(rect: egui::Rect) -> egui::Rect {
    rect.expand(2.5)
}

/// Paint the keyboard focus ring for a custom interact
/// (Q7 键盘与无障碍全扫): every hand-painted card / row /
/// tile that takes Tab focus calls this one seat, so a
/// focused card is visible on every face — the frame's
/// selected stroke alone could not say it (a focused but
/// unselected card looked exactly like a resting one).
/// Paint-only: no layout moves, the 1.5px state border
/// keeps its width and colour in every state.
pub(super) fn paint_focus_ring(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            focus_ring_rect(response.rect),
            radius + 2.5,
            egui::Stroke::new(CARD_STROKE_W, ACCENT),
            egui::StrokeKind::Outside,
        );
    }
}

impl CardSignals {
    /// Classify a response a card already holds (the
    /// product wall reads its gestures off the card
    /// frame's own response instead of a second
    /// interact).
    pub(super) fn classify(response: egui::Response) -> CardSignals {
        let enter = card_enter_open(
            response.has_focus(),
            response
                .ctx
                .input(|i| i.key_pressed(egui::Key::Enter)),
        );
        CardSignals {
            select: response.clicked(),
            open: response.double_clicked() || enter,
            enter,
            response,
        }
    }
}

/// Sense a standard card's gestures over `rect`: the
/// one interact a wall's card click goes through, so
/// the click / double-click reading exists exactly
/// once, in the component.
pub(super) fn std_card_signals(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    sense: egui::Sense,
) -> CardSignals {
    let signals = CardSignals::classify(ui.interact(rect, id, sense));
    // Q7: the shared card seat paints the focus ring, so
    // every wall that senses through here shows Tab focus
    // without a per-face painter.
    paint_focus_ring(ui, &signals.response, CARD_RADIUS as f32);
    signals
}

#[cfg(test)]
mod q7_focus_tests {
    use super::*;

    #[test]
    fn enter_opens_only_the_focused_card() {
        assert!(card_enter_open(true, true));
        assert!(!card_enter_open(false, true));
        assert!(!card_enter_open(true, false));
        assert!(!card_enter_open(false, false));
    }

    #[test]
    fn focus_ring_stands_clear_of_the_state_border() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 80.0));
        let ring = focus_ring_rect(rect);
        assert_eq!(ring.min, egui::pos2(7.5, 17.5));
        assert_eq!(ring.max, egui::pos2(112.5, 102.5));
        // The ring never shrinks into the card: the state
        // border keeps its own band in every state.
        assert!(ring.contains_rect(rect));
    }
}

/// One node of a card context menu (line WS): the shared
/// construction every card face's right-click menu now
/// rides. A face declares its menu as data — the items it
/// already offers elsewhere (a card-face button, a
/// double-click landing), with the same gating computed
/// before the call: a gated-off entry is simply not pushed,
/// a greyed one is pushed disabled — and reads back the
/// picked item's caller-assigned `id`. The construction
/// itself (min width, row rendering, close on pick, the
/// submenu recursion) lives here exactly once; no face
/// hand-rolls `context_menu` over a card any more. (The
/// folder tree's menu is the one standing exception: its
/// colour-swatch submenu is a painted construction, not
/// text nodes, and stays hand-written in folders.rs.)
pub(super) enum CardMenuNode<'a> {
    /// A clickable row. `enabled: false` greys it (the
    /// standing greyed-entry caliber, e.g. 修订语言 with
    /// its gate closed); a disabled row never picks.
    Item {
        id: usize,
        label: &'a str,
        enabled: bool,
        tone: MenuTone,
    },
    /// A text submenu of further nodes. `enabled: false`
    /// greys the whole submenu (the #31 version card's
    /// move seats at the wall's ends, its merge seat on a
    /// one-version wall).
    Submenu {
        label: &'a str,
        enabled: bool,
        items: Vec<CardMenuNode<'a>>,
    },
    /// A non-clickable text row (a state line, e.g. the
    /// module wall's 待合并来源 marker).
    Label(&'a str),
    Separator,
}

impl<'a> CardMenuNode<'a> {
    pub(super) fn item(id: usize, label: &'a str) -> Self {
        Self::item_enabled(id, label, true)
    }

    pub(super) fn item_enabled(id: usize, label: &'a str, enabled: bool) -> Self {
        Self::Item { id, label, enabled, tone: MenuTone::Normal }
    }

    pub(super) fn choice(id: usize, label: &'a str, current: bool, new_group: bool) -> Self {
        let tone = if current {
            MenuTone::Selected
        } else if new_group {
            MenuTone::NewGroup
        } else {
            MenuTone::Normal
        };
        Self::Item { id, label, enabled: !current, tone }
    }

    pub(super) fn danger(id: usize, label: &'a str, enabled: bool) -> Self {
        Self::Item { id, label, enabled, tone: MenuTone::Danger }
    }

    pub(super) fn submenu(label: &'a str, items: Vec<CardMenuNode<'a>>) -> Self {
        CardMenuNode::Submenu {
            label,
            enabled: true,
            items,
        }
    }

    pub(super) fn submenu_enabled(
        label: &'a str,
        enabled: bool,
        items: Vec<CardMenuNode<'a>>,
    ) -> Self {
        CardMenuNode::Submenu {
            label,
            enabled,
            items,
        }
    }
}

/// Show `nodes` as the context menu of `response` and
/// return the picked item's id, if any. The caller applies
/// the pick after the call, in the action-collection
/// pattern every wall already keeps.
pub(super) fn card_context_menu(
    response: &egui::Response,
    min_width: f32,
    nodes: &[CardMenuNode<'_>],
) -> Option<usize> {
    let mut picked: Option<usize> = None;
    response.context_menu(|ui| {
        card_menu_nodes(ui, min_width, nodes, &mut picked);
        if picked.is_some() {
            ui.close();
        }
    });
    picked
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuTone {
    Normal,
    Selected,
    NewGroup,
    Danger,
    Branch,
}

pub(super) fn prepare_context_menu(ui: &mut egui::Ui, min_width: f32) {
    ui.set_min_width(min_width.max(176.0));
    ui.spacing_mut().button_padding = egui::vec2(10.0, 4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.spacing_mut().interact_size.y = 30.0;
}

/// Paint behind the native button so focus, accessibility and keyboard
/// activation still use the same response as pointer interaction.
pub(super) fn context_row(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    tone: MenuTone,
) -> egui::Response {
    let selected = tone == MenuTone::Selected;
    let accent = if ui.visuals().dark_mode { ACCENT_DEEP } else { ACCENT };
    let fg = match tone {
        MenuTone::Selected => accent,
        MenuTone::Danger if enabled => palette_color(ROSE),
        _ => palette_color(TEXT_MAIN),
    };
    let mut button = egui::Button::new(egui::RichText::new(label).size(14.0).color(fg))
        .frame(true)
        .stroke(egui::Stroke::NONE)
        .fill(egui::Color32::TRANSPARENT);
    if selected {
        button = button.selected(true);
    } else if tone == MenuTone::NewGroup {
        button = button.right_text(
            egui::RichText::new(tr("新建组")).size(11.5).color(palette_color(TEXT_FAINT)),
        );
    } else if tone == MenuTone::Branch {
        button = button.right_text(egui::menu::SubMenuButton::arrow_atom(None));
    }
    let background = ui.painter().add(egui::Shape::Noop);
    // A selected language is read-only, but must remain fully legible.
    let alpha = ui.visuals().disabled_alpha;
    if selected && !enabled {
        ui.visuals_mut().disabled_alpha = 1.0;
    }
    let response = ui.add_enabled(enabled, button);
    if selected && !enabled {
        ui.visuals_mut().disabled_alpha = alpha;
    }
    let open = tone == MenuTone::Branch && egui::menu::MenuState::from_ui(ui, |state, _| {
        state.open_item == Some(egui::menu::SubMenu::id_from_widget_id(response.id))
    });
    let hot = enabled && (open || response.hovered() || response.has_focus());
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let fade = ui.ctx().animate_bool_with_time(response.id.with("menu-hover"), hot, 0.11);
    let pressed = response.is_pointer_button_down_on();
    let tint = match tone {
        MenuTone::Danger => palette_color(ROSE),
        MenuTone::Selected => accent,
        _ => palette_color(TEXT_MAIN),
    };
    let base = if selected { 0.16 } else { 0.0 };
    let strength = if pressed { 0.14 } else { fade * 0.085 };
    ui.painter().set(
        background,
        egui::Shape::rect_filled(response.rect, 5.0, tint.gamma_multiply(base + strength)),
    );
    response
}

fn card_menu_nodes(
    ui: &mut egui::Ui,
    min_width: f32,
    nodes: &[CardMenuNode<'_>],
    picked: &mut Option<usize>,
) {
    prepare_context_menu(ui, min_width);
    let max_height = (ui.ctx().content_rect().height() - 40.0).max(96.0);
    let height: f32 = nodes.iter().map(|node| match node {
        CardMenuNode::Separator => 11.0,
        _ => 32.0,
    }).sum();
    if height > max_height {
        egui::ScrollArea::vertical()
            .max_height(max_height)
            .auto_shrink([true, true])
            .show(ui, |ui| {
                prepare_context_menu(ui, min_width);
                card_menu_rows(ui, nodes, picked);
            });
    } else {
        card_menu_rows(ui, nodes, picked);
    }
}

fn card_menu_rows(ui: &mut egui::Ui, nodes: &[CardMenuNode<'_>], picked: &mut Option<usize>) {
    let mut has_rows = false;
    let mut divide = false;
    for node in nodes {
        if divide && !matches!(node, CardMenuNode::Separator) {
            ui.add(egui::Separator::default().spacing(9.0));
            divide = false;
        }
        match node {
            CardMenuNode::Item { id, label, enabled, tone } => {
                if context_row(ui, label, *enabled, *tone).clicked() {
                    *picked = Some(*id);
                }
            }
            CardMenuNode::Submenu { label, enabled, items } => {
                let row = context_row(ui, label, *enabled, MenuTone::Branch);
                // A disabled branch is greyed AND inert: its
                // submenu never opens.
                if *enabled {
                    egui::menu::SubMenu::new().show(ui, &row, |ui| {
                        card_menu_nodes(ui, 176.0, items, picked);
                    });
                }
            }
            CardMenuNode::Label(text) => {
                ui.label(egui::RichText::new(*text).size(12.0).color(palette_color(TEXT_FAINT)));
            }
            CardMenuNode::Separator => {
                divide = has_rows;
                continue;
            }
        }
        has_rows = true;
    }
}

/// The six-ability menu segment (line S6, user ruling
/// 2026-12-15: 有卡片处六能力全支持 — 插入缝 / 拖拽排序
/// ride the card's own seam and drag seats; 删除 / 复制 /
/// 剪切 / 粘贴 ride this ONE segment, inserted verbatim
/// into every card face's context menu so no face
/// hand-writes the four rows again). A face declares only
/// the enablement, computed from its selection and the
/// app clipboard's payload kind: `Some(true)` live,
/// `Some(false)` greyed (the capability stands on the
/// card but its gate is shut — nothing selected, or the
/// clipboard payload has no landing on this face),
/// `None` omitted (the row does not exist on this card:
/// another member's content whose delete is not this
/// face's to offer, a read-only card's delete). The
/// delete label is the face's permission verdict (user
/// ruling 2026-12-15, fifth item): own content 删除,
/// an own share or an admin-managed organisation item
/// 下架, another member's item 从列表移除 — the segment
/// only wears the word; the pick's landing stays the
/// face's standing handler. Pick ids are `base` +
/// SIX_*; faces pick a base clear of their own ids.
/// Right-clicking an unselected card selects it first
/// (the face's own plain-click selection, applied on
/// `response.secondary_clicked()` before the menu
/// renders) — the segment's enablement then reads the
/// selection the pick will act on.
pub(super) const SIX_COPY: usize = 0;
pub(super) const SIX_CUT: usize = 1;
pub(super) const SIX_PASTE: usize = 2;
pub(super) const SIX_DELETE: usize = 3;

#[derive(Clone, Copy)]
pub(super) struct SixAbility {
    pub copy: Option<bool>,
    pub cut: Option<bool>,
    pub paste: Option<bool>,
    pub delete: Option<bool>,
    /// The delete row's word (see above); 删除 unless the
    /// face's permission split names 下架 / 从列表移除.
    pub delete_label: &'static str,
}

impl SixAbility {
    pub(super) fn new(
        copy: Option<bool>,
        cut: Option<bool>,
        paste: Option<bool>,
        delete: Option<bool>,
    ) -> Self {
        SixAbility {
            copy,
            cut,
            paste,
            delete,
            delete_label: tr("删除"),
        }
    }

    pub(super) fn delete_label(mut self, label: &'static str) -> Self {
        self.delete_label = label;
        self
    }
}

/// Build the segment as menu nodes: a separator, then
/// 复制 / 剪切 / 粘贴 / 删除 in the standing order,
/// omitting `None` rows. Faces extend their node list
/// with this; a face whose menu already ends in a
/// separator still takes the segment whole (the double
/// rule reads as one block boundary, never two menus).
pub(super) fn six_ability_nodes(
    base: usize,
    ability: SixAbility,
) -> Vec<CardMenuNode<'static>> {
    let mut nodes = vec![CardMenuNode::Separator];
    if let Some(enabled) = ability.copy {
        nodes.push(CardMenuNode::item_enabled(
            base + SIX_COPY,
            tr("复制"),
            enabled,
        ));
    }
    if let Some(enabled) = ability.cut {
        nodes.push(CardMenuNode::item_enabled(
            base + SIX_CUT,
            tr("剪切"),
            enabled,
        ));
    }
    if let Some(enabled) = ability.paste {
        nodes.push(CardMenuNode::item_enabled(
            base + SIX_PASTE,
            tr("粘贴"),
            enabled,
        ));
    }
    if let Some(enabled) = ability.delete {
        nodes.push(CardMenuNode::danger(
            base + SIX_DELETE,
            ability.delete_label,
            enabled,
        ));
    }
    nodes
}

impl App {
    /// The app clipboard's payload kind for the segment's
    /// paste enablement (line S6): a face greys 粘贴
    /// unless the standing payload has a landing on it —
    /// page references land on page lists, entries and
    /// versions on the index face. Read-only; the paste
    /// itself stays each face's standing service.
    pub(super) fn clip_payload_kind(&self) -> Option<&'static str> {
        use crate::page_ref_state::ClipPayload;
        self.page_ref.clipboard.current().map(|clip| match clip.payload {
            ClipPayload::PageRefs(_) => "pages",
            ClipPayload::Entries(_) => "entries",
            ClipPayload::Versions(_) => "versions",
            ClipPayload::Modules(_) => "modules",
            ClipPayload::Indexes(_) => "indexes",
            ClipPayload::Presentations(_) => "presentations",
            ClipPayload::LanShares(_) => "lan_shares",
            ClipPayload::Cards { .. } => "cards",
        })
    }

    /// Whether the clipboard payload lands on `face` —
    /// S3's paste table is the one judge; the six-ability
    /// segment's paste enablement reads it, never a
    /// per-face payload guess (line S6).
    pub(super) fn clip_paste_compatible(
        &self,
        face: crate::page_ref_state::PasteFace,
    ) -> bool {
        self.page_ref.clipboard.current().is_some_and(|clip| {
            use crate::page_ref_state::{ClipOp, PasteRoute, paste_route};
            match paste_route(clip.payload.kind(), face) {
                PasteRoute::ModuleIntoVersionZone => clip.op == ClipOp::Cut,
                route => route.is_compatible(),
            }
        })
    }
}

/// ============================================================
/// 标准标题（std_title）：以普通视图（104）标题行为基准的
/// 全站共用标题行（用户 2026-12-01 定名，与标准卡 std_card
/// 同例）。几何：行距内容区上方 20（页面 body 的顶边距，本
/// 组件不自加）、距下方内容 5+15（item_spacing 5 +
/// add_space(15)、尾随间距归零——由行后的收尾组成，三页现
/// 行 B 段同一口径）。左侧是标题本体，一处实现
/// （App::std_title），缩略（100）/ 备注（101）/ 普通（104）
/// 三页调用；行右侧是各页自有元素（缩略视图的缓存钮等），经
/// right 闭包以 right_to_left 填入，不在组件内。模块详情
/// （31）的名字槽取同一文本口径（std_title_text），其行机与
/// 保存通道是它自己的（见 content_detail.rs 的
/// unit_header_ui）。
/// 标题可双击重命名：就地编辑走全站共用的改名编辑口径
/// （flow_edit_field 一族：LEFT_CENTER、按内容量宽、28px
/// 行高、聚焦一次、Esc 先于失焦判定、失焦提交），提交按
/// 宿主走各自的改名通道（StdTitleRename）：稿件走演示稿
/// 通道（POST /v1/showroom/{id}/rename）；canonical 索引走
/// CanonicalIndex 通道（线 YQ：PUT /v1/module-indexes/{id}
/// 全量三元组——先回读记录、只换名，落点与 DF4 管理对话
/// 框的改名同门）；临时页序没有单一可改名
/// 对象，不给改名（同一行机的展示形态，双击无动作）。
/// ============================================================

/// The std_title's text caliber — the title kit's page
/// caliber (widgets.rs `title_text`: 18px strong in the
/// main text colour), kept under this name for the
/// standing call sites; the style itself is defined once
/// in the title kit (user ruling 2026-12-06).
pub(super) fn std_title_text(text: &str) -> egui::RichText {
    title_text(text)
}

/// Which rename channel a std_title opening's
/// double-click editor commits through (user ruling
/// 2026-12-01 08:46: the title row is the std_title on
/// every host, the rename following the host): Deck for a
/// deck's own title (the original channel), Index for an
/// index's title, None for a title with no single
/// renamable object behind it (a multi-select temporary
/// sequence) — the row then renders in the same form with
/// the editor never opening.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StdTitleRename {
    Deck,
    CanonicalIndex,
    None,
}

/// The std_title's open rename editor (App-held, one at a
/// time): the item being renamed (a deck item or an index,
/// per `rename`) and its staged text.
pub(super) struct DeckTitleEdit {
    pub(super) item_id: String,
    pub(super) text: String,
    /// The channel the commit rides — the channel of the
    /// std_title opening that opened the editor.
    pub(super) rename: StdTitleRename,
    /// The language context stamped by the opening host
    /// (names-by-language, user ruling 2026-12-04): the
    /// name being edited is that language's name, and the
    /// commit carries it so only that language's slot is
    /// written. None = the host had no switched context;
    /// the commit then carries no lang and the write
    /// lands on the standing name caliber.
    pub(super) lang: Option<String>,
}

impl App {
    /// 标准标题本体（稿件通道）：左侧标题（或打开时的就地
    /// 编辑器），右侧是调用方的自有元素（right 闭包）。
    /// `item` 是本页帧持有的条目克隆——提交成功时组件把新
    /// 名写回这份克隆，本页即时生效；墙面列表与栈内其他
    /// 帧的克隆由 apply_deck_title 一并同步。非稿件宿主走
    /// std_title_chan（同一行机，改名通道按宿主换）。
    pub(super) fn std_title(
        &mut self,
        ui: &mut egui::Ui,
        item: &mut Value,
        lang: Option<String>,
        right: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        self.std_title_chan(ui, item, StdTitleRename::Deck, lang, right);
    }

    /// The std_title row on a non-deck host: the row
    /// machine is the deck form's own — only the
    /// double-click editor's commit channel follows the
    /// host (`rename`), and on the None channel the editor
    /// never opens (the label carries no click sense).
    pub(super) fn std_title_chan(
        &mut self,
        ui: &mut egui::Ui,
        item: &mut Value,
        rename: StdTitleRename,
        lang: Option<String>,
        right: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        self.std_title_chan_chip(ui, item, rename, lang, None, right);
    }

    /// The std_title row carrying the host object's own
    /// review chip beside the title (user ruling
    /// 2026-12-12: the 「需复核」 tag stands in the
    /// original tag position, never on a row of its own —
    /// the product detail's title-row posture). The chip
    /// source is read live by the caller each frame, so a
    /// toolbar toggle shows or clears it in the same
    /// frame's draw.
    pub(super) fn std_title_chan_chip(
        &mut self,
        ui: &mut egui::Ui,
        item: &mut Value,
        rename: StdTitleRename,
        lang: Option<String>,
        title_chip: Option<String>,
        right: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let item_id = s(item, "id");
        // The displayed name resolves through the host's
        // language context (names-by-language): the
        // context language's slot, then the global
        // preference's, then the scalar title.
        let shown_title = self.obj_name(item, "title", lang.as_deref());
        let editing = self
            .deck_title_edit
            .as_ref()
            .is_some_and(|e| e.item_id == item_id && e.rename == rename);
        let mut commit = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            if editing {
                if let Some(edit) = &mut self.deck_title_edit {
                    // The shared rename-editor contract
                    // (flow_edit_field's family): the galley
                    // pinned LEFT_CENTER, the width measured
                    // from the current text, the 28px row
                    // height, focus requested once. The font
                    // follows the display state (18px; TextEdit
                    // has no weight channel, so the strong face
                    // is a declared approximation while editing,
                    // as in idx_edit_field / meta_edit_ui).
                    let font = egui::FontId::new(18.0, egui::FontFamily::Proportional);
                    let measured = ui
                        .painter()
                        .layout_no_wrap(edit.text.clone(), font.clone(), palette_color(TEXT_MAIN))
                        .size()
                        .x;
                    let width = (measured + 28.0).clamp(160.0, ui.available_width().max(160.0));
                    let resp = ui.add_sized(
                        [width, 28.0],
                        egui::TextEdit::singleline(&mut edit.text)
                            .font(font)
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if self.deck_title_edit_focus {
                        resp.request_focus();
                        self.deck_title_edit_focus = false;
                    }
                    // Esc is checked first: egui surrenders
                    // the TextEdit's focus on Escape, and that
                    // blur must not be misread as a commit (the
                    // folder editor's rule).
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        cancel = true;
                    } else if resp.lost_focus() {
                        commit = true;
                    }
                }
            } else if rename == StdTitleRename::None {
                // No rename channel: the title renders in
                // the same form, but the label carries no
                // click sense and no editor ever opens —
                // a double-click is inert.
                ui.add(egui::Label::new(std_title_text(&shown_title)));
            } else {
                let resp = ui
                    .add(
                        egui::Label::new(std_title_text(&shown_title))
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_text("双击重命名");
                if resp.double_clicked() {
                    self.deck_title_edit = Some(DeckTitleEdit {
                        item_id: item_id.clone(),
                        text: shown_title.clone(),
                        rename,
                        lang: lang.clone(),
                    });
                    self.deck_title_edit_focus = true;
                }
            }
            if let Some(source) = &title_chip {
                Self::paint_review_chip(ui, source);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                right(self, ui);
            });
        });
        if cancel {
            self.deck_title_edit = None;
        } else if commit {
            // An untouched buffer closes without a write
            // (commit_meta_edit's discipline).
            let unchanged = self
                .deck_title_edit
                .as_ref()
                .is_some_and(|e| e.text.trim() == shown_title);
            if unchanged {
                self.deck_title_edit = None;
            } else if let Some((id, name)) = self.std_title_edit_commit() {
                if id == item_id {
                    item["title"] = json!(name);
                }
            }
        }
    }

    /// Commit the std_title's rename editor through the
    /// opening host's rename channel: the deck endpoint
    /// (POST /v1/showroom/{id}/rename) for a deck's title,
    /// the canonical index channel for an index's. An
    /// emptied name is refused BEFORE the edit
    /// state is taken, so the editor survives a rejected
    /// commit (the folder editor's audit-L6 rule). On
    /// success returns the (item id, new name) so the
    /// calling surface can write its own item clone back.
    pub(super) fn std_title_edit_commit(&mut self) -> Option<(String, String)> {
        let (item_id, name, rename, edit_lang) = match self.deck_title_edit.as_ref() {
            Some(edit) => (
                edit.item_id.clone(),
                edit.text.trim().to_string(),
                edit.rename,
                edit.lang.clone(),
            ),
            None => return None,
        };
        if name.is_empty() {
            self.say(if matches!(rename, StdTitleRename::CanonicalIndex) {
                "索引名不能为空"
            } else {
                "名称不能为空"
            });
            return None;
        }
        self.deck_title_edit = None;
        match rename {
            StdTitleRename::Deck => {
                // A deck this library does not hold is a
                // server deck. A member never writes the
                // server original: the rename is refused
                // with the landing instruction below.
                // Admin in place (relay model, user ruling
                // 2026-12-04; retired by line VZ and
                // restored by line ZG, user ruling
                // 2026-12-07): an admin renaming a server
                // deck retitles the server row itself — no
                // copy is minted and the view does not
                // switch. The write rides the TM's REST
                // channel (the local dispatch's rename arm
                // never falls through, so a work-channel
                // call could never reach the server), and
                // its landing speaks and applies the title.
                // Scope is the server's word (see
                // org_admin_in_place): a dept_admin whose
                // department does not cover the row's
                // submitter is refused by the server and
                // the refusal speaks as the rename failure.
                // Members are refused below.
                if !self.showroom_is_local(&item_id)
                    && self.org_admin_in_place()
                {
                    let mut body = json!({ "name": name });
                    if let Some(l) = &edit_lang {
                        body["lang"] = json!(l);
                    }
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "POST",
                        format!("/v1/showroom/{item_id}/rename"),
                        Some(body),
                        OrgWriteCtx::new(&format!(
                            "showroom-item:{item_id}"
                        ))
                        .shape(OrgShape::AdminDeckRename {
                            item_id: item_id.clone(),
                            name: name.clone(),
                        }),
                    );
                    return None;
                }
                if !self.showroom_is_local(&item_id) {
                    self.say("组织演示不能直接改名，请先「落地到本地库」再改");
                    return None;
                }
                let rename_id = item_id.clone();
                let mut body = json!({ "name": name });
                if let Some(l) = &edit_lang {
                    body["lang"] = json!(l);
                }
                match self.call_work(
                    "POST",
                    &format!("/v1/showroom/{rename_id}/rename"),
                    Some(body),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        self.apply_deck_title(&rename_id, &name);
                        Some((item_id, name))
                    }
                    Err(e) => {
                        self.msg = format!("重命名失败：{e}");
                        None
                    }
                }
            }
            StdTitleRename::CanonicalIndex => {
                // The canonical index channel (line YQ): the
                // rename lands on the canonical store through
                // PUT /v1/module-indexes/{id}, which takes the
                // record's full (name, folder_id, note)
                // triple — so the record is re-read first and
                // only its name changes. No apply_* seat: the
                // canonical face re-reads the index list every
                // frame, and the caller's shim takes the new
                // name from this commit's return.
                let record = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| {
                        v.get("indexes").and_then(Value::as_array).cloned()
                    })
                    .and_then(|list| {
                        list.into_iter().find(|item| {
                            item.get("id").and_then(Value::as_str)
                                == Some(item_id.as_str())
                        })
                    });
                let Some(record) = record else {
                    self.msg = "重命名失败：索引不存在".into();
                    return None;
                };
                let body = json!({
                    "name": name,
                    "folder_id": record
                        .get("folder_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    "note": record
                        .get("note")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                });
                match self.call_work(
                    "PUT",
                    &format!("/v1/module-indexes/{item_id}"),
                    Some(body),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        Some((item_id, name))
                    }
                    Err(e) => {
                        self.msg = format!("重命名失败：{e}");
                        None
                    }
                }
            },
            // No editor ever opens on the None channel, so
            // no commit can arrive from it.
            StdTitleRename::None => None,
        }
    }


    /// Write a renamed deck's title into every in-memory
    /// copy the walls and pages render from: the three wall
    /// lists, every open showroom frame's item clone (one
    /// deck's chain holds one clone per frame), the notes
    /// slot's deck-hosted item (the 101 view holds a clone
    /// of its own since the view slots phase 2) and the
    /// normal slot's clone (104 is a slot since phase 4,
    /// not a frame). The frame currently being rendered is
    /// out of the stack while it renders; its clone is
    /// written back by std_title itself. A 105 light open
    /// over the deck holds the deck's clone in its ctx -
    /// the retired Preview frame's copy in its converged
    /// form - and is written here too.
    pub(super) fn apply_deck_title(&mut self, item_id: &str, name: &str) {
        for list in [
            &mut self.showroom_live,
            &mut self.showroom_pending,
            &mut self.local_showroom,
        ] {
            for it in list.iter_mut() {
                if it.get("id").and_then(|v| v.as_str()) == Some(item_id) {
                    it["title"] = json!(name);
                }
            }
        }
        for frame in self.showroom.stack.iter_mut() {
            let item = match frame {
                SrFrame::Deck(st) => &mut st.item,
                SrFrame::Wall | SrFrame::History(_) => continue,
            };
            if item.get("id").and_then(|v| v.as_str()) == Some(item_id) {
                item["title"] = json!(name);
            }
        }
        if let Some(st) = &mut self.view_slots.normal {
            if st.item.get("id").and_then(|v| v.as_str()) == Some(item_id) {
                st.item["title"] = json!(name);
            }
        }
        for overlay in self.overlays.iter_mut() {
            if let Overlay::Light(light) = overlay {
                if let LightCtx::Deck { item } = &mut light.ctx {
                    if item.get("id").and_then(|v| v.as_str()) == Some(item_id) {
                        item["title"] = json!(name);
                    }
                }
            }
        }
        if let Some(st) = &mut self.view_slots.notes {
            if st.host == NotesHost::Deck
                && st.item.get("id").and_then(|v| v.as_str()) == Some(item_id)
            {
                st.item["title"] = json!(name);
                st.title = name.to_string();
            }
        }
    }

}

#[cfg(test)]
mod standard_card_tests {
    use super::*;

    fn labels(tags: &CardTags) -> Vec<String> {
        let mut result = Vec::new();
        tags.visit(|text, _, _| result.push(text));
        result
    }

    #[test]
    fn actual_language_and_missing_translation_are_two_tags() {
        let entries = [json!({"language":"中文"}), json!({"language":"zh"})];
        let tags = CardTags::for_entries(&entries, "en");
        assert_eq!(labels(&tags), [lang_display_name("zh"), tr("缺译").to_string()]);
        assert!(labels(&CardTags::for_entries(&entries, "ZH")).is_empty());
        assert!(labels(&CardTags::for_entries(&entries, "")).is_empty());
    }

    #[test]
    fn later_entries_report_fallback_even_when_the_cover_matches() {
        let row = json!({"canon_entries":[
            {"language":"en"}, {"language":"zh"}, {"language":"日语"},
            {"language":"zh"}, {"language":""}, {}
        ]});
        let tags = CardTags::for_showroom(&row, "英语");
        assert_eq!(labels(&tags), [lang_display_name("zh"), lang_display_name("ja"), tr("缺译").to_owned()]);
        assert!(!language_falls_back("pt_BR", "PT-br"));
        assert!(!language_falls_back("", "zh"));
        assert!(language_falls_back("ja", "zh"));
    }

    #[test]
    fn fallback_chips_fit_the_minimum_card_after_language_switches() {
        let ctx = egui::Context::default();
        let entries = [json!({"language":"中文"})];
        for requested in ["en", "zh", "ja"] {
            let tags = CardTags::for_entries(&entries, requested);
            let mut bounds = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(CARD_MIN_WIDTH - 2.0 * CARD_STROKE_W);
                egui::Frame::NONE.inner_margin(CARD_PADDING).show(ui, |ui| {
                    bounds = ui.max_rect();
                    card_tag_row_with_link(ui, &tags, "v1.0.0", |_| {});
                });
            });
            output.textures_delta.clear();
            let mut painted = Vec::new();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                    assert!(bounds.intersect(shape.clip_rect).contains_rect(rect));
                    painted.push(text.galley.text().to_owned());
                }
            }
            let mut expected = vec!["v1.0.0".to_owned()];
            if requested != "zh" {
                expected.extend([lang_display_name("zh"), tr("缺译").to_owned()]);
            }
            assert_eq!(painted, expected);
        }
    }

    #[test]
    fn all_card_variants_keep_the_same_frame_dimensions() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut size = None;
            for variant in [CardVariant::Normal, CardVariant::Mine, CardVariant::Draft, CardVariant::Rejected] {
                for selected in [false, true] {
                    let rect = standard_card_v(ui, selected, None, true, variant, |ui| {
                        ui.set_width(CARD_MIN_WIDTH - CARD_STROKE_W * 2.0);
                        ui.set_min_height(card_height(CARD_MIN_WIDTH) - CARD_STROKE_W * 2.0);
                    }).response.rect;
                    let expected = *size.get_or_insert(rect.size());
                    assert!((rect.size() - expected).length() < 1.0);
                    assert!((rect.height() - card_height(CARD_MIN_WIDTH)).abs() < 1.0);
                }
            }
        });
        output.textures_delta.clear();
    }
}
