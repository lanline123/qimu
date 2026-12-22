use super::*;
use crate::account_menu::{AccountMenu, AccountMenuAction, AccountMenuEntry};
use crate::server_menu::{ServerMenu, ServerMenuAction, ServerMenuEntry};
use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Write as _;

thread_local! {
    pub(super) static LIGHT_THEME: Cell<bool> = const { Cell::new(false) };
    pub(super) static ENGLISH_UI: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn palette_color(dark: egui::Color32) -> egui::Color32 {
    if !LIGHT_THEME.get() {
        return dark;
    }
    // Contrast step (user report 2026-11-30): the light ladder's
    // canvas sank one step (#F5F6F8 -> #E9ECF1, doubling the
    // canvas-to-card lightness gap) and both border tiers darkened
    // one step (CARD_BORDER / SEPARATOR #E3E5EA -> #D4D8E0,
    // FIELD_BORDER #D2D5DE -> #BEC4D0). Matching is by VALUE:
    // CHROME / HEADER_BG share APP_BG's value and ride its arm;
    // LINE_34 shares SEPARATOR's value and rides its arm.
    let rgb = if dark == APP_BG {
        0xe9ecf1
    } else if dark == CARD_BG {
        0xffffff
    } else if dark == PANEL_BG {
        0xffffff
    } else if dark == HOVER_BG {
        0xf1f2f5
    } else if dark == FIELD_BG {
        0xf1f2f5
    } else if dark == CARD_BORDER {
        0xd4d8e0
    } else if dark == PRESSED_BG {
        0xe4e6ec
    } else if dark == SEPARATOR {
        0xd4d8e0
    } else if dark == FIELD_BORDER {
        0xbec4d0
    } else if dark == TEXT_MAIN {
        0x000000
    } else if dark == TEXT_WEAK {
        0x373740
    } else if dark == TEXT_FAINT {
        0x55555f
    } else if dark == ACCENT_DEEP {
        0x1d4ed8
    } else if dark == CHIP_GREEN_BG {
        0xdcfce7
    } else if dark == CHIP_ORANGE_BG {
        0xfef3c7
    } else if dark == CHIP_BLUE_BG {
        0xdbeafe
    } else if dark == MINE_BG {
        0xeaf0fe
    } else if dark == ROSE_SOFT_BG {
        0xffe4e6
    } else if dark == CHIP_GREEN_FG {
        0x166534
    } else if dark == CHIP_ORANGE_FG {
        0xb45309
    } else if dark == ROSE {
        0xbe123c
    } else if dark == SEL_BG {
        0xe9efff
    } else {
        return dark;
    };
    egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub(super) fn query_component(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            output.push(char::from(byte));
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}

/// The wall faces' name match (line XW, user ruling
/// 2026-12-07 09:21): the toolbar search, run on a wall,
/// narrows that wall's own list by name — a case-insensitive
/// substring over the item's name-like fields, the core
/// search's match caliber (module by name / description,
/// index by name / note) carried to the walls' own rows.
/// An empty query matches everything: clearing the search
/// term is the exit from a wall's search state.
///
/// The wall search's query, trimmed and lowercased ONCE
/// per filter pass (perf line P5): the standing form
/// lowercased the query — and every candidate text —
/// again for every row of every frame the search stood.
/// Callers filtering a list compute this once and test
/// each row with `wall_search_hit_lowered`; the match
/// caliber is unchanged.
pub(super) fn wall_search_query(query: &str) -> String {
    query.trim().to_lowercase()
}

/// `wall_search_hit` against an already-lowered query
/// (see `wall_search_query`). An empty query matches
/// everything, as before.
pub(super) fn wall_search_hit_lowered(query_lower: &str, texts: &[&str]) -> bool {
    query_lower.is_empty()
        || texts
            .iter()
            .any(|text| search_text_contains(text, query_lower))
}

/// Case-insensitive substring with the search's exact
/// caliber — `text.to_lowercase()` contains the
/// already-lowered `needle` — without allocating a
/// lowercased copy of every candidate (perf line P5; the
/// core search's `search_text_contains` is the same
/// rule): a verbatim hit and the pure-ASCII case answer
/// allocation-free, only a non-ASCII miss pays the
/// original allocation. Identical result for every
/// input.
pub(super) fn search_text_contains(text: &str, needle: &str) -> bool {
    if needle.is_empty() || text.contains(needle) {
        return true;
    }
    if text.is_ascii() && needle.is_ascii() {
        if needle.len() > text.len() {
            return false;
        }
        return text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()));
    }
    text.to_lowercase().contains(needle)
}

/// Where a canonical search hit drills to (line VL, VG
/// item 23): the search's hits are the canonical model's
/// own objects — a module, an index, or a page entity.
/// The legacy hit kinds (old index / unit / deck) retired
/// from this search with the old-format retirement: the
/// old store's objects no longer surface here.
#[derive(Clone)]
pub(super) enum SearchTarget {
    /// A canonical module: drills into #31.
    Module(String),
    /// A canonical index: opens the #20 workspace on it.
    Index(String),
    /// A canonical page entity: drills into the module
    /// one of its live references stands in, landed on
    /// that reference's version.
    Page {
        module_id: String,
        version_id: String,
        /// The page entity and the chosen live reference
        /// (tail line B): the hit copies / cuts / deletes
        /// as that reference, through the one clipboard
        /// and the one delete resolver.
        page_id: String,
        reference_id: String,
    },
}

impl SearchTarget {
    fn caption(&self) -> &'static str {
        match self {
            Self::Module(_) => "模块",
            Self::Index(_) => "索引",
            Self::Page { .. } => "页面",
        }
    }
}

/// One canonical search hit, in the shape the results
/// page's standard cards consume: the card's title, its
/// secondary line, the version whose first page paints
/// its cover (empty = the placeholder ground), and the
/// language it presents in.
#[derive(Clone)]
pub(super) struct SearchHit {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) cover_version_id: String,
    pub(super) language: String,
    pub(super) target: SearchTarget,
}

struct WorkspaceMessage {
    body: String,
    at: f64,
}

#[derive(Default)]
pub(super) struct WorkspaceControls {
    pub(super) search_text: String,
    focus_search: bool,
    /// The page the current search was run from (line WF):
    /// the results are a content page of their own, and the
    /// deck bar's back returns to this page. Recorded on
    /// every search run that starts off the results page; a
    /// re-run from the results page itself keeps the first
    /// origin.
    pub(super) search_from: Option<Page>,
    pub(super) search_hits: Vec<SearchHit>,
    /// How many hits the results page has revealed so far
    /// (perf line P5): a fresh search reveals its cards a
    /// batch per frame instead of laying out the full
    /// 150-card cap (and warming every cover) on the
    /// landing frame. Reset by every search run; the
    /// final page — hits, order, selection, gestures —
    /// is exactly the standing one.
    search_revealed: usize,
    /// The search wall's selection: the shared model's
    /// (anchor, multi) pair over hit positions (as ids),
    /// display order = the grouped sections' order.
    pub(super) search_anchor: Option<String>,
    pub(super) search_multi: Vec<String>,
    /// The message wall's selection, same pair over
    /// message ids (S2: search/message single-select
    /// hand-rolling retired).
    pub(super) msg_anchor: Option<String>,
    pub(super) msg_multi: Vec<String>,
    /// Message cards' previous-frame rects (Q7): the
    /// whole-card gesture read is allocated BEFORE the
    /// card over the previous rect — the product wall's
    /// card_rects discipline — so the in-card delete
    /// button keeps its own hit rect. The frame response
    /// the card used to classify is hover-sensed: select,
    /// context menu and Tab focus never landed on it, so
    /// the message selection (and with it Delete / copy)
    /// was unreachable by mouse and keyboard alike.
    pub(super) msg_card_rects: std::collections::HashMap<String, egui::Rect>,
    search_error: Option<String>,
    messages: VecDeque<WorkspaceMessage>,
    pub(super) unread: usize,
    server_menu: ServerMenu,
    account_menu: AccountMenu,
}

