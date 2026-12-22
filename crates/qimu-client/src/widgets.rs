//! Shared chrome widgets: the page title bar,
//! tree rows, frame helpers, the button family and the
//! segmented controls.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

// Converge batch 3: the C30 native-dialog frame
// (dlg_frame) and its hand-drawn title-row close mark
// (dlg_close_x) retired here. Every seat that drew its
// own title row over that frame -- assemblies, folder
// sync, the import plan / page-merge / suspected-pair
// prompts, the template picker, message clearing and
// the editor-opening status face -- renders through
// modal_kit now, whose header and frame are the one
// dialog surface; a second frame-and-close-mark pair
// beside it was the un-converged remainder.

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

/// ============================================================
/// 标题组件（title kit）：全站内容页标题的唯一式样定义
/// （用户 2026-12-06 定案：全站标题同一个样式，把式样抽
/// 离出来、全站调用）。四档口径同源一处，任何面不得再手
/// 写标题的字号/字重/颜色字面量：
/// - 页面标题 `title_text`：18px strong、TEXT_MAIN
///   （即 std_title 的文本口径；cards.rs 的 std_title_text
///   委托于此，std_title 行机与双击改名仍在 cards.rs）。
/// - 弹窗标题 `dialog_title_text`：strong、TEXT_MAIN，字号
///   读设置 `dialog_title_size`（标准值即 18；用户
///   2026-12-07 08:53 定案：18 定为标准值、另在设置页
///   可调）。只限弹窗/对话框标题（modal_kit 的标题与各
///   对话框内的标题点）；内容页标题不跟随此设置，恒走
///   `title_text` 的 18 定值。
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

/// A dialog title: the title kit's strong / TEXT_MAIN form
/// at the user-set dialog title size (standard 18, see
/// `load_dialog_title_size`). Dialogs only — modal_kit's
/// header renders through here; content-page titles keep
/// `title_text`'s fixed 18 and never follow the setting.
pub(super) fn dialog_title_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .strong()
        .size(load_dialog_title_size())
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
    // Q7: Tab focus on a tree row is visible (the shared
    // ring seat); selection fill alone could not say it.
    paint_focus_ring(ui, &resp, 6.0);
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

/// The shared empty state (line WR): ONE presentation for
/// "nothing here yet", in the two forms the faces use. The
/// note form is a single weak line — the index detail's
/// entry wall, #31's empty language groups and version
/// list, and the search page's no-result line all read
/// through here instead of hand-rolling the same label.
pub(super) fn empty_group_row(
    ui: &mut egui::Ui,
    wall_w: f32,
    new_label: &str,
    import_label: Option<&str>,
) -> (egui::Rect, bool, bool) {
    let row = egui::Frame::NONE
        .fill(palette_color(CARD_BG))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width((wall_w - 20.0).max(1.0));
            ui.horizontal_wrapped(|ui| {
                ui.weak(tr("拖放到此处"));
                let create = btn_default(ui, new_label).clicked();
                let import = import_label.is_some_and(|label| btn_default(ui, label).clicked());
                (create, import)
            }).inner
        });
    (row.response.rect, row.inner.0, row.inner.1)
}

pub(super) fn empty_note(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(palette_color(TEXT_WEAK)));
}

