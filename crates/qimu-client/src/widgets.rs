//! Shared chrome widgets: dialog frames, the page title bar,
//! tree rows, frame helpers, the button family and the
//! segmented controls.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// Native-dialog frame (component C30): the prototype's <dialog>
/// surface — --panel fill, 1px --line stroke, 10px radius (the
/// 18 → 14 → 10 cascade), the shared --shadow token, and
/// .modal-body's 20px padding on all four sides. The global style
/// already resolves radius/shadow for the default window frame;
/// dialogs that draw their own title row (title_bar(false)) pass
/// this frame explicitly so the surface tier is --panel rather
/// than the generic window CARD_BG. Shadow values mirror
/// apply_modern_style's window_shadow per theme.
pub(super) fn dlg_frame() -> egui::Frame {
    let shadow_color = if LIGHT_THEME.get() {
        egui::Color32::from_rgba_unmultiplied(20, 25, 40, 26)
    } else {
        egui::Color32::from_black_alpha(128)
    };
    egui::Frame::NONE
        .fill(palette_color(PANEL_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(SEPARATOR)))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(20))
        .shadow(egui::epaint::Shadow {
            offset: [0, 14],
            blur: 34,
            spread: 0,
            color: shadow_color,
        })
}

/// The ✕ for dialogs that draw their own title row: it keeps the
/// close path the egui title-bar X used to provide (dismiss, no
/// action taken). Wire it to the same flag the X fed — the
/// dialog's cancel/dismissed flag — never to a confirm action.
pub(super) fn dlg_close_x(ui: &mut egui::Ui) -> bool {
    ui.add(
        egui::Button::new(
            egui::RichText::new("✕")
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        )
        .frame(false)
        .min_size(egui::vec2(28.0, 28.0)),
    )
    .clicked()
}

/// One frame of `confirm_pop`: where the pop landed (the
/// caller registers it as blocked with its surface's hit
/// arbitration) and which of its two answers was clicked.
pub(super) struct ConfirmPopOutcome {
    pub rect: egui::Rect,
    pub confirmed: bool,
    pub cancelled: bool,
}

/// Anchored confirmation popover — the prototype's .del-pop,
/// modernized (2026-12-04): a small floating panel hung 8px
/// under the control that armed it, right-aligned to it.
/// Modern flat surface on the site scale: PANEL_BG fill, 1px
/// FIELD_BORDER stroke, radius 6, a soft shadow; a strong
/// 13px question over a 12px weak explanation, then a
/// right-aligned row of the shared button family — ghost
/// 取消, danger-filled confirm. Presentation only, by
/// contract: the caller owns the armed state and acts on the
/// outcome; the pop never dismisses or commits on its own
/// (no outside-click close — the prototype pop closes from
/// its own buttons or by being replaced, and so does this).
pub(super) fn confirm_pop(
    ctx: &egui::Context,
    id: egui::Id,
    anchor: egui::Rect,
    title: &str,
    body: &str,
    confirm_label: &str,
) -> ConfirmPopOutcome {
    let width = 252.0;
    let screen = ctx.viewport_rect();
    let x = (anchor.right() - width)
        .max(screen.min.x + 8.0)
        .min((screen.max.x - width - 8.0).max(screen.min.x + 8.0));
    let pos = egui::pos2(x, anchor.bottom() + 8.0);
    let mut outcome = ConfirmPopOutcome {
        rect: egui::Rect::NOTHING,
        confirmed: false,
        cancelled: false,
    };
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let inner = egui::Frame::new()
                .fill(palette_color(PANEL_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                .corner_radius(6)
                .inner_margin(egui::Margin::same(12))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: if LIGHT_THEME.get() {
                        egui::Color32::from_rgba_unmultiplied(20, 25, 40, 32)
                    } else {
                        egui::Color32::from_black_alpha(110)
                    },
                })
                .show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(panel_title_text(title));
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if btn_danger_strong(ui, confirm_label).clicked() {
                            outcome.confirmed = true;
                        }
                        if btn_weak(ui, tr("取消")).clicked() {
                            outcome.cancelled = true;
                        }
                    });
                });
            outcome.rect = inner.response.rect;
        });
    outcome
}

/// Ink compensation for the hand-painted #7c title-bar name
/// (diagnosis 2026-11-30): the name's layout box already sits
/// exactly on the bar's centre line, but the glyph ink rides
/// high inside the box — the baseline is placed by the font's
/// ascent while the box also carries descent and line gap —
/// so the ink centre sits an estimated 1–3px above the box
/// centre at 17px. The name is painted by hand (chip()'s
/// construction), centred in the 28px row and shifted down
/// by this amount, so the INK centre meets the bar centre.
/// One named constant for the whole client, tuned on the
/// user's machine: fonts are system fonts and differ per
/// machine, so re-tune HERE if a machine disagrees. The
/// value is the diagnosis estimate's midpoint (1–2px).
pub(super) const TITLE_NAME_INK_DY: f32 = 1.5;

/// Width reserve for the #7c backbar's right tab cluster
/// (five tabs + the repick button, ≈430–470px per the
/// diagnosis): the name/note editor's adaptive width
/// (idx_edit_field) caps at the available width minus this
/// reserve, so a long edit never grows under the cluster.
pub(super) const IDX_BAR_CLUSTER_RESERVE: f32 = 470.0;

