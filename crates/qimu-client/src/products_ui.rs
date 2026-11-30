//! The product page (product module phase 1, 2026-11-30):
//! a top-level board beside 演示厅 / 索引 / 页面 — sidebar
//! with source filter + folder tree, a wall of product cards
//! (a card designed for products, not a deck card copy), and
//! a drill detail aggregating the product's related
//! materials (PPT decks / indexes, PDF documents, links).
//!
//! Products are working data: every read and write goes
//! through call_work, so the local library serves what it
//! holds and products it does not hold (shared to the
//! signed-in user, or server-dispatched) fall through to
//! REST. Without an enterprise subscription the module is
//! local + sharing only — the server dispatch face stays
//! gated shut (see the server's /v1/products/dispatched).

use super::*;

impl App {
    /// Refresh the product list + folder caches from
    /// call_work. Runs when the page's stale flag is set (page
    /// entry, toolbar refresh, any product mutation).
    pub(super) fn reread_products(&mut self) {
        self.products.stale = false;
        if let Ok(v) = self.call_work("GET", "/v1/products", None) {
            self.products.items = v["products"].as_array().cloned().unwrap_or_default();
        }
        if let Ok(v) = self.call_work("GET", "/v1/product-folders", None) {
            self.products.folders = v["folders"].as_array().cloned().unwrap_or_default();
        }
    }

    /// Open one product's detail frame (the payload decides
    /// editability: local rows and the owner's own rows are
    /// editable, shared / dispatched rows read-only).
    pub(super) fn open_product_detail(&mut self, product_id: &str) {
        match self.call_work("GET", &format!("/v1/products/{product_id}"), None) {
            Ok(detail) => {
                let name_draft = s(&detail["product"], "name");
                let intro_draft = s(&detail["product"], "intro");
                self.products
                    .stack
                    .push(ProductsFrame::Detail(ProductDetailState {
                        product_id: product_id.to_string(),
                        detail,
                        name_draft,
                        intro_draft,
                        mat_tab: 0,
                        pdf_title: String::new(),
                        pdf_path: String::new(),
                        link_title: String::new(),
                        link_url: String::new(),
                        confirm_delete_material: None,
                        confirm_delete_product: false,
                    }));
            }
            Err(e) => self.msg = format!("打开产品失败：{e}"),
        }
    }

    /// The shared-card door for a product share (inbox /
    /// group space / library): land on the product page with
    /// the detail already pushed.
    pub(super) fn open_shared_product(&mut self, product_id: &str) {
        self.navigate_to(Page::Products);
        self.open_product_detail(product_id);
    }

