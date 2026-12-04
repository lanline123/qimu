//! 首页域：首页与最近使用、首页动作与模板新建。

use super::*;


/// Home is a launcher: its stack holds only the root frame today
/// (actions navigate to other pages rather than drilling in), but
/// it follows the same stack discipline so recent-item detail can
/// drill in later without a second mechanism.
pub(super) enum HomeFrame {
    Root,
}

/// 「从模板新建」 picker state (home launcher): choose an existing
/// index as the template; its resolved entries seed the new index's
/// first commit.
pub(super) struct PickTemplateState {
    pub(super) new_name: String,
    pub(super) template_id: String,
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
        let viewport_width = ui.ctx().viewport_rect().width();
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 40,
                right: 40,
                top: 52,
                bottom: 18,
            })
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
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
                    ui.add_space(28.0);
                    let mut action = None;
                    let columns = if viewport_width <= 1000.0 { 2 } else { 4 };
                    let width = if viewport_width > 1200.0 {
                        ui.available_width().min(980.0)
                    } else {
                        ui.available_width()
                    };
                    let card_width = ((width + 12.0) / columns as f32 - 12.0).floor();
                    let actions = [
                        ("new", "新建索引", ChromeIcon::NewIndex),
                        ("sample", "打开示例项目", ChromeIcon::Showroom),
                        ("import", "导入素材…", ChromeIcon::Import),
                        ("template", "从模板新建", ChromeIcon::Settings),
                    ];
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    for row in actions.chunks(columns) {
                        ui.horizontal(|ui| {
                            for &(key, label, icon) in row {
                                if self.home_action_card(ui, card_width, icon, tr(label)) {
                                    action = Some(key);
                                }
                            }
                        });
                    }
                    self.run_home_action(action);
                    ui.add_space(40.0);
                    self.home_recent_ui(ui);
                });
            });
    }

    pub(super) fn run_home_action(&mut self, action: Option<&str>) {
        match action {
            Some("new") => self.act_new_index(),
            Some("sample") => self.open_sample_project(),
            Some("import") => {
                self.page = Page::Content;
                self.act_import_ppt();
            }
            Some("template") => {
                let first = self.indexes.first().map(|x| s(x, "id")).unwrap_or_default();
                self.overlays.push(Overlay::PickTemplate(PickTemplateState {
                    new_name: String::new(),
                    template_id: first,
                }));
            }
            _ => {}
        }
    }

    pub(super) fn home_recent_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("最近使用")).size(13.0).strong());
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
                .any(|value| value.to_lowercase().contains(&query))
            {
                continue;
            }
            found = true;
            let time = fmt_time(i(&r, "ms"));
            let response = home_recent_row(ui, [&title, &time, "—", kind], true);
            if !version.is_empty() {
                response.clone().on_hover_text(version);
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
                    self.open_index_detail(&s(&r, "id"));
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
        resp.clicked()
    }

    /// 「打开示例项目」: the server seeds groups and folders but no
    /// sample deck, so the sample is whatever the deployment
    /// prepared — an index or showroom item named 示例 first, else
    /// the first live showroom item; the empty case says so plainly.
    pub(super) fn open_sample_project(&mut self) {
        if let Some(idx) = self
            .indexes
            .iter()
            .find(|x| s(x, "name").contains("示例"))
            .cloned()
        {
            self.deep_source = Some(Page::Home);
            self.page = Page::Index;
            self.open_index_detail(&s(&idx, "id"));
            return;
        }
        let item = self
            .showroom_live
            .iter()
            .find(|x| s(x, "title").contains("示例"))
            .cloned()
            .or_else(|| self.showroom_live.first().cloned());
        match item {
            Some(it) => {
                self.deep_source = Some(Page::Home);
                self.page = Page::Showroom;
                self.open_showroom_deck(&it);
            }
            None => {
                self.msg = "示例项目尚未准备：当前服务器没有示例内容".into();
            }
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

    pub(super) fn pick_template_ui(
        &mut self,
        ui: &mut egui::Ui,
        mut t: PickTemplateState,
    ) -> Option<Overlay> {
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        egui::Window::new(tr("从模板新建"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                ui.label(
                    egui::RichText::new(tr("选择模板（现有索引将作为模板）"))
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(6.0);
                if self.indexes.is_empty() {
                    ui.label(
                        egui::RichText::new(tr(
                            "暂无可用模板：先创建一个索引，之后就能以它为模板新建。",
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for idx in self.indexes.clone() {
                                ui.radio_value(&mut t.template_id, s(&idx, "id"), s(&idx, "name"));
                            }
                        });
                }
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(tr("新索引名称"))
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut t.new_name)
                        .desired_width(360.0)
                        .margin(egui::vec2(10.0, 6.0)),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ready = !t.new_name.trim().is_empty() && !t.template_id.is_empty();
                        if ui
                            .add_enabled(ready, egui::Button::new(tr("创建")))
                            .clicked()
                        {
                            create = true;
                        }
                        if btn_default(ui, tr("取消")).clicked() {
                            cancelled = true;
                        }
                    });
                });
            });
        if !open || cancelled {
            return None;
        }
        if create {
            let group_id = self
                .indexes
                .iter()
                .find(|x| s(x, "id") == t.template_id)
                .map(|x| s(x, "group_id"))
                .unwrap_or_default();
            // The template's resolved entries: the create call takes
            // the minimal shape; a follow-up commit restores the
            // locked policies and page excerpts verbatim.
            let mut entries_min: Vec<Value> = Vec::new();
            let mut entries_raw: Vec<Value> = Vec::new();
            if let Ok(detail) =
                self.call_work("GET", &format!("/v1/indexes/{}", t.template_id), None)
            {
                if let Some(res) = detail.get("resolved_entries").and_then(|r| r.as_array()) {
                    for re in res {
                        if let Some(e) = re.get("entry") {
                            entries_raw.push(e.clone());
                            entries_min.push(json!({
                                "unit_id": s(e, "unit_id"),
                                "rendition_id": s(e, "rendition_id"),
                            }));
                        }
                    }
                }
            }
            let r = self.call_work(
                "POST",
                "/v1/indexes",
                Some(json!({
                    "name": t.new_name.trim(),
                    "group_id": group_id,
                    "scope": "company",
                    "entries": entries_min,
                })),
            );
            match r {
                Ok(v) => {
                    let new_id = s(&v, "id");
                    if !entries_raw.is_empty() {
                        let _ = self.call_work(
                            "POST",
                            &format!("/v1/indexes/{new_id}/commits"),
                            Some(json!({
                                "branch": "main",
                                "message": "从模板创建",
                                "entries": entries_raw,
                            })),
                        );
                    }
                    self.msg = "已从模板创建".into();
                    self.page = Page::Index;
                    // Phase-1 (design §3.1 point 17): read-after-
                    // write — the detail open below navigates
                    // from the refreshed lists, so consume at
                    // once (new index's meta by id).
                    self.mark(Change::Indexes);
                    self.mark(Change::Units);
                    if new_id.is_empty() {
                        self.mark(Change::IndexMeta);
                    } else {
                        self.mark_index_meta(&new_id);
                    }
                    self.flush_dirty_now();
                    if !new_id.is_empty() {
                        self.open_index_detail(&new_id);
                    }
                    return None;
                }
                Err(e) => {
                    self.msg = format!("创建失败：{e}");
                }
            }
        }
        Some(Overlay::PickTemplate(t))
    }

}