/// Page title bar (standard part, user ruling 2026-11-30): the
/// framed header row that tops a page — extracted from #7c's
/// backbar so every page head shares ONE recipe: PANEL_BG
/// fill, 1.0 FIELD_BORDER stroke, radius 8, inner margins
/// 12 sides / 8 top-bottom. The content is forced to the
/// frame's full inner width, so the bar always spans the
/// body edge to edge — its left and right edges ride on the
/// content box's edges even when the caller's row anchors
/// only the left side; a caller whose row already anchors
/// the right (the #7c backbar's right-to-left tab cluster)
/// is unaffected. Callers add their own row inside.
pub(super) fn page_title_bar<R>(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(palette_color(PANEL_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        .corner_radius(8)
        .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
}

/// ============================================================
/// 标题组件（title kit）：全站内容页标题的唯一式样定义
/// （用户 2026-12-06 定案：全站标题同一个样式，把式样抽
/// 离出来、全站调用）。四档口径同源一处，任何面不得再手
/// 写标题的字号/字重/颜色字面量：
/// - 页面/弹窗标题 `title_text`：18px strong、TEXT_MAIN
///   （即 std_title 的文本口径；cards.rs 的 std_title_text
///   委托于此，std_title 行机与双击改名仍在 cards.rs）。
/// - 分区/组头标题 `section_title_text`：15px strong、
///   TEXT_MAIN（group_header 名行的口径）。
/// - 面板标题 `panel_title_text`：strong、TEXT_MAIN、不带
///   字号（随正文）——内联面板/对话框首行标题的口径。
/// - 小节标题 `mini_title_text`：12.5px strong、TEXT_MAIN
///   （modal_kit::section_label 的口径，其本体委托于此）。
/// 备注小字 `title_note_text`：12px、TEXT_WEAK（组头备注
/// 的同行跟排口径）。标题下细线 `title_rule`：标题行下方
/// TITLE_LINE_GAP 后一条 1px 全宽 SEPARATOR 实线；线距对
/// 账取组头口径的名下 4px 为全站唯一值（std_title 口径本
/// 无线，其 5+15 的 B 段下距不变——取舍见 UL 报告）。
/// ============================================================

pub(super) const TITLE_PAGE_SIZE: f32 = 18.0;
pub(super) const TITLE_SECTION_SIZE: f32 = 15.0;
pub(super) const TITLE_MINI_SIZE: f32 = 12.5;
pub(super) const TITLE_NOTE_SIZE: f32 = 12.0;
pub(super) const TITLE_LINE_GAP: f32 = 4.0;

pub(super) fn title_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .strong()
        .size(TITLE_PAGE_SIZE)
        .color(palette_color(TEXT_MAIN))
}

pub(super) fn section_title_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .strong()
        .size(TITLE_SECTION_SIZE)
        .color(palette_color(TEXT_MAIN))
}

pub(super) fn panel_title_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .strong()
        .color(palette_color(TEXT_MAIN))
}

pub(super) fn mini_title_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .strong()
        .size(TITLE_MINI_SIZE)
        .color(palette_color(TEXT_MAIN))
}

pub(super) fn title_note_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .size(TITLE_NOTE_SIZE)
        .color(palette_color(TEXT_WEAK))
}

/// The title rule: a 1px full-width SEPARATOR rule sitting
/// TITLE_LINE_GAP below the title row. The paint is ANCHORED
/// to the title row's rect (user ruling 2026-12-06 18:09:
/// the rule belongs under the title, 4px below the name) —
/// a sequential add_space + allocate path leaves the rule's
/// slot to the layout's spacing arithmetic and the rendered
/// rule drifts up onto the title row (line UK's diagnosis,
/// group_header carries a (12, 12) spacing pin that made the
/// drift bite there). The (gap + 1) slot is still allocated
/// so what follows clears the rule. Returns the rule's rect.
pub(super) fn title_rule(ui: &mut egui::Ui, title_row: egui::Rect) -> egui::Rect {
    let width = ui.available_width();
    let _ = ui.allocate_exact_size(
        egui::vec2(width, TITLE_LINE_GAP + 1.0),
        egui::Sense::hover(),
    );
    let line = egui::Rect::from_min_size(
        egui::pos2(title_row.min.x, title_row.bottom() + TITLE_LINE_GAP),
        egui::vec2(width, 1.0),
    );
    ui.painter()
        .rect_filled(line, 0.0, palette_color(SEPARATOR));
    line
}

