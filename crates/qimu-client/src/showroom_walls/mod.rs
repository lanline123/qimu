//! 演示厅墙面域：五区墙与聚合、卡片与封面（impl App 自 showroom.rs 拆出）。
//!
//! 顶层五区并列（用户裁定 2026-12-06 23:52，线 VX）：
//! 全部 / 组织 / 我的 / 分享 / 群组。
//!
//! 子模块划分（2026-12-03 拆分；2026-12-04 中转模型收敛改组）：
//! - `org` — 组织墙：可见集的摆法分发（文件夹分组 / 合并平铺）。
//! - `merged` — 全部墙×组织墙的共享纯函数层（状态/缓存/座位仍各墙自有）。
//! - `all` — 组织墙的合并集机器：可见集推导与组织卡片（命名沿革见文件头）。
//! - `allwall` — 全部墙（2026-12-04 恢复）：五源合并集、计数与聚合卡片（uni_* 一族）。
//! - `plaza` — 服务器列表墙面形态（文件夹平铺/分组）与广场卡片。
//! - `library` — 我的墙：`library_view` 与本地卡片（本地层，不收敛）。
//! - `inbox` — 收件墙：收件视图与分享卡片（分享通道，不收敛）。
//! - `groups` — 群组区：群组范围已发布演示的墙面与群组空间的头（成员与组长加成员）。
//! - `review` — 审核面。
//! 新功能落点规矩：新墙面独立成子模块；跨墙共用的文件夹 / 顺序 / 卡片机器留在 mod.rs，不复制进各墙。

use super::*;

mod org;
mod merged;
mod all;
mod allwall;
mod plaza;
mod library;
mod inbox;
mod groups;
mod review;
pub(crate) use org::*;
pub(crate) use merged::*;
pub(crate) use all::*;
pub(crate) use allwall::*;
pub(crate) use plaza::*;
pub(crate) use library::*;
pub(crate) use inbox::*;
pub(crate) use groups::*;
pub(crate) use review::*;

/// One partitioned group's rendered layout geometry
/// (showroom_cards_partitioned): the cards that stood
/// in the render paired with their ids, and the
/// placeholder slots the standing seat opened.
#[derive(Clone, Default)]
pub(super) struct SrGroupGeom {
    pub(super) cards: Vec<(String, egui::Rect)>,
    pub(super) placeholders: Vec<egui::Rect>,
}

/// One partitioned wall's cross-group drag seat state
/// (order_seat_partitioned / order_resolve_partitioned):
/// the previous frame's layout geometry, the standing
/// seat the render is showing, and the flip guard.
/// Rides egui temp data keyed by list — the dragfloat
/// seat's own storage shape, one folder dimension
/// wider, because the shared seat cannot name a
/// target group.
#[derive(Clone, Default)]
struct SrCrossDrag {
    dragged: Vec<String>,
    target: Option<(Option<String>, Option<String>)>,
    geom_cards: Vec<(String, Option<String>, egui::Rect)>,
    geom_blocks: Vec<(Option<String>, egui::Rect)>,
    geom_placeholders: Vec<egui::Rect>,
    flip_guard: Option<(egui::Pos2, (Option<String>, Option<String>))>,
}

fn sr_cross_drag_id(list: &str) -> egui::Id {
    egui::Id::new(("sr-cross-drag", list.to_string()))
}

fn sr_cross_drag_load(ui: &egui::Ui, list: &str) -> SrCrossDrag {
    ui.data_mut(|d| d.get_temp::<SrCrossDrag>(sr_cross_drag_id(list)))
        .unwrap_or_default()
}

fn sr_cross_drag_store(ui: &egui::Ui, list: &str, state: SrCrossDrag) {
    ui.data_mut(|d| d.insert_temp(sr_cross_drag_id(list), state));
}

/// The cross-group seat candidate under the pointer,
/// pure over the previous frame's geometry: the
/// standing placeholder slots are a keep zone (a
/// pointer on the opened slots keeps the seat that
/// opened them), otherwise the shared drag_seam_target
/// over every presented group, filtered to landable
/// folders (the dangling bucket presents but never
/// lands), with a seat naming a dragged card itself
/// normalized to the first staying card after it in
/// the same group — the same physical seat the
/// placeholder opens at. The #20 wall's candidate,
/// carried verbatim in shape.
fn sr_cross_candidate(
    geom_cards: &[(String, Option<String>, egui::Rect)],
    geom_blocks: &[(Option<String>, egui::Rect)],
    geom_placeholders: &[egui::Rect],
    standing: &Option<(Option<String>, Option<String>)>,
    dragged: &[String],
    pos: egui::Pos2,
    landable: impl Fn(&Option<String>) -> bool,
) -> Option<(Option<String>, Option<String>)> {
    if geom_placeholders.iter().any(|r| r.contains(pos))
        && standing
            .as_ref()
            .is_some_and(|(folder, _)| landable(folder))
    {
        return standing.clone();
    }
    drag_seam_target(geom_cards, geom_blocks, pos, None)
        .filter(|(folder, _)| landable(folder))
        .map(|(folder, before)| {
            let before = match before {
                Some(bid) if dragged.iter().any(|d| d == &bid) => geom_cards
                    .iter()
                    .skip_while(|(id, _, _)| id != &bid)
                    .skip(1)
                    .find(|(id, f, _)| {
                        *f == folder && !dragged.iter().any(|d| d == id)
                    })
                    .map(|(id, _, _)| id.clone()),
                other => other,
            };
            (folder, before)
        })
}

#[cfg(test)]
mod sr_cross_drag_tests {
    use super::*;

    fn rect(x: f32, y: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(100.0, 80.0))
    }

    // Two presented groups: the folder-less root with
    // a/b, folder f1 with x/y, an empty folder f2
    // heading its own block, and a dangling bucket.
    fn geom() -> (
        Vec<(String, Option<String>, egui::Rect)>,
        Vec<(Option<String>, egui::Rect)>,
    ) {
        let cards = vec![
            ("a".to_string(), None, rect(0.0, 0.0)),
            ("b".to_string(), None, rect(112.0, 0.0)),
            ("x".to_string(), Some("f1".to_string()), rect(0.0, 120.0)),
            ("y".to_string(), Some("f1".to_string()), rect(112.0, 120.0)),
            (
                "z".to_string(),
                Some("gone".to_string()),
                rect(0.0, 360.0),
            ),
        ];
        let blocks = vec![
            (None, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 100.0))),
            (
                Some("f1".to_string()),
                egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(400.0, 220.0)),
            ),
            (
                Some("f2".to_string()),
                egui::Rect::from_min_max(egui::pos2(0.0, 220.0), egui::pos2(400.0, 300.0)),
            ),
            (
                Some("gone".to_string()),
                egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(400.0, 460.0)),
            ),
        ];
        (cards, blocks)
    }

    fn landable(folder: &Option<String>) -> bool {
        match folder {
            None => true,
            Some(fid) => fid == "f1" || fid == "f2",
        }
    }

    #[test]
    fn seat_crosses_into_another_group() {
        let (cards, blocks) = geom();
        // Dragging a (root) over x's left half seats in
        // f1 in front of x; over y's right half appends
        // to f1.
        let dragged = vec!["a".to_string()];
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &dragged,
                egui::pos2(20.0, 160.0),
                landable,
            ),
            Some((Some("f1".to_string()), Some("x".to_string())))
        );
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &dragged,
                egui::pos2(190.0, 160.0),
                landable,
            ),
            Some((Some("f1".to_string()), None))
        );
    }

    #[test]
    fn empty_group_and_empty_root_land() {
        let (cards, blocks) = geom();
        let dragged = vec!["a".to_string(), "b".to_string()];
        // The empty folder f2's block appends.
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &dragged,
                egui::pos2(200.0, 260.0),
                landable,
            ),
            Some((Some("f2".to_string()), None))
        );
        // The root block's blank appends to 未分类.
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &vec!["x".to_string()],
                egui::pos2(300.0, 40.0),
                landable,
            ),
            Some((None, None))
        );
    }

    #[test]
    fn dangling_bucket_never_lands() {
        let (cards, blocks) = geom();
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &vec!["a".to_string()],
                egui::pos2(20.0, 400.0),
                landable,
            ),
            None
        );
    }

    #[test]
    fn placeholder_keep_zone_and_dragged_normalize() {
        let (cards, blocks) = geom();
        let dragged = vec!["a".to_string()];
        let standing = Some((Some("f1".to_string()), Some("x".to_string())));
        // A pointer on the opened slot keeps the seat
        // even where the seam target would append.
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[rect(300.0, 120.0)],
                &standing,
                &dragged,
                egui::pos2(320.0, 160.0),
                landable,
            ),
            standing
        );
        // A seat in front of the dragged card itself
        // normalizes to the first staying card after it.
        assert_eq!(
            sr_cross_candidate(
                &cards,
                &blocks,
                &[],
                &None,
                &dragged,
                egui::pos2(20.0, 40.0),
                landable,
            ),
            Some((None, Some("b".to_string())))
        );
    }
}

