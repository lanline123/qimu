//! The left fixed sidebar frame: the panel that hosts each
//! page's navigation fill, its resident per-page action slot and
//! the community foot slot (see community.rs). The fills
//! themselves — the per-page `*_nav_body` trees and lists — stay
//! with their pages; this file is the frame and the action slot
//! that the frame's sizing table (action_height) belongs to.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// Sidebar width contract (sidebar resize, user ruling
/// 2026-12-02): one width shared by every page's left fixed
/// panel, dragged at the panel's right edge (see
/// `sidebar_resize_stripe`), double-click on the stripe
/// restores the default. The live width rides on App
/// (`sidebar_width`), persists in client-settings (see
/// load_sidebar_width in local_env.rs); these three are its
/// default and its drag limits.
pub(super) const SIDEBAR_WIDTH_DEFAULT: f32 = 268.0;
pub(super) const SIDEBAR_WIDTH_MIN: f32 = 180.0;
pub(super) const SIDEBAR_WIDTH_MAX: f32 = 520.0;

impl App {
    pub(super) fn shell_sidebar(&mut self, ui: &mut egui::Ui) {
        let page = self.page;
        let panel = egui::Panel::left("workspace_sidebar")
            .exact_size(self.sidebar_width)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(palette_color(PANEL_BG)))
            .show(ui, |ui| {
                // Toolbar divider, sidebar segment (plan B,
                // user ruling 2026-11-30): the content area
                // under the toolbar draws the divider on its
                // own top row, over its own fill — a line drawn
                // by the toolbar panel itself either sat ~1px
                // under the buttons (at its content band's
                // bottom) or vanished under the later panels
                // (at its outer edge). This panel's frame
                // carries no inner margin, so max_rect().min.y
                // IS the panel's top edge — the row directly
                // under the toolbar's outer bottom edge, a true
                // 6px under the toolbar buttons; +0.5 centers
                // the 1px stroke on that row (the community
                // foot's own top line below uses the same
                // construction). The central panel paints the
                // matching segment over its own width (shell.rs
                // workspace_ui); the two abut into one
                // full-width line.
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.min.y + 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                self.sidebar_community_panel(ui);
                // Single-button pages size to the button (32px +
                // the panel's 16px of vertical margin + a breath):
                // taller boxes left dead space above the community
                // foot (user ruling 2026-11-24).
                let action_height = match page {
                    Page::Home => 166.0,
                    Page::Index => 52.0,
                    Page::Content => 52.0,
                    // Showroom: the 分享 (inbox) zone's bottom
                    // slot carries two stacked actions （待保存
                    // + 粘贴链接 / 分享码， user ruling
                    // 2026-11-30) — two 32px buttons + the 6px
                    // gap + the panel's 16px of vertical
                    // margin = 86. The other zones keep the
                    // single-button sizing.
                    Page::Showroom => {
                        if self.showroom.zone == "inbox" {
                            86.0
                        } else {
                            52.0
                        }
                    }
                    // Trash: 刷新 over 清空回收站 (rulings
                    // 2026-12-21 11:11 / 11:12) — two stacked
                    // actions, the inbox zone's sizing:
                    // 2x32px + 6px gap + 16px margin = 86.
                    Page::Trash => 86.0,
                    Page::Products => 52.0,
                    // Message center: the 清除消息 button takes
                    // the same single-button sizing as the other
                    // one-button pages.
                    Page::Messages => 52.0,
                    Page::Settings => 0.0,
                    // Media tool page: its sidebar is filters
                    // and totals only — no bottom action slot.
                    Page::Media => 0.0,
                    // Search results page (line WF): no bottom
                    // action slot either.
                    Page::Search => 0.0,
                    Page::Params => 0.0,
                };
                if action_height > 0.0 {
                    egui::Panel::bottom("sidebar_actions")
                        .exact_size(action_height)
                        // No separator line above the actions block
                        // (user ruling 2026-11-24, all sidebars): the
                        // only line here is the community foot's own.
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::NONE
                                .fill(palette_color(PANEL_BG))
                                .inner_margin(egui::Margin::symmetric(12, 8)),
                        )
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            self.sidebar_actions(ui, page);
                        });
                }
                egui::Frame::NONE.inner_margin(12).show(ui, |ui| {
                    // Scrollbar hidden, scrolling kept (user
                    // ruling 2026-12-05): this one ScrollArea
                    // carries every page's sidebar body, and
                    // its bar is not wanted in the fixed rail —
                    // AlwaysHidden drops the bar entirely;
                    // wheel / drag scrolling is untouched.
                    egui::ScrollArea::vertical()
                        .id_salt(page.label())
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                        )
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 6.0;
                            match page {
                                Page::Home => self.home_nav_body(ui),
                                Page::Showroom => self.sr_nav_body(ui),
                                Page::Products => self.pd_nav_body(ui),
                                Page::Content => self.ct_nav_body(ui),
                                Page::Index => self.ix_nav_body(ui),
                                Page::Trash => self.trash_nav_body(ui),
                                Page::Settings => self.st_nav_body(ui),
                                Page::Messages => self.msg_nav_body(ui),
                                Page::Media => self.media_nav_body(ui),
                                // The search page's rail body is
                                // empty (line WF): its one control
                                // is the toolbar search box it was
                                // launched from.
                                Page::Search => {}
                                Page::Params => self.params_nav_body(ui),
                            }
                        });
                });
            });
        self.sidebar_resize_stripe(ui, panel.response.rect);
    }

    /// The sidebar's right-edge resize stripe (sidebar
    /// resize, user ruling 2026-12-02): a 7px hot zone
    /// straddling the panel's right edge — drag to resize
    /// the one site-wide sidebar width (the central panel
    /// and every nav fill follow in the same frame),
    /// double-click to restore the default width. The
    /// width is saved to client-settings when a drag ends
    /// (and on a double-click reset), never per frame.
    ///
    /// Conflict discipline: the stripe's inside half stops
    /// 8px short of the folder rows (the panel's content
    /// frame carries a 12px inner margin), so it never
    /// overlaps a row's click / right-click / long-press
    /// surface, and card drops keep targeting the rows'
    /// own rects exactly as before. A resize can only
    /// start from a press inside the stripe itself
    /// (click_and_drag press origin): a card or folder
    /// drag already in flight — whose press began on a
    /// card or a row — never engages it, and a press on
    /// the stripe arms no press gesture anywhere else.
    fn sidebar_resize_stripe(&mut self, ui: &mut egui::Ui, panel_rect: egui::Rect) {
        let stripe = egui::Rect::from_min_max(
            egui::pos2(panel_rect.max.x - 4.0, panel_rect.min.y),
            egui::pos2(panel_rect.max.x + 3.0, panel_rect.max.y),
        );
        let resp = ui.interact(
            stripe,
            egui::Id::new("sidebar_resize_stripe"),
            egui::Sense::click_and_drag(),
        );
        if resp.dragged() {
            self.sidebar_width = (self.sidebar_width + resp.drag_delta().x)
                .clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX);
        }
        if resp.drag_stopped() {
            save_sidebar_width(self.sidebar_width);
        }
        if resp.double_clicked() {
            self.sidebar_width = SIDEBAR_WIDTH_DEFAULT;
            save_sidebar_width(self.sidebar_width);
        }
        if resp.hovered() || resp.dragged() {
            ui.ctx()
                .set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter().vline(
                panel_rect.max.x - 0.5,
                panel_rect.y_range(),
                egui::Stroke::new(2.0, ACCENT),
            );
        }
        resp.on_hover_text(tr("拖动调整侧栏宽度，双击恢复默认"));
    }

    fn sidebar_actions(&mut self, ui: &mut egui::Ui, page: Page) {
        let actions: &[(&str, &str)] = match page {
            Page::Home => &[
                ("new", "新建索引"),
                ("sample", "打开示例项目"),
                ("import", "导入素材…"),
                ("template", "从模板新建"),
            ],
            Page::Index => &[("new", "新建索引")],
            _ => &[],
        };
        for &(key, label) in actions {
            let (fill, foreground) = if key == "new" {
                (ACCENT, egui::Color32::WHITE)
            } else {
                (palette_color(HOVER_BG), palette_color(TEXT_MAIN))
            };
            let button = egui::Button::new(egui::RichText::new(tr(label)).color(foreground))
                .fill(fill)
                .corner_radius(6);
            if ui.add_sized([ui.available_width(), 32.0], button).clicked() {
                self.run_home_action(Some(key));
            }
        }
        if page == Page::Content {
            let open = self.content.cache_open;
            let label = if open {
                tr("正在管理 · 点此返回")
            } else {
                tr("本地缓存")
            };
            let button = egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                .fill(ACCENT)
                .corner_radius(6);
            if ui.add_sized([ui.available_width(), 32.0], button).clicked() {
                self.content.stack.pop_to(0);
                self.content.cache_open = !self.content.cache_open;
            }
        }
        if page == Page::Products {
            let label = if self.products.create_open {
                tr("正在新建 · 点此收起")
            } else {
                tr("新建产品")
            };
            let button = egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                .fill(ACCENT)
                .corner_radius(6);
            if ui.add_sized([ui.available_width(), 32.0], button).clicked() {
                self.products.stack.pop_to(0);
                self.products.create_open = !self.products.create_open;
            }
        }
        if page == Page::Showroom && self.showroom.zone == "inbox" {
            // 分享 zone bottom acts (prototype .sp-bottom-acts
            // #showInboxActs above the .sp-foot community block;
            // user ruling 2026-11-30): 待保存 (ghost form) over
            // the merged 粘贴链接 / 分享码 fetch entry (accent
            // CTA form), in the sidebar's fixed bottom action
            // slot — the same slot the other pages' bottom
            // actions use, sized for two here.
            // 待保存 · N counts the inbox shares not yet saved
            // into my library (the prototype's unsavedInbox;
            // the same predicate as the inbox card's
            // 已在我的库 chip). The prototype's click switched
            // to the inbox view — this zone already IS that
            // view, so the click toggles the wall to just the
            // shares the count speaks for.
            let unsaved = self.inbox_unsaved_count();
            let only_unsaved = self.showroom.inbox_unsaved_only;
            let (fill, foreground) = if only_unsaved {
                (ACCENT, egui::Color32::WHITE)
            } else {
                (palette_color(HOVER_BG), palette_color(TEXT_MAIN))
            };
            let pending = egui::Button::new(
                egui::RichText::new(format!("待保存 · {unsaved}")).color(foreground),
            )
            .fill(fill)
            .corner_radius(6);
            if ui
                .add_sized([ui.available_width(), 32.0], pending)
                .clicked()
            {
                self.showroom.inbox_unsaved_only = !only_unsaved;
            }
            let fetch = egui::Button::new(
                egui::RichText::new(tr("粘贴链接 / 分享码")).color(egui::Color32::WHITE),
            )
            .fill(ACCENT)
            .corner_radius(6);
            if ui.add_sized([ui.available_width(), 32.0], fetch).clicked() {
                self.open_share_fetch_dialog();
            }
        }
        if page == Page::Trash {
            // 刷新 (ruling 2026-12-21 11:12): moved here
            // from the list header, above 清空回收站, in
            // the secondary ghost form — the inbox zone's
            // 待保存 caliber (HOVER_BG fill, main text,
            // full width, 32px, radius 6). Always enabled:
            // it is also the load-error state's way back.
            // The click is the header button's own landing:
            // mark the bin stale and the page re-reads all
            // four folders' sections.
            let refresh = egui::Button::new(
                egui::RichText::new(tr("刷新"))
                    .color(palette_color(TEXT_MAIN)),
            )
            .fill(palette_color(HOVER_BG))
            .corner_radius(6);
            if ui
                .add_sized([ui.available_width(), 32.0], refresh)
                .clicked()
            {
                self.trash.loaded = false;
            }
            // 清空回收站 (ruling 2026-12-21 11:11): moved
            // here from the list header into the sidebar's
            // bottom action slot — the 新建索引 form
            // (full width, 32px, radius 6, white text) in
            // the danger fill instead of the accent, since
            // it purges. Greyed, not gone, while the bin
            // is empty or still loading (the 清除消息
            // add_enabled_ui caliber above). The click arms
            // the standing confirmation
            // (trash_empty_confirm_ui via trash_ask_empty:
            // the incomplete-load refusal and the snapshot
            // guard ride along), covering every folder —
            // versions, whole modules, indexes, decks and
            // products — whatever folder stands selected.
            let button = egui::Button::new(
                egui::RichText::new(tr("清空回收站")).color(egui::Color32::WHITE),
            )
            .fill(DANGER_BG)
            .corner_radius(6);
            let resp = ui
                .add_enabled_ui(
                    self.trash.loaded
                        && self.trash.folder_count(TrashFolder::All) > 0,
                    |ui| ui.add_sized([ui.available_width(), 32.0], button),
                )
                .inner;
            if resp.clicked() {
                self.trash_ask_empty();
            }
        }
        if page == Page::Messages {
            // 清除消息 (user ruling 2026-11-25): the same
            // accent-filled sidebar action form as the
            // share-fetch action above; it opens the three-mode clear dialog
            // (App::msg_clear_window). Greyed when there is
            // nothing to clear, by the same add_enabled_ui gate.
            let button = egui::Button::new(
                egui::RichText::new(tr("清除消息")).color(egui::Color32::WHITE),
            )
            .fill(ACCENT)
            .corner_radius(6);
            let resp = ui
                .add_enabled_ui(!self.messages.is_empty(), |ui| {
                    ui.add_sized([ui.available_width(), 32.0], button)
                })
                .inner;
            if resp.clicked() {
                self.msg_clear_open = true;
            }
        }
    }
}