/// The one wall group header (user rulings 2026-12-05:
/// every wall's group headers take the #30 form, flattened
/// later the same day): the folder / group name on the
/// left (strong, 15px at every tree depth, no indent —
/// callers pass a real folder's name as its ancestor
/// chain joined with "/", so the hierarchy reads in the
/// text itself), the folder's note in 12px weak type
/// beside it, then 4px and a solid 1px full-width rule.
/// `note` is the note slot: `Some` renders the folder's note
/// (an empty note shows the faint 「添加备注」 placeholder,
/// exactly #30's form); `None` leaves the slot out entirely
/// (pseudo sections with no folder behind them — the index
/// wall's 根目录 / 未分类 — and the library wall's source
/// groups). `extra` draws any functional control the caller
/// keeps in the header row (the index wall's history fold
/// chip), after the note. Returns the header's full rect
/// (name row top through the rule's bottom).
///
/// The drawing pins the #30 wall's own item spacing (12,12)
/// for its duration and hands the caller's back untouched:
/// the walls run different ambient spacing, and the header
/// must read identically on every one of them — on #30
/// itself the pin is a no-op, so its rendering is unchanged
/// byte for byte.
pub(super) fn group_header(
    ui: &mut egui::Ui,
    name: &str,
    note: Option<&str>,
    depth: usize,
    extra: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    // Flat at every depth (user ruling 2026-12-05): one
    // size, no indent. `depth` stays in the signature so
    // no caller moves; it no longer shapes the drawing.
    let _ = depth;
    let saved_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
    let row = ui.horizontal(|ui| {
        let _ = ui.add(egui::Label::new(section_title_text(name)).sense(egui::Sense::click()));
        if let Some(note) = note {
            ui.add_space(4.0);
            if note.is_empty() {
                // An empty note shows a faint hint inside the
                // control (a control placeholder, not a wall
                // empty-state text — the distinction the
                // 2026-11-24 empty-text ruling keeps).
                let _ = ui.add(
                    egui::Label::new(
                        title_note_text(tr("添加备注"))
                            .color(palette_color(TEXT_WEAK).gamma_multiply(0.55)),
                    )
                    .sense(egui::Sense::click()),
                );
            } else {
                let _ = ui.add(egui::Label::new(title_note_text(note)).sense(egui::Sense::click()));
            }
        }
        extra(ui);
    });
    // The rule is pinned to the name row through the
    // title kit's anchored paint (title_rule).
    let row_rect = row.response.rect;
    let line = title_rule(ui, row_rect);
    ui.spacing_mut().item_spacing = saved_spacing;
    row_rect.union(line)
}

/// Ghost text action — the boards draw secondary actions as plain text
/// (no box): 开始演示 in accent, the rest in main/weak text color.
pub(super) fn text_action(ui: &mut egui::Ui, label: &str, color: egui::Color32, size: f32) -> bool {
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(size).color(color))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .corner_radius(egui::CornerRadius::same(6)),
    )
    .clicked()
}

/// Full-width panel row (folder tree / settings nav): the
/// prototype's .tree button — 28px min height (final compact
/// layer), 6px radius (tightening layer), ink text at rest, hover
/// --panel2, selected = --accent-soft fill with accent text. An
/// optional IconPark glyph (15px, the tree's mask-icon size) leads
/// the label. Returns the row's response (click + right-click
/// context menu both hang off it).
pub(super) fn tree_row(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    icon: Option<ChromeIcon>,
    label: &str,
    size: f32,
) -> egui::Response {
    tree_row_ex(
        ui,
        selected,
        indent,
        icon,
        None,
        label,
        size,
        egui::Sense::click(),
    )
}

/// tree_row with an explicit icon tint and sense. Selected rows
/// always dye BOTH the label and the icon with the accent — the
/// same color as the primary button's fill (user ruling
/// 2026-11-24; the prototype's .tree.active pairs the accent-soft
/// fill with accent text, and SEL_BG's own note says so). At rest
/// the icon takes `icon_color` when one is given (a folder's
/// custom color) and the default tint otherwise; the label keeps
/// its normal color either way.
#[allow(clippy::too_many_arguments)]
pub(super) fn tree_row_ex(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    icon: Option<ChromeIcon>,
    icon_color: Option<egui::Color32>,
    label: &str,
    size: f32,
    sense: egui::Sense,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 28.0), sense);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 6.0, palette_color(SEL_BG));
    } else if resp.hovered() {
        painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
    }
    let mut tx = rect.min.x + 10.0 + indent;
    if let Some(icon) = icon {
        let ir = egui::Rect::from_min_size(
            egui::pos2(tx, rect.center().y - 7.5),
            egui::vec2(15.0, 15.0),
        );
        let tint = if selected {
            palette_color(ACCENT)
        } else {
            icon_color.unwrap_or_else(|| palette_color(ICON_TINT))
        };
        icon.image(15.0, tint).paint_at(ui, ir);
        tx += 15.0 + 6.0;
    }
    let font = egui::FontId::new(size, egui::FontFamily::Proportional);
    let color = if selected {
        palette_color(ACCENT)
    } else {
        palette_color(TEXT_MAIN)
    };
    let galley = painter.layout_no_wrap(label.to_string(), font, color);
    let ty = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(tx, ty), galley, color);
    resp
}

/// Page body padding inside the shared content area: the prototype's main
/// padding — 22px sides, 20px top — with 46px at the bottom, the
/// --bottombar-h the prototype's content column reserves. The fill
/// is the canvas fill used by the prototype's content column.
pub(super) fn body_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(palette_color(APP_BG))
        .inner_margin(egui::Margin {
            left: PAGE_PAD_L as i8,
            right: 22,
            top: 20,
            bottom: 14,
        })
}

