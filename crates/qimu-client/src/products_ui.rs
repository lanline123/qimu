//! The product page (product module phase 1, 2026-11-30):
//! a top-level board beside 演示厅 / 索引 / 页面 — sidebar
//! with a folder tree, a wall of product cards (a card
//! designed for products, not a deck card copy), and a drill
//! detail aggregating the product's related materials (PPT
//! decks / indexes, PDF documents, links).
//!
//! Products are working data: every read and write goes
//! through call_work, so the local library serves what it
//! holds and products it does not hold (shared to the
//! signed-in user, or server-dispatched) fall through to
//! REST. The wall does not split by origin (user ruling
//! 2026-11-30): local and dispatched products share one
//! wall — a dispatched card carries a cloud tag instead of
//! an origin chip, and offers 缓存 / 取消缓存 in the showroom
//! deck card's posture (cache = land the product and its
//! material rows in the local library; uncache = drop that
//! copy, back to reference-only). The dispatched catalog
//! itself stays behind the enterprise gate on the server
//! (see /v1/products/dispatched); the hint about that gate
//! lives only in the settings page's 产品下发 row, never on
//! this page.

use super::*;

/// The cloud tag (user ruling 2026-11-30): a server-dispatched
/// product wears no origin chip — wherever its origin shows,
/// it is this tag: the 11px globe badge the server-synced
/// sidebar folders wear (same icon, same tint, same
/// 「来自服务器」 hover), with a weak text label. Local
/// products wear nothing.
fn pd_cloud_tag(ui: &mut egui::Ui) {
    let (slot, resp) = ui.allocate_exact_size(egui::vec2(11.0, 18.0), egui::Sense::hover());
    let icon_rect = egui::Rect::from_center_size(slot.center(), egui::vec2(11.0, 11.0));
    ChromeIcon::Globe
        .image(11.0, palette_color(ICON_TINT))
        .paint_at(ui, icon_rect);
    resp.on_hover_text(tr("来自服务器"));
    ui.label(
        egui::RichText::new(tr("服务器下发"))
            .size(11.0)
            .color(palette_color(TEXT_WEAK)),
    );
}

impl App {
    /// Refresh the product list + folder caches. Runs when
    /// the page's stale flag is set (page entry, toolbar
    /// refresh, any product mutation).
    ///
    /// Async P1-B (DESIGN §1.4 A class): the three reads ride
    /// the TaskManager — the local list leg first, the
    /// server-dispatched leg chained from its fill-in (it
    /// merges over the list's rows), the folders leg in
    /// parallel. The wall keeps its standing rows until the
    /// merged rows land whole; a failed leg leaves the wall
    /// with what it has, exactly the synchronous failure
    /// shape. A mutation that lands mid-flight re-arms
    /// `stale`, and the fill-in runs one more pass then.
    pub(super) fn reread_products(&mut self) {
        if let CallState::Pending { started, .. } = self.products.list_state {
            if started.elapsed() < std::time::Duration::from_secs(150) {
                return;
            }
        }
        self.products.stale = false;
        match self.remote_submit_work_get(
            RemoteKind::ProductsList,
            "products",
            "/v1/products".to_string(),
        ) {
            SubmitResult::Flight(token) => {
                self.products.list_state = CallState::Pending {
                    token,
                    started: std::time::Instant::now(),
                };
            }
            SubmitResult::Gated(_) | SubmitResult::Refused(_) => {
                // No flight exists; the wall keeps its rows,
                // the synchronous failure shape.
                self.products.list_state = CallState::Idle;
            }
        }
        let _ = self.remote_submit_work_get(
            RemoteKind::ProductsFolders,
            "products",
            "/v1/product-folders".to_string(),
        );
    }

