//! 「准备客户拜访」离线检查 panel (line C-visit,
//! 我方新增): pick the indexes / products going to the
//! customer, run the core's read-only audit
//! (`POST /v1/visit-check`, local library only), and
//! read the verdict — 全绿明示可离线， otherwise the
//! located issues with their counts. The panel writes
//! nothing; re-running after a fix is the whole loop.

use super::*;

pub(super) struct VisitCheckState {
    loaded: bool,
    indexes: Vec<Value>,
    products: Vec<Value>,
    picked_indexes: Vec<String>,
    picked_products: Vec<String>,
    report: Option<Value>,
    msg: String,
    modal_size: egui::Vec2,
}

impl Default for VisitCheckState {
    fn default() -> Self {
        Self {
            loaded: false,
            indexes: Vec::new(),
            products: Vec::new(),
            picked_indexes: Vec::new(),
            picked_products: Vec::new(),
            report: None,
            msg: String::new(),
            modal_size: egui::vec2(680.0, 520.0),
        }
    }
}

fn toggle(list: &mut Vec<String>, id: &str) {
    if let Some(pos) = list.iter().position(|x| x == id) {
        list.remove(pos);
    } else {
        list.push(id.to_string());
    }
}

fn category_label(category: &str) -> &'static str {
    match category {
        "version_latest" => "版本最新",
        "reference_valid" => "引用有效",
        "material_file" => "材料本地可开",
        "language_complete" => "语言完整",
        "review_pending" => "机翻待复核",
        "expired_withdrawn" => "过期撤回",
        _ => "其他",
    }
}

impl App {
    pub(super) fn open_visit_check(&mut self) {
        self.overlays
            .push(Overlay::VisitCheck(VisitCheckState::default()));
    }

    fn visit_check_load(&mut self, st: &mut VisitCheckState) {
        st.loaded = true;
        match self.call_work("GET", "/v1/module-indexes", None) {
            Ok(resp) => {
                st.indexes = resp
                    .get("indexes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
            Err(e) => st.msg = format!("{}：{e}", tr("读取索引失败")),
        }
        match self.call_work("GET", "/v1/products", None) {
            Ok(resp) => {
                st.products = resp
                    .get("products")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
            Err(e) => st.msg = format!("{}：{e}", tr("读取产品失败")),
        }
    }

    fn visit_check_run(&mut self, st: &mut VisitCheckState) {
        if st.picked_indexes.is_empty() && st.picked_products.is_empty() {
            st.msg = tr("请先勾选要带去拜访的索引或产品").to_string();
            return;
        }
        let body = json!({
            "index_ids": st.picked_indexes,
            "product_ids": st.picked_products,
            "language": self.content_lang_pref.clone(),
        });
        match self.call_work("POST", "/v1/visit-check", Some(body)) {
            Ok(resp) => {
                st.report = resp.get("report").cloned();
                st.msg.clear();
            }
            Err(e) => st.msg = format!("{}：{e}", tr("检查失败")),
        }
    }

    pub(super) fn visit_check_ui(
        &mut self,
        ui: &mut egui::Ui,
        mut st: VisitCheckState,
    ) -> Option<Overlay> {
        if !st.loaded {
            self.visit_check_load(&mut st);
        }
        let mut close = false;
        let mut run = false;
        let mut modal_size = st.modal_size;
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("visit-check"),
                tr("准备客户拜访 · 离线检查"),
                ChromeIcon::Bell,
            )
            .no_icon()
            .resizable(&mut modal_size),
            |ui| {
                ui.label(tr(
                    "只读检查，不改任何数据：版本最新 / 引用有效 / 视频·图片·PDF·Word·Excel 材料本地可开 / 语言完整 / 机翻待复核 / 过期撤回。",
                ));
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        ui.label(egui::RichText::new(tr("索引")).strong());
                        egui::ScrollArea::vertical()
                            .id_salt("visit-indexes")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                if st.indexes.is_empty() {
                                    ui.label(tr("暂无索引"));
                                }
                                for index in &st.indexes {
                                    let id = s(index, "id");
                                    let mut picked =
                                        st.picked_indexes.contains(&id);
                                    if ui
                                        .checkbox(&mut picked, s(index, "name"))
                                        .changed()
                                    {
                                        toggle(&mut st.picked_indexes, &id);
                                    }
                                }
                            });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        ui.label(egui::RichText::new(tr("产品")).strong());
                        egui::ScrollArea::vertical()
                            .id_salt("visit-products")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                if st.products.is_empty() {
                                    ui.label(tr("暂无产品"));
                                }
                                for product in &st.products {
                                    let id = s(product, "id");
                                    let mut picked =
                                        st.picked_products.contains(&id);
                                    if ui
                                        .checkbox(&mut picked, s(product, "name"))
                                        .changed()
                                    {
                                        toggle(&mut st.picked_products, &id);
                                    }
                                }
                            });
                    });
                });
                ui.add_space(8.0);
                if ui.button(tr("开始检查")).clicked() {
                    run = true;
                }
                if !st.msg.is_empty() {
                    ui.add_space(6.0);
                    ui.label(&st.msg);
                }
                if let Some(report) = &st.report {
                    ui.add_space(8.0);
                    ui.separator();
                    let all_green = report
                        .get("all_green")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let offline_ready = report
                        .get("offline_ready")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let color = if all_green {
                        egui::Color32::from_rgb(0x1e, 0x9e, 0x57)
                    } else if offline_ready {
                        egui::Color32::from_rgb(0xd9, 0x7c, 0x06)
                    } else {
                        egui::Color32::from_rgb(0xd9, 0x2b, 0x2b)
                    };
                    ui.label(
                        egui::RichText::new(s(report, "summary"))
                            .strong()
                            .size(15.0)
                            .color(color),
                    );
                    let issues = report
                        .get("issues")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if issues.is_empty() {
                        ui.label(tr("全部通过，可以离线出发。"));
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("visit-issues")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                for issue in &issues {
                                    let blocking =
                                        s(issue, "severity") == "blocking";
                                    let mark = if blocking { "阻断" } else { "提醒" };
                                    ui.label(format!(
                                        "[{} · {}] {} — {}",
                                        mark,
                                        category_label(&s(issue, "category")),
                                        s(issue, "location_name"),
                                        s(issue, "detail"),
                                    ));
                                }
                            });
                    }
                }
            },
        );
        st.modal_size = modal_size;
        if dialog.should_close() {
            close = true;
        }
        if run {
            self.visit_check_run(&mut st);
        }
        if close {
            None
        } else {
            Some(Overlay::VisitCheck(st))
        }
    }
}