/// The card form of the shared empty state: the empty
/// folder's placeholder on the standard walls (#30 / #20)
/// — a standard-card-sized frame (one grid column of the
/// shared 280 minimum, the 16:9 cover + standard body
/// height, CARD_BG fill, 1.5 CARD_BORDER stroke, radius 6)
/// carrying the folder's create entries, centred as a
/// measured row. The import entry is optional: a face
/// with no import seat of its own (the #40 product wall)
/// passes None and the create entry centres alone.
/// Returns the painted rect (callers keep their own rect
/// bookkeeping) and which entry was clicked, in (new,
/// import) order.
pub(super) fn empty_placeholder_card(
    ui: &mut egui::Ui,
    wall_w: f32,
    new_label: &str,
    import_label: Option<&str>,
) -> (egui::Rect, bool, bool) {
    let prior_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
    let (_, placeholder_width) = showroom_columns_for_width(wall_w, 280.0);
    ui.spacing_mut().item_spacing = prior_spacing;
    let placeholder_height = placeholder_width * 9.0 / 16.0 + CARD_BODY_H;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(placeholder_width, placeholder_height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 6.0, palette_color(CARD_BG));
    ui.painter().rect_stroke(
        rect,
        6.0,
        egui::Stroke::new(1.5, palette_color(CARD_BORDER)),
        egui::StrokeKind::Middle,
    );
    let mut want_new = false;
    let mut want_import = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((rect.height() - 28.0) / 2.0);
            // Both button widths are measured up front to
            // centre the pair: an unmeasured row in a
            // centred column lays out from the left edge.
            let new_galley = ui.painter().layout_no_wrap(
                new_label.to_string(),
                egui::FontId::proportional(12.5),
                egui::Color32::WHITE,
            );
            let new_w = new_galley.size().x + 20.0;
            let import_w = import_label.map_or(0.0, |label| {
                ui.painter()
                    .layout_no_wrap(
                        label.to_string(),
                        egui::FontId::proportional(12.5),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
                    + 20.0
            });
            let pair_gap = if import_label.is_some() { 8.0 } else { 0.0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let w = ui.available_width();
                ui.add_space((w - new_w - pair_gap - import_w).max(0.0) / 2.0);
                if q_primary_button(ui, new_label).clicked() {
                    want_new = true;
                }
                if let Some(label) = import_label {
                    ui.add_space(pair_gap);
                    if btn_default(ui, label).clicked() {
                        want_import = true;
                    }
                }
            });
        });
    });
    // The button scope must not size this block: the
    // placeholder occupies exactly its frame height in
    // the flow.
    ui.advance_cursor_after_rect(rect);
    (rect, want_new, want_import)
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

pub(super) fn home_recent_row(ui: &mut egui::Ui, columns: [&str; 3], interactive: bool) -> egui::Response {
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
    let compact = rect.width() < 480.0;
    let widths = if compact { [0.73, 0.0, 0.27] } else { [0.55, 0.30, 0.15] };
    for (index, (text, fraction)) in columns.into_iter().zip(widths).enumerate() {
        if fraction == 0.0 { continue; }
        let width = rect.width() * fraction;
        let color = if interactive && index == 0 {
            palette_color(TEXT_MAIN)
        } else {
            palette_color(TEXT_WEAK)
        };
        let column = egui::Rect::from_min_size(
            egui::pos2(x, rect.min.y),
            egui::vec2((width - 10.0).max(0.0), rect.height()),
        );
        let label = short_label(ui, text, color, column.width());
        let pos = egui::pos2(column.left(), column.center().y - label.size().y * 0.5);
        painter.with_clip_rect(painter.clip_rect().intersect(column)).galley(pos, label, color);
        x += width;
    }
    if !interactive {
        painter.hline(
            rect.x_range(),
            rect.max.y - 0.5,
            egui::Stroke::new(1.0, palette_color(SEPARATOR)),
        );
    }
    // Q7: the focused recent row wears the shared ring —
    // focus is this list's selection for the chords.
    if interactive {
        paint_focus_ring(ui, &response, 6.0);
        return response.on_hover_text(columns.join(" · "));
    }
    response
}

pub(super) fn short_label(
    ui: &egui::Ui, text: &str, color: egui::Color32, width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(), egui::FontId::proportional(12.0), color,
    );
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.painter().layout_job(job)
}

/// The same streaming count from a width measured OUTSIDE
/// a scroll area (user report 2026-12-11, the #30 picking
/// wall): inside a vertical ScrollArea the content Ui is
/// free to be wider than the viewport — with horizontal
/// scrolling off and auto_shrink off on that axis the
/// area expands to fit its content — so once any row
/// overflows, `available_width` there reports the
/// content's own width, the count grows, the next row is
/// wider still, and the cards run off to the right in
/// one row instead of wrapping to the screen. A wall
/// that measures its viewport before entering the scroll
/// area and counts from that width wraps adaptively no
/// matter what the content did last frame.
pub(super) fn showroom_columns_for_width(available: f32, minimum_width: f32) -> (usize, f32) {
    let columns = ((available + 12.0) / (minimum_width + 12.0))
        .floor()
        .max(1.0) as usize;
    let width = ((available + 12.0) / columns as f32 - 12.0).floor();
    (columns, width.max(1.0))
}