impl App {
    /// Sidebar zone header (user ruling 2026-11-24): the zone's
    /// label on the left, its create button at the row's right
    /// end. Returns true when the button was clicked.
    pub(super) fn sr_header_row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        icon: ChromeIcon,
        tip: &str,
    ) -> bool {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, icon, tip) {
                    clicked = true;
                }
            });
        });
        clicked
    }

    /// The folder-tree sidebars' 目录 header: label on the left,
    /// and at the right end the sync button beside the create
    /// button (user ruling 2026-11-25: server folders are pulled
    /// down by hand through the sync dialog — the button opens
    /// it; it never pulls anything by itself). The create half
    /// behaves exactly like sr_header_row's button.
    pub(super) fn sr_folder_header(&mut self, ui: &mut egui::Ui, scope: &str) {
        let mut create = false;
        let mut sync = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("目录")
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    create = true;
                }
                if self.small_icon_button(ui, ChromeIcon::Download, tr("同步服务器目录")) {
                    sync = true;
                }
            });
        });
        if create {
            self.sr_new_folder(scope);
        }
        if sync {
            self.open_folder_sync();
        }
    }

    /// Open the shared inline editor for a new root folder (the
    /// editor itself renders under the tree's 全部 row, or under
    /// the zone header where the zone has no folder tree).
    pub(super) fn sr_new_folder(&mut self, scope: &str) {
        self.folder_edit = Some(FolderEdit {
            target: None,
            parent: None,
            text: "新文件夹".into(),
            scope: scope.into(),
            after: None,
        });
        self.folder_edit_focus = true;
    }

    pub(super) fn sr_nav_body(&mut self, ui: &mut egui::Ui) {
        // Zone order (restored 2026-12-04; five zones
        // since the 2026-12-06 23:52 ruling, line VX):
        // 全部 / 组织 / 我的 / 分享 / 群组 stand side by
        // side — 全部 kept its top seat, 群组 rose from
        // the org wall's sidebar section to its own zone.
        // An unknown (legacy) zone value highlights 组织
        // — the seat showroom_wall normalises it to — for
        // the one frame before the stored value is
        // rewritten.
        let zones = ["all", "org", "library", "inbox", "groups"];
        let active = zones
            .iter()
            .position(|id| *id == self.showroom.zone)
            .unwrap_or(1);
        let labels = [
            tr("全部"),
            tr("组织"),
            tr("我的"),
            tr("分享"),
            tr("群组"),
        ];
        ui.horizontal(|ui| {
            if let Some(next) = segmented(ui, &labels, active) {
                self.showroom.zone = zones[next].to_string();
                self.showroom.inbox_unsaved_only = false;
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                self.showroom.stack.pop_to(0);
                // Entering a zone lands on its 全部 selection
                // (user ruling 2026-11-24).
                match zones[next] {
                    // Entering 全部 lands on its unfiltered
                    // merged wall over the four sources'
                    // lists as they stand — no re-read on
                    // entry (the 2026-11-30 fix's discipline,
                    // kept with the wall's restoration).
                    "all" => self.showroom.uni_filter = 0,
                    // Entering 组织 lands on its unfiltered
                    // merged wall over the visible set's lists
                    // as they stand — no re-read on entry (fix
                    // 2026-11-30: the entry re-read froze the
                    // switch frame on a full local reload plus
                    // four serial blocking requests). The
                    // lists are kept current by the same
                    // refresh paths the other zones rely on,
                    // exactly like entering any other zone.
                    "org" => {
                        self.showroom.all_filter = 0;
                        self.showroom.folder = None;
                        self.showroom.folder_anchor = None;
                        // Entering the zone lands on the
                        // structure tree's root （全部）, the
                        // zone-entry discipline's standing
                        // selection.
                        self.showroom.org_tree_sel = None;
                    }
                    // The library wall has no sidebar
                    // selection to reset: its source rows
                    // were retired (user ruling 2026-12-05)
                    // and the wall always shows every group.
                    "library" => {}
                    // Entering 群组 lands on a standing
                    // group: the current pick while it
                    // still names a space, else the first
                    // space — the wall never opens on a
                    // group the sidebar does not show.
                    "groups" => {
                        let standing = self
                            .showroom
                            .group_id
                            .as_ref()
                            .is_some_and(|gid| {
                                self.group_spaces
                                    .iter()
                                    .any(|sp| s(&sp["group"], "id") == *gid)
                            });
                        if !standing {
                            self.showroom.group_id = self
                                .group_spaces
                                .first()
                                .map(|sp| s(&sp["group"], "id"));
                        }
                    }
                    _ => self.showroom.share_source = 0,
                }
            }
        });
        ui.add_space(8.0);
        match self.showroom.zone.as_str() {
            // The org arm is the match's default: a legacy
            // zone value (plaza / groups) reads as org here
            // for the one frame before showroom_wall
            // normalises the stored value.
            "all" => {
                // The 全部 sidebar (user ruling 2026-11-30,
                // restored with the zone 2026-12-04): a
                // create header, a search box, and the
                // source filter rows — NO folder tree (the
                // zone owns no folders; a folder created
                // here is created with the library scope
                // and lands in the library tree). The
                // filter rows are a pure presentation
                // filter over the merged wall; the zone
                // itself stays "all".
                if self.sr_header_row(ui, "全部", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                if matches!(&self.folder_edit, Some(e) if e.target.is_none() && e.parent.is_none())
                {
                    self.folder_edit_row(
                        ui,
                        0.0,
                        ChromeIcon::Folder,
                        palette_color(ICON_TINT),
                    );
                    ui.add_space(2.0);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.showroom.uni_search)
                        .hint_text(tr("搜索"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                let counts = self.uni_counts();
                for (idx, (label, icon)) in [
                    (tr("全部"), ChromeIcon::Settings),
                    // Renamed from 公共 (user ruling
                    // 2026-12-06 23:53): the public tier
                    // folded into the organization source,
                    // and the filter row takes the zone's
                    // own name — the five rows now mirror
                    // the five top-level zones, same names,
                    // same order.
                    (tr("组织"), ChromeIcon::Showroom),
                    (tr("我的"), ChromeIcon::Folder),
                    (tr("分享"), ChromeIcon::Share),
                    (tr("群组"), ChromeIcon::Directory),
                ]
                .into_iter()
                .enumerate()
                {
                    if tree_row(
                        ui,
                        self.showroom.uni_filter == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {}", counts[idx]),
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.uni_filter = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            "library" => {
                if self.sr_header_row(ui, "目录", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                // (No standalone new-folder editor row here:
                // the library folder tree below renders it, the
                // way every other folder-tree sidebar does.)
                // (No source rows here either: the wall always
                // shows every source group under its own
                // header — the sidebar's single-source filter
                // rows duplicated that dimension and were
                // retired, user ruling 2026-12-05.)
                // The library scope's folder tree (folderfix
                // 2026-11-30): folders created by this zone's
                // header button — and by the 全部 zone's, which
                // shares this scope — land in the local library,
                // but until now NO surface listed the library
                // scope, so every created folder was invisible
                // and creation read as broken. This tree is
                // their listing/management surface (create via
                // the header button or the tree's own menus,
                // rename / delete / color / drag included).
                let mut lib_sel = self.showroom.library_folder.clone();
                let lib_anchor = self.showroom.library_anchor.clone();
                let gestures = self.folder_tree(
                    ui,
                    &mut lib_sel,
                    false,
                    "library",
                    lib_anchor.as_deref(),
                );
                // The shared landing (user ruling 2026-12-05):
                // a click returns to the wall from any depth
                // and lands on the 本地演示 group; a
                // double-click anchors the filter.
                self.tree_click_landing(TreeDomain::ShowroomLibrary, &gestures, lib_sel);
            }
            "inbox" => {
                if self.sr_header_row(ui, "分享来源", ChromeIcon::FolderPlus, tr("新建文件夹"))
                {
                    self.sr_new_folder("inbox");
                }
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("个人分享", ChromeIcon::Share),
                    ("部门分享", ChromeIcon::Directory),
                    // Group shares land in the inbox since
                    // line VX (their old home, the group
                    // space, re-sourced to group-scope
                    // publications): the source filter gains
                    // their row.
                    ("群组分享", ChromeIcon::Folder),
                ]
                .into_iter()
                .enumerate()
                {
                    let count = self
                        .inbox
                        .iter()
                        .filter(|item| Self::share_matches_source(item, idx))
                        .count();
                    // The new-folder button lives on the 分享来源
                    // header row above (user ruling 2026-11-24);
                    // the rows here are plain source filters.
                    let clicked = tree_row(
                        ui,
                        self.showroom.share_source == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {count}"),
                        12.5,
                    )
                    .clicked();
                    if clicked {
                        self.showroom.share_source = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
                // The inbox scope's folder tree (folderfix
                // 2026-11-30): same defect as the library scope
                // — the 分享来源 header's create button wrote
                // inbox-scope folders no surface ever listed.
                // The tree below is their home; it renders the
                // new-folder editor itself.
                let mut inbox_sel = self.showroom.inbox_folder.clone();
                let inbox_anchor = self.showroom.inbox_anchor.clone();
                let gestures = self.folder_tree(
                    ui,
                    &mut inbox_sel,
                    false,
                    "inbox",
                    inbox_anchor.as_deref(),
                );
                // The shared landing (user ruling 2026-12-05):
                // a click returns to the wall from any depth
                // (this tree's clicks used to leave a drill
                // frame standing); a double-click anchors the
                // filter. The inbox wall is one flat flow with
                // no folder groups, so no scroll intent rides
                // the landing — the wall itself is the target.
                self.tree_click_landing(TreeDomain::ShowroomInbox, &gestures, inbox_sel);
            }
            "groups" => {
                // The group zone's sidebar (line VX; the
                // section lived in the org sidebar until the
                // 2026-12-06 23:52 ruling raised 群组 to a
                // top-level zone): the group list with its
                // create seat. The header row's button
                // creates a GROUP (user ruling 2026-11-24),
                // not a folder; it toggles an inline name
                // editor under the header that submits
                // through the same path as the groups view's
                // form. A row pick focuses the zone's wall
                // on that group.
                if self.sr_header_row(ui, "群组", ChromeIcon::Directory, tr("新建群组")) {
                    self.team_create_open = !self.team_create_open;
                }
                if self.team_create_open {
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_team_name);
                        if ui
                            .add_enabled(
                                !self.new_team_name.trim().is_empty(),
                                egui::Button::new("建组"),
                            )
                            .clicked()
                            && self.require_org_online("新建群组")
                        {
                            let name = self.new_team_name.clone();
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                "/v1/custom-groups".to_string(),
                                Some(json!({ "name": name.clone() })),
                                OrgWriteCtx::new("showroom:teams")
                                    .plain("群组已创建")
                                    .refresh(OrgRefresh::All)
                                    .err_prefix("建组失败：")
                                    .shape(OrgShape::TeamCreate)
                                    .clear(OrgField::TeamName, name),
                            );
                        }
                        if ui.button("取消").clicked() {
                            self.team_create_open = false;
                            self.new_team_name.clear();
                        }
                    });
                    ui.add_space(2.0);
                }
                let active_group = self
                    .active_showroom_group()
                    .map(|space| s(&space["group"], "id"));
                for space in &self.group_spaces {
                    let group = &space["group"];
                    let id = s(group, "id");
                    let label = format!(
                        "{} · {} 人",
                        s(group, "name"),
                        group["members"].as_array().map_or(0, Vec::len),
                    );
                    if tree_row(
                        ui,
                        active_group.as_ref() == Some(&id),
                        0.0,
                        Some(ChromeIcon::Folder),
                        &label,
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.group_id = Some(id);
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            _ => {
                // The org sidebar (org slice convergence,
                // 2026-12-04): a search box, the
                // organisation structure tree (the wall's
                // structure filter — see sr_nav_org_tree),
                // and the showroom-scope folder tree (the
                // wall's folder filter and the deck drag's
                // drop target). The hardcoded scope rows
                // that once stood between the search and
                // the folder tree （全部 / 全组织 / 部门 /
                // 群组 counts) were replaced by the real
                // structure tree at the same seat (user
                // ruling 2026-12-07 00:15, correcting the
                // same-day deletion ruling).
                ui.add(
                    egui::TextEdit::singleline(&mut self.showroom.all_search)
                        .hint_text(tr("搜索"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                self.sr_nav_org_tree(ui);
                ui.add_space(8.0);
                self.sr_folder_header(ui, "showroom");
                let mut selected = self.showroom.folder.clone();
                let anchor = self.showroom.folder_anchor.clone();
                let gestures =
                    self.folder_tree(ui, &mut selected, false, "showroom", anchor.as_deref());
                // The shared landing (user ruling 2026-12-05):
                // a plain click retires a live filter (the
                // filters take turns; a folder pick is the
                // last touch), returns to the wall from any
                // depth — the resident folder included — and
                // registers the scroll intent the grouped
                // presentation spends on the folder's group;
                // a double-click anchors the filter state on
                // the folder's subtree (dual-state tree, user
                // ruling 2026-12-04).
                self.tree_click_landing(TreeDomain::ShowroomOrg, &gestures, selected);
            }
        }
    }

    /// The org zone's organisation structure tree
    /// (user ruling 2026-12-07 00:15): the sidebar seat
    /// the retired scope rows held, now carrying the real
    /// structure — 全部 as the always-standing root, the
    /// server org structure's departments by their
    /// parent hierarchy, and my custom groups under a
    /// 群组 branch. Parent nodes carry a collapse
    /// chevron (the folder tree's discipline); a node
    /// click filters the org wall to that node's slice
    /// and retires the folder filter (the sidebar's
    /// last-touch discipline — a folder pick in turn
    /// visually supersedes the tree while it stands).
    /// With no org structure at all (no departments, no
    /// groups) the tree is the root row alone. Data:
    /// `org["departments"]` (+ `org["users"]` for the
    /// department anchor) and the group spaces' group
    /// list, both standing sweeps.
    pub(super) fn sr_nav_org_tree(&mut self, ui: &mut egui::Ui) {
        // Flatten the visible structure rows first: the
        // render loop below mutates the pick / collapse
        // state, so the rows are computed up front.
        enum Row {
            Root(usize),
            Branch(usize),
            Dept(String, String, usize, bool, usize),
            Group(String, String, usize),
        }
        let depts = self
            .org
            .get("departments")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let closed = self.showroom.org_tree_closed.clone();
        let mut rows: Vec<Row> = vec![Row::Root(self.all_zone_entries_cached().len())];
        fn collect_depts(
            depts: &[Value],
            parent: &str,
            depth: usize,
            closed: &std::collections::HashSet<String>,
            out: &mut Vec<(String, String, usize, bool)>,
        ) {
            for d in depts {
                if s(d, "parent_id") != parent {
                    continue;
                }
                let id = s(d, "id");
                if id.is_empty() {
                    continue;
                }
                let has_children = depts.iter().any(|x| s(x, "parent_id") == id);
                out.push((id.clone(), s(d, "name"), depth, has_children));
                if !closed.contains(&id) {
                    collect_depts(depts, &id, depth + 1, closed, out);
                }
            }
        }
        let mut dept_rows: Vec<(String, String, usize, bool)> = Vec::new();
        // Roots: departments without a parent in the list
        // (an empty parent, or a parent the payload does
        // not carry).
        let known: std::collections::HashSet<String> =
            depts.iter().map(|d| s(d, "id")).collect();
        for d in &depts {
            let parent = s(d, "parent_id");
            if parent.is_empty() || !known.contains(&parent) {
                let id = s(d, "id");
                if id.is_empty() {
                    continue;
                }
                let has_children = depts.iter().any(|x| s(x, "parent_id") == id);
                dept_rows.push((id.clone(), s(d, "name"), 0, has_children));
                if !closed.contains(&id) {
                    collect_depts(&depts, &id, 1, &closed, &mut dept_rows);
                }
            }
        }
        let dept_counts: Vec<usize> = dept_rows
            .iter()
            .map(|(id, ..)| self.org_tree_dept_items(id).len())
            .collect();
        for ((id, name, depth, has_children), count) in
            dept_rows.into_iter().zip(dept_counts)
        {
            rows.push(Row::Dept(id, name, depth, has_children, count));
        }
        if !self.group_spaces.is_empty() {
            let total: usize = self
                .group_spaces
                .iter()
                .map(|space| {
                    space["items"].as_array().map(|a| a.len()).unwrap_or(0)
                })
                .sum();
            rows.push(Row::Branch(total));
            if !closed.contains("#groups") {
                for space in &self.group_spaces {
                    let group = &space["group"];
                    let count =
                        space["items"].as_array().map(|a| a.len()).unwrap_or(0);
                    rows.push(Row::Group(s(group, "id"), s(group, "name"), count));
                }
            }
        }
        let folder_free =
            self.showroom.folder.is_none() && self.showroom.folder_anchor.is_none();
        let sel = self.showroom.org_tree_sel.clone();
        let mut pick: Option<Option<OrgTreeSel>> = None;
        let mut toggle: Option<String> = None;
        for row in rows {
            match row {
                Row::Root(count) => {
                    let label = format!("{} · {}", tr("全部"), count);
                    if tree_row(
                        ui,
                        folder_free && sel.is_none(),
                        0.0,
                        Some(ChromeIcon::Settings),
                        &label,
                        12.5,
                    )
                    .clicked()
                    {
                        pick = Some(None);
                    }
                }
                Row::Branch(count) => {
                    let label = format!("{} · {}", tr("群组"), count);
                    let is_closed = closed.contains("#groups");
                    let resp = tree_row(
                        ui,
                        false,
                        0.0,
                        Some(ChromeIcon::Folder),
                        &label,
                        12.5,
                    );
                    let ptr_in_arrow = Self::org_tree_arrow(
                        ui,
                        &resp,
                        0.0,
                        "#groups",
                        is_closed,
                        false,
                        &mut toggle,
                    );
                    if resp.clicked() && !ptr_in_arrow {
                        toggle = Some("#groups".to_string());
                    }
                }
                Row::Dept(id, name, depth, has_children, count) => {
                    let label = format!("{} · {}", name, count);
                    let selected = folder_free
                        && matches!(&sel, Some(OrgTreeSel::Dept(d)) if *d == id);
                    let indent = depth as f32 * 15.0;
                    let resp = tree_row(
                        ui,
                        selected,
                        indent,
                        Some(ChromeIcon::Directory),
                        &label,
                        12.5,
                    );
                    let ptr_in_arrow = has_children
                        && Self::org_tree_arrow(
                            ui,
                            &resp,
                            indent,
                            &id,
                            closed.contains(&id),
                            selected,
                            &mut toggle,
                        );
                    if resp.clicked() && !ptr_in_arrow {
                        pick = Some(Some(OrgTreeSel::Dept(id.clone())));
                    }
                }
                Row::Group(id, name, count) => {
                    let label = format!("{} · {}", name, count);
                    let selected = folder_free
                        && matches!(&sel, Some(OrgTreeSel::Group(g)) if *g == id);
                    if tree_row(
                        ui,
                        selected,
                        15.0,
                        Some(ChromeIcon::Folder),
                        &label,
                        12.5,
                    )
                    .clicked()
                    {
                        pick = Some(Some(OrgTreeSel::Group(id.clone())));
                    }
                }
            }
        }
        if let Some(key) = toggle {
            if !self.showroom.org_tree_closed.remove(&key) {
                self.showroom.org_tree_closed.insert(key);
            }
        }
        if let Some(pick) = pick {
            self.showroom.org_tree_sel = pick;
            self.showroom.folder = None;
            self.showroom.folder_anchor = None;
            // A structure pick lands on the wall like every
            // other sidebar pick in this rail — the folder
            // trees' outlet, the source rows and the group
            // rows all pop the drill — so from a deck detail
            // the click returns to the wall it filters;
            // without the pop the filter changed behind the
            // detail and the user never came back (line WM).
            self.showroom.stack.pop_to(0);
        }
    }

    /// One collapse arrow of the org structure tree,
    /// painted as an overlay in the indent band just
    /// left of the row's icon — the folder tree's
    /// discipline (folders.rs arrow_zone, user ruling
    /// 2026-12-13: the whole structure tree converges
    /// on the folder-tree drawing). The arrow takes no
    /// layout seat, so the root row, the dept rows and
    /// the group rows line up row for row with the
    /// folder tree below them in the same rail and the
    /// selected fill spans the full row width; the
    /// ~12px band is the arrow's own hot zone, fenced
    /// out of the row click by the returned flag.
    fn org_tree_arrow(
        ui: &mut egui::Ui,
        resp: &egui::Response,
        indent: f32,
        key: &str,
        closed: bool,
        selected: bool,
        toggle: &mut Option<String>,
    ) -> bool {
        let icon_x = resp.rect.min.x + 10.0 + indent;
        let zone = egui::Rect::from_min_max(
            egui::pos2((icon_x - 14.0).max(resp.rect.min.x), resp.rect.min.y),
            egui::pos2(icon_x - 2.0, resp.rect.max.y),
        );
        let glyph = if closed {
            ChromeIcon::ChevronRight
        } else {
            ChromeIcon::ChevronDown
        };
        let tint = if selected {
            palette_color(ACCENT)
        } else {
            palette_color(ICON_TINT)
        };
        let arrow_resp = ui.interact(
            zone,
            egui::Id::new(("org_tree_collapse_arrow", key)),
            egui::Sense::click(),
        );
        if arrow_resp.hovered() {
            ui.painter().rect_filled(zone, 4.0, palette_color(HOVER_BG));
        }
        let gs = zone.width().min(10.0);
        glyph.image(gs, tint).paint_at(
            ui,
            egui::Rect::from_center_size(zone.center(), egui::vec2(gs, gs)),
        );
        if arrow_resp.clicked() {
            *toggle = Some(key.to_string());
        }
        zone.contains(
            ui.input(|i| i.pointer.interact_pos())
                .unwrap_or(egui::Pos2::new(-1.0, -1.0)),
        )
    }

    pub(super) fn active_showroom_group(&self) -> Option<&Value> {
        self.group_spaces
            .iter()
            .find(|space| space["group"]["id"].as_str() == self.showroom.group_id.as_deref())
            .or_else(|| self.group_spaces.first())
    }

    /// One group-zone item by its id (the P0 group
    /// bucket's rows, derived into `group_spaces` by
    /// `rebuild_group_spaces`): group publications stand
    /// outside the org list, so the cover / open
    /// resolution that reads `showroom_live` falls back
    /// to the item's own payload here — it carries the
    /// same `canon_entries` presentation.
    pub(super) fn group_space_item(&self, item_id: &str) -> Option<Value> {
        self.group_spaces.iter().find_map(|space| {
            space["items"]
                .as_array()?
                .iter()
                .find(|x| s(x, "item_id") == item_id || s(x, "id") == item_id)
                .cloned()
        })
    }

    pub(super) fn share_matches_source(item: &Value, source: usize) -> bool {
        match source {
            1 => item["target_kind"] == "user",
            2 => item["target_kind"] == "dept",
            // Group shares land in the inbox since line
            // VX (the group zone presents group-scope
            // publications instead): they take the filter's
            // fourth seat.
            3 => item["target_kind"] == "group",
            _ => true,
        }
    }

    /// The toolbar search's narrowing of a showroom wall
    /// list (line XW, user ruling 2026-12-07 09:21): the
    /// term the toolbar run left in `wall_search` filters
    /// the zone's items by title at the wall's render
    /// site — the item-assembly functions stay unfiltered
    /// (their other readers count and order the full
    /// set). An empty term passes the list through.
    pub(super) fn showroom_wall_search_filter(&self, items: Vec<Value>) -> Vec<Value> {
        if self.showroom.wall_search.trim().is_empty() {
            return items;
        }
        // Query lowered once for the whole pass, fields
        // borrowed (perf line P5): this filter runs at
        // every wall render while a search stands.
        let query =
            crate::workspace_controls::wall_search_query(&self.showroom.wall_search);
        items
            .into_iter()
            .filter(|item| {
                crate::workspace_controls::wall_search_hit_lowered(
                    &query,
                    &[
                        item.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        item.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                        item.get("release_tag")
                            .and_then(|v| v.as_str())
                            .unwrap_or(""),
                        item.get("release_number")
                            .and_then(|v| v.as_str())
                            .unwrap_or(""),
                    ],
                )
            })
            .collect()
    }

    /// Showroom content slot, including the optional review queue.
    pub(super) fn sr_main_body(&mut self, ui: &mut egui::Ui) {
        // 审核面板是管理入口（身份模型 2026-12-20）：
        // 只在管理员身份下出现，层级维持超级管理员
        // （部门管理员走设置审批队列，不在此扩权）；
        // 本地身份下组织区按普通成员口径呈现。
        if self.showroom.zone == "org"
            && matches!(self.showroom.stack.top(), SrFrame::Wall)
            && self.in_admin_identity()
            && self.role() == "super"
            && (!self.showroom_pending.is_empty() || !self.submissions_pending.is_empty())
        {
            let review_height = ui.available_height() * 0.28;
            egui::Panel::bottom("showroom_review")
                .exact_size(review_height)
                .show(ui, |ui| self.sr_review_body(ui));
        }
        body_frame().show(ui, |ui| self.showroom_body(ui));
    }

    pub(super) fn find_showroom_item(&self, id: &str) -> Option<Value> {
        if id.contains('@') {
            if let Some(row) = self.showroom.release_page()
                .and_then(|page| page.rows.iter().find(|r| s(r, "id") == id)) {
                return Some(row.clone());
            }
        }
        self.showroom_pending
            .iter()
            .chain(self.review.records.iter())
            .chain(self.showroom_live.iter())
            .chain(self.local_showroom.iter())
            .find(|x| s(x, "id") == id)
            .cloned()
    }

    /// The selection id a merged （全部-zone) entry answers
    /// to: share-shaped entries key on the shared item,
    /// everything else on its own row id — the id space
    /// `selected_card` / `multi` live in.
    pub(super) fn sr_entry_sel_id(item: &Value) -> String {
        match s(item, "_zone").as_str() {
            "inbox" | "groups" => s(item, "item_id"),
            _ => s(item, "id"),
        }
    }

    /// Display-order selection ids of the showroom walls
    /// (org by its presentation mode / inbox): the
    /// Shift+click range reads it. The library zone's
    /// groups keep their own orders (the refs list, the
    /// local rows) at their click sites.
    pub(super) fn sr_wall_order(&self) -> Vec<String> {
        // The order is the PRESENTED set's order (line XW):
        // while the toolbar search narrows a wall, range
        // selection reads the filtered items like the
        // render does — the filter is a pass-through when
        // no search stands.
        match self.showroom.zone.as_str() {
            "inbox" => self
                .showroom_wall_search_filter(self.inbox_wall_items())
                .iter()
                .map(|x| s(x, "item_id"))
                .collect(),
            "all" => self
                .showroom_wall_search_filter(self.uni_wall_items())
                .iter()
                .map(Self::sr_entry_sel_id)
                .collect(),
            "groups" => self
                .active_showroom_group()
                .and_then(|space| space["items"].as_array().cloned())
                .map(|items| {
                    self.showroom_wall_search_filter(items)
                        .iter()
                        .map(|x| s(x, "item_id"))
                        .collect()
                })
                .unwrap_or_default(),
            "org" => {
                if self.showroom.folder_anchor.is_some() {
                    // The folder presentation reads the
                    // server list's own order.
                    self.showroom_wall_search_filter(self.plaza_wall_items())
                        .iter()
                        .map(|x| s(x, "id"))
                        .collect()
                } else if self.showroom.folder.is_none() {
                    // The structure tree's presentations
                    // read their own filtered orders (the
                    // merged wall's order stands behind the
                    // None pick).
                    match &self.showroom.org_tree_sel {
                        Some(OrgTreeSel::Dept(dept_id)) => self
                            .showroom_wall_search_filter(self.org_tree_dept_items(dept_id))
                            .iter()
                            .map(Self::sr_entry_sel_id)
                            .collect(),
                        Some(OrgTreeSel::Group(gid)) => self
                            .group_spaces
                            .iter()
                            .find(|space| s(&space["group"], "id") == *gid)
                            .and_then(|space| space["items"].as_array().cloned())
                            .map(|items| {
                                self.showroom_wall_search_filter(items)
                                    .iter()
                                    .map(|x| s(x, "item_id"))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        None => self
                            .showroom_wall_search_filter(self.all_wall_items())
                            .iter()
                            .map(Self::sr_entry_sel_id)
                            .collect(),
                    }
                } else {
                    self.showroom_wall_search_filter(self.all_wall_items())
                        .iter()
                        .map(Self::sr_entry_sel_id)
                        .collect()
                }
            }
            _ => self
                .showroom_wall_search_filter(self.plaza_wall_items())
                .iter()
                .map(|x| s(x, "id"))
                .collect(),
        }
    }

    /// The zone wall (root frame body): the plaza card grid,
    /// the 全部 merged wall, or the library / inbox / groups
    /// sub-view for the zone.
    /// The deck drag's per-frame housekeeping (move-to-folder,
    /// user ruling 2026-12-02): run the long-press gate of a
    /// live deck press, set / keep warm the DeckFolderDrag
    /// payload once armed, paint the ghost, and retire the
    /// press when the gesture ends without the folder tree
    /// consuming it — a release anywhere else is a cancel:
    /// showroom cards have no in-wall drop semantics. The
    /// folder tree renders before the wall and consumes
    /// sidebar drops itself, retiring the press there, so a
    /// release over a folder row never reaches this code with
    /// a live press. Mirrors content_wall's card-press
    /// discipline (App::card_press).
    pub(super) fn deck_drag_housekeep(&mut self, ui: &mut egui::Ui) {
        // The folder-drag housekeeping's own discipline
        // (gate, payload keep-warm, Escape mirror, release
        // retire), with the card itself floating in place
        // of the shared empty-frame ghost (drag-float
        // batch, user ruling 2026-12-21). The shared
        // folder_drag_housekeep paints that ghost
        // unconditionally, so this face runs the same
        // steps itself; the float paints only while the
        // pointer stands inside the wall clip — over the
        // sidebar tree it would cover the folder row's
        // dashed drop frame, which is the feedback that
        // matters there.
        if gate_housekeep(
            ui,
            self.showroom.deck_press.as_mut().map(|p| &mut p.gate),
        ) == DragSeatStep::Cancel
        {
            self.showroom.deck_press = None;
        }
        if let Some(press) = self.showroom.deck_press.clone() {
            if press.gate.armed {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    DeckFolderDrag {
                        ids: press.ids.clone(),
                        library: press.library,
                    },
                );
            }
        }
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.showroom.deck_press = None;
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.showroom.deck_press = None;
        }
    }

    /// The dragged showroom card's face for the float:
    /// the cover / presentation / tags the wall card
    /// itself presents, read off the same sources the
    /// card fns read (library_cover covers the live list
    /// and the local rows; an unlanded canonical demo
    /// paints through its presentation channel).
    fn sr_drag_face(&self, id: &str, title: &str) -> DragFloatFace {
        let item = self
            .find_showroom_item(id)
            .or_else(|| {
                self.inbox
                    .iter()
                    .find(|x| s(x, "item_id") == id)
                    .cloned()
            })
            .or_else(|| self.group_space_item(id));
        let cover = self.library_cover(id);
        let presentation = item
            .as_ref()
            .is_some_and(|it| {
                showroom_is_canon(it)
                    || s(it, "item_kind") == "showroom"
            })
            .then(|| id.to_string())
            .filter(|_| !self.showroom_is_local(id));
        let pages = item
            .as_ref()
            .and_then(|it| showroom_card_pages(it))
            .filter(|n| *n > 0);
        drag_float_face(
            title.to_string(),
            cover.clone(),
            0,
            None,
            presentation,
            CardTags {
                pages,
                version: item.as_ref().map(|e| s(e, "release_number")).unwrap_or_default(),
                ..self.showroom_language_tags(id)
            },
        )
    }

    /// The folder-drag presses' floats, painted after
    /// the wall render (showroom_wall's tail) so the
    /// cards never cover the floating card.
    pub(super) fn sr_paint_press_floats(&mut self, ui: &egui::Ui) {
        if let Some(press) = self
            .showroom
            .deck_press
            .clone()
            .filter(|p| p.gate.armed)
        {
            self.sr_paint_drag_float(
                ui,
                &press.ids,
                &press.title,
                press.grab,
                press.size,
            );
        }
        if let Some(press) = self
            .showroom
            .inbox_press
            .clone()
            .filter(|p| p.gate.armed)
        {
            self.sr_paint_drag_float(
                ui,
                &press.ids,
                &press.title,
                press.grab,
                press.size,
            );
        }
    }

    /// Paint the dragged card floating under the pointer
    /// (drag-float batch): the press rect is the card's
    /// cover, so the float stands at the whole card's
    /// size — cover plus the one body height — with the
    /// press's own grip. Nothing paints while the
    /// pointer stands outside the wall clip (the sidebar
    /// tree's drop frame stays uncovered there).
    fn sr_paint_drag_float(
        &mut self,
        ui: &egui::Ui,
        ids: &[String],
        title: &str,
        grab: egui::Vec2,
        cover_size: egui::Vec2,
    ) {
        let Some(pos) =
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let size = egui::vec2(
            cover_size.x,
            card_height(cover_size.x),
        );
        let rect = drag_ghost_rect(pos, grab, size, clip);
        let face = self.sr_drag_face(ids.first().map(String::as_str).unwrap_or(""), title);
        self.paint_drag_float(ui, rect, &face, ids.len());
    }

    /// The cover version of a live item: the first
    /// canonical entry's resolved version. Legacy items
    /// carry no canonical presentation and resolve no
    /// cover — the old source-index cover sweep is
    /// retired with the legacy format.
    pub(super) fn showroom_cover(&self, item_id: &str) -> String {
        let item = self
            .showroom_live
            .iter()
            .find(|item| item["id"] == item_id)
            .cloned()
            // Group-zone items stand outside the org list:
            // their own payload carries the same canonical
            // presentation (line VX).
            .or_else(|| self.group_space_item(item_id));
        let Some(item) = item else {
            return String::new();
        };
        if !showroom_is_canon(&item) {
            return String::new();
        }
        showroom_canon_entries(&item)
            .first()
            .map(|e| s(e, "version_id"))
            .unwrap_or_default()
    }

    /// The cover and later modules can land in different languages.
    pub(super) fn showroom_language_tags(&self, id: &str) -> CardTags {
        let pref = self.pref_lang();
        if let Some(item) = self.local_showroom.iter().chain(&self.showroom_live)
            .find(|item| item["id"] == id) {
            return CardTags::for_showroom(item, &pref);
        }
        self.group_space_item(id)
            .map(|item| CardTags::for_showroom(&item, &pref))
            .unwrap_or_default()
    }

    pub(super) fn library_cover(&self, item_id: &str) -> String {
        let cover = self.showroom_cover(item_id);
        if !cover.is_empty() {
            return cover;
        }
        self.local_showroom.iter()
            .find(|item| item["id"] == item_id)
            .and_then(|row| local_row_cover(row, &self.pref_lang()))
            .map(|(cover, _)| cover)
            .unwrap_or_default()
    }

    pub(super) fn showroom_cards(
        &mut self,
        ui: &mut egui::Ui,
        wall_w: f32,
        items: &[Value],
        mut card: impl FnMut(&mut Self, &mut egui::Ui, &Value, f32),
    ) {
        // Empty walls render blank: no placeholder text
        // (user ruling 2026-11-24).
        if items.is_empty() {
            return;
        }
        // The standard card grid (style convergence,
        // user ruling 2026-12-07 00:08): the same shared
        // pieces the #30 and #20 walls build with — the
        // widgets.rs column helper at the 280 minimum
        // (user ruling 2026-11-30: the #6 standard,
        // replacing this helper's own 216) and the (12,
        // 12) item spacing, saved and restored around the
        // grid exactly as the #30 wall does.
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
        let (columns, card_w) = card_grid(wall_w);
        // The placeholder grid (drag-float batch, user
        // ruling 2026-12-21): while an order drag stands
        // armed on a card of this group, the group renders
        // in placeholder order — the dragged batch leaves
        // the wall, a placeholder slot stands at the seat
        // the pointer indicates, and the other cards shift
        // aside on the shared shift animation. The seat
        // reads the previous frame's layout rects (stored
        // below on every render); the landing reads the
        // standing seat back (order_resolve_*), so the
        // drop is exactly the placeholder shown. A group
        // the batch does not stand in renders as it
        // always has on the flat walls. The partitioned
        // walls (the org folder form, the 我的 local
        // decks) do not seat here at all: their seat
        // crosses folder groups and lives in
        // showroom_cards_partitioned / the cross-group
        // seat machine below (the #20 / #30 caliber,
        // carried to the showroom 2026-12-24) — the
        // favorites group beside the local decks must
        // not grow a second placeholder for a local
        // drag whose id a favorite happens to share.
        let press = self
            .showroom
            .order_press
            .as_ref()
            .filter(|p| p.gate.armed && p.list != "showroom:library")
            .cloned();
        let dragged: Vec<String> =
            press.as_ref().map(|p| p.ids.clone()).unwrap_or_default();
        // The group's id space: the merged stamp where it
        // stands, item_id on the share-shaped walls, the
        // row id elsewhere — while a drag stands, the
        // space the dragged ids actually answer to wins,
        // so a group whose rows carry both ids (the inbox
        // record and its item) still seats its placeholder.
        let group_ids: Vec<String> = if !dragged.is_empty() {
            [
                items.iter().map(Self::sr_entry_sel_id).collect::<Vec<_>>(),
                items.iter().map(|i| s(i, "item_id")).collect::<Vec<_>>(),
                items.iter().map(|i| s(i, "id")).collect::<Vec<_>>(),
            ]
            .into_iter()
            .max_by_key(|ids| {
                ids.iter().filter(|id| dragged.contains(id)).count()
            })
            .unwrap_or_default()
        } else if matches!(self.showroom.zone.as_str(), "inbox" | "groups")
            || items
                .iter()
                .all(|i| !s(i, "item_id").is_empty() && s(i, "id").is_empty())
        {
            items.iter().map(|i| s(i, "item_id")).collect()
        } else {
            items
                .iter()
                .map(|i| {
                    let id = Self::sr_entry_sel_id(i);
                    if id.is_empty() {
                        s(i, "item_id")
                    } else {
                        id
                    }
                })
                .collect()
        };
        let rect_key = format!(
            "showroom-rects:{}:{}",
            self.showroom.zone,
            group_ids.first().cloned().unwrap_or_default()
        );
        let slots = press.as_ref().and_then(|press| {
            // The favorites list seats only in the
            // favorites group: a local deck whose id
            // happens to equal a favorited item_id must
            // not grow a second placeholder below.
            if press.list == "favorites"
                && !items
                    .iter()
                    .any(|i| dragged.contains(&s(i, "item_id")))
            {
                return None;
            }
            dragfloat_begin(
                ui,
                &rect_key,
                &format!("showroom-order:{}", press.list),
                &group_ids,
                &dragged,
                false,
            )
        });
        let frame_start = self.showroom.frame_rects.len();
        match slots {
            Some(slots) => {
                let by_id: std::collections::HashMap<&str, &Value> = group_ids
                    .iter()
                    .map(String::as_str)
                    .zip(items.iter())
                    .collect();
                let card_h = card_height(card_w);
                let mut layout: Vec<(String, egui::Rect)> = Vec::new();
                for row in slots.chunks(columns.max(1)) {
                    ui.horizontal_top(|ui| {
                        for slot in row {
                            match slot {
                                Some(id) => {
                                    if let Some(item) = by_id.get(id.as_str()) {
                                        let this = &mut *self;
                                        let card_fn = &mut card;
                                        let (rect, _) = dragfloat_slot(
                                            ui,
                                            egui::vec2(card_w, card_h),
                                            id,
                                            |ui| card_fn(this, ui, item, card_w),
                                        );
                                        layout.push((id.clone(), rect));
                                    }
                                }
                                None => {
                                    let rect = dragfloat_placeholder_slot(
                                        ui,
                                        egui::vec2(card_w, card_h),
                                    );
                                    self.showroom.frame_rects.push(rect);
                                    if let Some(first) = dragged.first() {
                                        layout.push((first.clone(), rect));
                                    }
                                }
                            }
                        }
                    });
                }
                dragfloat_store_rects(ui, &rect_key, layout);
            }
            None => {
                for row in items.chunks(columns) {
                    ui.horizontal_top(|ui| {
                        for item in row {
                            card(self, ui, item, card_w);
                        }
                    });
                }
                // Leave the layout rects for the frame a
                // drag arms on this group.
                let rects: Vec<egui::Rect> =
                    self.showroom.frame_rects[frame_start..].to_vec();
                if rects.len() == items.len() {
                    dragfloat_store_rects(
                        ui,
                        &rect_key,
                        group_ids.into_iter().zip(rects).collect(),
                    );
                }
            }
        }
        ui.spacing_mut().item_spacing = prev_spacing;
    }

    /// One folder group of a partitioned showroom wall
    /// (the org folder form, the 我的 local decks)
    /// under the cross-group drag seat: while a seat
    /// stands, the dragged batch leaves every group —
    /// the source group collapses — and one placeholder
    /// slot per dragged card opens in the seat's group
    /// at the seat, the staying cards shifting aside on
    /// the shared animation (the #20 wall's form). With
    /// no seat standing (no drag, the pointer over the
    /// sidebar, a seat that cannot land) the group
    /// renders in its standing order, dragged cards
    /// included under the armed wash. An empty group
    /// renders only its placeholder slots when the seat
    /// stands in it, so an empty folder / empty 未分类
    /// is a landing like any other. Answers the layout
    /// geometry the seat machine stores for the next
    /// frame: the rendered cards paired with their ids
    /// (never a zip against the standing list, which
    /// the lifted batch would misalign) and the
    /// placeholder slots' rects (the keep zone).
    pub(super) fn showroom_cards_partitioned(
        &mut self,
        ui: &mut egui::Ui,
        wall_w: f32,
        items: &[Value],
        ids: &[String],
        folder: &Option<String>,
        seat: &Option<(Option<String>, Option<String>)>,
        dragged: &[String],
        mut card: impl FnMut(&mut Self, &mut egui::Ui, &Value, f32),
    ) -> SrGroupGeom {
        let mut geom = SrGroupGeom::default();
        if items.is_empty()
            && !matches!(seat, Some((target, _)) if target == folder)
        {
            return geom;
        }
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
        let (columns, card_w) = card_grid(wall_w);
        let slots: Vec<Option<String>> = match seat {
            Some((target, before)) if target == folder => {
                drag_placeholder_order(ids, dragged, before.as_deref())
            }
            Some(_) => ids
                .iter()
                .filter(|id| !dragged.contains(id))
                .cloned()
                .map(Some)
                .collect(),
            None => ids.iter().cloned().map(Some).collect(),
        };
        let by_id: std::collections::HashMap<&str, &Value> = ids
            .iter()
            .map(String::as_str)
            .zip(items.iter())
            .collect();
        let card_h = card_height(card_w);
        for row in slots.chunks(columns.max(1)) {
            ui.horizontal_top(|ui| {
                for slot in row {
                    match slot {
                        Some(id) => {
                            if let Some(item) = by_id.get(id.as_str()) {
                                if seat.is_some() {
                                    let this = &mut *self;
                                    let card_fn = &mut card;
                                    let (rect, _) = dragfloat_slot(
                                        ui,
                                        egui::vec2(card_w, card_h),
                                        id,
                                        |ui| card_fn(this, ui, item, card_w),
                                    );
                                    geom.cards.push((id.clone(), rect));
                                } else {
                                    let frame_start =
                                        self.showroom.frame_rects.len();
                                    card(self, ui, item, card_w);
                                    if let Some(rect) = self
                                        .showroom
                                        .frame_rects
                                        .get(frame_start)
                                    {
                                        geom.cards.push((id.clone(), *rect));
                                    }
                                }
                            }
                        }
                        None => {
                            let rect = dragfloat_placeholder_slot(
                                ui,
                                egui::vec2(card_w, card_h),
                            );
                            self.showroom.frame_rects.push(rect);
                            geom.placeholders.push(rect);
                        }
                    }
                }
            });
        }
        ui.spacing_mut().item_spacing = prev_spacing;
        geom
    }

    /// 演示墙卡的剪切态判定（用户裁定 2026-12-21）：一
    /// 张演示墙卡的身份可能以三种载荷进剪贴板——演示本
    /// 体（Presentations）、分享的索引（Indexes）、分享
    /// 的产品（Cards Product），组装时按 item_kind 分流
    /// （clipboard_dispatch::clip_showroom_selection），
    /// 三者 item_id 同形。故各区卡（本地/收藏/组织/收
    /// 件/群组/全部）统一经此查，同一对象在任何区都同
    /// 步变淡；组织演示剪切降级不消费，样式随保留。
    pub(super) fn showroom_cut(&self, id: &str) -> bool {
        use crate::page_ref_state::{ClipCardDomain, ClipPayloadKind};
        self.page_ref.clipboard.is_cut_any(
            &[
                ClipPayloadKind::Presentations,
                ClipPayloadKind::Indexes,
                ClipPayloadKind::Cards(ClipCardDomain::Product),
            ],
            id,
        )
    }

    /// One showroom wall card. `presentation` names the
    /// canonical presentation an unlanded org demo's cover
    /// paints through (`presentation_thumb`); landed and
    /// local demos pass None and paint the local cover
    /// version. `cut` is the cut-state verdict
    /// (showroom_cut) the caller reads off the clipboard.
    pub(super) fn showroom_card(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        title: &str,
        cover: &str,
        item_id: &str,
        presentation: Option<&str>,
        selected: bool,
        variant: CardVariant,
        cut: bool,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> egui::Rect {
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                // The unified card height (user ruling
                // 2026-11-28): cover + the one body height,
                // shared with the content wall and the index
                // overview. This forwarder used to pin the
                // height to 0 and swallow the variant; both
                // now carry the caller's real values.
                title,
                cover,
                cover_page: if presentation.is_some() { 0 } else {
                    self.local_showroom_cover.get(item_id).copied().unwrap_or(0)
                },
                cover_lang: None,
                cover_presentation: presentation,
                selected,
                scope: None,
                variant,
                cut,
            },
            body,
        );
        // The blank-click hit test's content set: every
        // card the wall built this frame, selectable or
        // not (showroom_wall clears the list per frame).
        if ui.is_rect_visible(resp.inner) && presentation.is_none(){
            self.paint_release_cover(ui,item_id,resp.inner);
        }
        self.showroom.frame_rects.push(resp.response.rect);
        resp.inner
    }

    /// The unified card's Mine test, the same one the content
    /// wall and the index overview apply: the card is maintained
    /// by the signed-in user (display-name match).
    pub(super) fn card_mine(&self, maintainer: &str) -> CardVariant {
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        if !my_name.is_empty() && maintainer == my_name {
            CardVariant::Mine
        } else {
            CardVariant::Normal
        }
    }

    /// A showroom item's plaza folder home. The item's own server-side
    /// folder wins — that is the folder chosen in the publish dialog,
    /// and it is the same answer on every client; the local
    /// assignment map is the pre-column behavior, kept for items
    /// published before folders existed and for a user's own
    /// regrouping (empty = unassigned, shows only under 全部).
    pub(super) fn plaza_folder_of(&self, item_id: &str) -> String {
        if let Some(server) = self
            .showroom_live
            .iter()
            .find(|x| s(x, "id") == item_id)
            .map(|x| s(x, "folder_id"))
            .filter(|f| !f.is_empty())
        {
            return server;
        }
        self.plaza_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) a showroom item's plaza
    /// folder assignment. The server column is authoritative now, so
    /// this writes through to it first; a caller who may not move the
    /// item (it is someone else's) keeps a local assignment instead of
    /// failing outright.
    pub(super) fn set_plaza_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        // The server filing is attempted only while the
        // server is actually reachable (org-copy line):
        // offline it could only burn one doomed request
        // before the local mapping below does the filing
        // anyway — the copy rule's "never blocked by an
        // unreachable server" applied to the light case.
        // Async P2-C: the attempt rides the TM work lane
        // for this item; its landing runs the same two
        // branches the synchronous seat ran on the call's
        // return (see `OrgShape::PlazaFolder` in
        // org_write.rs — success patches the server row and
        // retires the local mapping, any failure files
        // locally instead).
        if self.org_online() {
            self.org_write_submit(
                OrgChannel::Work,
                "POST",
                format!("/v1/showroom/{item_id}/folder"),
                Some(json!({
                    "folder_id": if folder_id.is_empty() {
                        Value::Null
                    } else {
                        json!(folder_id)
                    },
                })),
                OrgWriteCtx::new(&format!("showroom-item:{item_id}")).shape(
                    OrgShape::PlazaFolder {
                        item_id: item_id.to_string(),
                        folder_id: folder_id.to_string(),
                    },
                ),
            );
        } else {
            self.plaza_folder_apply_local(item_id, folder_id);
        }
    }

    /// A local deck's library-folder assignment (the library
    /// tree's filing): the client-side library assignment map,
    /// "" when unfiled. Local decks home in no folder column —
    /// their showroom row's folder_id names a "showroom"-scope
    /// folder (core validates it so, and the publish dialog
    /// spends it) — so the library filing is a client-side
    /// mapping in exactly the plaza local assignment's shape.
    pub(super) fn library_folder_of(&self, item_id: &str) -> String {
        self.library_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) a local deck's
    /// library-folder assignment, persisted with the client
    /// settings like the plaza map.
    pub(super) fn set_library_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        let changed = if folder_id.is_empty() {
            self.library_item_folders.remove(item_id).is_some()
        } else {
            self.library_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "library_item_folders": self.library_item_folders.clone(),
            }));
        }
    }

    /// Landing of a deck drag on a folder row (move-to-folder,
    /// user ruling 2026-12-02), consumed by the folder tree:
    /// file every dragged deck into the target folder through
    /// its own channel — plaza items through the plaza
    /// assignment (the very backend the cover's right-click
    /// 移动到文件夹 menu applies), local decks through the
    /// library assignment map. The filing is a move: each deck
    /// leaves its previous folder for the target. Decks
    /// already filed there stay silent partners; when nothing
    /// actually moves the drop says nothing, exactly like a
    /// same-folder card drop on the content wall. A target
    /// that is no longer a folder of the channel's scope
    /// fails honestly and files nothing.
    pub(super) fn deck_folder_drop(
        &mut self,
        library: bool,
        ids: Vec<String>,
        folder_id: String,
    ) {
        let scope = if library { "library" } else { "showroom" };
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == scope)
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = if library {
                self.library_folder_of(id)
            } else {
                self.plaza_folder_of(id)
            };
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        for (id, _) in &entries {
            if library {
                self.set_library_item_folder(id, &folder_id);
            } else {
                self.set_plaza_item_folder(id, &folder_id);
            }
        }
        // Line YS: the filing joins the application history
        // as an external record (the assignments are
        // client-settings / server-column state, applied by
        // the App on undo/redo).
        crate::page_history::PAGE_REF_HISTORY
            .lock()
            .unwrap()
            .record(crate::page_history::RefOpRecord::ShowroomFiled {
                channel: if library {
                    crate::page_history::FiledChannel::Library
                } else {
                    crate::page_history::FiledChannel::Plaza
                },
                entries: entries
                    .iter()
                    .map(|(id, cur)| (id.clone(), cur.clone(), folder_id.clone()))
                    .collect(),
            });
        let moved = entries.len();
        let name = s(&folder, "name");
        self.changed(if library {
            Change::Library
        } else {
            Change::ShowroomLive
        });
        self.msg = if moved == 1 {
            craft_i18n::fmt(tr("已把演示移入文件夹「{folder}」"), &[("folder", &name)])
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份演示移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }

    /// Replace the merged 全部 wall's manual seat order,
    /// persisted with the client settings like the filing
    /// maps (the setter deck_order_move runs through here,
    /// so a write can never disagree with a drop about
    /// where the order lives).
    pub(super) fn set_all_wall_seats(&mut self, seats: Vec<String>) {
        persist_merged_seats(&mut self.all_wall_seats, "all_wall_seats", seats);
    }

    /// Perform a #10 order drag's drop (user ruling
    /// 2026-12-02): seat the dragged cards in front of
    /// `before` — a selection id of the merged wall — or at
    /// the visible wall's end when it is None. The content
    /// wall's card_drag_move, one wall over: the move is
    /// simulated on the display order first, and a drop that
    /// changes nothing stays silent (no write, no undo, no
    /// message). The seat list is rewritten whole from the
    /// merged display order, so it speaks for every entry
    /// the wall carries — under a zone filter the end seat
    /// lands just past the last visible card, and hidden
    /// entries keep their relative order around the moved
    /// set. No deck record is touched: the list is this
    /// client's view state (see load_all_wall_seats), so
    /// server decks reorder without a copy and local decks
    /// without a store write.
    pub(super) fn deck_order_move(&mut self, ids: Vec<String>, before: Option<String>) {
        self.showroom_order_move(ids, before, true);
    }

    /// The order-drag drop both seat lists share
    /// (convergence batch 4, 2026-12-12; deck_order_move
    /// and uni_order_move were one body over two lists):
    /// seat the dragged cards in front of `before`, or at
    /// the visible wall's end when it is None; a drop that
    /// changes nothing stays silent. `all_wall` names the
    /// merged wall's seat list and entry source; false is
    /// the restored 全部 wall's own. No deck record is
    /// touched: the lists are this client's view state.
    fn showroom_order_move(&mut self, ids: Vec<String>, before: Option<String>, all_wall: bool) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        let (order, visible): (Vec<String>, Vec<String>) = if all_wall {
            (
                self.all_zone_entries()
                    .iter()
                    .map(Self::sr_entry_sel_id)
                    .collect(),
                self.all_wall_items()
                    .iter()
                    .map(Self::sr_entry_sel_id)
                    .collect(),
            )
        } else {
            (
                self.uni_entries()
                    .iter()
                    .map(Self::sr_entry_sel_id)
                    .collect(),
                self.uni_wall_items()
                    .iter()
                    .map(Self::sr_entry_sel_id)
                    .collect(),
            )
        };
        let mut next: Vec<String> = order
            .iter()
            .filter(|id| !ids.contains(id))
            .cloned()
            .collect();
        let at = match &before {
            Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
            None => {
                // The visible wall's end in the full order:
                // just past its last remaining member.
                let mut end = next.len();
                for (idx, id) in next.iter().enumerate() {
                    if visible.contains(id) {
                        end = idx + 1;
                    }
                }
                end
            }
        };
        for (k, id) in ids.iter().enumerate() {
            next.insert(at + k, id.clone());
        }
        if next == order {
            return;
        }
        let moved = ids.len();
        // Line YS: the reorder joins the application history
        // as an external record (the seat list is
        // client-settings state), on the wall's OWN list.
        crate::page_history::PAGE_REF_HISTORY
            .lock()
            .unwrap()
            .record(crate::page_history::RefOpRecord::ShowroomSeats {
                all_wall,
                before: order,
                after: next.clone(),
            });
        if all_wall {
            self.set_all_wall_seats(next);
        } else {
            self.set_uni_seats(next);
        }
        self.msg = craft_i18n::fmt(tr("已移动 {n} 份演示"), &[("n", &moved.to_string())]);
    }

    /// Replace the restored 全部 wall's manual seat
    /// order, persisted under `uni_wall_seats`:
    /// set_all_wall_seats' discipline on the 全部 wall's
    /// own list (the setter uni_order_move runs through
    /// here, so a write can never disagree with a drop
    /// about where the order lives).
    pub(super) fn set_uni_seats(&mut self, seats: Vec<String>) {
        persist_merged_seats(&mut self.uni_seats, "uni_wall_seats", seats);
    }

    /// Perform the restored 全部 wall's order-drag drop:
    /// deck_order_move's body over the 全部 merge
    /// (uni_entries / uni_wall_items) and its own seat
    /// list — seat the dragged cards in front of
    /// `before`, or at the visible wall's end when it is
    /// None; a drop that changes nothing stays silent.
    /// No deck record is touched: the list is this
    /// client's view state (see load_uni_wall_seats).
    pub(super) fn uni_order_move(&mut self, ids: Vec<String>, before: Option<String>) {
        self.showroom_order_move(ids, before, false);
    }

    /// Apply an EXTERNAL history record's effect (line YS):
    /// showroom seat lists and filing maps are
    /// client-settings / server-column state, so the store
    /// replay cannot carry them — the App applies them here,
    /// through the very setters the forward operations used,
    /// and `page_ref_history_apply` commits the stack move
    /// only after this returns Ok. The plaza arm rides the
    /// same org-write lane the forward filing used, so an
    /// undo of a plaza filing lands exactly where the filing
    /// itself landed.
    pub(crate) fn apply_external_history(
        &mut self,
        record: &crate::page_history::RefOpRecord,
        undo: bool,
    ) -> Result<(), String> {
        use crate::page_history::{FiledChannel, RefOpRecord};
        match record {
            RefOpRecord::ShowroomSeats {
                all_wall,
                before,
                after,
            } => {
                let seats = if undo { before } else { after }.clone();
                if *all_wall {
                    self.set_all_wall_seats(seats);
                } else {
                    self.set_uni_seats(seats);
                }
                self.changed(Change::ShowroomLive);
                Ok(())
            }
            RefOpRecord::ShowroomFiled { channel, entries } => {
                for (id, before, after) in entries {
                    let target = if undo { before } else { after };
                    match channel {
                        FiledChannel::Plaza => {
                            self.set_plaza_item_folder(id, target)
                        }
                        FiledChannel::Library => {
                            self.set_library_item_folder(id, target)
                        }
                        FiledChannel::Inbox => {
                            self.set_inbox_item_folder(id, target)
                        }
                    }
                }
                self.changed(Change::ShowroomLive);
                Ok(())
            }
            RefOpRecord::ShortcutRemoved { entries } => {
                for (show, release, folder, uni_seat, all_seat) in entries {
                    let id = format!("{show}@{release}");
                    if undo {
                        let local = self
                            .local
                            .as_ref()
                            .ok_or_else(|| tr("本地库未打开").to_string())?;
                        local
                            .store
                            .lock()
                            .unwrap()
                            .add_release_shortcut(show, release)?;
                        self.set_library_item_folder(&id, folder);
                        if let Some(at) = uni_seat {
                            if !self.uni_seats.contains(&id) {
                                let mut seats = self.uni_seats.clone();
                                seats.insert((*at).min(seats.len()), id.clone());
                                self.set_uni_seats(seats);
                            }
                        }
                        if let Some(at) = all_seat {
                            if !self.all_wall_seats.contains(&id) {
                                let mut seats = self.all_wall_seats.clone();
                                seats.insert((*at).min(seats.len()), id.clone());
                                self.set_all_wall_seats(seats);
                            }
                        }
                    } else {
                        let local = self
                            .local
                            .as_ref()
                            .ok_or_else(|| tr("本地库未打开").to_string())?;
                        local
                            .store
                            .lock()
                            .unwrap()
                            .remove_release_shortcut(&id)?;
                        self.set_library_item_folder(&id, "");
                        let seats: Vec<String> = self
                            .uni_seats
                            .iter()
                            .filter(|x| *x != &id)
                            .cloned()
                            .collect();
                        self.set_uni_seats(seats);
                        let seats: Vec<String> = self
                            .all_wall_seats
                            .iter()
                            .filter(|x| *x != &id)
                            .cloned()
                            .collect();
                        self.set_all_wall_seats(seats);
                    }
                }
                self.refresh_local();
                Ok(())
            }
            _ => Err("不是界面层历史记录".to_string()),
        }
    }

    /// The #10 order drag's per-frame housekeeping (user
    /// ruling 2026-12-02): run the long-press gate of a live
    /// order press — the content wall's gate block, one wall
    /// over. An armed gate never cancels on release (the
    /// gate's own rule), so on the release frame the press
    /// still stands while the cards render: their click
    /// branches read it and stand down, and all_wall's
    /// resolve performs the drop before the press retires.
    /// Escape aborts an armed drag. No payload is set:
    /// nothing outside the wall consumes this drag.
    pub(super) fn all_order_housekeep(&mut self, ui: &mut egui::Ui) {
        // Line B: the order press stands on every zone
        // now (each card seats it with its list identity),
        // so no mode gate retires it here -- the gate, the
        // Escape abort, and the release retire below are
        // the whole discipline. The release frame keeps
        // the press for the wall's resolve; the frame
        // after clears whatever no wall resolved (a drop
        // over the sidebar tree, a zone switch mid-drag),
        // so a press can never stick.
        if gate_housekeep(ui, self.showroom.order_press.as_mut().map(|p| &mut p.gate))
            == DragSeatStep::Cancel
        {
            self.showroom.order_press = None;
        }
        if matches!(&self.showroom.order_press, Some(p) if p.gate.armed)
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.showroom.order_press = None;
        }
        if !ui.input(|i| i.pointer.primary_down() || i.pointer.any_released()) {
            self.showroom.order_press = None;
        }
    }

    /// The current display order a personal-seat list's
    /// drop reseats within (line B): the list's whole
    /// standing order, un-narrowed by the wall's search /
    /// filter anchors -- a drop under a narrowing seats
    /// in front of the visible card it names and leaves
    /// every hidden card's seat standing. The merged
    /// walls read their own order inside reorder(), so
    /// they pass none.
    pub(super) fn order_current(&self, list: &str) -> Vec<String> {
        match list {
            "favorites" => self
                .apply_personal_seats("favorites", self.library_refs.clone(), |e| {
                    s(e, "item_id")
                })
                .iter()
                .map(|e| s(e, "item_id"))
                .collect(),
            "showroom:library" => self
                .apply_personal_seats(
                    "showroom:library",
                    self.local_showroom
                        .iter()
                        .filter(|e| showroom_is_canon(e))
                        .cloned()
                        .collect(),
                    |e| s(e, "id"),
                )
                .iter()
                .map(|e| s(e, "id"))
                .collect(),
            "showroom:inbox" => self
                .apply_personal_seats("showroom:inbox", self.inbox.clone(), |item| {
                    s(item, "item_id")
                })
                .iter()
                .map(|item| s(item, "item_id"))
                .collect(),
            _ => match list.strip_prefix("showroom:groups:") {
                Some(gid) => {
                    let items = self
                        .group_spaces
                        .iter()
                        .find(|space| s(&space["group"], "id") == gid)
                        .and_then(|space| space["items"].as_array().cloned())
                        .unwrap_or_default();
                    self.apply_personal_seats(list, items, |item| s(item, "item_id"))
                        .iter()
                        .map(|item| s(item, "item_id"))
                        .collect()
                }
                None => Vec::new(),
            },
        }
    }

    /// Land an order drop through the unified reorder
    /// seat (line S8) and speak the merged walls' move
    /// line for the personal-seat lists too (the merged
    /// moves speak their own inside reorder()).
    fn order_land(&mut self, press: &DeckOrderPress, before: Option<String>) {
        let current = self.order_current(&press.list);
        let landed = self.reorder(&press.list, &current, &press.ids, before.as_deref());
        if landed && !matches!(press.list.as_str(), "showroom:org" | "showroom:all") {
            self.msg = craft_i18n::fmt(
                tr("已移动 {n} 份演示"),
                &[("n", &press.ids.len().to_string())],
            );
        }
    }

    /// Land a partitioned wall drag's drop at its
    /// (folder, before) seat (cross-group landing,
    /// 2026-12-24, the #20 / #30 caliber): the whole
    /// batch refiles into the target group first —
    /// plaza items through set_plaza_item_folder, local
    /// decks through set_library_item_folder, the very
    /// writebacks the sidebar tree drop and the move
    /// menu apply — then seats in front of `before`
    /// (None = the target group's end) through the
    /// standing seat list, whose semantics do not
    /// change: the grouping partitions the one order,
    /// so seating before a target-group card, or at the
    /// order's end for a group append, is exactly the
    /// placeholder the wall showed. Members already
    /// filed in the target group ride as silent
    /// partners whose seats still settle; a member
    /// whose assignment names a gone folder presents
    /// in the 未分类 group and a root landing clears
    /// that dangling assignment to match. A drop that
    /// changes neither folder nor seat stays silent.
    /// The filing joins the history as the folder-tree
    /// drop's own record, ahead of the seat record the
    /// org move writes, so undo walks the gesture back
    /// seat first, filing second.
    fn order_land_partitioned(
        &mut self,
        press: &DeckOrderPress,
        folder: Option<String>,
        before: Option<String>,
    ) {
        let library = match press.list.as_str() {
            "showroom:library" => true,
            "showroom:org" => false,
            _ => return,
        };
        if let Some(b) = &before {
            if press.ids.contains(b) {
                return;
            }
        }
        let scope = if library { "library" } else { "showroom" };
        let target = folder.clone().unwrap_or_default();
        let folder_name = if target.is_empty() {
            tr("未分类").to_string()
        } else {
            match self
                .folders
                .iter()
                .find(|f| s(f, "id") == target && s(f, "scope") == scope)
            {
                Some(f) => s(f, "name"),
                None => {
                    // The dangling bucket presents but
                    // never lands: a target that is no
                    // longer a folder of the scope files
                    // nothing, the folder-tree drop's
                    // honest failure.
                    self.msg = tr("移动失败：目标文件夹不存在").into();
                    return;
                }
            }
        };
        let current = self.order_current(&press.list);
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &press.ids {
            let cur = if library {
                self.library_folder_of(id)
            } else {
                self.plaza_folder_of(id)
            };
            if cur != target {
                entries.push((id.clone(), cur));
            }
        }
        for (id, _) in &entries {
            if library {
                self.set_library_item_folder(id, &target);
            } else {
                self.set_plaza_item_folder(id, &target);
            }
        }
        if !entries.is_empty() {
            crate::page_history::PAGE_REF_HISTORY
                .lock()
                .unwrap()
                .record(crate::page_history::RefOpRecord::ShowroomFiled {
                    channel: if library {
                        crate::page_history::FiledChannel::Library
                    } else {
                        crate::page_history::FiledChannel::Plaza
                    },
                    entries: entries
                        .iter()
                        .map(|(id, cur)| {
                            (id.clone(), cur.clone(), target.clone())
                        })
                        .collect(),
                });
            self.changed(if library {
                Change::Library
            } else {
                Change::ShowroomLive
            });
        }
        // Seat after the refile. The org move speaks
        // its own move line when the seat changes; a
        // filing overwrites it below, so one gesture
        // speaks once.
        let landed = if library {
            self.reorder(&press.list, &current, &press.ids, before.as_deref())
        } else {
            self.deck_order_move(press.ids.clone(), before);
            false
        };
        if !entries.is_empty() {
            let moved = entries.len();
            self.msg = if moved == 1 {
                craft_i18n::fmt(
                    tr("已把演示移入文件夹「{folder}」"),
                    &[("folder", &folder_name)],
                )
            } else {
                craft_i18n::fmt(
                    tr("已把 {n} 份演示移入文件夹「{folder}」"),
                    &[("n", &moved.to_string()), ("folder", &folder_name)],
                )
            };
        } else if landed {
            self.msg = craft_i18n::fmt(
                tr("已移动 {n} 份演示"),
                &[("n", &press.ids.len().to_string())],
            );
        }
    }

    /// Whether a sibling folder-drag press already paints
    /// the one drag ghost (the home zones arm the folder
    /// press and the order press on the same long press;
    /// the drop resolves by where the pointer stands --
    /// the sidebar tree files, the wall reseats).
    fn order_ghost_free(&self) -> bool {
        !matches!(&self.showroom.deck_press, Some(p) if p.gate.armed)
            && !matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed)
    }

    /// The flat order resolve for one list (line B): the
    /// shared flat_drag_resolve over this wall's card
    /// rects, landed through order_land. A press seated
    /// for another list never resolves here.
    pub(super) fn order_resolve_flat(
        &mut self,
        ui: &mut egui::Ui,
        list: &str,
        rects: &[(String, egui::Rect)],
    ) {
        let Some(press) = self.showroom.order_press.clone() else {
            return;
        };
        if press.list != list || !press.gate.armed {
            return;
        }
        // The placeholder seat is the drop (drag-float
        // batch): the wall already shows where the batch
        // lands, so the release lands that seat — inside
        // the wall clip only, exactly the flat resolve's
        // own boundary (a release over the sidebar files
        // through the tree or cancels, never reseats).
        // The float rides here unless a sibling folder
        // press already paints it.
        let active_key = format!("showroom-order:{list}");
        if let Some(before) = dragfloat_active_before_for(ui, &active_key, &press.ids) {
            if self.order_ghost_free() {
                self.sr_paint_drag_float(
                    ui,
                    &press.ids,
                    &press.title,
                    press.grab,
                    press.size,
                );
            }
            let inside = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                .is_some_and(|pos| ui.clip_rect().contains(pos));
            if inside && ui.input(|i| i.pointer.any_released()) {
                dragfloat_clear(ui, &active_key);
                self.order_land(&press, before);
            }
            return;
        }
        // No placeholder stood (the batch's group is not
        // on this render — a search hid it): the shared
        // flat resolve keeps its seam, ghost-free, and
        // the float stands in for the ghost.
        if self.order_ghost_free() {
            self.sr_paint_drag_float(
                ui,
                &press.ids,
                &press.title,
                press.grab,
                press.size,
            );
        }
        if let Some(before) = flat_drag_resolve(ui, &press.seat(), rects, false) {
            self.order_land(&press, before);
        }
    }

    /// Resolve this frame's cross-group placeholder
    /// seat for a partitioned wall (the org folder
    /// form, the 我的 local decks), before its groups
    /// render: (folder, seat-before id) over every
    /// group the wall presents — the wall landing
    /// crosses folders, the #20 caliber carried here
    /// 2026-12-24 — or None when no seat stands: the
    /// pointer outside the wall clip (over the sidebar,
    /// whose filing frame is the protagonist there),
    /// over a group that cannot land (a folder gone
    /// from the scope; the folder-less root is the
    /// 未分类 landing), or, with `guard_above_first`,
    /// above the first presented group where another
    /// list stands (the favorites above the local
    /// decks — a local drag over them lands nothing,
    /// never the first group's edge seat). Under a
    /// filter anchor only the presented groups stand
    /// in the geometry, so only they can land.
    ///
    /// The hit test reads the previous frame's layout
    /// geometry (stored by order_resolve_partitioned
    /// on every render, drag or not, so the arm frame
    /// already has it), never this frame's: the
    /// placeholder this seat opens shifts the very
    /// cards the pointer is judged against. The #20
    /// wall's three disciplines keep the seat from
    /// oscillating: the standing placeholder slots are
    /// a keep zone, a seat naming a dragged card
    /// normalizes to the first staying card after it,
    /// and flip hysteresis refuses a flip straight
    /// back within 16px of the crossing. The shared
    /// dragfloat seat cannot carry this — its standing
    /// seat has no folder dimension and seats only in
    /// the batch's home group — so the partitioned
    /// walls keep their own seat state in egui temp
    /// data, keyed by list, exactly as dragfloat keeps
    /// its own; nothing here outlives the drag.
    pub(super) fn order_seat_partitioned(
        &mut self,
        ui: &egui::Ui,
        list: &str,
        scope: &str,
        guard_above_first: bool,
    ) -> Option<(Option<String>, Option<String>)> {
        let mut state = sr_cross_drag_load(ui, list);
        let press = self
            .showroom
            .order_press
            .clone()
            .filter(|p| p.list == list && p.gate.armed);
        let Some(press) = press else {
            if state.target.is_some() || !state.dragged.is_empty() {
                state.target = None;
                state.flip_guard = None;
                state.dragged.clear();
                sr_cross_drag_store(ui, list, state);
            }
            return None;
        };
        if state.dragged != press.ids {
            state.dragged = press.ids.clone();
            state.target = None;
            state.flip_guard = None;
        }
        let pos = ui
            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))?;
        if !ui.clip_rect().contains(pos) {
            state.target = None;
            state.flip_guard = None;
            sr_cross_drag_store(ui, list, state);
            return None;
        }
        if let Some((guard_pos, _)) = &state.flip_guard {
            if pos.distance(*guard_pos) > 16.0 {
                state.flip_guard = None;
            }
        }
        let above_first = guard_above_first
            && state
                .geom_blocks
                .first()
                .is_some_and(|(_, block)| pos.y < block.top());
        let candidate = if above_first {
            None
        } else {
            sr_cross_candidate(
                &state.geom_cards,
                &state.geom_blocks,
                &state.geom_placeholders,
                &state.target,
                &press.ids,
                pos,
                |folder| match folder {
                    None => true,
                    Some(fid) => self
                        .folders
                        .iter()
                        .any(|f| s(f, "id") == *fid && s(f, "scope") == scope),
                },
            )
        };
        let candidate = match (&candidate, &state.target, &state.flip_guard) {
            (Some(next), Some(standing), Some((_, left)))
                if next == left && next != standing =>
            {
                Some(standing.clone())
            }
            _ => candidate,
        };
        if candidate != state.target {
            state.flip_guard = match (&state.target, &candidate) {
                (Some(left), Some(_)) => Some((pos, left.clone())),
                _ => None,
            };
            state.target = candidate.clone();
        }
        sr_cross_drag_store(ui, list, state);
        candidate
    }

    /// The partitioned walls' post-render half: store
    /// this frame's layout geometry as the next frame's
    /// seat hit test (every render, drag or not — the
    /// arm frame reads the geometry the standing wall
    /// left), paint the float unless a sibling folder
    /// press already paints it, and on release land
    /// exactly the seat the render showed
    /// (order_seat_partitioned's verdict, handed back
    /// by the caller), inside the wall clip only: a
    /// release over the sidebar files through the tree
    /// or cancels, never reseats. The blocks are made
    /// contiguous on the way in — each block's foot
    /// extends to the next group's head — so the
    /// spacing between groups is the upper group's
    /// append seat, never a dead gap the seam target
    /// would read as the last group's.
    pub(super) fn order_resolve_partitioned(
        &mut self,
        ui: &egui::Ui,
        list: &str,
        cards: Vec<(String, Option<String>, egui::Rect)>,
        mut blocks: Vec<(Option<String>, egui::Rect)>,
        placeholders: Vec<egui::Rect>,
        seat: Option<(Option<String>, Option<String>)>,
    ) {
        for at in 0..blocks.len().saturating_sub(1) {
            let next_top = blocks[at + 1].1.top();
            if blocks[at].1.bottom() < next_top {
                blocks[at].1.max.y = next_top;
            }
        }
        let mut state = sr_cross_drag_load(ui, list);
        state.geom_cards = cards;
        state.geom_blocks = blocks;
        state.geom_placeholders = placeholders;
        sr_cross_drag_store(ui, list, state);
        let Some(press) = self
            .showroom
            .order_press
            .clone()
            .filter(|p| p.list == list && p.gate.armed)
        else {
            return;
        };
        if self.order_ghost_free() {
            self.sr_paint_drag_float(
                ui,
                &press.ids,
                &press.title,
                press.grab,
                press.size,
            );
        }
        if ui.input(|i| i.pointer.any_released()) {
            let inside = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                .is_some_and(|pos| ui.clip_rect().contains(pos));
            // The gesture ends here either way: a seat
            // left standing would seed the next drag of
            // the same batch.
            let mut state = sr_cross_drag_load(ui, list);
            state.target = None;
            state.flip_guard = None;
            state.dragged.clear();
            sr_cross_drag_store(ui, list, state);
            if inside {
                if let Some((folder, before)) = seat {
                    self.order_land_partitioned(&press, folder, before);
                }
            }
        }
    }

    /// The #10 order drag's drop resolution, run at the end
    /// of all_wall with this frame's card geometry — the
    /// content wall's card_drag_resolve in the merged wall's
    /// flatter shape: one list, no folder groups, no merge
    /// target. While the drag is armed it paints the seam
    /// (the shared painters in drag.rs) and the ghost; on
    /// release it performs the drop through deck_order_move.
    pub(super) fn all_order_resolve(&mut self, ui: &mut egui::Ui) {
        // The merged walls' resolve (line B shape): the
        // press names its list (showroom:org /
        // showroom:all), the geometry is the merged
        // render's order_rects, the landing is the shared
        // order_land -- one resolve for every zone.
        let Some(list) = self
            .showroom
            .order_press
            .as_ref()
            .map(|p| p.list.clone())
        else {
            return;
        };
        let rects = self.showroom.order_rects.clone();
        self.order_resolve_flat(ui, &list, &rects);
    }

    /// The plaza sidebar's folders ("showroom" scope) in tree
    /// order, as (id, name, depth) — the move menu's targets.
    pub(super) fn plaza_folder_options(&self) -> Vec<(String, String, usize)> {
        let mut folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        let ordered = crate::index_controls::folder_walk_order(&folders);
        ordered
            .iter()
            .map(|f| (s(f, "id"), s(f, "name"), crate::index_controls::folder_depth_of(&folders, f)))
            .collect()
    }

    /// The plaza wall's items bucketed by their folder: the
    /// unassigned group first (the sidebar tree's 未分类
    /// seat — user ruling 2026-12-12), then the folders in
    /// sidebar tree order. Every
    /// folder this client knows heads a group — empty ones
    /// included (user ruling 2026-12-05, the #30 caliber:
    /// empty folders show their group header; the old
    /// drop-empties rationale above is superseded). Under a
    /// filter anchor the groups narrow to the anchor's
    /// subtree, the same set the items narrow by. Each
    /// group carries the folder's ancestor-chain label,
    /// its note and its tree depth for the shared group
    /// header. The
    /// folder set is this client's own table: folders the
    /// server has not synced here cannot head a group.
    pub(super) fn plaza_folder_groups(
        &self,
        items: &[Value],
    ) -> Vec<(String, String, String, usize, Vec<Value>)> {
        // Read the folder off the item itself rather than through
        // `plaza_folder_of`, which would re-scan the whole live list per
        // item — the same answer, one pass instead of a quadratic one.
        let folder_of = |it: &Value| -> String {
            let server = s(it, "folder_id");
            if !server.is_empty() {
                return server;
            }
            self.plaza_item_folders
                .get(&s(it, "id"))
                .cloned()
                .unwrap_or_default()
        };
        let anchor_set = self
            .showroom
            .folder_anchor
            .as_ref()
            .map(|a| self.folder_subtree_set("showroom", a));
        // The heads: every admitted folder in tree order,
        // labelled by its ancestor chain (user ruling
        // 2026-12-05: the hierarchy reads in the header
        // text itself — the drawing is flat at every
        // depth), named through this face's own name
        // resolution.
        let mut heads: Vec<crate::index_controls::FolderSection> = Vec::new();
        for (fid, raw_name, depth) in self.plaza_folder_options() {
            if let Some(set) = &anchor_set {
                if !set.contains(&fid) {
                    continue;
                }
            }
            let (name, note) = match self.folders.iter().find(|f| s(f, "id") == fid) {
                Some(f) => {
                    let mut names = vec![self.obj_name(f, "name", None)];
                    let mut parent = s(f, "parent_id");
                    for _ in 0..self.folders.len() {
                        if parent.is_empty() {
                            break;
                        }
                        let Some(next) = self.folders.iter().find(|x| s(x, "id") == parent) else {
                            break;
                        };
                        names.push(self.obj_name(next, "name", None));
                        parent = s(next, "parent_id");
                    }
                    names.reverse();
                    (names.join("/"), s(f, "note"))
                }
                None => (raw_name, String::new()),
            };
            heads.push(crate::index_controls::FolderSection {
                key: fid,
                label: name,
                note: Some(note),
                depth,
                rows: Vec::new(),
            });
        }
        // Items whose folder heads no section (gone, or
        // outside the anchor) fall back to the folder-less
        // lead group rather than disappear from the wall.
        crate::index_controls::folder_sections(
            items,
            heads,
            &crate::index_controls::FolderSectionSpec {
                root_key: "",
                root_label: tr("未分类"),
                admit_empty: true,
                admit_root: true,
                dangling: crate::index_controls::DanglingFolders::MergeRoot,
            },
            folder_of,
            |_| (String::new(), None, 0),
            |_| {},
        )
        .into_iter()
        .map(|sec| {
            (
                sec.key,
                sec.label,
                sec.note.unwrap_or_default(),
                sec.depth,
                sec.rows,
            )
        })
        .collect()
    }

    /// Folder-delete bookkeeping for plaza assignments, run on
    /// the delete drain BEFORE the refresh reloads the folder
    /// list (the deleted record is still readable here). Mirrors
    /// the core's own semantics: "lift" promotes the deleted
    /// folder's items to its parent (subfolder items keep their
    /// folders — the subfolders themselves are promoted, not
    /// deleted); "trash" removes the whole subtree, so items
    /// homed anywhere inside it become unassigned.
    pub(super) fn apply_plaza_folder_delete(&mut self, id: &str, mode: &str) {
        if self.plaza_item_folders.is_empty() {
            return;
        }
        let showroom_folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        let parent = showroom_folders
            .iter()
            .find(|f| s(f, "id") == id)
            .map(|f| s(f, "parent_id"))
            .unwrap_or_default();
        // subtree of `id` within the showroom scope (id included)
        let mut subtree: Vec<String> = vec![id.to_string()];
        let mut grew = true;
        while grew {
            grew = false;
            for f in &showroom_folders {
                let fid = s(f, "id");
                if !subtree.contains(&fid) && subtree.contains(&s(f, "parent_id")) {
                    subtree.push(fid);
                    grew = true;
                }
            }
        }
        let mut changed = false;
        if mode == "trash" {
            let before = self.plaza_item_folders.len();
            self.plaza_item_folders
                .retain(|_, fid| !subtree.contains(fid));
            changed = self.plaza_item_folders.len() != before;
        } else {
            for fid in self.plaza_item_folders.values_mut() {
                if *fid == id {
                    *fid = parent.clone();
                    changed = true;
                }
            }
            // A root folder's parent is "": promoted items
            // become unassigned (the empty value is not a home).
            if parent.is_empty() {
                let before = self.plaza_item_folders.len();
                self.plaza_item_folders.retain(|_, fid| !fid.is_empty());
                changed = changed || self.plaza_item_folders.len() != before;
            }
        }
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// The inbox drag's per-frame housekeeping (move-to-folder,
    /// user ruling 2026-12-02): run the long-press gate of a
    /// live inbox press, set / keep warm the InboxFolderDrag
    /// payload once armed, paint the ghost, and retire the
    /// press when the gesture ends without the folder tree
    /// consuming it — a release anywhere else is a cancel:
    /// inbox cards have no in-wall drop semantics. The folder
    /// tree renders before the wall and consumes sidebar
    /// drops itself, retiring the press there, so a release
    /// over a folder row never reaches this code with a live
    /// press. Mirrors the deck drag's housekeeping
    /// (App::deck_drag_housekeep), one payload over.
    pub(super) fn inbox_drag_housekeep(&mut self, ui: &mut egui::Ui) {
        // The deck housekeeping's discipline on the inbox
        // press (drag-float batch): gate, payload
        // keep-warm, the card itself floating inside the
        // wall clip, Escape mirror, release retire.
        if gate_housekeep(
            ui,
            self.showroom.inbox_press.as_mut().map(|p| &mut p.gate),
        ) == DragSeatStep::Cancel
        {
            self.showroom.inbox_press = None;
        }
        if let Some(press) = self.showroom.inbox_press.clone() {
            if press.gate.armed {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    InboxFolderDrag {
                        ids: press.ids.clone(),
                    },
                );
            }
        }
        if matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<InboxFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.showroom.inbox_press = None;
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.showroom.inbox_press = None;
        }
    }

    /// An inbox share's folder assignment (the inbox tree's
    /// filing): the client-side inbox assignment map, "" when
    /// unfiled. A share record homes in no folder model — no
    /// column, and core's folder backfill carries only
    /// indexes and content blocks — so the inbox filing is a
    /// client-side mapping in exactly the library decks'
    /// assignment shape, keyed by item_id (the wall's own
    /// identity space).
    pub(super) fn inbox_folder_of(&self, item_id: &str) -> String {
        self.inbox_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) an inbox
    /// share's folder assignment, persisted with the client
    /// settings like the library map.
    pub(super) fn set_inbox_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        let changed = if folder_id.is_empty() {
            self.inbox_item_folders.remove(item_id).is_some()
        } else {
            self.inbox_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "inbox_item_folders": self.inbox_item_folders.clone(),
            }));
        }
    }

    /// Landing of an inbox drag on a folder row (move-to-folder,
    /// user ruling 2026-12-02), consumed by the inbox scope's
    /// folder tree: file every dragged share into the target
    /// folder through the inbox assignment map. The filing is
    /// a move: each share leaves its previous folder for the
    /// target. Shares already filed there stay silent
    /// partners; when nothing actually moves the drop says
    /// nothing, exactly like a same-folder deck drop. A
    /// target that is no longer a folder of the inbox scope
    /// fails honestly and files nothing.
    pub(super) fn inbox_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == "inbox")
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = self.inbox_folder_of(id);
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        for (id, _) in &entries {
            self.set_inbox_item_folder(id, &folder_id);
        }
        // Line YS: the filing joins the application history
        // as an external record, as in deck_folder_drop.
        crate::page_history::PAGE_REF_HISTORY
            .lock()
            .unwrap()
            .record(crate::page_history::RefOpRecord::ShowroomFiled {
                channel: crate::page_history::FiledChannel::Inbox,
                entries: entries
                    .iter()
                    .map(|(id, cur)| (id.clone(), cur.clone(), folder_id.clone()))
                    .collect(),
            });
        let moved = entries.len();
        let name = s(&folder, "name");
        self.changed(Change::Inbox);
        self.msg = if moved == 1 {
            craft_i18n::fmt(tr("已把演示移入文件夹「{folder}」"), &[("folder", &name)])
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份演示移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }

    /// Ctrl+V landing on an open deck's page wall (paste
    /// phase 2, plan §3 #211): the fragment's pages join
    /// the deck's WORKING order at the shared paste seat
    /// (old-tail T1: the located insertion seam first —
    /// the lit seam line is the landing — then the
    /// activated card, then after the selected page, the
    /// end when nothing is selected; the internal
    /// payloads land through the very same seat) — the
    /// same working order the drag seam rearranges, saved
    /// through the same 另存为我的演示 channel, so the
    /// pinned deck itself is never written. (The legacy
    /// deck's own channel — each pasted page first becoming
    /// its own legacy block — retired with the legacy
    /// clipboard domain, line R4; see the body.)
    pub(super) fn paste_into_deck_wall(&mut self, bytes: &[u8]) {
        // The switched language view is read-only (the
        // internal paste's gate, old-tail T1): its working
        // order addresses the switched sequence, never a
        // landing.
        if matches!(
            self.showroom.stack.top(),
            SrFrame::Deck(st) if st.view_lang.is_some()
        ) {
            self.say("粘贴失败：切换语言视图只读，回到原语言再粘贴");
            return;
        }
        let Some((seat, item)) = (|| {
            let SrFrame::Deck(st) = self.showroom.stack.top() else {
                return None;
            };
            let display = deck_display_pages(st);
            let ids: Vec<String> = display
                .iter()
                .map(|pg| format!("{}:{}", pg.version_id, pg.slot))
                .collect();
            let seat = crate::page_ref_state::deck_paste_seat(
                &ids,
                self.page_ref.target.current(),
                &crate::page_ref_state::ListId::deck(&s(&st.item, "id")),
                st.selected_page,
            );
            Some((seat, st.item.clone()))
        })() else {
            return;
        };
        // The fragment's pages land as canonical content
        // and join the working order as canonical page
        // references. A legacy deck's content is not held
        // canonically, so the landing fails honestly there
        // — the legacy per-page block publish retired with
        // the old format.
        self.paste_into_canon_deck_wall(bytes, seat, &item);
    }

    /// Ctrl+V landing on a CANON-anchored deck's page wall
    /// (line SR1-d): the fragment's pages land in the local
    /// library as canonical shared entities + references in
    /// a fresh module formal version (the fingerprint kernel
    /// reuses
    /// every page the library already holds), and join the
    /// deck's working order at the seat as (canonical
    /// version, group slot) addresses — the same working
    /// order the drag seam rearranges, saved through the
    /// canonical save-as (`save_canonical_reordered_copy`),
    /// so the pinned deck itself is never written. The
    /// landing is atomic (the kernel's commit discipline):
    /// a fragment that cannot land lands nothing, where the
    /// legacy channel counted per-page failures.
    pub(super) fn paste_into_canon_deck_wall(
        &mut self,
        bytes: &[u8],
        seat: usize,
        item: &Value,
    ) {
        let Some(local) = self.local.clone() else {
            self.say("粘贴失败：本地库不可用");
            return;
        };
        // Duplicate guard: the whole segment already sits
        // in the deck's presented order, in order —
        // inserting it again would double it in silence.
        // Compared by fingerprint (the canonical entity
        // currency), through the local library's read of the
        // deck's own anchor; a deck whose content this
        // library does not hold gives the guard no opinion
        // and the paste proceeds (the legacy guard's
        // best-effort rule). Checked before anything lands,
        // so a refused paste leaves nothing behind.
        if let Some(frag) = fragment_page_fps(bytes) {
            if frag.len() >= 2 {
                if let Some(target) = local.canon_deck_page_fingerprints(item) {
                    if seq_has_run(&target, &frag) {
                        self.msg = format!(
                            "这 {} 页已在该演示中（同序），未重复插入",
                            frag.len()
                        );
                        return;
                    }
                }
            }
        }
        // The landing language: the fragment store that
        // carried copy provenance (clip_source_page_langs)
        // retired with the legacy clipboard domain (line
        // R4), so external fragments land unattributed and
        // the landing keeps its standing default.
        match local.land_paste_fragment("剪贴板页面", bytes, None) {
            Ok(landing) => {
                let n = landing.pages.len();
                if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                    let mut order = deck_display_pages(st);
                    let at = seat.min(order.len());
                    for (k, page) in landing.pages.iter().enumerate() {
                        order.insert(
                            at + k,
                            ShowroomPage {
                                version_id: landing.version_id.clone(),
                                slot: page.position as usize,
                                note: String::new(),
                                lang: String::new(),
                            },
                        );
                    }
                    st.reorder = Some(order);
                    st.selected_page = Some(at + n - 1);
                    // A fresh change retires the previous
                    // save's note (the legacy insert's
                    // discipline).
                    st.saved_copy = None;
                }
                self.say(format!(
                    "已插入 {n} 页到工作序；点「另存为我的演示」生成新稿，原稿不变"
                ));
            }
            Err(e) => self.say(format!("粘贴失败：{e}")),
        }
    }

    /// Ctrl+V landing on the 我的 wall — and, by the plan's
    /// §3 ruling, on the 全部 wall too (paste phase 2 item
    /// 2, user ruling 2026-12-01): a paste on a deck wall
    /// has no sequence to land in, so the fragment BECOMES
    /// a new local deck — pages to blocks, blocks to a
    /// locked page sequence, the sequence into the local
    /// library through the same composition
    /// save_reordered_copy saves through. On the 全部 wall
    /// the product still lands in 我的 (that wall mixes
    /// every zone's sources; a deck created there would
    /// have no clear home), and the completion line names
    /// the destination either way — the 明示 the plan asks
    /// for. On the 我的 wall the view scrolls to the
    /// 本地演示 group, so the new deck is on screen when
    /// the paste lands.
    pub(super) fn paste_create_local_deck(&mut self, bytes: &[u8], from_all: bool) {
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法新建本地演示".into();
            return;
        };
        // Whole-sequence duplicate guard (phase 2 item 3,
        // canonical half — line SR1-d): a fragment whose
        // page sequence exactly matches an existing
        // canonical index's must not silently become a
        // second deck of the same pages. (The legacy half of
        // the guard — seq_fp_duplicate_name over the old
        // model's indexes — retired with the legacy
        // clipboard domain, line R4; the landing language
        // that fed this query came from the same store, so
        // the query now runs unattributed.)
        if let Some(name) =
            local.paste_duplicate_index_name(bytes, None)
        {
            self.msg = format!("同样的页序已存在索引「{name}」，未重复新建");
            return;
        }
        // The name once took the fragment store's source
        // label (「{source} 剪贴板演示」); that store retired
        // with the legacy clipboard domain (line R4), so the
        // deck is always 「剪贴板演示」 now.
        let name = "剪贴板演示".to_string();
        // The canonical landing (line SR1-d): the fragment's
        // pages become shared entities + references in a
        // fresh module formal version — fingerprint-identical
        // pages
        // reuse the entities the library already holds —
        // stood up as a local deck over a canonical index.
        // The legacy per-page block publish this replaces
        // minted one old unit per page; nothing on this path
        // writes legacy rows any more. The landing is
        // atomic, so there is no per-page failure tail to
        // report: a fragment either becomes a deck whole or
        // leaves nothing behind.
        let landing =
            match local.land_paste_fragment(&name, bytes, None) {
                Ok(landing) => landing,
                Err(e) => {
                    self.say(format!("粘贴失败：{e}"));
                    return;
                }
            };
        match local.save_pasted_local_deck(&name, &landing) {
            Ok(_) => {
                if !from_all {
                    // Land on the folder-less 未分类
                    // section, where the unfiled new deck
                    // stands (the wall always shows every
                    // section now; the one-shot scroll
                    // replaces the retired single-section
                    // switch).
                    self.showroom.library_scroll = Some(Some(String::new()));
                }
                self.refresh_local();
                self.say(format!(
                    "已新建本地演示「{name}」（{} 页），在演示厅「我的」· 本地演示",
                    landing.pages.len()
                ));
            }
            Err(e) => self.msg = format!("新建本地演示失败：{e}"),
        }
    }
}

