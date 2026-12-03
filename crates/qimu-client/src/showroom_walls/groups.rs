//! 群组墙。

use crate::*;
use super::*;

impl App {
    pub(crate) fn groups_view(&mut self, ui: &mut egui::Ui) {
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let Some(space) = self.active_showroom_group().cloned() else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("showroom-groups")
            .show(ui, |ui| {
                let head_top = ui.cursor().min.y;
                let g = space.get("group").cloned().unwrap_or(json!({}));
                let gid = s(&g, "id");
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 组长 {}",
                        s(&g, "name"),
                        s(&g, "owner_name")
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
                    egui::RichText::new(format!("成员：{members}"))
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
                                    .unwrap_or_else(|| "选择同事".into()),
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
                                egui::Button::new("加成员").small(),
                            )
                            .clicked()
                            && self.require_org_online("添加成员")
                        {
                            let pick = self.team_member_pick.clone();
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                format!("/v1/custom-groups/{gid}/members"),
                                Some(json!({ "user_id": pick })),
                                OrgWriteCtx::new(&format!("custom-group:{gid}"))
                                    .plain("成员已加入")
                                    .refresh(OrgRefresh::All)
                                    .err_prefix("加成员失败："),
                            );
                        }
                    });
                }
                // The group header above the cards is
                // content for the blank-click test, never
                // background (its member picker must not
                // read as a wall click).
                let clip = ui.clip_rect();
                self.showroom.frame_rects.push(egui::Rect::from_min_max(
                    egui::pos2(clip.min.x, head_top),
                    egui::pos2(clip.max.x, ui.cursor().min.y),
                ));
                ui.add_space(12.0);
                let items = space["items"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                self.showroom_cards(
                    ui,
                    items,
                    Self::showroom_shared_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }
}