/// ============================================================
/// 墙面行虚拟化（perf P2, 2026-12-19, 我方新增·性能）：
/// #30/#20 两面墙的卡片行在视口外（加 overscan）时不再逐卡
/// 渲染，只占位一行实测高度并合成与真实渲染逐像素一致的
/// 卡 rect，供拖拽/seam/空白点击的几何消费方照常读取。
/// 卡高不是常量（摘要行、标签行折行、备注折行都会撑高），
/// 所以高度只能实测缓存：第一次（或数据/宽度/语言/会话
/// 形态变化后）全量渲染并记录每卡高度，之后滚动帧只渲染
/// 视口附近的行。缓存键 =（库 change stamp, 卡宽 bits,
/// 会话形态, 呈现语言）——任一变化整表失效重测；无 stamp
/// （无库/写锁竞争）时不虚拟化，行为与从前逐帧一致。
/// ============================================================

/// 视口上下各多渲染的距离（约三行卡），快速滚动时行在
/// 进入视口前已经实建，不出现空白占位闪烁。
pub(super) const WALL_ROW_OVERSCAN: f32 = 800.0;

#[derive(Default)]
pub(super) struct CardHeightCache {
    key: Option<((u64, i64), u32, u8, String)>,
    heights: std::collections::HashMap<String, f32>,
}

impl CardHeightCache {
    /// 本帧的缓存键；键变化（或无键）整表失效。返回 true
    /// 表示本帧可虚拟化（键在且与记录同键）。
    pub(super) fn begin(
        &mut self,
        key: Option<((u64, i64), u32, u8, &str)>,
    ) -> bool {
        let same = match (&self.key, &key) {
            (Some((s, w, k, lang)), Some((s2, w2, k2, lang2))) => {
                s == s2 && w == w2 && k == k2 && lang == lang2
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.heights.clear();
            self.key = key.map(|(s, w, k, lang)| (s, w, k, lang.to_string()));
        }
        self.key.is_some()
    }

    pub(super) fn height(&self, id: &str) -> Option<f32> {
        self.heights.get(id).copied()
    }

    pub(super) fn record(&mut self, id: &str, height: f32) {
        if self.key.is_some() && height > 0.0 {
            self.heights.insert(id.to_string(), height);
        }
    }
}

/// 一行卡是否完全落在视口 + overscan 之外（row_top 为该行
/// 在当前帧屏幕坐标下的顶边，滚动区内 cursor 即此坐标系，
/// 与 clip_rect 同系）。
pub(super) fn wall_row_offscreen(ui: &egui::Ui, row_top: f32, row_h: f32) -> bool {
    let clip = ui.clip_rect();
    row_top + row_h < clip.top() - WALL_ROW_OVERSCAN
        || row_top > clip.bottom() + WALL_ROW_OVERSCAN
}

/// 墙面帧计时日志（perf P2，真机验用）：环境变量
/// QIMU_PERF_LOG=1 时每 30 帧向 stderr 打一行
/// `[qimu-perf] wall=#30 cards=总/实建 ms=墙渲染耗时`。
/// 未设置时只有一次 OnceLock 读，零分配。
pub(super) fn wall_perf_start() -> Option<std::time::Instant> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("QIMU_PERF_LOG").is_some()) {
        Some(std::time::Instant::now())
    } else {
        None
    }
}