/// The ordered per-page fingerprints of a fragment: split
/// into single-page packages first, then fingerprint each
/// one. The fingerprint deliberately ignores part names
/// (assembly renames them), so a page's fingerprint is the
/// same read from the fragment or from a stored version.
/// None when the fragment cannot be read at all — callers
/// treat that as "no opinion", never as a match. (Moved
/// here from the retired legacy clipboard domain's plan.rs,
/// phase 6 line R4: the canonical deck-wall duplicate guard
/// above is its one remaining consumer.)
fn fragment_page_fps(bytes: &[u8]) -> Option<Vec<String>> {
    let pkg = qimu_core::pptx::Package::load(bytes).ok()?;
    let singles = qimu_core::pptx::split(&pkg).ok()?;
    let mut fps = Vec::with_capacity(singles.len());
    for one in &singles {
        let slides = qimu_core::pptx::slides(one).ok()?;
        let first = slides.first()?;
        fps.push(qimu_core::pptx::page_fingerprint(one, &first.part));
    }
    Some(fps)
}

/// Whether `frag` already occurs in `target` as one
/// contiguous run, in order (paste phase 2's duplicate
/// guard): a whole pasted segment that is already there
/// must not be inserted a second time in silence.
/// Fragments of fewer than two pages never match — a
/// single page is a reference, and one page legitimately
/// occurs at several places of a sequence; that is the
/// entity model's normal shape, not a duplicate segment.
/// (Moved here with fragment_page_fps, line R4.)
fn seq_has_run(target: &[String], frag: &[String]) -> bool {
    if frag.len() < 2 || target.len() < frag.len() {
        return false;
    }
    target.windows(frag.len()).any(|w| w == frag)
}