impl WorkspaceControls {
    pub(super) fn record_message(&mut self, message: &str, now: f64, mark_unread: bool) {
        if !message.is_empty() {
            self.messages.push_front(WorkspaceMessage {
                body: message.into(),
                at: now,
            });
            self.messages.truncate(30);
            if mark_unread {
                self.unread = (self.unread + 1).min(30);
            }
        }
    }

    /// Either toolbar popup menu (account / server) is open.
    /// A popup menu owns the user's attention while it is up,
    /// so global shortcuts (the deckbar Delete key) stand down
    /// until it closes.
    pub(super) fn menu_open(&self) -> bool {
        self.account_menu.is_open() || self.server_menu.is_open()
    }
}

fn menu_item(ui: &mut egui::Ui, label: &str) -> bool {
    if ui.button(tr(label)).clicked() {
        ui.close();
        true
    } else {
        false
    }
}

impl App {
    pub(super) fn workspace_edit_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(egui::RichText::new(tr("编辑")).size(12.0), |ui| {
            // The visible undo / redo entries (tail line
            // T8, 2026-12-19): direct deletes keep no
            // confirm dialog, so the way back must be
            // findable without knowing Ctrl+Z — the edit
            // menu carries the application history's two
            // directions, greyed while their stack is
            // empty, spending the keyboard seats' own
            // apply path (page_ref_history_key). A modal
            // standing over the menu greys both, the
            // chords' own gate.
            let (can_undo, can_redo) = {
                let history = crate::page_history::PAGE_REF_HISTORY
                    .lock()
                    .unwrap();
                (history.can_undo(), history.can_redo())
            };
            let modal = self.modal_dialog_open();
            if ui
                .add_enabled(
                    can_undo && !modal,
                    egui::Button::new(tr("撤销")),
                )
                .clicked()
            {
                self.page_ref_history_key(true);
                ui.close();
            }
            if ui
                .add_enabled(
                    can_redo && !modal,
                    egui::Button::new(tr("重做")),
                )
                .clicked()
            {
                self.page_ref_history_key(false);
                ui.close();
            }
            ui.separator();
            if menu_item(ui, "全局搜索") {
                self.workspace_controls.focus_search = true;
            }
            if menu_item(ui, "刷新") {
                if self.user.is_some() {
                    self.refresh_all();
                } else {
                    self.refresh_local();
                }
            }
        })
        .response
        .on_hover_text(tr("编辑"))
        .on_disabled_hover_text(tr("编辑"));
    }

    pub(super) fn workspace_context_menus(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(egui::RichText::new(tr("索引")).size(12.0), |ui| {
            if menu_item(ui, "索引总览") {
                self.navigate_to(Page::Index);
            }
            if menu_item(ui, "新建索引") {
                self.act_new_index();
            }
        })
        .response
        .on_hover_text(tr("索引"))
        .on_disabled_hover_text(tr("索引"));
        ui.menu_button(egui::RichText::new(tr("演示")).size(12.0), |ui| {
            if menu_item(ui, "演示厅") {
                self.navigate_to(Page::Showroom);
                self.showroom.zone = "org".into();
                self.showroom.stack.pop_to(0);
            }
        })
        .response
        .on_hover_text(tr("演示"))
        .on_disabled_hover_text(tr("演示"));
        ui.menu_button(egui::RichText::new(tr("组织")).size(12.0), |ui| {
            let sections = self.settings_sections();
            for (section, label) in sections.into_iter().enumerate() {
                if matches!(label, "个人资料" | "组织管理" | "内容组与授权" | "审批队列")
                    && menu_item(ui, label)
                {
                    self.navigate_to(Page::Settings);
                    self.settings.section = section;
                }
            }
            if self.user.is_none() && menu_item(ui, "登录") {
                self.login_open = true;
            }
        })
        .response
        .on_hover_text(tr("组织"))
        .on_disabled_hover_text(tr("组织"));
        ui.menu_button(egui::RichText::new(tr("窗口")).size(12.0), |ui| {
            if menu_item(ui, "最小化") {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            if menu_item(
                ui,
                if maximized {
                    "还原窗口"
                } else {
                    "最大化"
                },
            ) {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            let fullscreen = ui.input(|input| input.viewport().fullscreen.unwrap_or(false));
            if menu_item(ui, if fullscreen { "退出全屏" } else { "全屏" }) {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
            }
        })
        .response
        .on_hover_text(tr("窗口"))
        .on_disabled_hover_text(tr("窗口"));
        // The Settings entry sits in the menu row beside the
        // 12.0 menu labels, so it takes the same explicit size —
        // a plain button would fall back to TextStyle::Button
        // (12.5) and read visibly larger than its neighbours
        // (user report 2026-11-30).
        if ui
            .button(egui::RichText::new(tr("设置")).size(12.0))
            .on_hover_text(tr("设置"))
            .on_disabled_hover_text(tr("设置"))
            .clicked()
        {
            self.navigate_to(Page::Settings);
        }
    }

    pub(super) fn workspace_account_button(&mut self, ui: &mut egui::Ui) {
        use craft_ui::buttons::{ButtonVisuals, IconButton, IconButtonStyle};
        let name = self
            .user
            .as_ref()
            .map(|user| s(user, "display_name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_default();
        let text = if self.user.is_some() {
            if name.is_empty() {
                self.role()
            } else {
                format!("{name} · {}", self.role())
            }
        } else {
            tr("本地工作区").to_string()
        };
        let font = egui::FontId::proportional(12.0);
        let full_label = ui.painter().layout_no_wrap(
            text.clone(),
            font.clone(),
            palette_color(TEXT_WEAK),
        );
        // The button hugs its label (10px of padding per side,
        // the measure the server button below also uses) between
        // the 92px floor and the 204px cap in the width formula.
        // A label too wide for the cap is ellipsized to fit
        // instead of running into the clip rect mid-glyph, and
        // the hover then carries the full text so a long name
        // stays readable.
        let (label, truncated) = if full_label.size().x + 20.0 <= 204.0 {
            (full_label, false)
        } else {
            let mut shown = text.clone();
            let galley = loop {
                let candidate = ui.painter().layout_no_wrap(
                    format!("{shown}…"),
                    font.clone(),
                    palette_color(TEXT_WEAK),
                );
                if candidate.size().x + 20.0 <= 204.0 || shown.is_empty() {
                    break candidate;
                }
                shown.pop();
            };
            (galley, true)
        };
        let hover_text = if truncated {
            text.clone()
        } else {
            tr("账户信息").to_string()
        };
        let rest = ButtonVisuals {
            fill: egui::Color32::TRANSPARENT,
            stroke: egui::Stroke::NONE,
            icon: palette_color(TEXT_WEAK),
        };
        let hovered = ButtonVisuals {
            fill: palette_color(PRESSED_BG),
            icon: palette_color(TEXT_MAIN),
            ..rest
        };
        let style = IconButtonStyle {
            normal: rest,
            hovered,
            pressed: Some(hovered),
            selected: hovered,
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        let width = (label.size().x + 20.0).clamp(92.0, 204.0);
        if IconButton::new(tr("账户信息"), egui::vec2(width, 24.0), &style)
            .selected(self.workspace_controls.account_menu.is_open())
            .show(ui, |ui, rect, tint| {
                ui.painter()
                    .with_clip_rect(rect)
                    .galley_with_override_text_color(
                        egui::pos2(
                            rect.center().x - label.size().x / 2.0,
                            rect.center().y - label.size().y / 2.0,
                        ),
                        label.clone(),
                        tint,
                    );
            })
            .on_hover_text(hover_text)
            .clicked()
        {
            self.workspace_controls.server_menu.close();
            self.workspace_controls
                .account_menu
                .set_open(!self.workspace_controls.account_menu.is_open());
        }
    }

    pub(super) fn workspace_server_button(&mut self, ui: &mut egui::Ui) {
        use craft_ui::buttons::{ButtonVisuals, IconButton, IconButtonStyle};
        let placeholder = if self.conns.is_empty() { tr("连接组织") } else { tr("选择服务器") };
        let active_name = self
            .active
            .and_then(|index| self.conns.get(index))
            .filter(|conn| {
                conn.token.is_some() && conn.status == ConnStatus::Connected
            })
            .map(|conn| conn.name.clone());
        let name = active_name.unwrap_or_else(|| placeholder.to_string());
        let mut widest: Option<(&str, f32)> = None;
        for conn in self.conns.iter().filter(|conn| {
            conn.token.is_some() && conn.status == ConnStatus::Connected
        }) {
            let width = ui
                .painter()
                .layout_no_wrap(
                    conn.name.clone(),
                    egui::FontId::proportional(12.0),
                    palette_color(TEXT_WEAK),
                )
                .size()
                .x;
            if widest.is_none_or(|(_, current)| width > current) {
                widest = Some((&conn.name, width));
            }
        }
        let label = short_label(ui, &name, palette_color(TEXT_WEAK), 180.0);
        let rest = ButtonVisuals {
            fill: egui::Color32::TRANSPARENT,
            stroke: egui::Stroke::NONE,
            icon: palette_color(TEXT_WEAK),
        };
        let hovered = ButtonVisuals {
            fill: palette_color(PRESSED_BG),
            icon: palette_color(TEXT_MAIN),
            ..rest
        };
        let style = IconButtonStyle {
            normal: rest,
            hovered,
            pressed: Some(hovered),
            selected: hovered,
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        let text_width = widest.map_or(label.size().x, |(_, width)| width);
        let width = (text_width.max(label.size().x) + 20.0).clamp(72.0, 200.0);
        let action = if self.conns.is_empty() { tr("连接组织") } else { tr("切换服务器") };
        if IconButton::new(action, egui::vec2(width, 24.0), &style)
            .selected(self.workspace_controls.server_menu.is_open())
            .show(ui, |ui, rect, tint| {
                ui.painter()
                    .with_clip_rect(rect)
                    .galley_with_override_text_color(
                        egui::pos2(rect.left() + 10.0, rect.center().y - label.size().y / 2.0),
                        label.clone(),
                        tint,
                    );
            })
            .on_hover_text(if self.conns.is_empty() { action.to_string() } else { format!("{action} · {name}") })
            .clicked()
        {
            self.workspace_controls.account_menu.close();
            if self.conns.is_empty() {
                self.workspace_controls.server_menu.close();
                self.navigate_to(Page::Settings);
                self.select_settings_section("服务器");
                return;
            }
            self.workspace_controls
                .server_menu
                .set_open(!self.workspace_controls.server_menu.is_open());
        }
    }

    pub(super) fn workspace_preferences(&mut self, ui: &mut egui::Ui) {
        use craft_ui::buttons::{ButtonVisuals, IconButton, IconButtonStyle};
        let icons = ChromeIcons;
        let rest = ButtonVisuals {
            fill: egui::Color32::TRANSPARENT,
            stroke: egui::Stroke::NONE,
            icon: palette_color(ICON_TINT),
        };
        let hovered = ButtonVisuals {
            fill: palette_color(PRESSED_BG),
            icon: palette_color(TEXT_MAIN),
            ..rest
        };
        let style = IconButtonStyle {
            normal: rest,
            hovered,
            pressed: Some(hovered),
            selected: hovered,
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        // The theme glyph is the one chrome icon with a large
        // filled area (theme.svg's half-disc). Icon textures
        // rasterize pure white (SvgStyle current_color #ffffff,
        // painted on transparency by the egui_extras/resvg
        // loader) and the draw tint multiplies through, so the
        // shared style's ICON_TINT — which is TEXT_MAIN, pure
        // white — renders the half-disc as a solid white block
        // on the dark menu bar (the reported white background).
        // The prototype's menu icons sit at a muted tone, so the
        // theme button gets its own glyph colors: TEXT_WEAK at
        // rest, brightening to TEXT_MAIN on hover. The glyph
        // file and all other icons are unchanged.
        let theme_hovered = ButtonVisuals {
            fill: palette_color(PRESSED_BG),
            stroke: egui::Stroke::NONE,
            icon: palette_color(TEXT_MAIN),
        };
        let theme_style = IconButtonStyle {
            normal: ButtonVisuals {
                fill: egui::Color32::TRANSPARENT,
                stroke: egui::Stroke::NONE,
                icon: palette_color(TEXT_WEAK),
            },
            hovered: theme_hovered,
            pressed: Some(theme_hovered),
            selected: theme_hovered,
            corner_radius: egui::CornerRadius::same(6),
            focus_stroke: egui::Stroke::new(1.0, ACCENT),
        };
        if IconButton::new(tr("切换主题"), egui::vec2(29.0, 24.0), &theme_style)
            .show(ui, |ui, rect, tint| {
                icons.paint(ui, ChromeIcon::Theme, rect.center(), 15.0, tint)
            })
            .on_hover_text(tr("切换主题"))
            .clicked()
        {
            let light = !LIGHT_THEME.get();
            LIGHT_THEME.set(light);
            apply_modern_style(ui.ctx());
            save_client_settings(json!({ "theme": if light { "light" } else { "dark" } }));
            ui.ctx().request_repaint();
        }

        let label = ui.painter().layout_no_wrap(
            tr("消息").into(),
            egui::FontId::proportional(12.0),
            palette_color(TEXT_WEAK),
        );
        let unread = self.workspace_controls.unread;
        let count = (unread > 0).then(|| {
            ui.painter().layout_no_wrap(
                unread.to_string(),
                egui::FontId::proportional(10.5),
                egui::Color32::WHITE,
            )
        });
        let count_width = count.as_ref().map_or(0.0, |count| count.size().x + 15.0);
        let width = 35.0 + label.size().x + count_width;
        if IconButton::new(tr("消息中心"), egui::vec2(width, 24.0), &style)
            .selected(self.page == Page::Messages)
            .show(ui, |ui, rect, tint| {
                let y = rect.center().y;
                icons.paint(
                    ui,
                    ChromeIcon::Bell,
                    egui::pos2(rect.left() + 14.5, y),
                    15.0,
                    tint,
                );
                let x = rect.left() + 28.0;
                ui.painter().galley_with_override_text_color(
                    egui::pos2(x, y - label.size().y / 2.0),
                    label.clone(),
                    tint,
                );
                if let Some(count) = count {
                    let x = x + label.size().x + 3.0;
                    let bubble = egui::Rect::from_min_size(
                        egui::pos2(x, y - 7.5),
                        egui::vec2(count_width - 3.0, 15.0),
                    );
                    ui.painter().rect_filled(bubble, 255.0, palette_color(ROSE));
                    ui.painter().galley(
                        bubble.center() - count.size() / 2.0,
                        count,
                        egui::Color32::WHITE,
                    );
                }
            })
            .on_hover_text(if unread == 0 {
                tr("消息中心").to_owned()
            } else {
                format!("{} · {unread}", tr("消息中心"))
            })
            .clicked()
        {
            // The badge is the mirror's real unread count now:
            // opening the page no longer marks anything read —
            // read state flips per card, on the card's own
            // click (user ruling 2026-11-25).
            self.navigate_to(Page::Messages);
        }

        // Language switch (height settled at 24, user
        // ruling 2026-12-01). What actually sets this
        // tray's height is the content row's reservation,
        // not the segments: `ui.horizontal` reserves the
        // CALLER Ui's `spacing.interact_size.y` up front,
        // and the centred cross-axis layout fills each
        // segment's frame to that reserved height, so the
        // reservation is committed to the row in full. The
        // content Ui inherits the global interact height
        // (28, palette.rs apply_modern_style), so unpinned
        // the row is 28 and the painted tray is
        // 28 + 2×1 margin + 2×1 stroke = 32 — the whole
        // menu row, whatever the segments ask for. Four
        // earlier corrections (aae91e4b, cd01e875,
        // 14092282) only ever changed the lining and the
        // segments' own minimum, never this layer, which
        // is why the tray never got shorter. The pin in
        // the Frame closure below sets the content Ui's
        // interact height to 20 BEFORE the horizontal
        // call: row reservation 20, segments 20 (their
        // local spacing matches), painted tray
        // = 20 + 2×1 + 2×1 = 24, flush with the 24px
        // icon buttons in this cluster, 4px of air top
        // and bottom in the 32px row, centred by the
        // row's right-to-left layout. Do not re-derive
        // the tray height from the segment height alone;
        // that accounting is what kept missing the 28.
        // The selected segment keeps its pre-rebuild
        // treatment — PRESSED_BG ground with TEXT_MAIN
        // text, the prototype .seg-pills `.on` reading
        // (panel ground, ink text): no ACCENT fill, no
        // white text. Click behaviour is unchanged.
        egui::Frame::NONE
            .fill(palette_color(FIELD_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
            .corner_radius(6)
            .inner_margin(1)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 20.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.spacing_mut().button_padding = egui::vec2(9.0, 0.0);
                    for (english, label) in [(true, "English"), (false, "中文")] {
                        let selected = ENGLISH_UI.get() == english;
                        let button = egui::Button::new(
                            egui::RichText::new(label)
                                .size(12.0)
                                .strong()
                                .color(if selected {
                                    palette_color(TEXT_MAIN)
                                } else {
                                    palette_color(TEXT_WEAK)
                                }),
                        )
                        .fill(if selected {
                            palette_color(PRESSED_BG)
                        } else {
                            egui::Color32::TRANSPARENT
                        })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(6);
                        if ui.add(button).on_hover_text(label).clicked() && !selected {
                            ENGLISH_UI.set(english);
                            save_client_settings(
                                json!({ "locale": if english { "en-us" } else { "zh-hans" } }),
                            );
                            ui.ctx().request_repaint();
                        }
                    }
                });
            });
    }

    /// The wall face the toolbar search scopes to when it
    /// stands (line XW, user ruling 2026-12-07 09:21):
    /// name search is the toolbar search box's capability —
    /// there are no per-page search entries — and a search
    /// run on a wall searches only that wall's kind and
    /// presents in that wall's own content box. Returns the
    /// scope of the standing wall, or None when the standing
    /// face is no wall (a drill-down frame, another page):
    /// those keep the results-page channel.
    fn wall_search_scope(&self) -> Option<Page> {
        match self.page {
            Page::Content
                if matches!(self.content.stack.top(), ContentFrame::Wall(_))
                    && !self.content.cache_open =>
            {
                Some(Page::Content)
            }
            Page::Index if self.index.canonical_selected_id.is_none() => Some(Page::Index),
            Page::Showroom if matches!(self.showroom.stack.top(), SrFrame::Wall) => {
                Some(Page::Showroom)
            }
            Page::Products if matches!(self.products.stack.top(), ProductsFrame::Wall) => {
                Some(Page::Products)
            }
            _ => None,
        }
    }

    /// A picking session stands (the build-an-index session
    /// on #30, the canonical face's insert / replace /
    /// version pickers on #20.1.1): the search box answers
    /// under the sessions' standing guard — it may narrow
    /// the wall the session picks from, it never takes the
    /// user away (line XW; the sidebar outlet's pick-session
    /// exception is the same discipline).
    fn pick_session_standing(&self) -> bool {
        self.build_index.is_some()
            || self.insert_pick.is_some()
            || self.change_version.is_some()
            || self.index.canonical_pick_open
    }

    pub(super) fn workspace_search_box(&mut self, ui: &mut egui::Ui) {
        let width = (ui.ctx().content_rect().width() - 650.0).clamp(110.0, 250.0);
        // The hint names the standing wall's scope (line
        // XW): on a wall the box searches that wall's kind
        // alone; anywhere else it keeps the global wording.
        let hint = match self.wall_search_scope() {
            Some(Page::Content) => tr("搜索模块…"),
            Some(Page::Index) => tr("搜索索引…"),
            Some(Page::Showroom) => tr("搜索演示…"),
            Some(Page::Products) => tr("搜索产品…"),
            _ => tr("搜索模块、索引、页面…"),
        };
        let response = ui.add_sized(
            [width, 26.0],
            egui::TextEdit::singleline(&mut self.workspace_controls.search_text)
                .desired_width(width)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(hint),
        );
        if std::mem::take(&mut self.workspace_controls.focus_search) {
            response.request_focus();
        }
        if (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
        {
            self.run_workspace_search();
        }
    }

    pub(super) fn run_workspace_search(&mut self) {
        let query = self.workspace_controls.search_text.trim().to_string();
        // The wall-scoped run (line XW, user ruling
        // 2026-12-07 09:21): on one of the four walls the
        // term lands in that wall's own search state and
        // the wall's list narrows in place — no page
        // change, no results page. An empty term clears
        // the wall's search state: clearing the term is
        // the exit, back to the full wall (the folder
        // filter's exit caliber, line WM). The products
        // wall's state is its standing search field, the
        // one its item filter already reads.
        match self.wall_search_scope() {
            Some(Page::Content) => {
                self.content.module_search = query;
                return;
            }
            Some(Page::Index) => {
                self.index.canonical_search = query;
                return;
            }
            Some(Page::Showroom) => {
                self.showroom.wall_search = query;
                return;
            }
            Some(Page::Products) => {
                self.products.search = query;
                return;
            }
            _ => {}
        }
        // Off the walls a standing picking session holds
        // the search in place entirely: the global run
        // would switch the page to the results page, and a
        // session is never taken away by a search (line
        // XW, the pick-session guard).
        if self.pick_session_standing() {
            return;
        }
        let query = query.as_str();
        if query.is_empty() {
            return;
        }
        // The canonical search (line VL, VG item 23): this
        // search reads the local canonical library only —
        // modules, indexes and page entities as first-class
        // hits, computed by the local face's
        // /v1/module-search arm (core `search_module_model`).
        // The legacy funnel is retired from this search:
        // the in-memory scans of the old index / showroom /
        // unit lists and both /v1/search calls (the local
        // old-store full-text and the F7 organization merge)
        // are gone, so old Deck/Unit hits no longer surface.
        // Canonical content is local by ruling (G3), so
        // with no local library open there is nothing to
        // search and the results page simply reports no matches;
        // the server carries no canonical search branch yet
        // (a named gap — line VL report). The presentation
        // language rides along only to resolve module
        // covers; it never filters hits.
        let mut hits = Vec::new();
        self.workspace_controls.search_error = None;
        if self.local.is_some() {
            let language = self.pref_lang();
            match self.call_work(
                "GET",
                &format!(
                    "/v1/module-search?q={}&language={}",
                    query_component(query),
                    query_component(&language)
                ),
                None,
            ) {
                Ok(response) => {
                    for hit in response["hits"].as_array().into_iter().flatten() {
                        let target = match s(hit, "kind").as_str() {
                            "module" => SearchTarget::Module(s(hit, "id")),
                            "index" => SearchTarget::Index(s(hit, "id")),
                            "page" => SearchTarget::Page {
                                module_id: s(hit, "module_id"),
                                version_id: s(hit, "version_id"),
                                page_id: s(hit, "id"),
                                reference_id: s(hit, "reference_id"),
                            },
                            _ => continue,
                        };
                        hits.push(SearchHit {
                            title: s(hit, "title"),
                            detail: s(hit, "detail"),
                            cover_version_id: s(hit, "cover_version_id"),
                            language: s(hit, "language"),
                            target,
                        });
                    }
                }
                Err(error) => self.workspace_controls.search_error = Some(error),
            }
        }
        self.workspace_controls.search_hits = hits;
        self.workspace_controls.search_revealed = 0;
        self.workspace_controls.search_anchor = None;
        self.workspace_controls.search_multi.clear();
        // The results land on a content page of their own
        // (user ruling 2026-12-07, line WF): the central
        // panel switches to the results page, at the same
        // level as every other content page — the floating
        // results window is retired. The origin page is
        // recorded for the deck bar's back; the assignment
        // is direct, the deep-jump form, so the origin
        // page's own state is never touched and returning
        // restores it exactly as left.
        if self.page != Page::Search {
            self.workspace_controls.search_from = Some(self.page);
        }
        self.page = Page::Search;
    }

    pub(super) fn workspace_control_windows(&mut self, ctx: &egui::Context) {
        // Customer display mode carries no chrome (shell.rs
        // stands the menu bar/toolbar down): a menu left open
        // on entry must not float over the customer face —
        // the account menu now holds the identity switch and
        // logout. Close both and skip rendering; exiting the
        // mode does not resurrect them.
        if self.pd_customer_active() {
            self.workspace_controls.account_menu.close();
            self.workspace_controls.server_menu.close();
            return;
        }
        if self.workspace_controls.account_menu.is_open() {
            let display_name = self
                .user
                .as_ref()
                .map(|user| s(user, "display_name"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| {
                    if self.user.is_some() {
                        s(self.user.as_ref().unwrap(), "username")
                    } else {
                        tr("未登录").to_string()
                    }
                });
            let username = self
                .user
                .as_ref()
                .map(|user| s(user, "username"))
                .unwrap_or_default();
            let role = if self.user.is_some() {
                self.role()
            } else {
                String::new()
            };
            let server = self.active_server_label();
            let email = if self.user.is_some() {
                self.settings.profile.get("email").cloned().unwrap_or_default()
            } else {
                String::new()
            };
            let phone = if self.user.is_some() {
                self.settings.profile.get("phone").cloned().unwrap_or_default()
            } else {
                String::new()
            };
            let entry = AccountMenuEntry {
                name: &display_name,
                role: &role,
                username: &username,
                email: &email,
                phone: &phone,
                server: &server,
                signed_in: self.user.is_some(),
                identity: self.identity(),
                can_switch_identity: self.can_switch_identity(),
            };
            let controls = &mut self.workspace_controls;
            if let Some(action) =
                controls
                    .account_menu
                    .show(ctx, egui::Id::unique("workspace-account-menu"), &entry)
            {
                if !matches!(action, AccountMenuAction::SetIdentity(_)) {
                    controls.account_menu.close();
                }
                match action {
                    AccountMenuAction::SetIdentity(target) => self.set_identity(target.is_admin()),
                    AccountMenuAction::OpenProfile => {
                        if let Some(section) = self
                            .settings_sections()
                            .iter()
                            .position(|label| *label == "个人资料")
                        {
                            self.navigate_to(Page::Settings);
                            self.settings.section = section;
                        }
                    }
                    AccountMenuAction::Logout => self.logout(),
                    AccountMenuAction::Login => self.login_open = true,
                }
            }
        }
        if self.workspace_controls.server_menu.is_open() {
            let entries: Vec<_> = self
                .conns
                .iter()
                .enumerate()
                .map(|(index, conn)| {
                    let detail = if conn.username.is_empty() {
                        conn.url.clone()
                    } else {
                        format!("{} · {}", conn.url, conn.username)
                    };
                    let (status, color) = match conn.status {
                        ConnStatus::Connected => ("已连接", palette_color(CHIP_GREEN_FG)),
                        ConnStatus::Failed => ("连接失败", palette_color(ROSE)),
                        ConnStatus::LoggedOut => ("未登录", palette_color(TEXT_WEAK)),
                    };
                    ServerMenuEntry {
                        name: &conn.name,
                        detail,
                        status,
                        status_color: color,
                        active: self.active == Some(index),
                    }
                })
                .collect();
            let controls = &mut self.workspace_controls;
            if let Some(action) =
                controls
                    .server_menu
                    .show(ctx, egui::Id::unique("workspace-server-menu"), &entries)
            {
                controls.server_menu.close();
                match action {
                    ServerMenuAction::AddServer => {
                        self.navigate_to(Page::Settings);
                        self.select_settings_section("服务器");
                    }
                    ServerMenuAction::Select(index) => self.activate(index),
                    ServerMenuAction::Disconnect(index) => self.disconnect_conn(index),
                }
            }
        }
    }

    /// The search results page (user ruling 2026-12-07,
    /// line WF): the toolbar search's hits as a content
    /// page in the standard page form — the #30/#20 walls'
    /// own frame (20px on every side), one group header
    /// per hit kind, and the standard-card grid
    /// (showroom_columns at the 280 minimum, the walls'
    /// 12px spacing). The cards and their gesture reading
    /// are line VL's, unchanged: a single click selects, a
    /// double click drills. A failed search and an empty
    /// result read on the page itself, in the walls' empty
    /// form. The page carries no back link of its own —
    /// the deck bar's back returns to the page the search
    /// was run from (the back convergence, user ruling
    /// 2026-12-06 17:50).
    pub(super) fn search_body(&mut self, ui: &mut egui::Ui) {
        // The hits are cloned out of the controls state so
        // the cards can render through App (cover textures)
        // while the page's selection is written back
        // afterwards — the retired window's pattern, kept.
        let hits = self.workspace_controls.search_hits.clone();
        let error = self.workspace_controls.search_error.clone();
        let mut anchor = self.workspace_controls.search_anchor.clone();
        let mut multi = self.workspace_controls.search_multi.clone();
        // The grouped sections' positions, computed once
        // (perf line P5: the standing form re-filtered the
        // hits per kind for the display order and again
        // per section inside the scroll render). Display
        // order is the sections' positions flattened.
        let groups: [(&str, fn(&SearchTarget) -> bool); 3] = [
            ("模块", |t| matches!(t, SearchTarget::Module(_))),
            ("索引", |t| matches!(t, SearchTarget::Index(_))),
            ("页面", |t| matches!(t, SearchTarget::Page { .. })),
        ];
        let grouped: Vec<Vec<usize>> = groups
            .iter()
            .map(|(_, is_kind)| {
                hits.iter()
                    .enumerate()
                    .filter(|(_, hit)| is_kind(&hit.target))
                    .map(|(position, _)| position)
                    .collect()
            })
            .collect();
        let order: Vec<String> = grouped
            .iter()
            .flat_map(|positions| positions.iter().map(|position| position.to_string()))
            .collect();
        // Batched reveal (perf line P5): the landing frame
        // lays out the first batch of cards — more than a
        // viewport at the standing card size — and each
        // following frame reveals one batch more until the
        // full result stands. Selection order and the
        // final page are unchanged; only the first frames
        // after a search spread the layout/cover cost.
        const SEARCH_REVEAL_STEP: usize = 36;
        let reveal = self
            .workspace_controls
            .search_revealed
            .max(SEARCH_REVEAL_STEP)
            .min(hits.len().max(SEARCH_REVEAL_STEP));
        let mut drill: Option<SearchTarget> = None;
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                // Wall width measured outside the scroll area
                // (the #30 wrap discipline, 2026-12-11): inside,
                // available_width can ratchet wider than the
                // screen and the grid stops wrapping; the count
                // reads this width and the content is pinned to it.
                let wall_w = ui.available_width().max(1.0);
                egui::ScrollArea::vertical()
                    .id_salt("workspace-search-results")
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(wall_w);
                        if let Some(error) = &error {
                            ui.label(format!("{} · {error}", tr("搜索失败")));
                        }
                        if hits.is_empty() {
                            empty_note(ui, tr("没有匹配结果"));
                        }
                        // One section per hit kind, in the
                        // module / index / page order, under
                        // the shared group header; a kind with
                        // no hits shows no section. The reveal
                        // budget (above) caps how many cards
                        // this frame lays out, sections in
                        // order; a section past the budget
                        // waits for its frame whole, header
                        // included.
                        let mut first_section = true;
                        let mut budget = reveal;
                        for ((name, _), positions) in groups.iter().zip(grouped.iter()) {
                            if positions.is_empty() || budget == 0 {
                                continue;
                            }
                            let shown = positions.len().min(budget);
                            budget -= shown;
                            let positions = &positions[..shown];
                            if !first_section {
                                ui.add_space(8.0);
                            }
                            first_section = false;
                            let label = tr(name);
                            group_header(ui, &label, None, 0, |_| {});
                            let prev_spacing = ui.spacing().item_spacing;
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                            let (columns, card_w) = showroom_columns_for_width(wall_w, 280.0);
                            for row in positions.chunks(columns) {
                                ui.horizontal_top(|ui| {
                                    for &position in row {
                                        let hit = &hits[position];
                                        let resp = self.std_card(
                                            ui,
                                            StdCard {
                                                width: card_w,
                                                min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                                title: &hit.title,
                                                cover: &hit.cover_version_id,
                                                cover_page: 0,
                                                cover_lang: None,
                                                cover_presentation: None,
                                                selected: selection_contains(&anchor, &multi, &position.to_string()),
                                                scope: None,
                                                variant: CardVariant::Normal,
                                                cut: match &hit.target {
                                                    SearchTarget::Module(id) => self
                                                        .page_ref
                                                        .clipboard
                                                        .is_cut(crate::page_ref_state::ClipPayloadKind::Modules, id),
                                                    SearchTarget::Index(id) => self
                                                        .page_ref
                                                        .clipboard
                                                        .is_cut(crate::page_ref_state::ClipPayloadKind::Indexes, id),
                                                    SearchTarget::Page { reference_id, .. } => self
                                                        .page_ref
                                                        .clipboard
                                                        .is_cut(crate::page_ref_state::ClipPayloadKind::PageRefs, reference_id),
                                                },
                                            },
                                            |_app, ui| {
                                                if !hit.detail.is_empty() {
                                                    ui.label(
                                                        egui::RichText::new(&hit.detail)
                                                            .size(11.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                    );
                                                }
                                                let tags = CardTags {
                                                    language: hit.language.clone(),
                                                    ..Default::default()
                                                };
                                                card_tag_row(ui, &tags, |ui| {
                                                    chip(
                                                        ui,
                                                        tr(hit.target.caption()),
                                                        ACCENT,
                                                        CHIP_BLUE_BG,
                                                    );
                                                });
                                            },
                                        );
                                        let signals = std_card_signals(
                                            ui,
                                            resp.response.rect,
                                            ui.scope_id().with(("search-hit", position)),
                                            egui::Sense::click(),
                                        );
                                        // 六能力段（第二批线 A；
                                        // 搜索豁免缝/拖，尾巴线 B
                                        // 补页面命中，旧尾 T2 补
                                        // 模块/索引命中删除）：模块/
                                        // 索引/页面命中复制/剪切登记
                                        // 对应载荷（页面登记引用
                                        // 身份，core 锚引用）；删除
                                        // 走统一解析器同类整批
                                        // （页面删引用、模块整模块
                                        // 进回收站确认、索引走索引
                                        // 删除确认；混选整单拒绝），
                                        // 粘贴无落点置灰。右键先选中
                                        // 本卡，菜单读选择全集
                                        // （同类整批登记）。
                                        if !selection_contains(
                                            &anchor,
                                            &multi,
                                            &position.to_string(),
                                        ) && signals.response.secondary_clicked()
                                        {
                                            anchor =
                                                Some(position.to_string());
                                            multi.clear();
                                        }
                                        let search_nodes = six_ability_nodes(
                                            0,
                                            SixAbility::new(
                                                Some(true),
                                                Some(true),
                                                Some(false),
                                                Some(true),
                                            ),
                                        );
                                        if let Some(n) = card_context_menu(
                                            &signals.response,
                                            140.0,
                                            &search_nodes,
                                        ) {
                                            // 选择先写回，登记/解析
                                            // 读同一选择（渲染后写
                                            // 回会覆盖这里的改动，
                                            // 故先同步本地对）。
                                            self.workspace_controls
                                                .search_anchor =
                                                anchor.clone();
                                            self.workspace_controls
                                                .search_multi =
                                                multi.clone();
                                            if n == SIX_COPY {
                                                self.clip_register_selection(
                                                    false,
                                                );
                                            } else if n == SIX_CUT {
                                                self.clip_register_selection(
                                                    true,
                                                );
                                            } else if n == SIX_DELETE {
                                                let targets = self
                                                    .deckbar_delete_targets();
                                                if targets.is_empty() {
                                                    // 混选/无身份：
                                                    // 解析器整单拒绝，
                                                    // 明说不静默（复制
                                                    // 的拒绝口径）。
                                                    self.msg = "所选命中种类不同（模块/索引/页面），请同类选择后删除"
                                                        .to_string();
                                                } else {
                                                    self.deckbar_delete_selection(
                                                        targets,
                                                    );
                                                }
                                                anchor = self
                                                    .workspace_controls
                                                    .search_anchor
                                                    .clone();
                                                multi = self
                                                    .workspace_controls
                                                    .search_multi
                                                    .clone();
                                            }
                                        }
                                        if signals.open {
                                            drill = Some(hit.target.clone());
                                        } else if signals.select {
                                            let mods =
                                                ui.input(|i| i.modifiers);
                                            apply_wall_select(
                                                &mut anchor,
                                                &mut multi,
                                                &order,
                                                &position.to_string(),
                                                mods,
                                            );
                                        }
                                    }
                                });
                            }
                            ui.spacing_mut().item_spacing = prev_spacing;
                        }
                    });
            });
        self.workspace_controls.search_anchor = anchor;
        self.workspace_controls.search_multi = multi;
        // Advance the batched reveal one step per frame
        // until the full result stands (perf line P5).
        if reveal < hits.len() {
            self.workspace_controls.search_revealed = reveal + SEARCH_REVEAL_STEP;
            ui.ctx().request_repaint();
        } else {
            self.workspace_controls.search_revealed = reveal;
        }
        // 模块/索引命中删除的确认（旧尾 T2）：统一执行只
        // 武装 #30 整模块进回收站确认 / #20 索引删除确认，
        // 两确认的渲染座位原在各自面——搜索页武装时必须在
        // 本页渲染应答，否则确认悬空到下次进那两面才出现。
        // 同一确认状态一份，渲染函数与原面共用，不另起
        // 第二套删除。
        self.module_delete_confirm_ui(ui);
        self.canonical_index_delete_confirm_ui(ui);
        if let Some(target) = drill {
            self.workspace_controls.search_anchor = None;
            self.workspace_controls.search_multi.clear();
            self.search_drill(target);
        }
    }

    /// A search hit's drill landing (line VL's landings,
    /// verbatim): a module opens its #31, an index opens
    /// the #20 workspace on it, a page opens its anchor
    /// module's #31 landed on the anchor version.
    fn search_drill(&mut self, target: SearchTarget) {
        match target {
            SearchTarget::Module(id) => {
                self.navigate_to(Page::Content);
                self.close_unit_detail();
                self.open_unit_detail(&id);
            }
            SearchTarget::Index(id) => {
                // Land on the canonical index face with
                // the hit open (the importing jump's
                // reset set, applied inline: this is a
                // jump, not a pick from the wall).
                self.page = Page::Index;
                self.index.canonical_selected_id = Some(id);
                self.index.route_to(crate::index::IndexPage::Details);
                self.index.canonical_pick_open = false;
                self.change_version = None;
                self.page_ref.target.leave_workspace();
            }
            SearchTarget::Page {
                module_id,
                version_id,
                ..
            } => {
                self.navigate_to(Page::Content);
                self.close_unit_detail();
                self.open_unit_detail(&module_id);
                // Land the fresh frame on the hit's
                // version: seed the selection on the
                // opened snapshot, then reload through
                // the standing keep path, whose session
                // carry-over keeps the selection and
                // loads that version's pages.
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    if st.unit_id == module_id {
                        if let Some(cu) = &mut st.canonical {
                            cu.selected_version = Some(version_id);
                        }
                    }
                }
                self.reload_canonical_frame(&module_id);
            }
        }
    }

    /// The message center (full version, user ruling
    /// 2026-11-25): renders the LOCAL MIRROR list (App.messages)
    /// filtered by the sidebar directory's kind selection. The
    /// cards wear the standard list card (line WS): the kind
    /// keeps its own colours as the tag row's kind chip, and
    /// an unread card is marked in the tag row (the 未读 chip)
    /// and by its kind's colour on the card's scope stroke;
    /// clicking the card marks it read in the mirror and both
    /// marks disappear (per-card read — opening the
    /// page marks nothing). A `duplicate` card is the one
    /// exception (paste dedup, user rulings 2026-12-02): it is
    /// a jump target, clickable read or unread — the click
    /// marks it read if needed, then jumps to the page's
    /// current home (msg_jump_duplicate). The per-card 删除 button removes
    /// the local row (server-origin rows are tombstoned in
    /// core, so a later pull cannot resurrect them). Actions
    /// are collected during the render and applied after it,
    /// the dialog pattern.
    pub(super) fn page_messages(&mut self, ui: &mut egui::Ui) {
        let list: Vec<Value> = self
            .messages
            .iter()
            .filter(|m| match &self.msg_filter {
                None => true,
                Some(k) => s(m, "kind") == *k,
            })
            .cloned()
            .collect();
        let mut read_id: Option<String> = None;
        let mut delete_id: Option<String> = None;
        // A card click under the shared selection model,
        // and a menu delete resolved after the render
        // through the one delete resolver.
        let mut click: Option<(String, egui::Modifiers)> = None;
        let mut menu_delete: Option<String> = None;
        let order: Vec<String> = list.iter().map(|m| s(m, "id")).collect();
        let msg_anchor = self.workspace_controls.msg_anchor.clone();
        let msg_multi = self.workspace_controls.msg_multi.clone();
        // A clicked duplicate card: (message id, was unread,
        // the page entity id its ref carries).
        let mut jump_msg: Option<(String, bool, String)> = None;
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(22, 20))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(title_text(tr("消息中心")));
                ui.add_space(12.0);
                if list.is_empty() {
                    return;
                }
                // Scrollbar hidden, scrolling kept (user
                // ruling 2026-12-02, same treatment as the
                // #105 language rail): the floating bar
                // overlays the message cards' right edge.
                // AlwaysHidden drops the bar entirely;
                // wheel / drag scrolling is untouched, and
                // the width the bar floated over returns
                // to the content.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                    )
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for message in &list {
                            let id = s(message, "id");
                            let kind = s(message, "kind");
                            let unread = i(message, "read") == 0;
                            // Q7 whole-card read, allocated
                            // before the card (see
                            // msg_card_rects); a card in its
                            // first frame has no read yet.
                            let signals = self
                                .workspace_controls
                                .msg_card_rects
                                .get(&id)
                                .map(|rect| {
                                    std_card_signals(
                                        ui,
                                        *rect,
                                        ui.id().with(("msg_card", id.as_str())),
                                        egui::Sense::click(),
                                    )
                                });
                            let resp = standard_card(
                                ui,
                                selection_contains(
                                    &msg_anchor,
                                    &msg_multi,
                                    &id,
                                ),
                                if unread {
                                    Some(palette_color(msg_kind_color(&kind)))
                                } else {
                                    None
                                },
                                false,
                                |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(s(message, "title"))
                                                .size(13.0)
                                                .color(palette_color(TEXT_MAIN)),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new(tr("删除"))
                                                                .size(11.5)
                                                                .color(palette_color(
                                                                    TEXT_WEAK,
                                                                )),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    delete_id = Some(id.clone());
                                                }
                                                ui.label(
                                                    egui::RichText::new(msg_age(i(
                                                        message,
                                                        "created_ms",
                                                    )))
                                                    .size(11.5)
                                                    .color(palette_color(TEXT_WEAK)),
                                                );
                                            },
                                        );
                                    });
                                    // The tag row (line WS):
                                    // the kind chip in the
                                    // kind's own colours, and
                                    // the read state as the
                                    // 未读 chip beside it.
                                    card_tag_row(ui, &CardTags::default(), |ui| {
                                        chip(
                                            ui,
                                            msg_kind_label(&kind),
                                            palette_color(msg_kind_color(&kind)),
                                            palette_color(msg_kind_soft(&kind)),
                                        );
                                        if unread {
                                            badge(ui, tr("未读"), BadgeTone::Info);
                                        }
                                    });
                                    let body = s(message, "body");
                                    if !body.is_empty() {
                                        std_list_card_meta(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(body)
                                                    .size(12.5)
                                                    .color(palette_color(TEXT_WEAK)),
                                            );
                                        });
                                    }
                                },
                            );
                            self.workspace_controls
                                .msg_card_rects
                                .insert(id.clone(), resp.response.rect);
                            if let Some(signals) = signals {
                                // Enter is this face's select
                                // too (no drill landing here):
                                // the keyboard open signal
                                // folds into the click.
                                let select = signals.select || signals.enter;
                                // Menu delete: the same resolver
                                // the bottom bar and Delete key
                                // spend (applied below).
                                // 六能力（第二批线 A；消息
                                // 豁免缝/拖）：复制走系统剪
                                // 贴板文本（无内部载荷类），
                                // 删除走同一解析器；剪切/
                                // 粘贴无座位置灰。
                                let msg_nodes = six_ability_nodes(
                                    0,
                                    SixAbility::new(
                                        Some(true),
                                        Some(false),
                                        Some(false),
                                        Some(true),
                                    ),
                                );
                                if let Some(n) = card_context_menu(
                                    &signals.response,
                                    140.0,
                                    &msg_nodes,
                                ) {
                                    if n == SIX_COPY {
                                        ui.ctx().copy_text(message_clip_text(
                                            &s(message, "title"),
                                            &s(message, "body"),
                                        ));
                                    } else if n == SIX_DELETE {
                                        menu_delete = Some(id.clone());
                                    }
                                }
                                if select {
                                    click = Some((
                                        id.clone(),
                                        ui.input(|i| i.modifiers),
                                    ));
                                    if kind == "duplicate"
                                        && !ui.input(|i| {
                                            i.modifiers.ctrl
                                                || i.modifiers.command
                                                || i.modifiers.shift
                                        })
                                    {
                                        jump_msg = Some((
                                            id.clone(),
                                            unread,
                                            s(message, "ref_id"),
                                        ));
                                    } else if unread {
                                        read_id = Some(id.clone());
                                    }
                                }
                            }
                            ui.add_space(14.0);
                        }
                    });
            });
        if let Some((id, mods)) = click {
            apply_wall_select(
                &mut self.workspace_controls.msg_anchor,
                &mut self.workspace_controls.msg_multi,
                &order,
                &id,
                mods,
            );
        }
        if let Some(id) = menu_delete {
            // Select-then-resolve: a card outside the
            // effective set is selected alone first, then
            // the one resolver names the targets.
            if !selection_contains(
                &self.workspace_controls.msg_anchor,
                &self.workspace_controls.msg_multi,
                &id,
            ) {
                self.workspace_controls.msg_anchor = Some(id);
                self.workspace_controls.msg_multi.clear();
            }
            let targets = self.deckbar_delete_targets();
            self.deckbar_delete_selection(targets);
        } else if let Some(id) = delete_id {
            self.msg_delete(&id);
            selection_remove(
                &mut self.workspace_controls.msg_anchor,
                &mut self.workspace_controls.msg_multi,
                &[id],
            );
        } else if let Some((id, was_unread, page_id)) = jump_msg {
            if was_unread {
                self.msg_mark_read(&id);
            }
            self.msg_jump_duplicate(&page_id);
        } else if let Some(id) = read_id {
            self.msg_mark_read(&id);
        }
    }
}