pub(super) fn wall_perf_log(
    wall: &str,
    total: usize,
    rendered: usize,
    started: Option<std::time::Instant>,
) {
    let Some(started) = started else { return };
    static FRAMES: [std::sync::atomic::AtomicUsize; 3] = [
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    ];
    let slot = match wall {
        "#30" => 0,
        "#20" => 1,
        _ => 2,
    };
    let frame = FRAMES[slot].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if frame % 30 == 0 {
        eprintln!(
            "[qimu-perf] wall={wall} cards={total}/{rendered} ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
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

/// Prototype default and danger controls (the primary
/// control is `q_primary_button` below).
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
/// .del-pop .danger (font-weight 800): used by the
/// standard confirm dialog's danger variant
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

/// 标准确认栏 (std_confirm_bar, user ruling 2026-12-11):
/// the #31 drill header's 确定 / 取消 row — its position
/// and style judged good on the real device — named as
/// the shared component (the std_card / std_title naming
/// line) and carried to the #30 session heads. The bar
/// is accent-filled (radius 6, 12x8 inner margin); the
/// caller's left content stands in white on it, and the
/// seats sit at the right with the confirm rightmost:
/// white fill, accent strong text. 取消 — and the
/// optional extra seat left of it （页面排序 on the #30
/// session heads) — is white text on a translucent
/// white fill. Every seat is 28 high at radius 6; the
/// confirm's min width follows its label (72 for a
/// two-character label, 88 beyond, 确认更换's standing
/// width on #31). Returns which seat was clicked.
pub(super) struct StdConfirmBar {
    pub(super) confirm: bool,
    pub(super) cancel: bool,
    pub(super) extra: bool,
}

pub(super) fn std_confirm_bar(
    ui: &mut egui::Ui,
    confirm_label: &str,
    can_confirm: bool,
    extra_label: Option<&str>,
    left: impl FnOnce(&mut egui::Ui),
) -> StdConfirmBar {
    let mut act = StdConfirmBar {
        confirm: false,
        cancel: false,
        extra: false,
    };
    egui::Frame::NONE
        .fill(palette_color(ACCENT))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                left(ui);
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let confirm_width = if confirm_label.chars().count() > 2 {
                            88.0
                        } else {
                            72.0
                        };
                        let button = egui::Button::new(
                            egui::RichText::new(confirm_label)
                                .size(12.5)
                                .strong()
                                .color(palette_color(ACCENT)),
                        )
                        .fill(egui::Color32::WHITE)
                        .corner_radius(6)
                        .min_size(egui::vec2(confirm_width, 28.0));
                        if ui.add_enabled(can_confirm, button).clicked() {
                            act.confirm = true;
                        }
                        let ghost = |label: &str| {
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .size(12.5)
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_white_alpha(36))
                            .corner_radius(6)
                            .min_size(egui::vec2(72.0, 28.0))
                        };
                        if ui.add(ghost(tr("取消"))).clicked() {
                            act.cancel = true;
                        }
                        if let Some(extra_label) = extra_label {
                            if ui.add(ghost(extra_label)).clicked() {
                                act.extra = true;
                            }
                        }
                    },
                );
            });
        });
    act
}

