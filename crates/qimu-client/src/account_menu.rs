use super::role_visibility::Identity;
use super::server_menu::{server_list, ServerMenuAction};
use super::{palette_color, tr, Conn, CARD_BORDER, FIELD_BG, PANEL_BG, ROSE, TEXT_MAIN, TEXT_WEAK};
use eframe::egui;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AccountMenuAction {
    SetIdentity(Identity),
    OpenProfile,
    Logout,
    Server(ServerMenuAction),
}

pub(super) struct AccountMenuEntry<'a> {
    pub name: &'a str,
    pub role: &'a str,
    pub connections: &'a [Conn],
    pub active: Option<usize>,
    pub offline: bool,
    pub server: &'a str,
    pub signed_in: bool,
    pub identity: Identity,
    pub can_switch_identity: bool,
}

#[derive(Default)]
pub(super) struct AccountMenu {
    open: bool,
}

impl AccountMenu {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        id: impl Into<egui::Id>,
        entry: &AccountMenuEntry<'_>,
    ) -> Option<AccountMenuAction> {
        if !self.open {
            return None;
        }

        let mut action = None;
        egui::Window::new(
            egui::RichText::new(tr("工作区与账户"))
                .size(13.5)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        )
        .id(id.into())
        .open(&mut self.open)
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 38.0))
        .default_width(340.0)
        .vscroll(true)
        .max_height((ctx.content_rect().height() - 120.0).max(120.0))
        .resizable(false)
        .movable(false)
        .collapsible(false)
        .frame(
            egui::Frame::NONE
                .fill(palette_color(PANEL_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                .corner_radius(10)
                .inner_margin(14),
        )
        .title_frame(
            egui::Frame::NONE
                .fill(palette_color(PANEL_BG))
                .inner_margin(egui::Margin::symmetric(12, 7)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (avatar, _) =
                    ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(avatar, 10.0, palette_color(FIELD_BG));
                let initial = entry.name.chars().next().unwrap_or('·');
                ui.painter().text(
                    avatar.center(),
                    egui::Align2::CENTER_CENTER,
                    initial,
                    egui::FontId::proportional(18.0),
                    palette_color(TEXT_MAIN),
                );
                ui.add_space(11.0);
                ui.vertical(|ui| {
                    let subtitle = if entry.signed_in {
                        format!(
                            "{} · {}",
                            entry.server,
                            tr(entry.identity.label(entry.role))
                        )
                    } else {
                        tr("当前使用本机数据").to_string()
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(entry.name).size(15.0).strong())
                            .truncate(),
                    )
                    .on_hover_text(entry.name);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&subtitle)
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        )
                        .truncate(),
                    )
                    .on_hover_text(subtitle);
                });
            });
            ui.add_space(6.0);
            if entry.signed_in && ui.button(tr("个人资料")).clicked() {
                action = Some(AccountMenuAction::OpenProfile);
            }
            if entry.can_switch_identity {
                let (target, label) = if entry.identity.is_admin() {
                    (Identity::Local, tr("切回本地身份"))
                } else {
                    (Identity::Admin, tr("切换到管理员身份"))
                };
                if ui
                    .add_sized([ui.available_width(), 30.0], egui::Button::new(label))
                    .on_hover_text(tr(target.label(entry.role)))
                    .clicked()
                {
                    action = Some(AccountMenuAction::SetIdentity(target));
                }
                ui.add_space(6.0);
            }
            ui.separator();
            if let Some(server_action) =
                server_list(ui, entry.connections, entry.active, entry.offline)
            {
                action = Some(AccountMenuAction::Server(server_action));
            }
            if entry.signed_in || !entry.connections.is_empty() {
                ui.separator();
                ui.horizontal(|ui| {
                    if !entry.connections.is_empty() && ui.button(tr("管理服务器")).clicked() {
                        action = Some(AccountMenuAction::Server(ServerMenuAction::Manage));
                    }
                    if entry.signed_in {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button(
                                    egui::RichText::new(tr("退出登录")).color(palette_color(ROSE)),
                                )
                                .clicked()
                            {
                                action = Some(AccountMenuAction::Logout);
                            }
                        });
                    }
                });
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnStatus;

    #[test]
    fn workspace_menu_shows_actions_for_each_session() {
        let mut connections = Vec::new();
        for status in [
            ConnStatus::Connected,
            ConnStatus::LoggedOut,
            ConnStatus::Failed,
            ConnStatus::Connected,
        ] {
            connections.push(Conn {
                name: "Organization".repeat(12),
                url: "https://example.test".into(),
                username: "member".into(),
                token: None,
                status,
                api_version: None,
                caps: None,
                min_client_api: None,
            });
        }
        for (count, signed_in, admin) in [
            (0, false, false),
            (2, false, false),
            (4, true, false),
            (4, true, true),
        ] {
            let ctx = egui::Context::default();
            let mut menu = AccountMenu { open: true };
            let entry = AccountMenuEntry {
                name: if signed_in {
                    "Alex"
                } else {
                    tr("本地工作区")
                },
                role: if admin { "super" } else { "" },
                connections: &connections[..count],
                active: signed_in.then_some(0),
                offline: false,
                server: "Office",
                signed_in,
                identity: Identity::Local,
                can_switch_identity: admin,
            };
            let mut labels = Vec::new();
            for _ in 0..3 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    assert_eq!(
                        menu.show(ui.ctx(), egui::Id::unique("test-menu"), &entry),
                        None
                    );
                });
                output.textures_delta.clear();
                for shape in output.shapes {
                    if let egui::Shape::Text(text) = shape.shape {
                        labels.push(text.galley.text().to_owned());
                    }
                }
            }
            let visible = |label: &str| labels.iter().any(|s| s.contains(tr(label)));
            assert_eq!(visible("个人资料"), signed_in, "{labels:?}");
            assert_eq!(visible("退出登录"), signed_in);
            assert_eq!(visible("切换到管理员身份"), admin);
            assert_eq!(visible("管理服务器"), count > 0);
            assert_eq!(visible("连接组织"), count == 0);
            assert_eq!(visible("连接其他组织"), count > 0);
            assert_eq!(visible("重试"), count == 4);
            assert_eq!(visible("已连接"), signed_in);
        }
    }
}
