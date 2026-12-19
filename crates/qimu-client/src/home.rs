//! 首页域：首页与最近使用、首页动作与模板新建。

use super::*;


/// Home is a launcher: its stack holds only the root frame today
/// (actions navigate to other pages rather than drilling in), but
/// it follows the same stack discipline so recent-item detail can
/// drill in later without a second mechanism.
pub(super) enum HomeFrame {
    Root,
}

/// Byte count for the de-duplication card: exact bytes
/// under 1 KB, one decimal above — the saved figure is a
/// real sum, shown rounded only in its unit.
fn fmt_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}





impl App {
    pub(super) fn home_nav_body(&mut self, ui: &mut egui::Ui) {
        for page in [Page::Showroom, Page::Products, Page::Index, Page::Content] {
            // No 产品 entry while the local product feature
            // is off (settings ruling 2026-11-30): the same
            // products_enabled gate the toolbar tab and the
            // View menu already read, in their shape — hidden,
            // not greyed — and navigate_to would land Home
            // anyway. Its seat follows the toolbar's tab
            // order: after 演示厅, before 索引页.
            if page == Page::Products && !super::settings_ui::products_enabled() {
                continue;
            }
            let image = page.icon().image(16.0, palette_color(ICON_TINT));
            let button = egui::Button::image_and_text(image, tr(page.label()))
                .fill(palette_color(HOVER_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)));
            if ui.add_sized([ui.available_width(), 34.0], button).clicked() {
                self.navigate_to(page);
            }
        }
    }

    pub(super) fn page_home(&mut self, ui: &mut egui::Ui) {
        self.home_sample_ui(ui);
        let viewport_width = ui.ctx().viewport_rect().width();
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 40,
                right: 40,
                top: 52,
                bottom: 18,
            })
            .show(ui, |ui| {
                // Wall width measured outside the scroll area
                // (the #30 wrap discipline, 2026-12-11): inside,
                // available_width can ratchet wider than the
                // screen and the grid stops wrapping; the count
                // reads this width and the content is pinned to it.
                let wall_w = ui.available_width().max(1.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.set_max_width(wall_w);
                    ui.label(egui::RichText::new(tr("欢迎使用启幕")).size(30.0).strong());
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · 版本 {}",
                            tr("PPT 内容管理与索引系统"),
                            env!("CARGO_PKG_VERSION")
                        ))
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    ui.add_space(20.0);
                    // 身份与工作区呈现（身份模型 2026-12-20）：
                    // 当前身份明示；销售/内容维护是本地身份
                    // 下的呈现简化，管理员档即管理员身份的
                    // 显式切换（非管理员无此座位）。档位不
                    // 决定入口显隐——本地库操作恒显、管理
                    // 入口只随身份（role_visibility 单源）；
                    // 工具栏/底栏/侧栏全集不动。搜索框与
                    // 工具栏同一个，不新造搜索。
                    let tier = self.workspace_tier();
                    self.workspace_switcher_ui(ui, tier);
                    ui.add_space(12.0);
                    self.home_search_ui(ui);
                    ui.add_space(20.0);
                    let mut action = None;
                    let columns = if viewport_width <= 1000.0 { 2 } else { 4 };
                    let width = if viewport_width > 1200.0 {
                        ui.available_width().min(980.0)
                    } else {
                        ui.available_width()
                    };
                    let card_width = ((width + 12.0) / columns as f32 - 12.0).floor();
                    // 销售六项三档全显；内容维护/管理员在此
                    // 之上保留既有动作（示例/导入）。组装演示
                    // 即既有新建索引
                    // 动作（act_new_index），不新造组装面。
                    let unread = self.workspace_controls.unread;
                    let updates_label = if unread > 0 {
                        format!("{} · {unread}", tr("我的资料更新提醒"))
                    } else {
                        tr("我的资料更新提醒").to_string()
                    };
                    let mut actions: Vec<(&str, String, ChromeIcon)> = Vec::new();
                    if super::settings_ui::products_enabled() {
                        actions.push((
                            "products",
                            tr("产品中心").to_string(),
                            ChromeIcon::Product,
                        ));
                    }
                    actions.push((
                        "showroom",
                        tr("演示大厅").to_string(),
                        ChromeIcon::Showroom,
                    ));
                    actions.push((
                        "assemble",
                        tr("组装演示").to_string(),
                        ChromeIcon::NewIndex,
                    ));
                    actions.push((
                        "favorites",
                        tr("我的收藏").to_string(),
                        ChromeIcon::Star,
                    ));
                    actions.push((
                        "recent",
                        tr("最近使用").to_string(),
                        ChromeIcon::History,
                    ));
                    actions.push(("updates", updates_label, ChromeIcon::Bell));
                    if tier >= crate::role_workspace::WorkspaceTier::Content {
                        actions.push((
                            "sample",
                            tr("打开示例项目").to_string(),
                            ChromeIcon::Showroom,
                        ));
                        actions.push((
                            "import",
                            tr("导入素材…").to_string(),
                            ChromeIcon::Import,
                        ));
                    }
                    // 入口显隐不在首页判读：本地库操作恒显、
                    // 管理入口只随管理员身份，单源在
                    // role_visibility。
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    for row in actions.chunks(columns) {
                        ui.horizontal(|ui| {
                            for (key, label, icon) in row {
                                if self.home_action_card(ui, card_width, *icon, label) {
                                    action = Some(*key);
                                }
                            }
                        });
                    }
                    self.run_home_action(action);
                    ui.add_space(28.0);
                    self.home_smart_ui(ui);
                    ui.add_space(40.0);
                    self.home_update_stats_ui(ui, columns, card_width);
                    ui.add_space(40.0);
                    self.home_recent_ui(ui);
                });
            });
    }

    /// 生效工作区档：管理员身份恒管理员档；本地身份下
    /// 手动存档（client-settings `role_workspace`）优先
    /// 并夹回内容维护，无存档按账号推导。身份判读单源
    /// 在 role_visibility，纯档位判定在 role_workspace。
    pub(super) fn workspace_tier(&self) -> crate::role_workspace::WorkspaceTier {
        let manual = client_settings()["role_workspace"]
            .as_str()
            .and_then(crate::role_workspace::WorkspaceTier::from_str);
        crate::role_workspace::effective_tier(
            self.user.is_some(),
            &self.role(),
            manual,
            self.in_admin_identity(),
        )
    }

    /// 身份明示 + 工作区切换器：当前身份恒明示（本地
    /// 身份 / 管理员身份·层级）；销售/内容维护是本地
    /// 身份呈现，人人可切；管理员座位只对管理员账号
    /// 渲染（非管理员无此入口，不是置灰），点它即显式
    /// 切入管理员身份，点销售/内容维护即切回本地身份
    /// ——档位与身份是同一个切换动作，不再两套判读。
    /// 首页动作卡豁免六能力，切换器同理只是身份/呈现
    /// 开关。
    pub(super) fn workspace_switcher_ui(
        &mut self,
        ui: &mut egui::Ui,
        tier: crate::role_workspace::WorkspaceTier,
    ) {
        use crate::role_workspace::WorkspaceTier;
        let identity = self.identity();
        let can_switch = self.can_switch_identity();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{}：{}",
                    tr("当前身份"),
                    tr(identity.label(&self.role()))
                ))
                .size(12.5)
                .strong()
                .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(tr("工作区"))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
            );
            for candidate in WorkspaceTier::ALL {
                // 管理员档即管理员身份座位：非管理员不
                // 渲染，界面无此入口。
                if candidate == WorkspaceTier::Admin && !can_switch {
                    continue;
                }
                let resp =
                    ui.selectable_label(candidate == tier, tr(candidate.label()));
                let resp = if candidate == WorkspaceTier::Admin {
                    resp.on_hover_text(tr(
                        "切入管理员身份，管理对应层级及以下组织内容",
                    ))
                } else if identity.is_admin() {
                    resp.on_hover_text(tr("切回本地身份"))
                } else {
                    resp
                };
                if resp.clicked() && candidate != tier {
                    // 同一个显式动作写两处存档：身份
                    // （显隐单源）与呈现档位。
                    self.set_identity(candidate == WorkspaceTier::Admin);
                    save_client_settings(json!({
                        "role_workspace": candidate.as_str()
                    }));
                }
            }
        });
    }

    /// 销售首页搜索框：与工具栏搜索同一状态、同一执行
    /// （run_workspace_search），回车进既有搜索结果面。
    pub(super) fn home_search_ui(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width().min(560.0);
        let response = ui.add_sized(
            [width, 34.0],
            egui::TextEdit::singleline(&mut self.workspace_controls.search_text)
                .desired_width(width)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(tr("搜索模块、索引、页面…")),
        );
        if (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
        {
            self.run_workspace_search();
        }
    }

    pub(super) fn run_home_action(&mut self, action: Option<&str>) {
        match action {
            // 组装演示 = 既有新建索引动作；侧栏「新建索引」
            // 仍走同一 key，入口与动作都不新造。
            Some("new") | Some("assemble") => self.act_new_index(),
            Some("sample") => self.open_sample_project(),
            Some("import") => {
                self.page = Page::Content;
                self.act_import_ppt();
            }
            // 销售六项：全部跳既有面。产品中心/演示大厅走
            // navigate_to（产品功能关闭时其既有收口落主页，
            // 卡片本身也已按 products_enabled 隐藏）。
            Some("products") => self.navigate_to(Page::Products),
            Some("showroom") => self.navigate_to(Page::Showroom),
            // 我的收藏 = 演示厅「我的」库区（收藏组所在面）。
            Some("favorites") => {
                self.showroom.zone = "library".to_string();
                self.navigate_to(Page::Showroom);
            }
            // 最近使用就在本页下方：清掉其过滤词，整表呈现。
            Some("recent") => self.home_recent_query.clear(),
            // 我的资料更新提醒 = 消息中心（未读数同源）。
            Some("updates") => self.navigate_to(Page::Messages),
            _ => {}
        }
    }

    /// 更新效果 (line C, 我方新增): five real counts over
    /// the local library — pages updated this month,
    /// showrooms / products auto-updated this month by a
    /// new effective-latest formal version, stale
    /// fixed-pin pages, and content-package de-duplication
    /// with the space it saved. Built only from the shared
    /// card family (`card_frame` + `mini_title_text` +
    /// `dashed_rule`), in the action cards' grid. A
    /// library with no data shows 0, never a placeholder
    /// figure; the auto-update counts name the day their
    /// event ledger started recording, since landings
    /// before it left no trace to count.
    pub(super) fn home_update_stats_ui(
        &mut self,
        ui: &mut egui::Ui,
        columns: usize,
        card_width: f32,
    ) {
        let now = client_now_ms();
        if self.home_update_stats.is_none()
            || now - self.home_update_stats_at_ms >= 30_000
        {
            self.home_update_stats_at_ms = now;
            if let Ok(v) = self.call_work("GET", "/v1/update-effect-stats", None) {
                self.home_update_stats = v.get("stats").cloned();
            }
        }
        let stats = self.home_update_stats.clone().unwrap_or_default();
        let count = |key: &str| i(&stats, key).max(0);
        ui.label(mini_title_text(tr("更新效果")));
        ui.add_space(4.0);
        let since = stats
            .get("events_since_ms")
            .and_then(Value::as_i64)
            .map(|ms| {
                format!(
                    "{} {} {}",
                    tr("本地库真实计数；自动更新自"),
                    fmt_time(ms).split(' ').next().unwrap_or_default(),
                    tr("起记录，此前无数据按 0 计")
                )
            })
            .unwrap_or_else(|| {
                tr("本地库真实计数；自动更新尚无记录，按 0 计").to_string()
            });
        ui.label(
            egui::RichText::new(since)
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(12.0);
        let saved = count("dedup_saved_bytes");
        let cards: [(String, String, String); 5] = [
            (
                tr("本月更新页").to_string(),
                count("pages_updated_this_month").to_string(),
                tr("正式版引用的页").to_string(),
            ),
            (
                tr("本月自动更新演示").to_string(),
                count("auto_updated_showrooms_this_month").to_string(),
                tr("跟随最新被新版带动").to_string(),
            ),
            (
                tr("本月自动更新产品").to_string(),
                count("auto_updated_products_this_month").to_string(),
                tr("跟随最新被新版带动").to_string(),
            ),
            (
                tr("过期页").to_string(),
                count("stale_pages").to_string(),
                tr("索引钉住旧正式版的页").to_string(),
            ),
            (
                tr("去重文件").to_string(),
                count("dedup_files").to_string(),
                format!("{} {}", tr("节约"), fmt_bytes(saved)),
            ),
        ];
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
        for row in cards.chunks(columns.max(1)) {
            ui.horizontal(|ui| {
                for (label, value, note) in row {
                    ui.allocate_ui_with_layout(
                        egui::vec2(card_width, 92.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            card_frame().show(ui, |ui| {
                                ui.set_min_width(card_width - 24.0);
                                ui.label(
                                    egui::RichText::new(label)
                                        .size(12.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                ui.label(
                                    egui::RichText::new(value)
                                        .size(24.0)
                                        .strong()
                                        .color(palette_color(TEXT_MAIN)),
                                );
                                dashed_rule(ui);
                                ui.label(
                                    egui::RichText::new(note)
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            });
                        },
                    );
                }
            });
        }
    }

    pub(super) fn home_recent_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(mini_title_text(tr("最近使用")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.home_recent_query)
                        .hint_text(tr("搜索最近文件"))
                        .desired_width(170.0)
                        .margin(egui::vec2(9.0, 6.0)),
                );
            });
        });
        ui.spacing_mut().item_spacing.y = 0.0;
        home_recent_row(
            ui,
            [tr("名称"), tr("打开时间"), tr("大小"), tr("类型")],
            false,
        );

        let query = self.home_recent_query.trim().to_lowercase();
        let mut open = None;
        let mut found = false;
        for r in recent_items() {
            let kind = match s(&r, "kind").as_str() {
                "index" => tr("索引"),
                "unit" => tr("模块"),
                "showroom" => tr("演示稿"),
                _ => "",
            };
            let title = s(&r, "title");
            let version = s(&r, "ver");
            if ![title.as_str(), kind, version.as_str()]
                .iter()
                .any(|value| {
                    crate::workspace_controls::search_text_contains(value, &query)
                })
            {
                continue;
            }
            found = true;
            let time = fmt_time(i(&r, "ms"));
            let response = home_recent_row(ui, [&title, &time, "—", kind], true);
            // Q7: register the focused row as the chords'
            // selection (copy / cut / Delete read it in
            // deck_bar/keys.rs; the widget id is re-checked
            // against live focus there).
            if response.has_focus() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        recent_focus_id(),
                        (
                            response.id,
                            s(&r, "kind"),
                            s(&r, "id"),
                            title.clone(),
                        ),
                    );
                });
            }
            if !version.is_empty() {
                response.clone().on_hover_text(version.clone());
            }
            // 六能力（第二批线 A；最近豁免缝/拖）：复制/
            // 剪切按种类登记载荷，删除只删最近记录（不
            // 动对象），粘贴无落点置灰。
            let recent_nodes = six_ability_nodes(
                0,
                SixAbility::new(
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(true),
                )
                .delete_label(tr("从最近使用移除")),
            );
            if let Some(n) =
                card_context_menu(&response, 160.0, &recent_nodes)
            {
                let rkind = s(&r, "kind");
                let rid = s(&r, "id");
                if n == SIX_COPY || n == SIX_CUT {
                    self.clip_register_typed(
                        &rkind,
                        &rid,
                        &title,
                        n == SIX_CUT,
                    );
                } else if n == SIX_DELETE {
                    let mut items = recent_items();
                    items.retain(|x| {
                        !(s(x, "kind") == rkind && s(x, "id") == rid)
                    });
                    save_client_settings(json!({
                        "recent_items": items
                    }));
                }
            }
            if response.clicked() {
                open = Some(r);
            }
        }
        if !found {
            ui.add_space(56.0);
            ui.vertical_centered(|ui| {
                if query.is_empty() {
                    ui.label(tr("你最近使用的文件会显示在这里"));
                    ui.add_space(7.0);
                    ui.label(
                        egui::RichText::new(tr("新建一个索引，或打开示例项目先熟悉一下界面。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    ui.label(tr("没有匹配的最近文件"));
                }
            });
        }
        if let Some(r) = open {
            self.deep_source = Some(Page::Home);
            match s(&r, "kind").as_str() {
                "index" => {
                    self.page = Page::Index;
                    self.open_index_face();
                }
                "unit" => {
                    self.page = Page::Content;
                    self.open_unit_detail(&s(&r, "id"));
                }
                "showroom" => {
                    self.page = Page::Showroom;
                    self.open_deck_for_ref("showroom", &s(&r, "id"), &s(&r, "title"));
                }
                _ => {}
            }
        }
    }

    /// One launcher action card (A27): 22px icon + label on a
    /// 66px-tall card; the whole card is the button.
    pub(super) fn home_action_card(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        icon: ChromeIcon,
        label: &str,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 66.0), egui::Sense::click());
        let painter = ui.painter();
        let fill = if resp.hovered() {
            palette_color(HOVER_BG)
        } else {
            palette_color(CARD_BG)
        };
        painter.rect_filled(rect, 6.0, fill);
        painter.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, palette_color(CARD_BORDER)),
            egui::StrokeKind::Inside,
        );
        let ir = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + 16.0, rect.center().y - 11.0),
            egui::vec2(22.0, 22.0),
        );
        icon.image(22.0, palette_color(TEXT_MAIN)).paint_at(ui, ir);
        let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
        let g = painter.layout_no_wrap(label.to_string(), font, palette_color(TEXT_MAIN));
        painter.galley(
            egui::pos2(rect.min.x + 50.0, rect.center().y - g.size().y / 2.0),
            g,
            palette_color(TEXT_MAIN),
        );
        // Q7: the action cards are exempt from the six
        // abilities, not from visible keyboard focus.
        paint_focus_ring(ui, &resp, 6.0);
        resp.clicked()
    }

    /// A disposable offline walkthrough, isolated from the user's library.
    pub(super) fn open_sample_project(&mut self) {
        self.page = Page::Home;
        self.content.sample_page = Some((tr("标准质保 2 年").to_string(), None));
    }

    fn home_sample_ui(&mut self, ui: &mut egui::Ui) {
        let Some((mut text, mut separate)) = self.content.sample_page.take() else {
            return;
        };
        let mut close = false;
        let dialog = egui::Modal::new(egui::Id::new("offline-sample")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.heading(tr("示例项目 · 一页更新两份演示"));
            ui.label(tr("试着修改下方页面。示例只在当前窗口生效，关闭后自动还原。"));
            ui.separator();
            ui.strong(tr("售后服务模块 / 中文 / 第 1 页"));
            ui.text_edit_singleline(&mut text);
            ui.separator();
            ui.label(format!("{}　{text}", tr("公司介绍 · 共享页面")));
            if let Some(value) = separate.as_mut() {
                ui.label(tr("客户方案 · 独立页面"));
                ui.text_edit_singleline(value);
                if ui.button(tr("恢复共享")).clicked() {
                    separate = None;
                }
            } else {
                ui.label(format!("{}　{text}", tr("客户方案 · 共享页面")));
                if ui.button(tr("仅为此客户制作独立副本")).clicked() {
                    separate = Some(text.clone());
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(tr("重置示例")).clicked() {
                    text = tr("标准质保 2 年").to_string();
                    separate = None;
                }
                close = ui.button(tr("关闭示例")).clicked();
            });
        });
        if !close && !dialog.should_close() {
            self.content.sample_page = Some((text, separate));
        }
    }

    /// Record a recent-use entry (home launcher): newest first,
    /// de-duplicated by (kind, id), capped at 10, persisted in the
    /// local client settings — recent use is a property of this
    /// device, not of the account.
    pub(super) fn note_recent(&mut self, kind: &str, id: &str, title: &str, ver: &str) {
        if id.is_empty() || title.is_empty() {
            return;
        }
        let mut items = recent_items();
        items.retain(|x| !(s(x, "kind") == kind && s(x, "id") == id));
        items.insert(
            0,
            json!({
                "kind": kind, "id": id, "title": title, "ver": ver,
                "ms": client_now_ms(),
            }),
        );
        items.truncate(10);
        save_client_settings(json!({ "recent_items": items }));
    }

}
