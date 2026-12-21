//! 组织墙：中转模型收敛后的单一组织面（2026-12-04）。
//!
//! 员工看到的组织内容只有这一面：账号可见的全部组织
//! 内容按可见性规则推导成一个集（推导在 all.rs 的合并
//! 机器里），本文件只负责按侧栏状态把这一面摆出来——
//! 三种摆法同源一集：
//! - 筛选锚点在位（双击文件夹）：锚点子树的分组呈现；
//! - 文件夹被选中（单击）：全集按文件夹分组，滚到该夹
//!   的组（统一落点，用户裁定 2026-12-05——组织墙自此
//!   有真滚动定位，与其余各墙同机）；
//! - 其余：合并集平铺，带墙内调序拖拽（原全部墙的合并
//!   形态）。
//! 左栏原「全部 / 全组织 / 部门 / 群组」四行写死范围
//! 行于 2026-12-07 00:15 用户裁定换成组织架构树（同日
//! 23:54 的删除裁定就此更正）：同位置放真实组织架构
//! （部门层级＋群组分支、全部为根、节点可折叠），点
//! 节点按节点筛选本墙；无组织架构时树只剩全部一行。
//! 群组范围演示自 23:52 裁定起归顶层群组区
//! （groups.rs）；组织树里的群组节点是同一批演示在
//! 本墙的筛选入口，不改变其归属。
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
            && self.showroom.folder.is_none()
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
    /// presentations of the one derived visible set,
    /// picked by the sidebar state. See the module doc.
    pub(crate) fn org_view(&mut self, ui: &mut egui::Ui) {
        if self.showroom.folder_anchor.is_some() {
            // The filter state (dual-state tree, user
            // ruling 2026-12-04): the anchor's subtree in
            // the folder presentation.
            self.plaza_wall_body(ui);
            return;
        }
        if self.showroom.folder.is_some() {
            // The plain folder selection's presentation
            // (unified landing, user ruling 2026-12-05):
            // the whole visible set grouped by folder,
            // scrolled to the selected folder's group by
            // the intent the sidebar click registered —
            // the org wall's true scroll-locate.
            self.plaza_wall_body(ui);
            return;
        }
        // The structure tree's filter (user ruling
        // 2026-12-07 00:15): a picked node narrows the
        // wall to its slice of the visible set — a
        // department node's branch publications, a group
        // node's group publications. The folder states
        // above win while they stand (the sidebar's
        // last-touch discipline: a tree pick clears the
        // folder, a folder pick visually supersedes the
        // tree until it clears).
        match self.showroom.org_tree_sel.clone() {
            Some(OrgTreeSel::Dept(dept_id)) => {
                let items = self.showroom_wall_search_filter(self.org_tree_dept_items(&dept_id));
                // Wall width measured outside the scroll area
                // (the #30 wrap discipline, 2026-12-11): inside,
                // available_width can ratchet wider than the
                // screen and the grid stops wrapping; the count
                // reads this width and the content is pinned to it.
                let wall_w = ui.available_width().max(1.0);
                egui::ScrollArea::vertical()
                    .id_salt("showroom-orgtree")
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(wall_w);
                        self.showroom_cards(ui, wall_w, &items, |app, ui, item, width| {
                            let id = s(item, "id");
                            card_with_order_rect(
                                app,
                                ui,
                                item,
                                width,
                                id,
                                |app, ui, item, width| app.showroom_org_card(ui, item, width),
                            );
                        });
                        // The dept filter's order drag lands
                        // on the org wall's seats (line B:
                        // the subset reseats within the
                        // merged order).
                        let rects = self.showroom.order_rects.clone();
                        self.order_resolve_flat(ui, "showroom:org", &rects);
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
            Some(OrgTreeSel::Group(gid)) => {
                let items = self.showroom_wall_search_filter(
                    self.group_spaces
                        .iter()
                        .find(|space| s(&space["group"], "id") == gid)
                        .and_then(|space| space["items"].as_array().cloned())
                        .unwrap_or_default(),
                );
                // Wall width measured outside the scroll area
                // (the #30 wrap discipline, 2026-12-11): inside,
                // available_width can ratchet wider than the
                // screen and the grid stops wrapping; the count
                // reads this width and the content is pinned to it.
                let wall_w = ui.available_width().max(1.0);
                egui::ScrollArea::vertical()
                    .id_salt("showroom-orgtree-group")
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_max_width(wall_w);
                        self.showroom_cards(ui, wall_w, &items, |app, ui, item, width| {
                            let id = s(item, "item_id");
                            card_with_order_rect(
                                app,
                                ui,
                                item,
                                width,
                                id,
                                |app, ui, item, width| {
                                    app.showroom_shared_card(ui, item, width)
                                },
                            );
                        });
                        // The group filter's order drag
                        // lands on that group's personal
                        // seats (line B), the group zone's
                        // own list.
                        let rects = self.showroom.order_rects.clone();
                        self.order_resolve_flat(ui, &format!("showroom:groups:{gid}"), &rects);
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
            None => self.org_wall(ui),
        }
    }

    /// A department's subtree in the server org
    /// structure, the department itself included (the
    /// `parent_id` walk over `org["departments"]`).
    pub(crate) fn dept_subtree(&self, dept_id: &str) -> std::collections::HashSet<String> {
        let depts = self
            .org
            .get("departments")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let mut set = std::collections::HashSet::new();
        set.insert(dept_id.to_string());
        loop {
            let before = set.len();
            for d in &depts {
                let id = s(d, "id");
                if !id.is_empty()
                    && set.contains(&s(d, "parent_id"))
                    && !set.contains(&id)
                {
                    set.insert(id);
                }
            }
            if set.len() == before {
                break;
            }
        }
        set
    }

    /// The org wall's entries published from one
    /// department's branch (the structure tree's
    /// department filter): the merged visible set's
    /// entries whose publication tier is a department
    /// tier (`dept` / `dept_sub` — the tier names the
    /// submitter's own department, so the anchor is the
    /// submitter's department, read off the org user
    /// list) and whose submitter sits in the picked
    /// department's subtree. Org-wide and named-user
    /// tiers are not department publications and stay
    /// under the tree's root only. The wall's search
    /// text narrows the result, as on the merged wall.
    pub(crate) fn org_tree_dept_items(&self, dept_id: &str) -> Vec<Value> {
        let subtree = self.dept_subtree(dept_id);
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let dept_of = |user_id: &str| -> String {
            users
                .iter()
                .find(|u| s(u, "id") == user_id)
                .map(|u| s(u, "dept_id"))
                .unwrap_or_default()
        };
        let query = self.showroom.all_search.trim().to_lowercase();
        self.all_zone_entries_cached()
            .iter()
            .filter(|e| {
                matches!(s(e, "scope").as_str(), "dept" | "dept_sub")
                    && subtree.contains(&dept_of(&s(e, "submitted_by_id")))
            })
            .filter(|e| {
                query.is_empty()
                    || crate::workspace_controls::search_text_contains(
                        e.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        &query,
                    )
            })
            .cloned()
            .collect()
    }
}
