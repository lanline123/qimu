//! 群组空间的头：群组标题、成员名单与组长加成员。
//!
//! 群组作为独立区已退役（中转模型收敛，2026-12-04）：
//! 群组条目并入组织墙的可见集（部门面），按群组浏览时
//! org_view 在卡片上方摆这一段头——成员管理（组长加
//! 成员）随头保留，功能不随区退役而消失。

use crate::*;
use super::*;

impl App {
    /// One group space's header block (the org wall's
    /// group presentation): name + owner line, the member
    /// list, and — for the group's owner — the add-member
    /// picker row. The caller files the block's rect into
    /// frame_rects (it is content for the blank-click
    /// test, never background).
    pub(crate) fn group_space_header(&mut self, ui: &mut egui::Ui, space: &Value) {
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let g = space.get("group").cloned().unwrap_or(json!({}));
        let gid = s(&g, "id");
        ui.label(
            egui::RichText::new(craft_i18n::fmt(
                tr("{name} · 组长 {owner}"),
                &[("name", &s(&g, "name")), ("owner", &s(&g, "owner_name"))],
            ))
            .strong(),
        );
        let members = g
            .get("members")
            .and_then(|m| m.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|m| s(m, "name"))
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .unwrap_or_default();
        ui.label(
            egui::RichText::new(craft_i18n::fmt(
                tr("成员：{members}"),
                &[("members", &members)],
            ))
                .small()
                .weak(),
        );
        // owner can add members
        if s(&g, "owner_id") == self.my_id {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(format!("tm_{gid}"))
                    .selected_text(
                        users
                            .iter()
                            .find(|u| s(u, "id") == self.team_member_pick)
                            .map(|u| s(u, "display_name"))
                            .unwrap_or_else(|| tr("选择同事").into()),
                    )
                    .show_ui(ui, |ui| {
                        for u in &users {
                            ui.selectable_value(
                                &mut self.team_member_pick,
                                s(u, "id"),
                                s(u, "display_name"),
                            );
                        }
                    });
                if ui
                    .add_enabled(
                        !self.team_member_pick.is_empty(),
                        egui::Button::new(tr("加成员")).small(),
                    )
                    .clicked()
                    && self.require_org_online(tr("添加成员"))
                {
                    let pick = self.team_member_pick.clone();
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "POST",
                        format!("/v1/custom-groups/{gid}/members"),
                        Some(json!({ "user_id": pick })),
                        OrgWriteCtx::new(&format!("custom-group:{gid}"))
                            .plain(tr("成员已加入"))
                            .refresh(OrgRefresh::All)
                            .err_prefix(tr("加成员失败：")),
                    );
                }
            });
        }
    }
}