    /// The products reads' fill-in (async P1-B): the list
    /// leg stamps and holds its rows, then chains the
    /// dispatched leg while org-online (or finishes with
    /// the local rows alone); the dispatched leg merges
    /// over the held rows and finishes. The folders leg is
    /// independent.
    pub(super) fn on_products_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::ProductsList => match ev.outcome {
                Ok(v) => {
                    let mut items = v["products"].as_array().cloned().unwrap_or_default();
                    // Stamp the rows this library itself served: an
                    // admin-origin row among them is a cached copy.
                    // (When the local library failed to open, the
                    // work call fell through to REST — then nothing
                    // here is a local copy and nothing may claim to
                    // be one.)
                    if self.local.is_some() {
                        for p in items.iter_mut() {
                            p["_local"] = json!(true);
                        }
                    }
                    self.products.list_partial = Some(items);
                    if self.org_online() {
                        match self.remote_submit_get(
                            RemoteKind::ProductsDispatched,
                            "products",
                            "/v1/products/dispatched".to_string(),
                        ) {
                            SubmitResult::Flight(_) => {}
                            SubmitResult::Gated(_) | SubmitResult::Refused(_) => {
                                self.finish_products_list();
                            }
                        }
                    } else {
                        self.finish_products_list();
                    }
                }
                Err(_) => {
                    self.products.list_state = CallState::Idle;
                    self.products.list_partial = None;
                    if self.products.stale {
                        self.reread_products();
                    }
                }
            },
            RemoteKind::ProductsDispatched => {
                // Merge the server-dispatched catalog into the
                // same wall (user ruling 2026-11-30: one wall, no
                // origin split). Rows the library already holds
                // win by id — they are the cached copies. Any
                // failure (offline, signed out, the enterprise
                // 产品下发 gate shut server-side) just leaves the
                // wall with what it has: the gate's hint lives in
                // settings, never as a prompt here.
                if let Ok(v) = ev.outcome {
                    if let Some(items) = self.products.list_partial.as_mut() {
                        let held: Vec<String> = items.iter().map(|p| s(p, "id")).collect();
                        for mut p in v["products"].as_array().cloned().unwrap_or_default() {
                            if held.contains(&s(&p, "id")) {
                                continue;
                            }
                            // The dispatched payload carries the
                            // full materials; the wall row wants
                            // the counts the local list computes.
                            let mats = p["materials"].as_array().cloned().unwrap_or_default();
                            p["material_count"] = json!(mats.len());
                            let mut kinds = serde_json::Map::new();
                            for m in &mats {
                                let k = s(m, "kind");
                                let n = kinds.get(&k).and_then(|x| x.as_i64()).unwrap_or(0);
                                kinds.insert(k, json!(n + 1));
                            }
                            p["material_kinds"] = Value::Object(kinds);
                            p["_remote"] = json!(true);
                            items.push(p);
                        }
                    }
                }
                self.finish_products_list();
            }
            RemoteKind::ProductsFolders => {
                if let Ok(v) = ev.outcome {
                    self.products.folders =
                        v["folders"].as_array().cloned().unwrap_or_default();
                }
            }
            RemoteKind::ProductsDetail => {
                // The detail open's fill-in: land the payload
                // on the frame that asked for it (still
                // standing, still waiting), seeding the
                // header drafts; a failure retires the frame
                // (or unwedges it if covered) with the
                // synchronous open failure message.
                let pid = ev.res_key.clone();
                match ev.outcome {
                    Ok(detail) => {
                        for frame in self.products.stack.iter_mut() {
                            if let ProductsFrame::Detail(d) = frame {
                                if d.product_id == pid && d.open_in_flight {
                                    d.name_draft = s(&detail["product"], "name");
                                    d.intro_draft = s(&detail["product"], "intro");
                                    d.detail = detail;
                                    d.open_in_flight = false;
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let mut retired = false;
                        let is_top = matches!(
                            self.products.stack.top(),
                            ProductsFrame::Detail(d)
                                if d.product_id == pid && d.open_in_flight
                        );
                        if is_top {
                            self.products.stack.pop();
                            retired = true;
                        } else {
                            for frame in self.products.stack.iter_mut() {
                                if let ProductsFrame::Detail(d) = frame {
                                    if d.product_id == pid && d.open_in_flight {
                                        d.open_in_flight = false;
                                        retired = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if retired {
                            self.msg = format!("打开产品失败：{}", e.into_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Close out one products reread pass (async P1-B): the
    /// held rows become the wall's rows, the slot frees, and
    /// a `stale` re-armed mid-flight buys one more pass.
    fn finish_products_list(&mut self) {
        if let Some(items) = self.products.list_partial.take() {
            self.products.items = items;
        }
        self.products.list_state = CallState::Idle;
        if self.products.stale {
            self.reread_products();
        }
    }

    /// Cache a server-dispatched product (the showroom deck
    /// card's 缓存 posture, product form): fetch the full
    /// server payload and land it in the local library through
    /// the local cache route, so the product and its material
    /// rows open offline. The materials' targets keep their
    /// own posture — a referenced deck still follows the
    /// showroom cache, a PDF its path, a link its URL.
    pub(super) fn pd_cache_product(&mut self, id: &str, name: &str) {
        // Async P3: the read-then-cache chain rides two TM
        // flights (the detail GET, then the cache POST built
        // from it); the landings run in
        // `on_product_cache_landed` with the sync wording.
        match self.remote_submit_chain(
            RemoteKind::ProductCache,
            &format!("pd-cache:{id}"),
            CallReq::Rest {
                method: "GET".to_string(),
                path: format!("/v1/products/{id}"),
                body: None,
            },
        ) {
            SubmitResult::Flight(tok) => {
                self.pd_cache_ctx.insert(
                    tok,
                    PdCacheCtx {
                        id: id.to_string(),
                        name: name.to_string(),
                        stage: PdCacheStage::Detail,
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("缓存失败：{}", f.into_string());
            }
        }
    }

    /// Uncache: drop the local copy of a dispatched product;
    /// it returns to reference-only and its card offers 缓存
    /// again whenever the server is reachable.
    pub(super) fn pd_uncache_product(&mut self, id: &str, name: &str) {
        match self.call_work(
            "POST",
            &format!("/v1/products/{id}/uncache"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.products.stale = true;
                self.msg = format!("已取消缓存：{name}");
            }
            Err(e) => self.msg = format!("取消缓存失败：{e}"),
        }
    }

    /// Open one product's detail frame (the payload decides
    /// editability: local rows and the owner's own rows are
    /// editable, shared / dispatched rows read-only).
    pub(super) fn open_product_detail(&mut self, product_id: &str) {
        // Async P1-B: the frame pushes at once with an
        // empty detail (its body renders the empty state)
        // and the read rides the TM; the fill-in lands the
        // payload and seeds the header drafts, or retires
        // the frame with the synchronous failure message.
        self.products
            .stack
            .push(ProductsFrame::Detail(ProductDetailState {
                product_id: product_id.to_string(),
                detail: json!({}),
                open_in_flight: true,
                name_draft: String::new(),
                intro_draft: String::new(),
                mat_tab: 0,
                pdf_title: String::new(),
                pdf_path: String::new(),
                link_title: String::new(),
                link_url: String::new(),
                confirm_delete_material: None,
                confirm_delete_product: false,
            }));
        match self.remote_submit_work_get(
            RemoteKind::ProductsDetail,
            product_id,
            format!("/v1/products/{product_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_products_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::ProductsDetail,
                    res_key: product_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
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
        // No source rows (user ruling 2026-11-30): the wall
        // does not split 服务器下发 / 我的, and the enterprise
        // hint about 产品下发 lives only in the settings page's
        // enterprise section — the sidebar is search + the
        // folder tree, nothing else.
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.products.search)
                .hint_text(tr("搜索产品"))
                .desired_width(ui.available_width()),
        );
        ui.add_space(10.0);
        // Folder header row, in the folder-tree sidebars'
        // form (sr_folder_header; user ruling 2026-12-01):
        // a weak 12px label on the left and the create action
        // at the row's right end as the same FolderPlus icon
        // button the page board uses (28x28, 15px glyph,
        // 「新建文件夹」 on hover) — not a text small_button.
        // The page header's second button （同步服务器目录）
        // has no product counterpart: product folders live in
        // their own /v1/product-folders domain, outside the
        // shared folder-sync system, so there is nothing to
        // sync from here. The label keeps the product
        // domain's own word 文件夹.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr("文件夹"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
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
        // Dual-state rows (user ruling 2026-12-04), the
        // product tree's own form of the shared caliber:
        // a plain click selects (create target / delete
        // focus), retires any filter and registers the
        // wall's scroll landing; a double-click anchors
        // the filter on the row's folder — drawn with the
        // shared tree's anchor mark, a short accent bar at
        // the row's right edge.
        let paint_anchor = |ui: &egui::Ui, rect: egui::Rect| {
            let bar = egui::Rect::from_min_max(
                egui::pos2(rect.max.x - 6.0, rect.center().y - 7.0),
                egui::pos2(rect.max.x - 3.0, rect.center().y + 7.0),
            );
            ui.painter().rect_filled(bar, 2.0, palette_color(ACCENT));
        };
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
            self.products.folder_filter = None;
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
            let resp = tree_row(
                ui,
                self.products.folder_sel.as_deref() == Some(fid.as_str()),
                0.0,
                Some(ChromeIcon::Folder),
                &format!("{} · {}", s(&f, "name"), count),
                12.5,
            );
            if self.products.folder_filter.as_deref() == Some(fid.as_str()) {
                paint_anchor(ui, resp.rect);
            }
            if resp.double_clicked() {
                self.products.folder_sel = Some(fid.clone());
                self.products.folder_filter = Some(fid);
                self.products.stack.pop_to(0);
            } else if resp.clicked() {
                self.products.folder_sel = Some(fid.clone());
                self.products.folder_filter = None;
                self.products.folder_scroll = Some(fid);
                self.products.stack.pop_to(0);
            }
        }
        let unfiled = self
            .products
            .items
            .iter()
            .filter(|p| p["folder_id"].is_null())
            .count();
        let resp = tree_row(
            ui,
            self.products.folder_sel.as_deref() == Some(""),
            0.0,
            Some(ChromeIcon::Folder),
            &format!("未分组 · {unfiled}"),
            12.5,
        );
        if self.products.folder_filter.as_deref() == Some("") {
            paint_anchor(ui, resp.rect);
        }
        if resp.double_clicked() {
            self.products.folder_sel = Some(String::new());
            self.products.folder_filter = Some(String::new());
            self.products.stack.pop_to(0);
        } else if resp.clicked() {
            self.products.folder_sel = Some(String::new());
            self.products.folder_filter = None;
            self.products.folder_scroll = Some(String::new());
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
                            if self.products.folder_filter.as_deref() == Some(fid.as_str()) {
                                self.products.folder_filter = None;
                            }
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
            // The filter anchor narrows the list (dual-state
            // tree, user ruling 2026-12-04); the plain
            // selection no longer does.
            .filter(|p| match &self.products.folder_filter {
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
        // The sidebar click's one-shot scroll landing
        // (dual-state tree, user ruling 2026-12-04), spent
        // on the matching group inside the scroll area
        // below.
        let scroll_target = self.products.folder_scroll.take();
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
        // Folder-grouped flow (user ruling 2026-12-01): the
        // wall takes the page board's content-box form — each
        // folder's products render as one block under a folder
        // title row, instead of one flat grid. The shown set
        // carries its folder titles: with no filter anchor,
        // every non-empty folder group renders in sidebar
        // order plus the unfiled products as one untitled
        // closing group (the page flow's folder-less group
        // wears no fake title either); a folder anchor shows
        // its own title row, and the 未分组 anchor shows no
        // title. Under the dual-state tree (user ruling
        // 2026-12-04) the grouping keys on the filter anchor,
        // not the selection — the selection stays the create
        // target and the delete focus only. A product whose
        // folder_id points at a folder the list no longer
        // holds joins the unfiled group, so the unfiltered
        // wall never drops a card the flat grid showed.
        // Each group also carries its folder id (None for
        // the unfiled group) so the scroll landing can find
        // its group.
        let groups: Vec<(Option<String>, Option<String>, Vec<Value>)> =
            match &self.products.folder_filter {
                None => {
                    let mut out: Vec<(Option<String>, Option<String>, Vec<Value>)> = Vec::new();
                    for f in &self.products.folders {
                        let fid = s(f, "id");
                        let group: Vec<Value> = items
                            .iter()
                            .filter(|p| s(p, "folder_id") == fid)
                            .cloned()
                            .collect();
                        if !group.is_empty() {
                            out.push((Some(fid), Some(s(f, "name")), group));
                        }
                    }
                    let unfiled: Vec<Value> = items
                        .iter()
                        .filter(|p| {
                            let fid = s(p, "folder_id");
                            fid.is_empty()
                                || !self
                                    .products
                                    .folders
                                    .iter()
                                    .any(|f| s(f, "id") == fid)
                        })
                        .cloned()
                        .collect();
                    if !unfiled.is_empty() {
                        out.push((None, None, unfiled));
                    }
                    out
                }
                Some(fid) if fid.is_empty() => vec![(None, None, items.clone())],
                Some(fid) => {
                    let name = self.product_folder_name(fid);
                    let title = if name.is_empty() { None } else { Some(name) };
                    vec![(Some(fid.clone()), title, items.clone())]
                }
            };
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            let (columns, width) = showroom_columns(ui, 280.0);
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for (gi, (gfid, title, group)) in groups.iter().enumerate() {
                if gi > 0 {
                    ui.add_space(14.0);
                }
                if let Some(want) = &scroll_target {
                    // The click's landing: this group is the
                    // one the sidebar click named (the
                    // unfiled group answers to "").
                    let hit = match gfid {
                        None => want.is_empty(),
                        Some(f) => f == want,
                    };
                    if hit {
                        ui.scroll_to_rect(ui.cursor(), Some(egui::Align::TOP));
                    }
                }
                if let Some(name) = title {
                    // The folder title row, in the page wall's
                    // flow_folder_header form at depth 0: the
                    // folder name strong at 15px, then 6px and
                    // a full-width 1px separator rule under it.
                    // Product folders carry no note field and
                    // no wall rename, so the header's note slot
                    // and double-click editor have no product
                    // counterpart and are not fabricated here.
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(name)
                                .strong()
                                .size(15.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                    ui.add_space(6.0);
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 1.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rect, 0.0, palette_color(SEPARATOR));
                }
                for row in group.chunks(columns.max(1)) {
                    ui.horizontal_top(|ui| {
                        for p in row {
                            self.pd_product_card(ui, p, width, &order);
                        }
                    });
                }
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
    /// product body — a material-composition line and a tag
    /// row — in place of the deck card's page count and status
    /// chips. A dispatched product's tag row leads with the
    /// cloud tag (never an origin chip), and its body carries
    /// the cache action row in the showroom deck card's
    /// posture.
    fn pd_product_card(&mut self, ui: &mut egui::Ui, p: &Value, width: f32, order: &[String]) {
        let id = s(p, "id");
        let name = s(p, "name");
        let cover = s(p, "cover_ref");
        let origin = s(p, "origin");
        // A dispatched product whose row this library served
        // is a cached copy; a `_remote` row is reference-only.
        let cached = p["_local"].as_bool().unwrap_or(false);
        let intro = s(p, "intro");
        let mc = i(p, "material_count");
        let kinds = p["material_kinds"].clone();
        let info = if mc > 0 {
            let mut parts = vec![craft_i18n::fmt(tr("{n} 个材料"), &[("n", &mc.to_string())])];
            for (key, template) in [("ppt", "{n} 演示"), ("pdf", "{n} 文档"), ("link", "{n} 链接")] {
                let n = i(&kinds, key);
                if n > 0 {
                    parts.push(craft_i18n::fmt(tr(template), &[("n", &n.to_string())]));
                }
            }
            parts.join(" · ")
        } else if !intro.is_empty() {
            intro.clone()
        } else {
            tr("暂无材料").to_string()
        };
        let folder_name = {
            let fid = s(p, "folder_id");
            if fid.is_empty() {
                String::new()
            } else {
                self.product_folder_name(&fid)
            }
        };
        let selected = if self.products.multi.is_empty() {
            self.products.selected.as_deref() == Some(id.as_str())
        } else {
            self.products.multi.contains(&id)
        };
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                min_height: width * 9.0 / 16.0 + CARD_BODY_H,
                title: &name,
                cover: &cover,
                cover_page: 0,
                selected,
                scope: None,
                variant: CardVariant::Normal,
            },
            |app, ui| {
                ui.label(
                    egui::RichText::new(info)
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                card_tag_row(ui, None, |ui| {
                    if origin == "admin" {
                        pd_cloud_tag(ui);
                    }
                    if !folder_name.is_empty() {
                        chip(ui, &folder_name, palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                    }
                    // Review mark on the version the
                    // card face presents (its cover
                    // version, `cover_ref`): the
                    // version-level reminder propagated
                    // up to the product card (user
                    // ruling 2026-12-04 22:38).
                    app.paint_review_chip_for(ui, &cover);
                });
                if origin == "admin" {
                    // The cache row, in the showroom plaza
                    // card's posture: the download tool slot
                    // reads 缓存到本地 until the product is
                    // cached, then 已缓存（点击更新缓存） with
                    // the slot accent-filled; 取消缓存 beside
                    // it drops the local copy. Offline and
                    // uncached there is nothing to offer, so
                    // the row stays away (the plaza card's own
                    // gating).
                    if cached {
                        ui.horizontal(|ui| {
                            if app.tool_slot(
                                ui,
                                true,
                                true,
                                tr("已缓存（点击更新缓存）"),
                                ChromeIcon::Download,
                            ) {
                                app.pd_cache_product(&id, &name);
                            }
                            if text_action(ui, tr("取消缓存"), palette_color(TEXT_WEAK), 12.0) {
                                app.pd_uncache_product(&id, &name);
                            }
                        });
                    } else if app.org_online() {
                        ui.horizontal(|ui| {
                            if app.tool_slot(ui, true, false, tr("缓存到本地"), ChromeIcon::Download)
                            {
                                app.pd_cache_product(&id, &name);
                            }
                        });
                    }
                }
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
        // A dispatched product stays read-only even when a
        // cached copy sits in this library (phase-1 posture:
        // shared / dispatched rows read-only) — the copy is
        // removed through the card's 取消缓存， never edited
        // into divergence from the catalog.
        if s(&st.detail["product"], "origin") == "admin" {
            return false;
        }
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
                    pd_cloud_tag(ui);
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

        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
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
        // Review mark (user ruling 2026-12-04 22:38): a
        // ppt material presents its target's cover version
        // in this row — a deck's first-page version, an
        // index's cover version — and the row wears that
        // version's reminder chip when it carries one.
        // PDF / link materials present no version and
        // never carry the chip.
        let mat_mark = if kind == "ppt" {
            let vid = match s(m, "ref_kind").as_str() {
                "deck" => self.pd_deck_cover_version(&s(m, "ref_id")),
                "index" => {
                    let v = self.cover_vid(&s(m, "ref_id"));
                    if v.is_empty() {
                        None
                    } else {
                        Some(v)
                    }
                }
                _ => None,
            };
            vid.and_then(|v| self.review_mark_source(&v))
        } else {
            None
        };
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
                    if let Some(src) = &mat_mark {
                        Self::paint_review_chip(ui, src);
                        ui.add_space(6.0);
                    }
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


/// Product page state (product module phase 1, 2026-11-30):
/// the wall's folder selection and search, the product list
/// cache the wall renders, and the drill stack. The wall does
/// not split by origin (user ruling 2026-11-30): local and
/// server-dispatched products share one wall; a dispatched
/// card carries a cloud tag, and its row says whether this
/// library holds a cached copy (`_local`) or only the server
/// reference (`_remote`) — both stamps are client-side only,
/// set by reread_products.
/// Products are working data served through call_work (the
/// local library first, REST for products this library does
/// not hold — shared or dispatched ones).
pub(super) struct ProductsState {
    /// Folder selection: None = every folder; Some(id) = that
    /// folder; Some("") = 未分组 (folder_id null). Under the
    /// dual-state tree (user ruling 2026-12-04) this is the
    /// plain selection only — the create target and the
    /// delete focus; it no longer filters the wall.
    pub(super) folder_sel: Option<String>,
    /// The folder tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): set by a double-click on a
    /// folder row (product folders are flat, so the anchor's
    /// subtree is the folder itself; Some("") anchors on
    /// 未分组）, cleared by any plain click. While it is
    /// Some, the wall and the item filter narrow to it.
    pub(super) folder_filter: Option<String>,
    /// One-shot scroll intent for the wall (a plain folder
    /// click): the folder id to land on, "" for the 未分组
    /// group. Taken by pd_wall on its next render.
    pub(super) folder_scroll: Option<String>,
    pub(super) search: String,
    /// The product list cache (list payload rows, each with
    /// material_count). Fed by reread_products.
    pub(super) items: Vec<Value>,
    pub(super) folders: Vec<Value>,
    /// Set whenever the list may have changed; the wall takes
    /// it on entry and after every mutation.
    pub(super) stale: bool,
    /// Async P1-B: the standing reread's slot (the list leg
    /// chains into the dispatched leg before the wall's rows
    /// are replaced).
    pub(super) list_state: CallState<()>,
    /// Async P1-B: the list leg's rows, held while the
    /// dispatched leg is in flight — the merge that used to
    /// run inline in `reread_products` runs in the fill-in
    /// over exactly these rows.
    pub(super) list_partial: Option<Vec<Value>>,
    pub(super) selected: Option<String>,
    /// Ctrl/⌘ multi-selection under the shared selection model.
    pub(super) multi: Vec<String>,
    /// Card rects of the current wall render (blank-click hit
    /// test), rebuilt by every wall render.
    pub(super) frame_rects: Vec<egui::Rect>,
    pub(super) create_open: bool,
    pub(super) create_name: String,
    pub(super) create_intro: String,
    pub(super) folder_create_open: bool,
    pub(super) folder_name: String,
    pub(super) stack: NavStack<ProductsFrame>,
}

impl Default for ProductsState {
    fn default() -> Self {
        Self {
            folder_sel: None,
            folder_filter: None,
            folder_scroll: None,
            search: String::new(),
            items: Vec::new(),
            folders: Vec::new(),
            stale: true,
            list_state: CallState::Idle,
            list_partial: None,
            selected: None,
            multi: Vec::new(),
            frame_rects: Vec::new(),
            create_open: false,
            create_name: String::new(),
            create_intro: String::new(),
            folder_create_open: false,
            folder_name: String::new(),
            stack: NavStack::new(ProductsFrame::Wall),
        }
    }
}

/// One frame of the product drill stack: the wall, or one
/// product's detail (materials aggregate).
pub(super) enum ProductsFrame {
    Wall,
    Detail(ProductDetailState),
}

/// The open product's detail frame state: the detail payload
/// ({product, materials, local?}) plus the add-material form
/// drafts. The frame owns its drafts (drill-down discipline).
pub(super) struct ProductDetailState {
    pub(super) product_id: String,
    pub(super) detail: Value,
    /// Async P1-B: the open read is in flight; the frame
    /// renders its empty-detail body until the fill-in
    /// lands the payload (or retires the frame).
    pub(super) open_in_flight: bool,
    /// Header edit drafts (name / intro), seeded from the
    /// payload at open time.
    pub(super) name_draft: String,
    pub(super) intro_draft: String,
    /// Add-material tab: 0 = 演示/索引, 1 = PDF 文档, 2 = 链接.
    pub(super) mat_tab: usize,
    pub(super) pdf_title: String,
    pub(super) pdf_path: String,
    pub(super) link_title: String,
    pub(super) link_url: String,
    /// Material id armed for the two-step inline delete.
    pub(super) confirm_delete_material: Option<String>,
    pub(super) confirm_delete_product: bool,
}

/// Async P3: the product-cache chain's continuation — the
/// product id/name the sync seat held on its stack, and
/// which leg the flight was.
pub(super) struct PdCacheCtx {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) stage: PdCacheStage,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PdCacheStage {
    Detail,
    Cache,
}

impl App {
    /// The product-cache chain's landing (async P3): leg 1
    /// builds the cache body from the detail payload and
    /// submits leg 2; leg 2 lands the sync seat's outcome
    /// lines verbatim.
    pub(super) fn on_product_cache_landed(
        &mut self,
        ev: RemoteEvent,
        ctx: Option<PdCacheCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        match ctx.stage {
            PdCacheStage::Detail => match ev.outcome {
                Ok(detail) => {
                    let body = json!({
                        "product": detail["product"].clone(),
                        "materials": detail["materials"].clone(),
                    });
                    match self.remote_submit_work(
                        RemoteKind::ProductCache,
                        &format!("pd-cache:{}", ctx.id),
                        "POST",
                        format!("/v1/products/{}/cache", ctx.id),
                        Some(body),
                        None,
                    ) {
                        SubmitResult::Flight(tok) => {
                            self.pd_cache_ctx.insert(
                                tok,
                                PdCacheCtx {
                                    stage: PdCacheStage::Cache,
                                    ..ctx
                                },
                            );
                        }
                        SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                            self.msg =
                                format!("缓存失败：{}", f.into_string());
                        }
                    }
                }
                Err(f) => {
                    self.msg = format!("缓存失败：{}", f.into_string());
                }
            },
            PdCacheStage::Cache => match ev.outcome {
                Ok(_) => {
                    self.products.stale = true;
                    self.msg = format!("已缓存到本地：{}", ctx.name);
                }
                Err(f) => {
                    self.msg = format!("缓存失败：{}", f.into_string());
                }
            },
        }
    }
}