/// The cover a local showroom row's own payload presents:
/// its first canonical entry's resolved version, plus
/// whether that presentation fell back at `pref` (wall
/// language-follow, user ruling 2026-12-04) — the entry's
/// reported language against the preference. None when
/// the payload carries no canonical entry (a legacy row
/// resolves no cover; the legacy resolved-entries cover
/// is retired with the old format).
pub(super) fn local_row_cover(e: &Value, pref: &str) -> Option<(String, bool)> {
    let first = e["canon_entries"].as_array().and_then(|a| a.first())?;
    let vid = s(first, "version_id");
    if vid.is_empty() {
        return None;
    }
    let fell_back = language_falls_back(&s(first, "language"), pref);
    Some((vid, fell_back))
}

#[cfg(test)]
mod canon_cover_tests {
    use super::*;

    #[test]
    fn local_row_cover_reads_canon_entries() {
        let item = json!({
            "id": "shr-1",
            "canon_index_id": "midx-1",
            "canon_commit_id": "mc-1",
            "canon_entries": [
                {"version_id": "mv-1", "language": "en", "policy_json": "{}", "entry_json": "{}"}
            ]
        });
        // The cover version is the first canonical entry's
        // resolved version; presented in en, a zh preference
        // marks the fallback, an en one does not.
        let (vid, fell_back) = local_row_cover(&item, "zh").unwrap();
        assert_eq!(vid, "mv-1");
        assert!(fell_back);
        let (_, fell_back_en) = local_row_cover(&item, "en").unwrap();
        assert!(!fell_back_en);
        // A legacy row without entries resolves no cover here.
        assert!(local_row_cover(&json!({"id": "shr-2"}), "zh").is_none());
    }
}