/// The segmented control: the prototype's segctl form
/// （视图/页签切换 — a --panel2 container, neutral --panel3
/// selected fill). Converge batch 3 (user ruling
/// 2026-12-12): the accent-filled Solid pill style had
/// zero seats and is deleted with its q_seg_pills
/// painter; this soft form is the one segmented control.
/// The accent-soft paradigm belongs to .show-seg, which
/// the showroom sidebar draws directly.
pub(super) fn segmented(
    ui: &mut egui::Ui,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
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
/// ghost button and ONE segmented control. New surfaces (Home,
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


#[cfg(test)]
mod showroom_columns_tests {
    use super::showroom_columns_for_width;

    #[test]
    fn dialog_title_default_is_18px() {
        // Tail line T8: the 18-vs-19 call settles on 18 —
        // the dialog title default is the title kit's
        // page-title caliber, one shared constant.
        assert_eq!(super::TITLE_PAGE_SIZE, 18.0);
        assert_eq!(super::super::DIALOG_TITLE_SIZE_DEFAULT, 18.0);
    }

    #[test]
    fn columns_wrap_to_the_measured_width() {
        // A 1200px viewport at the 280 minimum: four
        // columns of 291, never a fifth running off-screen.
        assert_eq!(showroom_columns_for_width(1200.0, 280.0), (4, 291.0));
        // Narrower than one minimum column: one column at
        // the width there is.
        assert_eq!(showroom_columns_for_width(200.0, 280.0), (1, 200.0));
        // The row a count admits always fits the width it
        // was counted from.
        for available in [320.0, 575.0, 576.0, 900.0, 1600.0, 2560.0] {
            let (columns, width) = showroom_columns_for_width(available, 280.0);
            assert!(columns >= 1);
            assert!(
                columns as f32 * width + (columns - 1) as f32 * 12.0 <= available + 0.5,
                "{available}: {columns} x {width} overflows"
            );
        }
    }

    /// Resolution matrix (user item 5, 2026-12-23): the
    /// card walls at the common window widths under the
    /// common Windows display scalings. egui works in
    /// logical points, so a physical width W at scaling S
    /// reaches the wall as W / S; the walls then count
    /// columns from that width minus their frame inset
    /// (0 for the showroom walls, 10 for the index body,
    /// 40 for the #30 module wall). For every cell: the
    /// row fits without overflow, no further minimum-width
    /// column would fit (the count is maximal), and the
    /// card width never drops under the 280 minimum the
    /// walls ask for — one width for the whole row, so
    /// every card in a wall is the same width and the
    /// insertion seams sit on a constant pitch (the seam
    /// centering itself is asserted in drag::seat_tests).
    /// This is geometry only; how the walls actually look
    /// at each resolution stays a real-device check.
    #[test]
    fn columns_hold_across_resolutions_and_scalings() {
        // Exact pins for the #30 wall (inset 40) so a
        // formula change shows up as a named cell, not a
        // property wobble: (physical, scaling) -> (cols, w).
        for (physical, scaling, expected) in [
            (1280.0, 1.0, (4, 301.0)),
            (1280.0, 1.25, (3, 320.0)),
            (1280.0, 1.5, (2, 400.0)),
            (1600.0, 1.0, (5, 302.0)),
            (1600.0, 1.25, (4, 301.0)),
            (1600.0, 1.5, (3, 334.0)),
            (1920.0, 1.0, (6, 303.0)),
            (1920.0, 1.25, (5, 289.0)),
            (1920.0, 1.5, (4, 301.0)),
            (2560.0, 1.0, (8, 304.0)),
            (2560.0, 1.25, (6, 324.0)),
            (2560.0, 1.5, (5, 323.0)),
        ] {
            let available = physical / scaling - 40.0;
            assert_eq!(
                showroom_columns_for_width(available, 280.0),
                expected,
                "{physical} @ {scaling} (available {available})"
            );
        }
        for physical in [1280.0, 1600.0, 1920.0, 2560.0] {
            for scaling in [1.0, 1.25, 1.5] {
                for inset in [0.0, 10.0, 40.0] {
                    let available = physical / scaling - inset;
                    let (columns, width) = showroom_columns_for_width(available, 280.0);
                    let row = columns as f32 * width + (columns - 1) as f32 * 12.0;
                    assert!(
                        row <= available + 0.5,
                        "{physical} @ {scaling} inset {inset}: \
                         {columns} x {width} = {row} overflows {available}"
                    );
                    assert!(
                        width >= 280.0,
                        "{physical} @ {scaling} inset {inset}: card width {width} under minimum"
                    );
                    // Maximality: one more minimum column
                    // (plus its gap) would not fit.
                    assert!(
                        (columns + 1) as f32 * 280.0 + columns as f32 * 12.0 > available,
                        "{physical} @ {scaling} inset {inset}: {columns} columns is not maximal"
                    );
                }
            }
        }
        // Widening the window never loses a column.
        let mut previous = 0;
        for available in [800.0, 1024.0, 1280.0, 1536.0, 1920.0, 2048.0, 2560.0] {
            let (columns, _) = showroom_columns_for_width(available, 280.0);
            assert!(columns >= previous, "columns dropped at {available}");
            previous = columns;
        }
    }
}
