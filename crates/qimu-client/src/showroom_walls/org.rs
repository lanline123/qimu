//! 组织墙：中转模型收敛后的单一组织面（2026-12-04）。
//!
//! 员工看到的组织内容只有这一面：账号可见的全部组织
//! 内容按可见性规则推导成一个集（推导在 all.rs 的合并
//! 机器里），本文件只负责按侧栏状态把这一面摆出来——
//! 四种摆法同源一集：
//! - 文件夹选中时：该文件夹的服务器条目平铺（原公共墙
//!   的文件夹语义，文件夹树就在侧栏）；
//! - 范围过滤 = 全组织：服务器条目按文件夹分组（原公共
//!   墙的分组形态）；
//! - 范围过滤 = 群组且有活动群组：该群组的头（成员与
//!   组长加成员）+ 其条目（原群组墙）；
//! - 其余（全部 / 部门）：合并集平铺，带墙内调序拖拽
//!   （原全部墙的合并形态，来源收敛为组织两源）。
//! 本地层（我的）与分享通道（分享给我的）不在此面：
//! 两层并排、不合并（PLAN §3）。

use crate::*;
use super::*;

impl App {
    /// Whether this client has any organisation presence
    /// at all: a saved connection, a session, or any org
    /// list already holding rows (cache backfill counts —
    /// an offline client that once pulled the org wall
    /// still has an org face to land on). Drives the org
    /// zone's one-shot landing correction and the 演示厅
    /// home's zone choice.
    pub(crate) fn org_presence(&self) -> bool {
        self.user.is_some()
            || !self.conns.is_empty()
            || !self.showroom_live.is_empty()
            || !self.group_spaces.is_empty()
            || !self.inbox.is_empty()
    }

    /// The org wall's merged mode (org slice convergence):
    /// no folder selected and the scope filter on 全部 or
    /// 部门 — the mode whose cards arm the in-wall order
    /// drag instead of the folder drag. In every other org
    /// mode the sidebar's folder tree stands beside the
    /// wall as the drag target, exactly as the retired
    /// plaza zone's cards assumed.
    pub(crate) fn org_order_mode(&self) -> bool {
        self.showroom.zone == "org"
            && self.showroom.folder_anchor.is_none()
            && matches!(self.showroom.all_filter, 0 | 2)
    }

    /// Whether the in-wall order drag is the live deck
    /// drag on the wall being rendered: the org wall's
    /// merged mode, or the restored 全部 wall (user
    /// ruling 2026-12-04 restoring the zone) — the two
    /// merged walls whose cards reorder in place instead
    /// of feeding a folder tree. The cards of all four
    /// sources and the order press's housekeeping read
    /// this one predicate; each wall's drop still lands
    /// on its own seat list (all_order_resolve branches
    /// on the zone).
    pub(crate) fn wall_order_mode(&self) -> bool {
        self.org_order_mode() || self.showroom.zone == "all"
    }

    /// The org wall body (showroom_wall's org arm): the
    /// four presentations of the one derived visible set,
    /// picked by the sidebar state. See the module doc.
    pub(crate) fn org_view(&mut self, ui: &mut egui::Ui) {
        if self.showroom.folder_anchor.is_some() {
            // The filter state (dual-state tree, user
            // ruling 2026-12-04): the anchor's subtree in
            // the folder presentation. The plain folder
            // selection no longer routes the wall here —
            // without an anchor the presentations below
            // run regardless of it.
            self.plaza_wall_body(ui);
            return;
        }
        match self.showroom.all_filter {
            1 => self.plaza_wall_body_face(ui, Some("org")),
            3 => {
                let Some(space) = self.active_showroom_group().cloned() else {
                    // No group spaces at all: the wall is
                    // blank (empty walls render blank, user
                    // ruling 2026-11-24).
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("showroom-groups")
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let head_top = ui.cursor().min.y;
                        self.group_space_header(ui, &space);
                        // The group header is content for
                        // the blank-click test, never
                        // background (its member picker must
                        // not read as a wall click).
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
                        self.showroom_cards(ui, items, Self::showroom_shared_card);
                        // Blank click clears the selection
                        // (the shared wall model).
                        if blank_click_clear(ui, &self.showroom.frame_rects) {
                            self.showroom.selected_card = None;
                            self.showroom.multi.clear();
                        }
                    });
            }
            _ => self.org_wall(ui),
        }
    }
}
