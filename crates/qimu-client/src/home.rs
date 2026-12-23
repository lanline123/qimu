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

/// 首页卡片最小宽的唯一来源（用户裁定 2026-12-23：
/// 导入 PPT / 新建索引 / 试用示例卡宽与更新效果卡
/// 一致）：动作卡与更新效果卡共用此常量，不各写各的。
const HOME_CARD_MIN_WIDTH: f32 = 202.0;

/// Uniform card width across every row (user ruling
/// 2026-12-21: 各个卡片的宽度要保持一致): the column
/// count comes from the viewport, every card — last row
/// included — takes the same width, left-aligned, never
/// stretched to fill a short row. Capacity is NOT clamped
/// to the item count: a 3-card row must take the same card
/// width as a 5-card row at the same viewport, not stretch
/// to fill (2026-12-23 动作卡与更新效果卡同宽).
fn home_grid<T>(
    ui: &mut egui::Ui,
    width: f32,
    items: &[T],
    min_width: f32,
    mut draw: impl FnMut(&mut egui::Ui, f32, &T),
) {
    if items.is_empty() {
        return;
    }
    let gap = 12.0;
    let capacity = (((width + gap) / (min_width + gap)).floor() as usize).max(1);
    let card_width = ((width + gap) / capacity as f32 - gap).max(1.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        for row in items.chunks(capacity) {
            ui.horizontal_top(|ui| {
                for item in row {
                    draw(ui, card_width, item);
                }
            });
        }
    });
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
        let recent = recent_items();
        let returning = !recent.is_empty();
        let inset = if ui.available_width() < 620.0 { 16 } else { 32 };
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: inset,
                right: inset,
                top: 26,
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
                    ui.horizontal_wrapped(|ui| {
                        let heading = if returning { tr("继续工作") } else { tr("欢迎使用启幕") };
                        ui.label(egui::RichText::new(heading).size(26.0).strong());
                        let unread = self.workspace_controls.unread;
                        if unread > 0 {
                            ui.add_space(8.0);
                            if ui.button(format!("{} · {unread}", tr("未读消息"))).clicked() {
                                self.run_home_action(Some("updates"));
                            }
                        }
                    });
                    ui.add_space(4.0);
                    let intro = if returning {
                        tr("从最近使用的内容继续，也可以导入新的演示稿。")
                    } else {
                        tr("导入 PPT，选页组装为索引，再放映或导出。")
                    };
                    ui.label(egui::RichText::new(intro).size(13.0).color(palette_color(TEXT_WEAK)));
                    ui.add_space(18.0);
                    self.home_actions_ui(ui, wall_w, returning);
                    ui.add_space(20.0);
                    // 更新效果在三动作卡正下方、恒全部
                    // 展开（用户裁定 2026-12-23）：不存在
                    // 折叠选项，标题与最近使用同款小标题。
                    ui.label(mini_title_text(tr("更新效果")));
                    self.home_update_stats_ui(ui, ui.available_width());
                    if returning {
                        ui.add_space(18.0);
                        ui.scope(|ui| self.home_recent_ui(ui, recent));
                    }
                    ui.add_space(16.0);
                    ui.weak(craft_i18n::fmt(
                        tr("PPT 内容管理与索引系统 · 版本 {version}"),
                        &[("version", env!("CARGO_PKG_VERSION"))],
                    ));
                });
            });
    }

    pub(super) fn run_home_action(&mut self, action: Option<&str>) {
        match action {
            // 组装演示 = 既有新建索引动作；侧栏「新建索引」
            // 仍走同一 key，入口与动作都不新造。
            Some("new") | Some("assemble") => self.act_new_index(),
            Some("sample") => self.open_sample_project(),
            Some("template") => self.act_new_index_from_template(),
            Some("import") => {
                self.page = Page::Content;
                self.act_import_ppt();
            }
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

    fn home_update_stats_ui(&mut self, ui: &mut egui::Ui, width: f32) {
        let now = client_now_ms();
        if let Some(rx) = &self.home_stats_rx {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                result => {
                    self.home_stats_rx = None;
                    self.home_update_stats = result.ok().and_then(Result::ok);
                    self.home_update_stats_at_ms = now;
                }
            }
        }
        if self.home_stats_rx.is_none() && now.saturating_sub(self.home_update_stats_at_ms) >= 30_000 {
            self.home_update_stats_at_ms = now;
            if let Some(local) = &self.local {
                let root = local.root.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                self.home_stats_rx = Some(rx);
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let stats = qimu_core::store::Store::open_readonly(&root)
                        .and_then(|store| store.update_effect_stats(now))
                        .and_then(|stats| serde_json::to_value(stats).map_err(|e| e.to_string()));
                    let _ = tx.send(stats);
                    ctx.request_repaint();
                });
            }
        }
        let Some(stats) = self.home_update_stats.clone() else {
            ui.label(if self.home_stats_rx.is_some() { tr("加载中…") } else { tr("读取失败") });
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
            return;
        };
        let count = |key: &str| i(&stats, key).max(0);
        ui.add_space(4.0);
        // Caliber line: the auto-update counts name the day
        // their event ledger started recording, since landings
        // before it left no trace to count — without it a
        // short count reads as the true figure.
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
        // Same min width as the action cards above, so
        // both grids share column count and card width.
        home_grid(ui, width, &cards, HOME_CARD_MIN_WIDTH, |ui, width, (label, value, note)| {
            let frame = card_frame();
            let inner_width = (width - frame.total_margin().sum().x).max(1.0);
            ui.vertical(|ui| {
                frame.show(ui, |ui| {
                    ui.set_width(inner_width);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let weak = palette_color(TEXT_WEAK);
                    ui.add(egui::Label::new(egui::RichText::new(label).size(12.5).color(weak)).truncate())
                        .on_hover_text(label);
                    ui.label(egui::RichText::new(value).size(24.0).strong().color(palette_color(TEXT_MAIN)));
                    dashed_rule(ui);
                    ui.add(egui::Label::new(egui::RichText::new(note).size(12.0).color(weak)).truncate())
                        .on_hover_text(note);
                });
            });
        });
    }

    fn home_recent_ui(&mut self, ui: &mut egui::Ui, recent: Vec<Value>) {
        ui.horizontal_wrapped(|ui| {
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
            [tr("名称"), tr("打开时间"), tr("类型")],
            false,
        );

        let query = self.home_recent_query.trim().to_lowercase();
        let mut open = None;
        let mut found = false;
        for r in recent {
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
            let response = home_recent_row(ui, [&title, &time, kind], true);
            // 剪切态（用户裁定 2026-12-21）：被剪的最近
            // 行变淡＋虚线框（共享 helper）；种类与登记
            // 载荷同口径（clip_register_typed 的三类）。
            {
                use crate::page_ref_state::ClipPayloadKind as K;
                let cut_kind = match s(&r, "kind").as_str() {
                    "unit" => Some(K::Modules),
                    "index" => Some(K::Indexes),
                    "showroom" => Some(K::Presentations),
                    _ => None,
                };
                if let Some(cut_kind) = cut_kind {
                    if self
                        .page_ref
                        .clipboard
                        .is_cut(cut_kind, &s(&r, "id"))
                    {
                        paint_cut_state(ui, response.rect, 6.0, response.has_focus());
                    }
                }
            }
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
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.label(tr("没有匹配的最近文件"));
                if ui.button(tr("清除筛选")).clicked() {
                    self.home_recent_query.clear();
                }
            });
        }
        if let Some(r) = open {
            self.deep_source = Some(Page::Home);
            match s(&r, "kind").as_str() {
                "index" => {
                    let id = s(&r, "id");
                    if self.index.canonical_selected_id.as_deref() != Some(id.as_str()) {
                        self.index.canonical_enter_branch("main".to_owned());
                    }
                    self.pd_open_canonical_index(&id);
                    self.note_recent("index", &id, &s(&r, "title"), "");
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

    fn home_actions_ui(&mut self, ui: &mut egui::Ui, width: f32, compact: bool) {
        let actions = [
            ("import", ChromeIcon::Import, tr("导入 PPT"), tr("将演示稿拆成可复用的内容模块")),
            ("assemble", ChromeIcon::NewIndex, tr("新建索引"), tr("从模块中选页，组装一份演示")),
            ("sample", ChromeIcon::Showroom, tr("试用示例"), tr("体验更新一页，同步两份演示")),
        ];
        let mut action = None;
        home_grid(ui, width, &actions, HOME_CARD_MIN_WIDTH, |ui, width, (key, icon, label, detail)| {
            let primary = *key == "import" && !compact;
            let text_width = (width - 56.0).max(24.0);
            let title = ui.painter().layout((*label).into(), egui::FontId::proportional(15.0),
                palette_color(TEXT_MAIN), text_width);
            let hint = ui.painter().layout((*detail).into(), egui::FontId::proportional(12.0),
                palette_color(TEXT_WEAK), text_width);
            let height = if compact { 48.0_f32.max(title.size().y + 18.0) }
                else { 98.0_f32.max(title.size().y + hint.size().y + 34.0) };
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
            let painter = ui.painter_at(rect);
            let fill = palette_color(if resp.hovered() { HOVER_BG } else { CARD_BG });
            painter.rect_filled(rect, 8.0, fill);
            let border = if primary || resp.hovered() { ACCENT } else { palette_color(CARD_BORDER) };
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
            let top = if compact { rect.center().y - title.size().y / 2.0 } else { rect.top() + 14.0 };
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 23.0, top + title.size().y / 2.0), egui::vec2(20.0, 20.0));
            icon.image(20.0, if primary { ACCENT } else { palette_color(ICON_TINT) }).paint_at(ui, icon_rect);
            let pos = egui::pos2(rect.left() + 43.0, top);
            if !compact {
                painter.galley(pos + egui::vec2(0.0, title.size().y + 6.0), hint, palette_color(TEXT_WEAK));
            }
            painter.galley(pos, title, palette_color(TEXT_MAIN));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, *label));
            paint_focus_ring(ui, &resp, 8.0);
            if resp.on_hover_text(*detail).clicked() {
                action = Some(*key);
            }
        });
        self.run_home_action(action);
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