/// The page side inset (22px) as a standalone frame, for
/// content that rides the page line without the body frame's
/// vertical padding: the #101 pick bar and the #101 body below
/// its title box. The title box's own horizontal 22px is its
/// style definition (UNIT_HEADER_SIDE_INSET) and is applied by
/// the title box itself, so the #101 mount takes its vertical
/// padding from body_frame with the sides zeroed, and what
/// rides the page line takes its sides from here.
pub(super) fn page_side_frame() -> egui::Frame {
    egui::Frame::NONE.inner_margin(egui::Margin {
        left: PAGE_PAD_L as i8,
        right: 22,
        top: 0,
        bottom: 0,
    })
}

/// The tool row's vertical separator: 20 high, #343434, with the
/// framework's 6px breathing room on each side.
/// Toolbar separator: the prototype's .tool-sep — 1×18px --line
/// with 5px side margins.
pub(super) fn tool_vsep(ui: &mut egui::Ui) {
    ui.add_space(5.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, 18.0), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0, palette_color(LINE_34)),
    );
    ui.add_space(5.0);
}

pub(super) fn home_recent_row(ui: &mut egui::Ui, columns: [&str; 4], interactive: bool) -> egui::Response {
    let sense = if interactive {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), sense);
    let painter = ui.painter();
    if interactive && response.hovered() {
        painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
    }
    let mut x = rect.min.x + 2.0;
    for (index, (text, fraction)) in columns.into_iter().zip([2.2, 1.1, 1.0, 1.0]).enumerate() {
        let width = rect.width() * fraction / 5.3;
        let color = if interactive && index == 0 {
            palette_color(TEXT_MAIN)
        } else {
            palette_color(TEXT_WEAK)
        };
        let column = egui::Rect::from_min_size(
            egui::pos2(x, rect.min.y),
            egui::vec2((width - 10.0).max(0.0), rect.height()),
        );
        painter
            .with_clip_rect(painter.clip_rect().intersect(column))
            .text(
                column.left_center(),
                egui::Align2::LEFT_CENTER,
                text,
                egui::FontId::proportional(12.0),
                color,
            );
        x += width;
    }
    if !interactive {
        painter.hline(
            rect.x_range(),
            rect.max.y - 0.5,
            egui::Stroke::new(1.0, palette_color(SEPARATOR)),
        );
    }
    response
}

pub(super) fn showroom_columns(ui: &egui::Ui, minimum_width: f32) -> (usize, f32) {
    let available = ui.available_width();
    let columns = ((available + 12.0) / (minimum_width + 12.0))
        .floor()
        .max(1.0) as usize;
    let width = ((available + 12.0) / columns as f32 - 12.0).floor();
    (columns, width.max(1.0))
}

pub(super) fn client_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The device-local recent-use record (home launcher, A27): newest
/// first, entries are {kind, id, title, ver, ms}.
pub(super) fn recent_items() -> Vec<Value> {
    client_settings()
        .get("recent_items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

/// Prototype primary, default and danger controls.
pub(super) fn btn_primary(ui: &mut egui::Ui, label: &str) -> egui::Response {
    q_primary_button(ui, label)
}

pub(super) fn btn_default(ui: &mut egui::Ui, label: &str) -> egui::Response {
    btn_default_enabled(ui, true, label)
}

pub(super) fn btn_default_enabled(ui: &mut egui::Ui, enabled: bool, label: &str) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.5)
                .color(palette_color(TEXT_MAIN)),
        )
        .fill(palette_color(BTN_BG))
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 28.0)),
    )
}

pub(super) fn btn_danger(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.5)
                .color(egui::Color32::WHITE),
        )
        .fill(DANGER_BG)
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// The bold form of the danger button, for the prototype
/// .del-pop .danger (font-weight 800): used by confirm_pop
/// and by the standard confirm dialog's danger variant
/// (modal_kit::confirm, line UY). The shared btn_danger
/// stays unbolded — its other 19 call sites (trash purge,
/// review reject, product delete, ...) keep the regular
/// weight.
pub(super) fn btn_danger_strong(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .strong()
                .size(12.5)
                .color(egui::Color32::WHITE),
        )
        .fill(DANGER_BG)
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// The weak form, for dialog cancels: no fill, no border — muted
/// text only (the prototype's transparent ghost tier, .sp-ghost;
/// the .btn family itself has no ghost form). Min height matches
/// the .btn row (28) so mixed button rows stay aligned.
pub(super) fn btn_weak(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.5)
                .color(palette_color(TEXT_WEAK)),
        )
        .frame(false)
        .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// Segmented selected-state styles (A6), following the
/// prototype's own division of labour: Soft is the segctl form
/// （视图/页签切换 — a --panel2 container, neutral --panel3
/// selected fill); Solid is the accent-filled pill （筛选激活，
/// the .idx-toolbar filter form) through q_seg_pills. The third
/// paradigm (accent-soft) belongs to .show-seg, which the
/// showroom sidebar draws directly.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SegStyle {
    Solid,
    Soft,
}

