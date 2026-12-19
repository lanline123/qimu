//! The menu bar (top row 1, 32px): the text menus on the left;
//! on the right, the session cluster — server and account as
//! quiet text controls, with preferences beside them.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).

use super::*;

impl App {
    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        // Row 1 — menu bar (.menubar-row): the text menus on the
        // left; on the right, the session cluster in the
        // prototype's slots — the server and account as quiet
        // text controls, with account details and logout in a card.
        egui::Panel::top("menu_row")
            .exact_size(32.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette_color(PANEL_BG))
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                // horizontal_centered allocates the panel's
                // full 32px and centers its child vertically:
                // MenuBar's own strip is only as tall as its
                // tallest control and would otherwise sit at
                // the top of the row, leaving every menu label
                // and right-cluster control riding high.
                ui.horizontal_centered(|ui| {
                    egui::MenuBar::new().ui(ui, |ui| {
                        ui.menu_button(egui::RichText::new(tr("文件")).size(12.0), |ui| {
                            ui.set_min_width(160.0);
                            if ui.button(tr("新建索引")).clicked() {
                                self.act_new_index();
                                ui.close();
                            }
                            if ui.button(tr("从模板新建")).clicked() {
                                self.act_new_index_from_template();
                                ui.close();
                            }
                            if ui.button(tr("拼装…")).clicked() {
                                self.open_assemblies();
                                ui.close();
                            }
                            if ui.button(tr("准备客户拜访…")).clicked() {
                                self.open_visit_check();
                                ui.close();
                            }
                            if ui.button(tr("导入 PPT")).clicked() {
                                self.navigate_to(Page::Content);
                                self.act_import_ppt();
                                ui.close();
                            }
                            // The explicit EXTERNAL clipboard
                            // entry (dual-channel separation
                            // 2026-12-02): pages copied in
                            // PowerPoint / WPS enter only when
                            // the user names the host as the
                            // source here — the gesture runs
                            // the bridge capture and lands the
                            // pages at the current surface,
                            // exactly where Ctrl+V would land
                            // an in-app paste. It sits beside
                            // the import entry as its second
                            // source (file / host clipboard):
                            // the paste buttons' right-click
                            // could not host it — a greyed
                            // deck-bar button takes no
                            // interaction at all, and the
                            // in-app clipboard is empty in
                            // exactly the case this entry
                            // serves.
                            if ui.button(tr("从 PowerPoint / WPS 粘贴")).clicked() {
                                self.paste_dispatch_external();
                                ui.close();
                            }
                            ui.separator();
                            if self.user.is_some() {
                                if ui.button(tr("退出登录")).clicked() {
                                    self.logout();
                                    ui.close();
                                }
                            } else if ui.button(tr("登录")).clicked() {
                                self.login_open = true;
                                ui.close();
                            }
                            if ui.button(tr("退出")).clicked() {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text(tr("文件"))
                        .on_disabled_hover_text(tr("文件"));
                        self.workspace_edit_menu(ui);
                        ui.menu_button(egui::RichText::new(tr("视图")).size(12.0), |ui| {
                            ui.set_min_width(160.0);
                            for page in Page::ALL {
                                if page == Page::Products && !super::settings_ui::products_enabled()
                                {
                                    continue;
                                }
                                if ui.button(tr(page.label())).clicked() {
                                    self.navigate_to(page);
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text(tr("视图"))
                        .on_disabled_hover_text(tr("视图"));
                        self.workspace_context_menus(ui);
                        ui.menu_button(egui::RichText::new(tr("帮助")).size(12.0), |ui| {
                            ui.set_min_width(160.0);
                            if ui.button(tr("检查更新")).clicked() {
                                self.check_update(true);
                                ui.close();
                            }
                            if ui.button(tr("关于启幕")).clicked() {
                                self.about_open = true;
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text(tr("帮助"))
                        .on_disabled_hover_text(tr("帮助"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.workspace_preferences(ui);
                            ui.add_space(6.0);
                            self.workspace_account_button(ui);
                            ui.add_space(6.0);
                            self.workspace_server_button(ui);
                        });
                    });
                });
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.max.y - 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
            });
    }
}
