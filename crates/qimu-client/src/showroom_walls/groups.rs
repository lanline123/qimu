//! 群组区：群组范围已发布演示的墙面与群组空间的头。
//!
//! 群组于 2026-12-06 23:52 用户裁定升回顶层独立区
//! （线 VX）：墙面读 P0 通道的 `group` 桶——发布时选
//! 群组范围、经审批的 canonical 演示，按其 `group:<id>`
//! 范围归到各群组名下（`rebuild_group_spaces` 从桶行与
//! 我的群组列表派生 `group_spaces`，形状与旧组空间
//! 一致）。旧组空间端点供的「分享到群组」记录改落
//! 收件箱（服务端 list_inbox 一并投递），不再经此区。
//! 群组的头（成员名单与组长加成员）随墙保留。

use crate::*;
use super::*;

impl App {
    /// Derive the group spaces the walls read from the
    /// P0 group bucket's raw rows (`canon_group_rows`)
    /// grouped under my teams (`my_teams` — the same
    /// group records the retired group-space endpoint
    /// headed its spaces with): one space per team, its
    /// items the bucket rows published at that group's
    /// scope, each stamped into the share-record keying
    /// the shared card and the selection model read
    /// (`item_id` = the row's own id, `item_kind` =
    /// "showroom"). A row whose group is not among my
    /// teams has no header to stand under and is skipped
    /// — the channel's bucket is built from the same team
    /// list, so this only covers a group dissolved
    /// between the two reads. Called from both landings
    /// (bucket rows, teams) so either order settles.
    pub(crate) fn rebuild_group_spaces(&mut self) {
        let mut spaces = Vec::new();
        for team in &self.my_teams {
            let gid = s(team, "id");
            if gid.is_empty() {
                continue;
            }
            let want = format!("group:{gid}");
            let items = self
                .canon_group_rows
                .iter()
                .filter(|row| {
                    s(row, "scope") == want
                        && !self.org_shadowed.contains(&s(row, "id"))
                })
                .map(|row| {
                    let mut item = row.clone();
                    item["item_id"] = json!(s(row, "id"));
                    item["item_kind"] = json!("showroom");
                    item
                })
                .collect::<Vec<_>>();
            spaces.push(json!({ "group": team.clone(), "items": items }));
        }
        self.group_spaces = spaces;
    }

    /// The group zone's wall (user ruling 2026-12-06
    /// 23:52: 群组 is a top-level zone with its own
    /// wall): the sidebar's active group — its header
    /// (members, the owner's add-member seat) over its
    /// published presentations. No active group (no
    /// teams at all) renders blank, the standing
    /// empty-wall rule.
    pub(crate) fn groups_view(&mut self, ui: &mut egui::Ui) {
        let Some(space) = self.active_showroom_group().cloned() else {
            return;
        };
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt("showroom-groups")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
                let head_top = ui.cursor().min.y;
                self.group_space_header(ui, &space);
                // The group header is content for the
                // blank-click test, never background (its
                // member picker must not read as a wall
                // click).
                let clip = ui.clip_rect();
                self.showroom.frame_rects.push(egui::Rect::from_min_max(
                    egui::pos2(clip.min.x, head_top),
                    egui::pos2(clip.max.x, ui.cursor().min.y),
                ));
                ui.add_space(12.0);
                // The group's own personal-seat list (line
                // B: keyed per group, so one group's order
                // never rewrites another's seats away).
                let list = format!("showroom:groups:{}", s(&space["group"], "id"));
                let items = self.showroom_wall_search_filter(self.apply_personal_seats(
                    &list,
                    space["items"]
                        .as_array()
                        .map(|items| items.to_vec())
                        .unwrap_or_default(),
                    |item| s(item, "item_id"),
                ));
                self.showroom_cards(ui, wall_w, &items, |app, ui, item, width| {
                    let id = s(item, "item_id");
                    card_with_order_rect(app, ui, item, width, id, |app, ui, item, width| {
                        app.showroom_shared_card(ui, item, width)
                    });
                });
                let rects = self.showroom.order_rects.clone();
                self.order_resolve_flat(ui, &list, &rects);
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    clear_wall_selection(
                        ui,
                        &mut self.showroom.selected_card,
                        &mut self.showroom.multi,
                    );
                    self.page_ref.target.clear();
                }
            });
    }

    /// One group space's header block (the group zone's
    /// wall): the shared group header (name + owner
    /// note), the member list, and — for the group's
    /// owner — the add-member picker row. The caller
    /// files the block's rect into frame_rects (it is
    /// content for the blank-click test, never
    /// background).
    pub(crate) fn group_space_header(&mut self, ui: &mut egui::Ui, space: &Value) {
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let g = space.get("group").cloned().unwrap_or(json!({}));
        let gid = s(&g, "id");
        // The header's title line takes the one shared
        // wall group header (widgets.rs group_header —
        // the #30 form the style convergence of
        // 2026-12-07 00:08 names): the group name as the
        // section title, the owner line in its note slot,
        // the anchored rule under it. The member list and
        // the add-member seat below are this zone's
        // functional rows, not header styling, and stay.
        let owner = s(&g, "owner_name");
        let owner_note = if owner.is_empty() {
            None
        } else {
            Some(craft_i18n::fmt(tr("组长 {owner}"), &[("owner", &owner)]))
        };
        group_header(ui, &s(&g, "name"), owner_note.as_deref(), 0, |_| {});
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