pub(super) fn segmented(
    ui: &mut egui::Ui,
    labels: &[&str],
    selected: usize,
    style: SegStyle,
) -> Option<usize> {
    match style {
        SegStyle::Solid => q_seg_pills(ui, labels, selected),
        SegStyle::Soft => {
            // The prototype's segctl: a --panel2 container with a
            // 1px --line border and a 2px inset; buttons at 6px
            // radius / 26px min height, selected = --panel3 fill
            // with ink text, resting = transparent with muted text.
            let mut changed = None;
            egui::Frame::NONE
                .fill(palette_color(HOVER_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(SEPARATOR)))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(2))
                .show(ui, |ui| {
                    // Pin the row reservation before the
                    // horizontal call: unpinned, the content
                    // Ui inherits the global interact height
                    // (28) and the row commits it in full,
                    // painting 28 + 2×2 margin + 2×1 stroke
                    // = 34 instead of the intended
                    // 26 + 4 + 2 = 32 below (the menu-bar
                    // language tray's height bug, same
                    // skeleton — see workspace_controls.rs).
                    ui.spacing_mut().interact_size.y = 26.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (i, label) in labels.iter().enumerate() {
                            let active = i == selected;
                            let btn = egui::Button::new(
                                egui::RichText::new(tr(*label)).size(12.5).color(if active {
                                    palette_color(TEXT_MAIN)
                                } else {
                                    palette_color(TEXT_WEAK)
                                }),
                            )
                            .fill(if active {
                                palette_color(PRESSED_BG)
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(egui::CornerRadius::same(6))
                            .min_size(egui::vec2(0.0, 26.0));
                            if ui.add(btn).clicked() && !active {
                                changed = Some(i);
                            }
                        }
                    });
                });
            changed
        }
    }
}

/// Badge (A7): the semantic tone table — one place decides what
/// ok / warn / bad / info / pin look like (chip geometry underneath).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum BadgeTone {
    Neutral,
    Ok,
    Warn,
    Bad,
    Info,
    Pin,
}

pub(super) fn badge(ui: &mut egui::Ui, text: &str, tone: BadgeTone) {
    let (fg, bg) = match tone {
        BadgeTone::Neutral => (palette_color(CHIP_GRAY_FG), palette_color(CHIP_GRAY_BG)),
        BadgeTone::Ok => (palette_color(CHIP_GREEN_FG), CHIP_GREEN_BG),
        BadgeTone::Warn | BadgeTone::Pin => (palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG),
        BadgeTone::Bad => (palette_color(BADGE_BAD_FG), BADGE_BAD_BG),
        BadgeTone::Info => (palette_color(ACCENT_DEEP), CHIP_BLUE_BG),
    };
    chip(ui, text, fg, bg);
}

/// Dashed separator rule (B4): the card family's row divider —
/// 1px dashed line in a 9px strip.
pub(super) fn dashed_rule(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
    let painter = ui.painter();
    let y = rect.center().y;
    let stroke = egui::Stroke::new(1.0, palette_color(SEPARATOR));
    let mut x = rect.min.x;
    while x < rect.max.x {
        let x2 = (x + 4.0).min(rect.max.x);
        painter.line_segment([egui::pos2(x, y), egui::pos2(x2, y)], stroke);
        x += 7.0;
    }
}

/// === Phase-1 unified components (2026-11-23) ===
/// The HTML prototype grew five button flavours and four segmented
/// controls; the client standardises on ONE primary button, ONE
/// ghost button and ONE segmented-pills control. New surfaces (Home,
/// Trash) are built only from these plus `card_frame()`; the four
/// legacy pages migrate onto them page by page (see phase-1 report).
pub(super) fn q_primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.5)
                .color(egui::Color32::WHITE),
        )
        .fill(ACCENT)
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// Segmented pills: returns the newly selected index when changed.
pub(super) fn q_seg_pills(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let mut changed = None;
    ui.horizontal(|ui| {
        for (i, label) in labels.iter().enumerate() {
            let active = i == selected;
            let btn =
                egui::Button::new(egui::RichText::new(tr(*label)).size(12.0).color(if active {
                    egui::Color32::WHITE
                } else {
                    palette_color(TEXT_WEAK)
                }))
                .fill(if active {
                    ACCENT
                } else {
                    palette_color(BTN_BG)
                })
                .corner_radius(255)
                .min_size(egui::vec2(0.0, 26.0));
            if ui.add(btn).clicked() && !active {
                changed = Some(i);
            }
        }
    });
    changed
}


/// Breadcrumb bar: renders the whole stack as a location
/// display — no crumb is clickable. The fold back to a
/// crumb's level is the bottom bar's back button alone
/// (back convergence, user ruling 2026-12-06 17:50); the
/// bar only says where the face stands, the last crumb
/// strong as the current level.
pub(super) fn crumb_bar(ui: &mut egui::Ui, crumbs: &[&str]) {
    ui.horizontal(|ui| {
        for (idx, label) in crumbs.iter().enumerate() {
            if idx > 0 {
                ui.label(egui::RichText::new("›").color(palette_color(TEXT_FAINT)));
            }
            if idx + 1 == crumbs.len() {
                ui.label(
                    egui::RichText::new(*label)
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN))
                        .strong(),
                );
            } else {
                ui.label(
                    egui::RichText::new(*label)
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        }
    });
}
impl App {
    /// Icon-only action button: an IconPark glyph (20px) inside a 30px
    /// hot zone, with a hover tooltip and an accessibility label — an
    /// icon button is never shipped without its name (hard floor).
    pub(super) fn icon_button(&mut self, ui: &mut egui::Ui, icon: ChromeIcon, label: &str) -> bool {
        self.icon_button_tinted(ui, icon, label, palette_color(ICON_TINT))
    }