/// Wall-clock age for a message row (created_ms): the mirror
/// stores real epoch milliseconds, unlike the old in-memory
/// history's egui-runtime seconds. Older than a day, the date
/// itself is shown (YYYY-MM-DD, UTC+8 — the product's locale).
fn msg_age(created_ms: i64) -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(created_ms);
    let seconds = ((now_ms - created_ms) / 1000).max(0);
    match seconds {
        0..=59 => tr("刚刚").to_string(),
        60..=3599 => format!("{} {}", seconds / 60, tr("分钟前")),
        3600..=86399 => format!("{} {}", seconds / 3600, tr("小时前")),
        _ => {
            // Days-from-epoch → civil date (Howard Hinnant's
            // algorithm), shifted to UTC+8.
            let days = ((created_ms + 8 * 3600_000) / 86_400_000) + 719_468;
            let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
            let doe = days - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = if m <= 2 { y + 1 } else { y };
            format!("{y:04}-{m:02}-{d:02}")
        }
    }
}

#[cfg(test)]
mod wall_search_hit_tests {
    use super::{wall_search_hit_lowered, wall_search_query};

    // Perf line P5 split the standing `wall_search_hit`
    // into query lowering once per pass plus the lowered
    // row test; the composition is the old caliber.
    fn wall_search_hit(query: &str, texts: &[&str]) -> bool {
        wall_search_hit_lowered(&wall_search_query(query), texts)
    }

    #[test]
    fn module_wall_name_search_matches_name_and_description() {
        // Tail line T8: the #30 by-name search stays —
        // the toolbar box scopes to the module wall and
        // this match narrows it by name / description,
        // case-insensitively; an empty term is the exit
        // and matches the whole wall again.
        assert!(wall_search_hit("电池", &["电池包介绍", ""]));
        assert!(wall_search_hit("pack", &["模块甲", "Battery PACK"]));
        assert!(wall_search_hit("  电池  ", &["电池包介绍", ""]));
        assert!(!wall_search_hit("光伏", &["电池包介绍", "储能"]));
        assert!(wall_search_hit("", &["电池包介绍", ""]));
        assert!(wall_search_hit("   ", &["", ""]));
    }
}
