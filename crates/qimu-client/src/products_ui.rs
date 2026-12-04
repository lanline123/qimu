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
                view_lang: None,
                lang_stand: String::new(),
                lang_src: None,
                lang_avail: None,
                lang_present: None,
                lang_results: Vec::new(),
                lang_pending: 0,
                lang_apply_seq: 0,
                lang_probe_started: false,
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
        // Language probe trigger: once per detail load,
        // after the open read has landed (the deck face
        // probes on open the same way).
        let want_probe = matches!(
            self.products.stack.top(),
            ProductsFrame::Detail(d)
                if !d.open_in_flight
                    && d.detail.get("product").is_some_and(|p| p.is_object())
                    && !d.lang_probe_started
        );
        if want_probe {
            self.probe_product_lang();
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
        // Wall language-follow (user ruling 2026-12-04):
        // fill any cover this preference has not
        // resolved yet — the cache is keyed by (product,
        // language), so a preference change re-resolves
        // on the next render instead of serving a stale
        // cover (the index wall's cover discipline).
        if self.local.is_some() {
            let pref = self.pref_lang();
            let missing: Vec<Value> = self
                .products
                .items
                .iter()
                .filter(|p| {
                    !s(p, "cover_ref").is_empty()
                        && !self.pd_covers.contains_key(&(s(p, "id"), pref.clone()))
                })
                .cloned()
                .collect();
            for p in missing {
                let resolved = self.pd_cover_resolve(&p);
                self.pd_covers.insert((s(&p, "id"), pref.clone()), resolved);
            }
        }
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
        // The cover the card presents under the current
        // presentation language (wall language-follow):
        // the preference-resolved counterpart of
        // cover_ref, or cover_ref itself while no
        // resolution stands.
        let cover_pair = self.pd_cover_of(p);
        let cover = cover_pair.vid.clone();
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
                    // version, as resolved above): the
                    // version-level reminder propagated
                    // up to the product card (user
                    // ruling 2026-12-04 22:38).
                    app.paint_review_chip_for(ui, &cover);
                    // Fallback presentation (the
                    // preference has no counterpart;
                    // the cover stands in the first
                    // language): the wall 缺译 mark,
                    // the index wall's own chip (user
                    // ruling 2026-12-04).
                    if cover_pair.fell_back && !cover.is_empty() {
                        chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                    }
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
        // A reload lands back on the standing
        // presentation (the index face's discipline: the
        // switch is not remembered) and re-arms the
        // probe; an apply still in flight voids by the
        // sequence bump.
        st.view_lang = None;
        st.lang_present = None;
        st.lang_results = Vec::new();
        st.lang_pending = 0;
        st.lang_apply_seq += 1;
        st.lang_src = None;
        st.lang_avail = None;
        st.lang_probe_started = false;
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

    /// Probe the top product detail's switchable
    /// languages (the deck face's probe, material by
    /// material): build every ppt material's resolve
    /// inputs — a deck material from its item payload
    /// by the deck face's own assembly, an index
    /// material from the local index detail by the
    /// index face's — then ONE harvest lang-resolve
    /// over the union (no target language), whose
    /// available-languages answer lands in
    /// `on_products_lang_landed`. Any ppt material
    /// that cannot be addressed exactly leaves the
    /// whole face unswitchable (lang_src stays None),
    /// and a harvest the local route does not answer
    /// leaves lang_avail None: the toolbar renders the
    /// two states as their own disabled wordings, the
    /// deck face's caliber.
    pub(super) fn probe_product_lang(&mut self) {
        let (pid, materials) = match self.products.stack.top() {
            ProductsFrame::Detail(d) => (
                d.product_id.clone(),
                d.detail["materials"].as_array().cloned().unwrap_or_default(),
            ),
            _ => return,
        };
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            d.lang_probe_started = true;
        }
        let mut srcs: Vec<PdMatSrc> = Vec::new();
        let mut all_items: Vec<Value> = Vec::new();
        let mut addressable = true;
        for m in &materials {
            let mid = s(m, "id");
            if s(m, "kind") != "ppt" {
                // PDF / link materials are
                // language-neutral: no resolve inputs,
                // they present verbatim in every
                // language.
                srcs.push(PdMatSrc {
                    mat_id: mid,
                    items: Vec::new(),
                    published: false,
                    stand_cover: String::new(),
                });
                continue;
            }
            match s(m, "ref_kind").as_str() {
                "deck" => {
                    let ref_id = s(m, "ref_id");
                    let item = self
                        .showroom_live
                        .iter()
                        .chain(self.local_showroom.iter())
                        .find(|it| s(it, "id") == ref_id)
                        .cloned();
                    let Some(item) = item else {
                        addressable = false;
                        break;
                    };
                    let pages = showroom_pages(&item);
                    let Some((items, _spans)) = deck_lang_src(&item, &pages) else {
                        addressable = false;
                        break;
                    };
                    all_items.extend(items.iter().cloned());
                    srcs.push(PdMatSrc {
                        mat_id: mid,
                        items,
                        // A live deck is a published
                        // face: its switch rides the
                        // published resolution, the deck
                        // face's own rule.
                        published: s(&item, "state") == "live",
                        stand_cover: self.pd_deck_cover_version(&ref_id).unwrap_or_default(),
                    });
                }
                "index" => {
                    let ref_id = s(m, "ref_id");
                    let detail = self
                        .local
                        .as_ref()
                        .and_then(|l| l.index_detail(&ref_id, "main"));
                    let Some(detail) = detail else {
                        addressable = false;
                        break;
                    };
                    // The index face's own item assembly
                    // (its lang_switch_items): the
                    // pinned version, plus its excerpt
                    // page ids when the entry carries
                    // any.
                    let items: Vec<Value> = detail["resolved_entries"]
                        .as_array()
                        .map(|rows| {
                            rows.iter()
                                .map(|row| {
                                    let ver =
                                        row.get("resolved").cloned().unwrap_or(Value::Null);
                                    let mut item = json!({ "version_id": s(&ver, "id") });
                                    if let Some(slots) = row
                                        .get("entry")
                                        .and_then(|e| e.get("excerpt_slots"))
                                        .and_then(|x| x.as_array())
                                        .filter(|a| !a.is_empty())
                                    {
                                        item["pages"] = Value::Array(slots.clone());
                                    }
                                    item
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    all_items.extend(items.iter().cloned());
                    srcs.push(PdMatSrc {
                        mat_id: mid,
                        items,
                        published: false,
                        stand_cover: self.cover_vid(&ref_id),
                    });
                }
                _ => {
                    srcs.push(PdMatSrc {
                        mat_id: mid,
                        items: Vec::new(),
                        published: false,
                        stand_cover: String::new(),
                    });
                }
            }
        }
        if !addressable {
            return;
        }
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            if d.product_id == pid {
                d.lang_src = Some(srcs);
            }
        }
        if all_items.is_empty() {
            if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
                if d.product_id == pid {
                    d.lang_avail = Some(Vec::new());
                }
            }
            return;
        }
        let ctx = PdLangCtx {
            product_id: pid.clone(),
            mat_id: String::new(),
            seq: 0,
            target: String::new(),
        };
        match self.remote_submit_work_query(
            RemoteKind::ProductLangProbe,
            &pid,
            "/v1/lang-resolve".to_string(),
            json!({ "items": all_items }),
        ) {
            SubmitResult::Flight(tok) => {
                self.pd_lang_ctx.insert(tok, ctx);
            }
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_products_lang_landed(
                    RemoteEvent {
                        token: 0,
                        kind: RemoteKind::ProductLangProbe,
                        res_key: pid,
                        session_gen: self.session_gen,
                        knocked: false,
                        outcome: Err(fail),
                    },
                    Some(ctx),
                );
            }
        }
    }

    /// Apply (or, with None, clear) the top product
    /// detail's language switch: every ppt material
    /// re-resolves against the target language through
    /// the standing lang-resolve route — a published
    /// material (a live deck) through the published
    /// resolution, the rest through the working one —
    /// and the rows re-present when every material has
    /// landed. Nothing is written: the product, its
    /// materials and the store are untouched, and
    /// clearing restores the standing presentation
    /// exactly.
    pub(super) fn pd_lang_switch(&mut self, target: Option<String>) {
        let pid = match self.products.stack.top() {
            ProductsFrame::Detail(d) => d.product_id.clone(),
            _ => return,
        };
        let Some(target) = target else {
            if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
                if d.product_id == pid {
                    d.lang_apply_seq += 1;
                    d.lang_pending = 0;
                    d.lang_results = Vec::new();
                    d.view_lang = None;
                    d.lang_present = None;
                }
            }
            self.say("已切回原文");
            return;
        };
        let srcs = match self.products.stack.top() {
            ProductsFrame::Detail(d) => d.lang_src.clone(),
            _ => None,
        };
        let Some(srcs) = srcs else { return };
        let stand_now = self.pref_lang();
        let seq = match self.products.stack.top_mut() {
            ProductsFrame::Detail(d) if d.product_id == pid => {
                d.lang_apply_seq += 1;
                // The standing language is captured at
                // the first apply; a switch-to-switch
                // keeps the original standing language
                // (the deck face's own language never
                // moves either).
                if d.view_lang.is_none() {
                    d.lang_stand = stand_now;
                }
                d.lang_apply_seq
            }
            _ => return,
        };
        let priority_lang = self
            .lang_priority_codes()
            .into_iter()
            .next()
            .unwrap_or_default();
        let mut results: Vec<Option<PdMatPresent>> = vec![None; srcs.len()];
        let mut pending = 0usize;
        let mut failed: Option<String> = None;
        for (idx, src) in srcs.iter().enumerate() {
            if src.items.is_empty() {
                results[idx] = Some(PdMatPresent {
                    cover_vid: src.stand_cover.clone(),
                    mark: Some(LangSwitchMark::Kept),
                });
                continue;
            }
            let mut body = json!({ "lang": target, "items": src.items });
            if src.published {
                body["mode"] = json!("published");
                body["priority_lang"] = json!(priority_lang);
            }
            match self.remote_submit_work_query(
                RemoteKind::ProductLangApply,
                &format!("{pid}:{}", src.mat_id),
                "/v1/lang-resolve".to_string(),
                body,
            ) {
                SubmitResult::Flight(tok) => {
                    self.pd_lang_ctx.insert(
                        tok,
                        PdLangCtx {
                            product_id: pid.clone(),
                            mat_id: src.mat_id.clone(),
                            seq,
                            target: target.clone(),
                        },
                    );
                    pending += 1;
                }
                SubmitResult::Gated(f) | SubmitResult::Refused(f) => {
                    failed = Some(f.into_string());
                    break;
                }
            }
        }
        if let Some(e) = failed {
            // Void the flights already submitted (the
            // sequence bump strands their landings) and
            // report in the index/deck failure shape.
            if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
                if d.product_id == pid {
                    d.lang_apply_seq += 1;
                    d.lang_pending = 0;
                    d.lang_results = Vec::new();
                }
            }
            self.msg = format!("语言切换失败：{}", e);
            return;
        }
        let done = pending == 0;
        if let ProductsFrame::Detail(d) = self.products.stack.top_mut() {
            if d.product_id == pid {
                d.lang_results = results;
                d.lang_pending = pending;
                if done {
                    d.lang_present = Some(
                        d.lang_results
                            .iter()
                            .map(|r| {
                                r.clone().unwrap_or(PdMatPresent {
                                    cover_vid: String::new(),
                                    mark: None,
                                })
                            })
                            .collect(),
                    );
                    d.view_lang = Some(target.clone());
                }
            }
        }
        if done {
            self.say(format!(
                "已切换为{}视图（只读）",
                self.lang_list_name(&target)
            ));
        }
    }

    /// The product language probe / apply landings
    /// (async P1-B fill-ins): the probe's harvest answer
    /// fills the frame's available languages; each
    /// apply landing fills its material's slot, and
    /// the last one stands the switched view up whole.
    pub(super) fn on_products_lang_landed(
        &mut self,
        ev: RemoteEvent,
        ctx: Option<PdLangCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        match ev.kind {
            RemoteKind::ProductLangProbe => {
                let avail = ev.outcome.ok().map(|out| {
                    let mut codes: Vec<String> = Vec::new();
                    for c in out["available_langs"].as_array().into_iter().flatten() {
                        let code = lang_code_of(c.as_str().unwrap_or_default());
                        if !code.is_empty() && !codes.contains(&code) {
                            codes.push(code);
                        }
                    }
                    codes
                });
                if let Some(avail) = avail {
                    for frame in self.products.stack.iter_mut() {
                        if let ProductsFrame::Detail(d) = frame {
                            if d.product_id == ctx.product_id {
                                d.lang_avail = Some(avail.clone());
                                break;
                            }
                        }
                    }
                }
            }
            RemoteKind::ProductLangApply => {
                let mut finished: Option<String> = None;
                let mut failed: Option<String> = None;
                for frame in self.products.stack.iter_mut() {
                    let ProductsFrame::Detail(d) = frame else {
                        continue;
                    };
                    if d.product_id != ctx.product_id {
                        continue;
                    }
                    if d.lang_apply_seq != ctx.seq || d.lang_pending == 0 {
                        return;
                    }
                    match ev.outcome {
                        Ok(outcome) => {
                            let src = d
                                .lang_src
                                .as_ref()
                                .and_then(|srcs| {
                                    srcs.iter().find(|x| x.mat_id == ctx.mat_id).cloned()
                                });
                            let Some(src) = src else { return };
                            let pos = d
                                .lang_src
                                .as_ref()
                                .and_then(|srcs| {
                                    srcs.iter().position(|x| x.mat_id == ctx.mat_id)
                                })
                                .unwrap_or(usize::MAX);
                            let present =
                                Self::pd_present_from_outcome(&outcome, &src, &ctx.target);
                            if let Some(slot) = d.lang_results.get_mut(pos) {
                                *slot = Some(present);
                            }
                            d.lang_pending -= 1;
                            if d.lang_pending == 0 {
                                d.lang_present = Some(
                                    d.lang_results
                                        .iter()
                                        .map(|r| {
                                            r.clone().unwrap_or(PdMatPresent {
                                                cover_vid: String::new(),
                                                mark: None,
                                            })
                                        })
                                        .collect(),
                                );
                                d.view_lang = Some(ctx.target.clone());
                                finished = Some(ctx.target.clone());
                            }
                        }
                        Err(e) => {
                            d.lang_pending = 0;
                            d.lang_results = Vec::new();
                            failed = Some(e.into_string());
                        }
                    }
                    break;
                }
                if let Some(e) = failed {
                    self.msg = format!("语言切换失败：{}", e);
                } else if let Some(target) = finished {
                    self.say(format!(
                        "已切换为{}视图（只读）",
                        self.lang_list_name(&target)
                    ));
                }
            }
            _ => {}
        }
    }

    /// Roll one material's resolve outcome up to its
    /// row presentation: the index face's per-entry
    /// dispositions, aggregated over the material's
    /// entries. The presented cover follows the first
    /// entry — bound lands on its counterpart's home
    /// version, everything else stands on the anchor
    /// version. A published material's bound entry
    /// whose landed version wears a language other
    /// than the target is the published face's
    /// substitute presentation (user ruling
    /// 2026-12-04 01:09): it counts as missing, the
    /// deck landing's own rule.
    fn pd_present_from_outcome(
        outcome: &Value,
        src: &PdMatSrc,
        target: &str,
    ) -> PdMatPresent {
        let anchor = src
            .items
            .first()
            .map(|it| s(it, "version_id"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| src.stand_cover.clone());
        let entries = outcome["entries"].as_array().cloned().unwrap_or_default();
        if entries.is_empty() {
            return PdMatPresent {
                cover_vid: anchor,
                mark: Some(LangSwitchMark::Kept),
            };
        }
        let first = &entries[0];
        let cover_vid = if first["state"].as_str() == Some("bound") {
            let hv = s(&first["home"], "version_id");
            if hv.is_empty() {
                anchor.clone()
            } else {
                hv
            }
        } else {
            anchor.clone()
        };
        let target_code = lang_code_of(target);
        let mut any_bound = false;
        let mut any_missing = false;
        let mut any_kept = false;
        let mut any_unavail = false;
        let mut backtracked = false;
        let mut marked = false;
        let mut missing_scattered = true;
        let mut substitute = false;
        for e in &entries {
            match e["state"].as_str().unwrap_or_default() {
                "bound" => {
                    any_bound = true;
                    if e["pairs"]
                        .as_array()
                        .is_some_and(|ps| {
                            ps.iter()
                                .any(|p| p["backtracked"].as_bool() == Some(true))
                        })
                    {
                        backtracked = true;
                    }
                    if src.published
                        && lang_code_of(&s(&e["entry"], "lang")) != target_code
                    {
                        substitute = true;
                    }
                }
                "missing" => {
                    any_missing = true;
                    if e["scattered"].as_bool() != Some(true) {
                        missing_scattered = false;
                    }
                    if e["pairs"]
                        .as_array()
                        .is_some_and(|ps| {
                            ps.iter()
                                .any(|p| p["marked_missing"].as_bool() == Some(true))
                        })
                    {
                        marked = true;
                    }
                }
                "kept" => any_kept = true,
                _ => any_unavail = true,
            }
        }
        let mark = if any_missing || substitute {
            LangSwitchMark::Missing {
                scattered: any_missing && missing_scattered && !substitute,
                marked,
            }
        } else if any_bound {
            LangSwitchMark::Bound { backtracked }
        } else if any_kept {
            LangSwitchMark::Kept
        } else if any_unavail {
            LangSwitchMark::Unavailable
        } else {
            LangSwitchMark::Kept
        };
        PdMatPresent {
            cover_vid,
            mark: Some(mark),
        }
    }

    /// The wall card's cover under the current
    /// presentation language (wall language-follow,
    /// user ruling 2026-12-04): the preference-resolved
    /// cover pair for the product, or the raw cover_ref
    /// while no resolution stands cached.
    fn pd_cover_of(&self, p: &Value) -> IndexCover {
        let pref = self.pref_lang();
        self.pd_covers
            .get(&(s(p, "id"), pref))
            .cloned()
            .unwrap_or_else(|| IndexCover {
                vid: s(p, "cover_ref"),
                fell_back: false,
            })
    }

    /// Resolve one product's cover at the current
    /// preference through the standing cover machinery
    /// (the local store's single-item working
    /// resolution, the index wall's own): bound lands
    /// on the counterpart's home version, kept stands,
    /// missing stands marked fallen-back. A cover the
    /// machinery cannot answer (not in this library)
    /// stands raw and unmarked — the index wall's
    /// payload fallback posture.
    fn pd_cover_resolve(&self, p: &Value) -> IndexCover {
        let cover_ref = s(p, "cover_ref");
        if cover_ref.is_empty() {
            return IndexCover::default();
        }
        let pref = self.pref_lang();
        if pref.is_empty() {
            return IndexCover {
                vid: cover_ref,
                fell_back: false,
            };
        }
        match self
            .local
            .as_ref()
            .and_then(|l| l.index_cover_at_lang(&cover_ref, None, &pref))
        {
            Some((vid, fell_back)) => IndexCover { vid, fell_back },
            None => IndexCover {
                vid: cover_ref,
                fell_back: false,
            },
        }
    }

    /// Returns true when the frame should close (back action
    /// or the product was deleted).
    fn pd_detail(&mut self, ui: &mut egui::Ui, st: &mut ProductDetailState) -> bool {
        let product = st.detail["product"].clone();
        let materials = st.detail["materials"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // Switched view = read-only (the index/deck
        // detail discipline): every write on this face
        // keys off `editable`, so the switch gates it
        // in this one place — the info form, the
        // folder chips, the material delete / set-cover
        // actions, the add-material section and the
        // danger zone all stand down while a switched
        // view stands; 打开 and 返回 stay live.
        let editable = self.pd_detail_editable(st) && st.view_lang.is_none();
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
            for (mi, m) in materials.iter().enumerate() {
                self.pd_material_row(ui, st, m, editable, mi);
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
        pos: usize,
    ) {
        let kind = s(m, "kind");
        // This row's switched presentation (the probe /
        // apply landings' per-material roll-up), when a
        // switched view stands.
        let view_lang = st.view_lang.clone();
        let present = if view_lang.is_some() {
            st.lang_present
                .as_ref()
                .and_then(|list| list.get(pos).cloned())
        } else {
            None
        };
        // (icon, standing name, presented name): the
        // presented name is the referenced object's name
        // resolved in the view language
        // (names-by-language — the view language's slot,
        // the preference's behind it, the standing name
        // last), the deck/index faces' own title rule.
        // PDF / link rows are language-neutral and
        // present verbatim.
        let (icon, standing, caption) = match kind.as_str() {
            "ppt" => {
                let (standing, presented) = match s(m, "ref_kind").as_str() {
                    "deck" => self
                        .showroom_live
                        .iter()
                        .chain(self.local_showroom.iter())
                        .find(|it| s(it, "id") == s(m, "ref_id"))
                        .map(|it| {
                            let standing = s(it, "title");
                            let presented = if present.is_some() {
                                self.obj_name(it, "title", view_lang.as_deref())
                            } else {
                                standing.clone()
                            };
                            (standing, presented)
                        })
                        .unwrap_or_else(|| (s(m, "ref_id"), s(m, "ref_id"))),
                    "index" => self
                        .indexes
                        .iter()
                        .find(|ix| s(ix, "id") == s(m, "ref_id"))
                        .map(|ix| {
                            let standing = s(ix, "name");
                            let presented = if present.is_some() {
                                self.obj_name(ix, "name", view_lang.as_deref())
                            } else {
                                standing.clone()
                            };
                            (standing, presented)
                        })
                        .unwrap_or_else(|| (s(m, "ref_id"), s(m, "ref_id"))),
                    _ => (s(m, "ref_id"), s(m, "ref_id")),
                };
                (ChromeIcon::Showroom, standing, presented)
            }
            "pdf" => (ChromeIcon::Pdf, s(m, "path"), s(m, "path")),
            _ => (ChromeIcon::Link, s(m, "url"), s(m, "url")),
        };
        let title = {
            let t = s(m, "title");
            if t.is_empty() {
                caption.clone()
            } else if present.is_some() && t == standing {
                // The stored title is just the referenced
                // object's own name (the add-material
                // rows seed it so): it follows the
                // switch. A title worded by the user
                // differs from the standing name and
                // stays as written.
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
        // Under a switched view the presented version is
        // the switch's counterpart, and the chip follows
        // it (the mark-display propagation rule: the chip
        // follows the version the face presents). PDF /
        // link materials present no version and never
        // carry the chip.
        let mat_mark = if kind == "ppt" {
            let vid = present
                .as_ref()
                .map(|p| p.cover_vid.clone())
                .filter(|v| !v.is_empty())
                .or_else(|| match s(m, "ref_kind").as_str() {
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
                });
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
                    // The switch disposition rides beside
                    // the review chip, in the entry card's
                    // own paintings: the 缺译 family in
                    // solid bright red, the scattered /
                    // backtracked / unavailable notes in
                    // grey.
                    if let Some(p) = &present {
                        match p.mark {
                            Some(LangSwitchMark::Missing {
                                scattered: false,
                                marked,
                            }) => {
                                chip(
                                    ui,
                                    tr(if marked { "已标缺译" } else { "缺译" }),
                                    egui::Color32::WHITE,
                                    CHIP_RED_BG,
                                );
                                ui.add_space(6.0);
                            }
                            Some(LangSwitchMark::Missing {
                                scattered: true,
                                ..
                            }) => {
                                chip(
                                    ui,
                                    tr("对偶散居"),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                                ui.add_space(6.0);
                            }
                            Some(LangSwitchMark::Bound { backtracked: true }) => {
                                chip(
                                    ui,
                                    tr("旧版对偶"),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                                ui.add_space(6.0);
                            }
                            Some(LangSwitchMark::Unavailable) => {
                                chip(
                                    ui,
                                    tr("不在本地库"),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                                ui.add_space(6.0);
                            }
                            _ => {}
                        }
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
    /// Language switch (product face of the 三面统一
    /// caliber, user rulings 2026-12-04 01:09 + 22:58):
    /// the switched view's target language while one
    /// stands; None = the standing presentation. A
    /// product holds no language entity of its own —
    /// the switch re-presents its referenced materials
    /// (each by its own face's resolution), never the
    /// product itself.
    pub(super) view_lang: Option<String>,
    /// The presentation language standing when the
    /// current switch was applied — the menu's way
    /// back. Clearing restores the standing
    /// presentation, which follows the global
    /// preference; a switch-to-switch keeps the
    /// original standing language.
    pub(super) lang_stand: String,
    /// Per-material resolve inputs, built by the probe
    /// from the detail payload (deck materials from
    /// their item payloads, index materials from the
    /// local index detail), aligned with the detail's
    /// materials order. None while unprobed, or when
    /// any ppt material cannot be addressed exactly —
    /// the face is then unswitchable (the deck face's
    /// own caliber for unaddressable pages).
    pub(super) lang_src: Option<Vec<PdMatSrc>>,
    /// Languages the probe found counterparts in;
    /// None while the probe is unanswered (or the
    /// local route did not answer at all — the
    /// materials are not in this library).
    pub(super) lang_avail: Option<Vec<String>>,
    /// Per-material switched presentation, aligned
    /// with the materials order; Some only while a
    /// switched view stands complete.
    pub(super) lang_present: Option<Vec<PdMatPresent>>,
    /// In-flight apply: per-material result slots
    /// aligned with lang_src, plus the count of
    /// resolve calls still outstanding.
    pub(super) lang_results: Vec<Option<PdMatPresent>>,
    pub(super) lang_pending: usize,
    /// Bumped on every apply / clear / reload; a
    /// landing whose captured sequence no longer
    /// matches is void (the deck face's apply
    /// discipline).
    pub(super) lang_apply_seq: u64,
    /// The probe runs once per detail load; a reload
    /// re-arms it (a switch never survives a reload,
    /// the index face's discipline).
    pub(super) lang_probe_started: bool,
}

/// One product material's language-switch inputs: the
/// lang-resolve items its referenced content resolves
/// by (a deck material: its entries, by the deck
/// face's own assembly; an index material: its
/// entries, by the index face's), whether the material
/// presents a published face (a live deck — the
/// published resolution then applies, the deck face's
/// rule), and the cover version the standing row
/// presents (the landing pad for materials with no
/// resolvable entries).
#[derive(Clone)]
pub(super) struct PdMatSrc {
    pub(super) mat_id: String,
    pub(super) items: Vec<Value>,
    pub(super) published: bool,
    pub(super) stand_cover: String,
}

/// One material's switched presentation: the cover
/// version the row now presents (its review mark
/// follows this version, the standing rule) and the
/// material-level roll-up of its entries' switch
/// dispositions, in the index face's mark vocabulary.
#[derive(Clone)]
pub(super) struct PdMatPresent {
    pub(super) cover_vid: String,
    pub(super) mark: Option<crate::index::LangSwitchMark>,
}

/// Async P3: the product language probe / apply
/// continuation, keyed by flight token in App — which
/// product and material a landing belongs to, the
/// apply sequence it rode, and its target language.
pub(super) struct PdLangCtx {
    pub(super) product_id: String,
    pub(super) mat_id: String,
    pub(super) seq: u64,
    pub(super) target: String,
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
