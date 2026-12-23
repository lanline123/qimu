use super::{palette_color, tr, Conn, ConnStatus, CHIP_GREEN_FG, ROSE, TEXT_WEAK};
use eframe::egui;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ServerMenuAction {
    Select(usize),
    Disconnect(usize),
    Manage,
}

pub(super) fn server_list(
    ui: &mut egui::Ui,
    connections: &[Conn],
    active: Option<usize>,
    offline: bool,
) -> Option<ServerMenuAction> {
    let mut action = None;
    if !connections.is_empty() {
        ui.strong(tr("我的组织"));
    }
    for (index, conn) in connections.iter().enumerate() {
        // The current-organization mark stands on the active
        // row in every state (fix-forward audit): a failed or
        // logged-out active connection is still the current
        // one, and hiding the ✓ there left the menu with no
        // current row at all. Reachability only picks the
        // row's action label below.
        let current = active == Some(index);
        let status = if current && offline {
            ConnStatus::Failed
        } else {
            conn.status
        };
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 123.0).max(80.0);
                ui.allocate_ui(egui::vec2(width, 42.0), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        let name = if current {
                            format!("✓ {}", conn.name)
                        } else {
                            conn.name.clone()
                        };
                        ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate())
                            .on_hover_text(&conn.name);
                        let detail = if conn.username.is_empty() {
                            conn.url.clone()
                        } else {
                            format!("{} · {}", conn.username, conn.url)
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&detail)
                                    .small()
                                    .color(palette_color(TEXT_WEAK)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(detail);
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if conn.status != ConnStatus::LoggedOut {
                        ui.menu_button("…", |ui| {
                            if ui.button(tr("断开连接")).clicked() {
                                action = Some(ServerMenuAction::Disconnect(index));
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text(tr("更多操作"));
                    }
                    if current && status == ConnStatus::Connected {
                        ui.colored_label(palette_color(CHIP_GREEN_FG), tr("已连接"));
                    } else {
                        let label = match status {
                            ConnStatus::LoggedOut => tr("登录"),
                            ConnStatus::Connected => tr("切换"),
                            ConnStatus::Failed => tr("重试"),
                        };
                        if ui.button(label).clicked() {
                            action = Some(ServerMenuAction::Select(index));
                        }
                        if status == ConnStatus::Failed {
                            ui.colored_label(palette_color(ROSE), "⚠")
                                .on_hover_text(tr("连接失败"));
                        }
                    }
                });
            });
        });
    }
    let connect = if connections.is_empty() {
        tr("连接组织")
    } else {
        tr("连接其他组织")
    };
    if ui
        .add_sized(
            [ui.available_width(), 30.0],
            egui::Button::new(format!("+ {connect}")),
        )
        .clicked()
    {
        action = Some(ServerMenuAction::Manage);
    }
    action
}