    fn product_folder_name(&self, folder_id: &str) -> String {
        self.products
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id)
            .map(|f| s(f, "name"))
            .unwrap_or_default()
    }

    // ---------------- sidebar ----------------

    pub(super) fn pd_nav_body(&mut self, ui: &mut egui::Ui) {
        // Source filter rows （全部 / 服务器下发 / 我的）: the
        // origin stamp made visible as the showroom's zone
        // rows make theirs.
        let total = self.products.items.len();
        let admin = self
            .products
            .items
            .iter()
            .filter(|p| s(p, "origin") == "admin")
            .count();
        for (idx, label, icon, count) in [
            (0usize, "全部", ChromeIcon::All, total),
            (1usize, "服务器下发", ChromeIcon::Globe, admin),
            (2usize, "我的", ChromeIcon::Folder, total - admin),
        ] {
            if tree_row(
                ui,
                self.products.source_filter == idx,
                0.0,
                Some(icon),
                &format!("{label} · {count}"),
                12.5,
            )
            .clicked()
            {
                self.products.source_filter = idx;
                self.products.stack.pop_to(0);
            }
        }
        if !super::settings_ui::enterprise_feature_on(&self.enterprise_status, "products") {
            ui.label(
                egui::RichText::new(tr("「服务器下发」需开启企业订阅（产品下发）"))
                    .size(11.0)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.products.search)
                .hint_text(tr("搜索产品"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(10.0);
        // Folder tree.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr("文件夹"))
                    .size(12.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(tr("新建")).clicked() {
                    self.products.folder_create_open = !self.products.folder_create_open;
                }
            });
        });
        if self.products.folder_create_open {
            ui.horizontal(|ui| {
                let w = ui.available_width() - 108.0;
                ui.add_sized(
                    [w.max(60.0), 26.0],
                    egui::TextEdit::singleline(&mut self.products.folder_name)
                        .hint_text(tr("文件夹名称")),
                );
                if btn_primary(ui, tr("创建")).clicked() {
                    let name = self.products.folder_name.trim().to_string();
                    if !name.is_empty() {
                        match self.call_work(
                            "POST",
                            "/v1/product-folders",
                            Some(json!({ "name": name })),
                        ) {
                            Ok(_) => {
                                self.products.folder_name.clear();
                                self.products.folder_create_open = false;
                                self.products.stale = true;
                            }
                            Err(e) => self.msg = format!("新建文件夹失败：{e}"),
                        }
                    }
                }
                if btn_default(ui, tr("取消")).clicked() {
                    self.products.folder_create_open = false;
                }
            });
        }
        ui.add_space(2.0);
        if tree_row(
            ui,
            self.products.folder_sel.is_none(),
            0.0,
            Some(ChromeIcon::All),
            "全部",
            12.5,
        )
        .clicked()
        {
            self.products.folder_sel = None;
            self.products.stack.pop_to(0);
        }
        for f in self.products.folders.clone() {
            let fid = s(&f, "id");
            let count = self
                .products
                .items
                .iter()
                .filter(|p| s(p, "folder_id") == fid)
                .count();
            if tree_row(
                ui,
                self.products.folder_sel.as_deref() == Some(fid.as_str()),
                0.0,
                Some(ChromeIcon::Folder),
                &format!("{} · {}", s(&f, "name"), count),
                12.5,
            )
            .clicked()
            {
                self.products.folder_sel = Some(fid);
                self.products.stack.pop_to(0);
            }
        }
        let unfiled = self
            .products
            .items
            .iter()
            .filter(|p| p["folder_id"].is_null())
            .count();
        if tree_row(
            ui,
            self.products.folder_sel.as_deref() == Some(""),
            0.0,
            Some(ChromeIcon::Folder),
            &format!("未分组 · {unfiled}"),
            12.5,
        )
        .clicked()
        {
            self.products.folder_sel = Some(String::new());
            self.products.stack.pop_to(0);
        }
        if let Some(fid) = self.products.folder_sel.clone() {
            if !fid.is_empty() {
                ui.add_space(6.0);
                if btn_default(ui, tr("删除当前文件夹（产品保留）")).clicked() {
                    match self.call_work(
                        "POST",
                        &format!("/v1/product-folders/{fid}/delete"),
                        Some(json!({})),
                    ) {
                        Ok(_) => {
                            self.products.folder_sel = None;
                            self.products.stale = true;
                            self.msg = "文件夹已删除，产品已移出分组".into();
                        }
                        Err(e) => self.msg = format!("删除文件夹失败：{e}"),
                    }
                }
            }
        }
    }

    // ---------------- body ----------------

    pub(super) fn pd_main_body(&mut self, ui: &mut egui::Ui) {
        if self.products.stale {
            self.reread_products();
        }
        body_frame().show(ui, |ui| {
            if matches!(self.products.stack.top(), ProductsFrame::Detail(_)) {
                // Frame-state take-out (the NavStack discipline):
                // render the taken frame, then swap it back or
                // pop it when its back action fired.
                let frame = self.products.stack.replace_top(ProductsFrame::Wall);
                if let ProductsFrame::Detail(mut st) = frame {
                    if self.pd_detail(ui, &mut st) {
                        self.products.stack.pop();
                    } else {
                        self.products.stack.replace_top(ProductsFrame::Detail(st));
                    }
                }
            } else {
                self.pd_wall(ui);
            }
        });
    }

    fn pd_filtered_items(&self) -> Vec<Value> {
        let q = self.products.search.trim().to_string();
        self.products
            .items
            .iter()
            .filter(|p| match self.products.source_filter {
                1 => s(p, "origin") == "admin",
                2 => s(p, "origin") != "admin",
                _ => true,
            })
            .filter(|p| match &self.products.folder_sel {
                None => true,
                Some(fid) if fid.is_empty() => p["folder_id"].is_null(),
                Some(fid) => s(p, "folder_id") == *fid,
            })
            .filter(|p| q.is_empty() || s(p, "name").contains(&q) || s(p, "intro").contains(&q))
            .cloned()
            .collect()
    }

    fn pd_wall(&mut self, ui: &mut egui::Ui) {
        self.products.frame_rects.clear();
        let items = self.pd_filtered_items();
        page_title_bar(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("产品"))
                        .size(15.0)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.label(
                    egui::RichText::new(format!("{} 个产品", items.len()))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let filter_name = match self.products.source_filter {
                        1 => "服务器下发",
                        2 => "我的",
                        _ => "全部",
                    };
                    ui.label(
                        egui::RichText::new(tr(filter_name))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
            });
        });
        ui.add_space(12.0);
        if self.products.create_open {
            self.pd_create_form(ui);
            ui.add_space(12.0);
        }
        if items.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无产品。点左下角「新建产品」创建第一个产品。"))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        let order: Vec<String> = items.iter().map(|p| s(p, "id")).collect();
        egui::ScrollArea::vertical().show(ui, |ui| {
            let (columns, width) = showroom_columns(ui, 280.0);
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for row in items.chunks(columns.max(1)) {
                ui.horizontal_top(|ui| {
                    for p in row {
                        self.pd_product_card(ui, p, width, &order);
                    }
                });
            }
            if blank_click_clear(ui, &self.products.frame_rects) {
                self.products.selected = None;
                self.products.multi.clear();
            }
        });
    }

    fn pd_create_form(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(tr("新建产品"))
                        .size(13.0)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.products.create_name)
                        .hint_text(tr("产品名称"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.products.create_intro)
                        .hint_text(tr("产品简介（一句话说明这个产品）"))
                        .desired_width(ui.available_width())
                        .desired_rows(2),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if btn_primary(ui, tr("创建产品")).clicked() {
                        let name = self.products.create_name.trim().to_string();
                        if name.is_empty() {
                            self.msg = "产品名称不能为空".into();
                        } else {
                            let folder_id = match &self.products.folder_sel {
                                Some(fid) if !fid.is_empty() => Some(fid.clone()),
                                _ => None,
                            };
                            match self.call_work(
                                "POST",
                                "/v1/products",
                                Some(json!({
                                    "name": name,
                                    "intro": self.products.create_intro.trim(),
                                    "folder_id": folder_id,
                                })),
                            ) {
                                Ok(_) => {
                                    self.products.create_name.clear();
                                    self.products.create_intro.clear();
                                    self.products.create_open = false;
                                    self.products.stale = true;
                                    self.msg = "产品已创建".into();
                                }
                                Err(e) => self.msg = format!("创建产品失败：{e}"),
                            }
                        }
                    }
                    if btn_default(ui, tr("取消")).clicked() {
                        self.products.create_open = false;
                    }
                });
            });
    }

    /// The product card (designed for products, phase 1): the
    /// unified card skeleton (cover on top, title, body) with a
    /// product body — a material-composition line and an
    /// origin-led tag row — in place of the deck card's page
    /// count and status chips.
    fn pd_product_card(&mut self, ui: &mut egui::Ui, p: &Value, width: f32, order: &[String]) {
        let id = s(p, "id");
        let name = s(p, "name");
        let cover = s(p, "cover_ref");
        let origin = s(p, "origin");
        let intro = s(p, "intro");
        let mc = i(p, "material_count");
        let kinds = p["material_kinds"].clone();
        let info = if mc > 0 {
            let mut parts = vec![format!("{mc} 个材料")];
            for (key, label) in [("ppt", "演示"), ("pdf", "文档"), ("link", "链接")] {
                let n = i(&kinds, key);
                if n > 0 {
                    parts.push(format!("{n} {label}"));
                }
            }
            parts.join(" · ")
        } else if !intro.is_empty() {
            intro.clone()
        } else {
            "暂无材料".to_string()
        };
        let folder_name = {
            let fid = s(p, "folder_id");
            if fid.is_empty() {
                String::new()
            } else {
                self.product_folder_name(&fid)
            }
        };
        let selected = self.products.selected.as_deref() == Some(id.as_str())
            || self.products.multi.contains(&id);
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                min_height: width * 9.0 / 16.0 + CARD_BODY_H,
                title: &name,
                cover: &cover,
                selected,
                scope: None,
                variant: CardVariant::Normal,
            },
            |_app, ui| {
                ui.label(
                    egui::RichText::new(info)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                card_tag_row(ui, None, |ui| {
                    if origin == "admin" {
                        chip(
                            ui,
                            "服务器下发",
                            palette_color(CHIP_GREEN_FG),
                            CHIP_GREEN_BG,
                        );
                    } else {
                        chip(ui, "个人", palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                    }
                    if !folder_name.is_empty() {
                        chip(ui, &folder_name, palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                    }
                });
            },
        );
        self.products.frame_rects.push(resp.response.rect);
        if cover.is_empty() {
            // Placeholder cover: the product glyph centered on
            // the cover ground std_card_cover painted.
            ChromeIcons.paint(
                ui,
                ChromeIcon::Product,
                resp.inner.center(),
                36.0,
                palette_color(ICON_TINT),
            );
        }
        if resp.response.double_clicked() {
            self.open_product_detail(&id);
        } else if resp.response.clicked() {
            let mods = ui.input(|inp| inp.modifiers);
            apply_wall_select(
                &mut self.products.selected,
                &mut self.products.multi,
                order,
                &id,
                mods,
            );
        }
    }

    // ---------------- detail ----------------

    fn pd_detail_editable(&self, st: &ProductDetailState) -> bool {
        st.detail["local"] == true || s(&st.detail["product"], "owner_id") == self.my_id
    }

    fn pd_reload_detail(&mut self, st: &mut ProductDetailState) {
        if let Ok(v) = self.call_work("GET", &format!("/v1/products/{}", st.product_id), None) {
            st.detail = v;
        }
        self.products.stale = true;
    }

    /// Open one material along its kind's existing path: a
    /// deck material opens the deck, an index material the
    /// index detail, a PDF the system default application, a
    /// link the browser.
    fn pd_open_material(&mut self, m: &Value) {
        match s(m, "kind").as_str() {
            "ppt" => match s(m, "ref_kind").as_str() {
                "deck" => {
                    let ref_id = s(m, "ref_id");
                    let item = self
                        .showroom_live
                        .iter()
                        .chain(self.local_showroom.iter())
                        .find(|it| s(it, "id") == ref_id)
                        .cloned();
                    match item {
                        Some(it) => self.open_showroom_deck(&it),
                        None => self.open_deck_for_ref("showroom", &ref_id, &s(m, "title")),
                    }
                }
                "index" => {
                    let ref_id = s(m, "ref_id");
                    self.open_index_detail_as(&ref_id, "main".to_string());
                }
                _ => {}
            },
            "pdf" => {
                let path = s(m, "path");
                if let Err(e) = spawn_open(std::path::Path::new(&path)) {
                    self.msg = format!("打开文件失败：{e}");
                }
            }
            "link" => {
                let url = s(m, "url");
                if !url.is_empty() {
                    if let Some(ctx) = &self.egui_ctx {
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    }
                }
            }
            _ => {}
        }
    }

    /// The first-page version id a deck item's cover would
    /// paint (its resolved first page), when resolvable from
    /// the item payloads the client already holds.
    fn pd_deck_cover_version(&self, item_id: &str) -> Option<String> {
        let item = self
            .showroom_live
            .iter()
            .chain(self.local_showroom.iter())
            .find(|it| s(it, "id") == item_id)?;
        showroom_pages(item)
            .first()
            .map(|pg| pg.version_id.clone())
            .filter(|v| !v.is_empty())
    }

    /// Returns true when the frame should close (back action
    /// or the product was deleted).
    fn pd_detail(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) -> bool {
        let product = st.detail["product"].clone();
        let materials = st.detail["materials"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let editable = self.pd_detail_editable(st);
        let pid = st.product_id.clone();
        let mut close = false;

        page_title_bar(ui, |ui| {
            ui.horizontal(|ui| {
                if btn_default(ui, tr("‹ 返回")).clicked() {
                    close = true;
                }
                ui.label(
                    egui::RichText::new(s(&product, "name"))
                        .size(15.0)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                );
                if s(&product, "origin") == "admin" {
                    chip(
                        ui,
                        "服务器下发",
                        palette_color(CHIP_GREEN_FG),
                        CHIP_GREEN_BG,
                    );
                } else {
                    chip(ui, "个人", palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let updated = i(&product, "updated_ms");
                    if updated > 0 {
                        ui.label(
                            egui::RichText::new(format!("更新于 {}", fmt_time(updated)))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
            });
        });
        ui.add_space(12.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // ---- product info ----
            if editable {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [ui.available_width() - 76.0, 28.0],
                        egui::TextEdit::singleline(&mut st.name_draft).hint_text(tr("产品名称")),
                    );
                    if btn_primary(ui, tr("保存")).clicked() {
                        let name = st.name_draft.trim().to_string();
                        if name.is_empty() {
                            self.msg = "产品名称不能为空".into();
                        } else {
                            match self.call_work(
                                "PATCH",
                                &format!("/v1/products/{pid}"),
                                Some(json!({
                                    "name": name,
                                    "intro": st.intro_draft.trim(),
                                })),
                            ) {
                                Ok(_) => {
                                    self.pd_reload_detail(st);
                                    self.msg = "产品信息已保存".into();
                                }
                                Err(e) => self.msg = format!("保存失败：{e}"),
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut st.intro_draft)
                        .hint_text(tr("产品简介"))
                        .desired_width(ui.available_width())
                        .desired_rows(2),
                );
                ui.add_space(6.0);
                // Folder assignment chips.
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(tr("文件夹："))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    let cur = s(&product, "folder_id");
                    if ui.selectable_label(cur.is_empty(), tr("未分组")).clicked() {
                        let _ = self.call_work(
                            "PATCH",
                            &format!("/v1/products/{pid}"),
                            Some(json!({ "folder_id": Value::Null })),
                        );
                        self.pd_reload_detail(st);
                    }
                    for f in self.products.folders.clone() {
                        let fid = s(&f, "id");
                        if ui.selectable_label(cur == fid, s(&f, "name")).clicked() {
                            let _ = self.call_work(
                                "PATCH",
                                &format!("/v1/products/{pid}"),
                                Some(json!({ "folder_id": fid })),
                            );
                            self.pd_reload_detail(st);
                        }
                    }
                });
            } else {
                let intro = s(&product, "intro");
                if intro.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("暂无简介"))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    ui.label(egui::RichText::new(intro).size(12.5));
                }
                let fid = s(&product, "folder_id");
                if !fid.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}：{}",
                            tr("文件夹"),
                            self.product_folder_name(&fid)
                        ))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
            ui.add_space(14.0);

            // ---- materials ----
            ui.label(
                egui::RichText::new(format!("{}（{}）", tr("相关材料"), materials.len()))
                    .size(13.5)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            if materials.is_empty() {
                ui.label(
                    egui::RichText::new(tr("暂无材料"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            for m in &materials {
                self.pd_material_row(ui, st, m, editable);
                ui.add_space(6.0);
            }

            // ---- add material ----
            if editable {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr("添加材料"))
                        .size(13.5)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(6.0);
                if let Some(next) = segmented(
                    ui,
                    &["演示 / 索引", "PDF 文档", "链接"],
                    st.mat_tab,
                    SegStyle::Soft,
                ) {
                    st.mat_tab = next;
                }
                ui.add_space(8.0);
                match st.mat_tab {
                    0 => self.pd_add_ppt(ui, st),
                    1 => self.pd_add_pdf(ui, st),
                    _ => self.pd_add_link(ui, st),
                }
                ui.add_space(18.0);
                // ---- danger zone ----
                if st.confirm_delete_product {
                    ui.horizontal(|ui| {
                        if btn_danger(ui, tr("确认删除产品")).clicked() {
                            match self.call_work(
                                "POST",
                                &format!("/v1/products/{pid}/delete"),
                                Some(json!({})),
                            ) {
                                Ok(_) => {
                                    self.products.stale = true;
                                    self.msg = "产品已删除".into();
                                    close = true;
                                }
                                Err(e) => self.msg = format!("删除产品失败：{e}"),
                            }
                        }
                        if btn_default(ui, tr("取消")).clicked() {
                            st.confirm_delete_product = false;
                        }
                    });
                } else if btn_danger(ui, tr("删除产品")).clicked() {
                    st.confirm_delete_product = true;
                }
            }
        });
        close
    }

    fn pd_material_row(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut ProductDetailState,
        m: &Value,
        editable: bool,
    ) {
        let kind = s(m, "kind");
        let (icon, caption) = match kind.as_str() {
            "ppt" => {
                let ref_name = match s(m, "ref_kind").as_str() {
                    "deck" => self
                        .showroom_live
                        .iter()
                        .chain(self.local_showroom.iter())
                        .find(|it| s(it, "id") == s(m, "ref_id"))
                        .map(|it| s(it, "title"))
                        .unwrap_or_else(|| s(m, "ref_id")),
                    "index" => self
                        .indexes
                        .iter()
                        .find(|ix| s(ix, "id") == s(m, "ref_id"))
                        .map(|ix| s(ix, "name"))
                        .unwrap_or_else(|| s(m, "ref_id")),
                    _ => s(m, "ref_id"),
                };
                (ChromeIcon::Showroom, ref_name)
            }
            "pdf" => (ChromeIcon::Pdf, s(m, "path")),
            _ => (ChromeIcon::Link, s(m, "url")),
        };
        let title = {
            let t = s(m, "title");
            if t.is_empty() {
                caption.clone()
            } else {
                t
            }
        };
        let pid = st.product_id.clone();
        let mid = s(m, "id");
        egui::Frame::new()
            .fill(palette_color(CARD_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                    ChromeIcons.paint(ui, icon, rect.center(), 17.0, palette_color(ICON_TINT));
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(&title)
                                .size(12.5)
                                .strong()
                                .color(palette_color(TEXT_MAIN)),
                        );
                        if title != caption {
                            ui.label(
                                egui::RichText::new(&caption)
                                    .size(11.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if editable {
                            if st.confirm_delete_material.as_deref() == Some(mid.as_str()) {
                                if btn_danger(ui, tr("确认删除")).clicked() {
                                    match self.call_work(
                                        "POST",
                                        &format!("/v1/products/{pid}/materials/{mid}/delete"),
                                        Some(json!({})),
                                    ) {
                                        Ok(_) => {
                                            st.confirm_delete_material = None;
                                            self.pd_reload_detail(st);
                                        }
                                        Err(e) => self.msg = format!("删除材料失败：{e}"),
                                    }
                                }
                                if btn_default(ui, tr("取消")).clicked() {
                                    st.confirm_delete_material = None;
                                }
                            } else if btn_default(ui, tr("删除")).clicked() {
                                st.confirm_delete_material = Some(mid.clone());
                            }
                        }
                        if kind == "ppt" && s(m, "ref_kind") == "deck" && editable {
                            let cover_now = s(&st.detail["product"], "cover_ref");
                            let cover_v = self.pd_deck_cover_version(&s(m, "ref_id"));
                            if let Some(v) = cover_v {
                                if v != cover_now && btn_default(ui, tr("设为封面")).clicked() {
                                    match self.call_work(
                                        "PATCH",
                                        &format!("/v1/products/{pid}"),
                                        Some(json!({ "cover_ref": v })),
                                    ) {
                                        Ok(_) => self.pd_reload_detail(st),
                                        Err(e) => self.msg = format!("设置封面失败：{e}"),
                                    }
                                }
                            }
                        }
                        if btn_primary(ui, tr("打开")).clicked() {
                            self.pd_open_material(m);
                        }
                    });
                });
            });
    }

    fn pd_add_material(&mut self, st: &mut ProductDetailState, body: Value) {
        let pid = st.product_id.clone();
        match self.call_work("POST", &format!("/v1/products/{pid}/materials"), Some(body)) {
            Ok(_) => {
                self.msg = "材料已添加".into();
                self.pd_reload_detail(st);
            }
            Err(e) => self.msg = format!("添加材料失败：{e}"),
        }
    }

    fn pd_add_ppt(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.label(
            egui::RichText::new(tr("演示（点一行添加）"))
                .size(12.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let decks: Vec<Value> = self
            .showroom_live
            .iter()
            .chain(self.local_showroom.iter())
            .cloned()
            .collect();
        if decks.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无可选演示"))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        for it in &decks {
            let title = s(it, "title");
            if ui
                .add(egui::Button::new(
                    egui::RichText::new(format!("＋ {title}")).size(12.0),
                ))
                .clicked()
            {
                self.pd_add_material(
                    st,
                    json!({
                        "kind": "ppt",
                        "ref_kind": "deck",
                        "ref_id": s(it, "id"),
                        "title": title,
                    }),
                );
                // First deck material seeds the cover when the
                // product has none (its first page's version).
                if s(&st.detail["product"], "cover_ref").is_empty() {
                    if let Some(v) = self.pd_deck_cover_version(&s(it, "id")) {
                        let pid = st.product_id.clone();
                        if self
                            .call_work(
                                "PATCH",
                                &format!("/v1/products/{pid}"),
                                Some(json!({ "cover_ref": v })),
                            )
                            .is_ok()
                        {
                            self.pd_reload_detail(st);
                        }
                    }
                }
            }
        }
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(tr("索引（点一行添加）"))
                .size(12.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        if self.indexes.is_empty() {
            ui.label(
                egui::RichText::new(tr("暂无可选索引"))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        for ix in self.indexes.clone() {
            let name = s(&ix, "name");
            if ui
                .add(egui::Button::new(
                    egui::RichText::new(format!("＋ {name}")).size(12.0),
                ))
                .clicked()
            {
                self.pd_add_material(
                    st,
                    json!({
                        "kind": "ppt",
                        "ref_kind": "index",
                        "ref_id": s(&ix, "id"),
                        "title": name,
                    }),
                );
            }
        }
    }

    fn pd_add_pdf(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.horizontal(|ui| {
            if btn_default(ui, tr("选择 PDF 文件…")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    st.pdf_path = path.display().to_string();
                    if st.pdf_title.trim().is_empty() {
                        st.pdf_title = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                    }
                }
            }
            if !st.pdf_path.is_empty() {
                ui.label(
                    egui::RichText::new(&st.pdf_path)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.pdf_title)
                .hint_text(tr("文档标题"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(8.0);
        if btn_primary(ui, tr("添加文档")).clicked() {
            if st.pdf_path.trim().is_empty() {
                self.msg = "请先选择 PDF 文件".into();
            } else {
                let body = json!({
                    "kind": "pdf",
                    "path": st.pdf_path.trim(),
                    "title": st.pdf_title.trim(),
                });
                st.pdf_path.clear();
                st.pdf_title.clear();
                self.pd_add_material(st, body);
            }
        }
    }

    fn pd_add_link(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) {
        ui.add(
            egui::TextEdit::singleline(&mut st.link_url)
                .hint_text(tr("链接地址（https://…）"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.link_title)
                .hint_text(tr("链接标题"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(8.0);
        if btn_primary(ui, tr("添加链接")).clicked() {
            if st.link_url.trim().is_empty() {
                self.msg = "请先填写链接地址".into();
            } else {
                let body = json!({
                    "kind": "link",
                    "url": st.link_url.trim(),
                    "title": st.link_title.trim(),
                });
                st.link_url.clear();
                st.link_title.clear();
                self.pd_add_material(st, body);
            }
        }
    }
}