    /// The brand logo at `size` px (shell tool row, login popup,
    /// about dialog) — the real Q-ribbon image, not a drawn tile.
    pub(super) fn logo_ui(&mut self, ui: &mut egui::Ui, size: f32) {
        let id = self.tex_icon(ui, "logo", *LOGO_PNG);
        ui.image((id, egui::vec2(size, size)));
    }

    /// Load the brand PNG into the texture cache once per client.
    pub(super) fn tex_icon(
        &mut self,
        ui: &egui::Ui,
        name: &'static str,
        bytes: &'static [u8],
    ) -> egui::TextureId {
        if !self.icon_tex.contains_key(name) {
            let img = image::load_from_memory(bytes).expect("embedded icon png");
            let mut rgba = img.to_rgba8();
            if name != "logo" {
                for pixel in rgba.pixels_mut() {
                    pixel.0[..3].fill(255);
                }
            }
            let (w, h) = rgba.dimensions();
            let ci =
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
            let tex = ui
                .ctx()
                .load_texture(name, ci, egui::TextureOptions::LINEAR);
            self.icon_tex.insert(name, tex);
        }
        self.icon_tex.get(name).expect("icon texture").id()
    }

    /// Same as `icon_button`, with a texture tint — used to weaken the
    /// glyph when it reports a state (e.g. already cached) rather than
    /// a fresh action.
    pub(super) fn icon_button_tinted(
        &mut self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        tint: egui::Color32,
    ) -> bool {
        // craft-ui's IconButton (storytold/craft-libs) with its native
        // interaction model — hover/pressed/focus painting and the
        // accessibility response come from the component; qimu supplies
        // the style values and paints its IconPark glyph, as the
        // component is designed for ("application-supplied colors and
        // painting"). 30px hot zone, 20px glyph, tooltip as before.
        let visuals = |fill: egui::Color32| craft_ui::buttons::ButtonVisuals {
            fill,
            stroke: egui::Stroke::NONE,
            icon: tint,
        };
        let style = craft_ui::buttons::IconButtonStyle {
            normal: visuals(egui::Color32::TRANSPARENT),
            hovered: visuals(palette_color(ICON_HOVER)),
            pressed: None,
            selected: visuals(palette_color(ICON_HOVER)),
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        let resp = craft_ui::buttons::IconButton::new(label, egui::vec2(30.0, 30.0), &style).show(
            ui,
            |ui, rect, icon_tint| {
                ChromeIcons.paint(ui, icon, rect.center(), 20.0, icon_tint);
            },
        );
        resp.on_hover_text(label).clicked()
    }

    /// Toolbar slot: a 24×24 square craft-ui IconButton
    /// carrying an IconPark glyph at 14px — stepped down from
    /// the prototype's .tool geometry (28×26, 15px glyph, 6px
    /// radius) by the fixed-bar size rulings (user 2026-11-30:
    /// the bars' icons read as filling the whole row; follow-up
    /// the same evening: square box, micro radius 4), so the
    /// tool slots share the bar buttons' 24×24 box / 14px glyph
    /// (`ChromeIcons::tool`). Its colours are the fixed bars'
    /// shared three-state set (`bar_button_style`, ruling
    /// 2026-11-30): grey when it cannot be clicked, an accent
    /// outline at rest, accent-filled with a white glyph while
    /// active (.ticon.on / .pagetabs.on). The label doubles as
    /// tooltip and accessibility name.
    pub(super) fn tool_slot(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        active: bool,
        label: &str,
        icon: ChromeIcon,
    ) -> bool {
        self.tool_slot_sized(ui, enabled, active, label, icon, 24.0)
            .clicked()
    }

    pub(super) fn tool_slot_sized(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        active: bool,
        label: &str,
        icon: ChromeIcon,
        height: f32,
    ) -> egui::Response {
        let style = bar_button_style(enabled, None);
        let resp = ui
            .add_enabled_ui(enabled, |ui| {
                craft_ui::buttons::IconButton::new(label, egui::vec2(height, height), &style)
                    .selected(enabled && active)
                    .show(ui, |ui, rect, icon_tint| {
                        ChromeIcons.paint(ui, icon, rect.center(), 14.0, icon_tint);
                    })
            })
            .inner;
        resp.on_hover_text(label).on_disabled_hover_text(label)
    }

    /// Toolbar placeholder slot: a tool whose feature is not
    /// built yet, rendered in the tool row's disabled form
    /// (muted glyph at half strength, no fill, no click) with a
    /// hover tooltip that says so — the toolbar counterpart of
    /// shell.rs's deckbar_placeholder, at tool-slot geometry
    /// (24x24, 14px glyph). Painted by hand rather than through
    /// a disabled scope because a disabled scope swallows
    /// hover and the tooltip must still work.
    pub(super) fn tool_slot_placeholder(&mut self, ui: &mut egui::Ui, label: &str, icon: ChromeIcon) {
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
        let glyph = palette_color(TEXT_WEAK).gamma_multiply(0.5);
        ChromeIcons.paint(ui, icon, rect.center(), 14.0, glyph);
        resp.on_hover_text(label);
    }

    /// Panel-footer icon button: 28×28 craft-ui IconButton with a
    /// 15px glyph — the prototype's .sp-foot action scale (28px
    /// rows, 15px glyphs, 6px radius).
    pub(super) fn small_icon_button(&mut self, ui: &mut egui::Ui, icon: ChromeIcon, label: &str) -> bool {
        let visuals = |fill: egui::Color32| craft_ui::buttons::ButtonVisuals {
            fill,
            stroke: egui::Stroke::NONE,
            icon: palette_color(ICON_TINT),
        };
        let style = craft_ui::buttons::IconButtonStyle {
            normal: visuals(egui::Color32::TRANSPARENT),
            hovered: visuals(palette_color(ICON_HOVER)),
            pressed: None,
            selected: visuals(palette_color(ICON_HOVER)),
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        let resp = craft_ui::buttons::IconButton::new(label, egui::vec2(28.0, 28.0), &style).show(
            ui,
            |ui, rect, icon_tint| {
                ChromeIcons.paint(ui, icon, rect.center(), 15.0, icon_tint);
            },
        );
        resp.on_hover_text(label).clicked()
    }

}

// ----------------------------------------------------------------
// SortRows — the reusable graceful drag-reorder row list
// (user ruling 2026-12-05 01:44, the base-language
// table's drag standard): the dragged row follows the
// pointer with a slight lift (translucent fill, soft
// shadow, ACCENT stroke — the site-wide drag visual
// family), the other rows SLIDE to open the target slot
// instead of jumping, and the drop lands with a short
// settle glide. Built for the settings base-language
// table; the content-language priority table can adopt
// it later without change (this round wires only the
// base table).
//
// egui's frame model shapes the implementation, stated
// plainly: there is no retained scene graph, so the
// "animation" is per-frame state — each row carries an
// animated y offset that lerps toward its displacement
// goal every frame (exponential approach, ~14/s), with
// repaints requested while any offset is still
// travelling. The dragged row is painted LAST, at the
// pointer, over the list; its slot stays behind as the
// opening the others slide around. What this cannot do
// within one frame is true physics (velocity, springs
// with overshoot) — the motion is a critically-damped
// glide, which reads as the same gesture.

/// One row of a `sort_rows` list: a stable key (the
/// caller maps keys back to its records), the label the
/// row shows, and an optional badge (the base table
/// badges its first row 第一基准）.
pub(super) struct SortRow {
    pub key: String,
    pub label: String,
    pub badge: Option<String>,
}

/// The drag/animation state of one `sort_rows` list.
/// The CALLER owns it (one per list) so the motion
/// survives across frames; nothing in it is persisted.
#[derive(Default)]
pub(super) struct SortRowsState {
    drag_key: Option<String>,
    drag_from: usize,
    drag_slot: usize,
    grab_dy: f32,
    /// Per-key animated y offsets (the sliding rows and
    /// the dropped row's settle glide share this map).
    offsets: std::collections::HashMap<String, f32>,
}

/// Paint one list of rows at fixed pitch and run the
/// drag. Returns the new key order on the frame the
/// drag is dropped (and only then) — the caller saves
/// it and re-reads its own rows in that order.
pub(super) fn sort_rows(
    ui: &mut egui::Ui,
    state: &mut SortRowsState,
    rows: &[SortRow],
    row_h: f32,
) -> Option<Vec<String>> {
    if rows.is_empty() {
        return None;
    }
    let gap = 4.0;
    let pitch = row_h + gap;
    let width = ui.available_width();
    let total_h = pitch * rows.len() as f32 - gap;
    let (area, _) =
        ui.allocate_exact_size(egui::vec2(width, total_h), egui::Sense::hover());
    let now = ui.input(|i| i.time);
    let dt = ui.input(|i| i.unstable_dt).min(0.05);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let slot_rect = |idx: usize| {
        egui::Rect::from_min_size(
            egui::pos2(area.left(), area.top() + idx as f32 * pitch),
            egui::vec2(width, row_h),
        )
    };

    // --- interaction: one drag-sense rect per row slot ---
    let mut dropped: Option<Vec<String>> = None;
    let mut any_drag_stopped = false;
    for (idx, row) in rows.iter().enumerate() {
        let resp = ui.interact(
            slot_rect(idx),
            egui::Id::new(("sort_rows_row", row.key.as_str())),
            egui::Sense::drag(),
        );
        if resp.drag_started() && state.drag_key.is_none() {
            state.drag_key = Some(row.key.clone());
            state.drag_from = idx;
            state.drag_slot = idx;
            state.grab_dy = pointer
                .map(|p| p.y - slot_rect(idx).top())
                .unwrap_or(row_h / 2.0);
            // The row's own slide offset is meaningless
            // while it rides the pointer.
            state.offsets.remove(&row.key);
        }
        if resp.drag_stopped() {
            any_drag_stopped = true;
        }
    }
    let dragging = state.drag_key.clone();
    if let (Some(key), Some(p)) = (&dragging, pointer) {
        // The target slot: the slot whose centre the
        // dragged row's centre is nearest to.
        let centre = p.y - state.grab_dy + row_h / 2.0;
        let slot = ((centre - area.top() - row_h / 2.0) / pitch).round();
        state.drag_slot = slot.clamp(0.0, (rows.len() - 1) as f32) as usize;
        let released = any_drag_stopped || !ui.input(|i| i.pointer.primary_down());
        if released {
            let from = state.drag_from;
            let to = state.drag_slot;
            let mut order: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
            if from < order.len() {
                let k = order.remove(from);
                order.insert(to.min(order.len()), k);
            }
            // The settle glide: the dropped row starts
            // its landing from where the pointer let go,
            // offset against its new slot, and the shared
            // offset animation carries it home.
            let visual_top = p.y - state.grab_dy;
            let home_top = area.top() + to as f32 * pitch;
            state
                .offsets
                .insert(key.clone(), visual_top - home_top);
            state.drag_key = None;
            if order.iter().map(|k| k.as_str()).collect::<Vec<_>>()
                != rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>()
                || from != to
            {
                dropped = Some(order);
            }
        }
    }

    // --- animation: offsets glide toward their goals ---
    let k = 1.0 - (-dt * 14.0).exp();
    let mut travelling = dragging.is_some();
    {
        // Displacement goals while a drag stands.
        let goals: std::collections::HashMap<String, f32> = match &dragging {
            Some(key) => {
                let mut g = std::collections::HashMap::new();
                for (idx, row) in rows.iter().enumerate() {
                    if &row.key == key {
                        continue;
                    }
                    let goal = if state.drag_from < state.drag_slot
                        && idx > state.drag_from
                        && idx <= state.drag_slot
                    {
                        -pitch
                    } else if state.drag_slot < state.drag_from
                        && idx >= state.drag_slot
                        && idx < state.drag_from
                    {
                        pitch
                    } else {
                        0.0
                    };
                    g.insert(row.key.clone(), goal);
                }
                g
            }
            None => std::collections::HashMap::new(),
        };
        let keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
        for key in &keys {
            let goal = goals.get(key).copied().unwrap_or(0.0);
            let cur = state.offsets.get(key).copied().unwrap_or(0.0);
            if (goal - cur).abs() < 0.3 {
                if goal == 0.0 {
                    state.offsets.remove(key);
                } else {
                    state.offsets.insert(key.clone(), goal);
                }
            } else {
                state.offsets.insert(key.clone(), cur + (goal - cur) * k);
                travelling = true;
            }
        }
        // Forget offsets of rows that left the list.
        state.offsets.retain(|key, _| keys.contains(key));
    }
    if travelling {
        ui.ctx().request_repaint();
    }
    let _ = now;

    // --- paint: the resting rows, then the lifted one ---
    let paint_row = |ui: &mut egui::Ui, rect: egui::Rect, row: &SortRow, lifted: bool| {
        let painter = ui.painter();
        if lifted {
            // The lift: a soft shadow under a translucent
            // fill with the ACCENT stroke — the site-wide
            // drag family's own dress.
            let shadow_rect = rect.translate(egui::vec2(0.0, 3.0));
            painter.rect_filled(
                shadow_rect,
                egui::CornerRadius::same(6),
                egui::Color32::from_black_alpha(46),
            );
            let mut fill = palette_color(PANEL_BG);
            fill = egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 232);
            painter.rect_filled(rect, egui::CornerRadius::same(6), fill);
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(6),
                egui::Stroke::new(1.5, palette_color(ACCENT)),
                egui::StrokeKind::Inside,
            );
        } else {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(6),
                palette_color(HOVER_BG),
            );
        }
        let inner = rect.shrink2(egui::vec2(10.0, 0.0));
        let mut cui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cui.label(
            egui::RichText::new("≡")
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
        cui.add_space(6.0);
        cui.label(
            egui::RichText::new(&row.label)
                .strong()
                .size(13.0)
                .color(palette_color(TEXT_MAIN)),
        );
        if let Some(b) = &row.badge {
            cui.add_space(6.0);
            badge(&mut cui, b, BadgeTone::Ok);
        }
    };
    for (idx, row) in rows.iter().enumerate() {
        if dragging.as_deref() == Some(row.key.as_str()) {
            continue;
        }
        let off = state.offsets.get(&row.key).copied().unwrap_or(0.0);
        let rect = slot_rect(idx).translate(egui::vec2(0.0, off));
        paint_row(ui, rect, row, false);
    }
    if let (Some(key), Some(p)) = (&dragging, pointer) {
        if let Some(row) = rows.iter().find(|r| &r.key == key) {
            let top = p.y - state.grab_dy;
            let rect = egui::Rect::from_min_size(
                egui::pos2(area.left(), top),
                egui::vec2(width, row_h),
            );
            paint_row(ui, rect, row, true);
        }
    }
    dropped
}
