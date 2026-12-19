//! 产品参数库页（#108，我方新增，2026-12-19 B/C 批 C 线
//! 第一切片）：参数实体增删改查 + 绑定记录登记。
//!
//! 入口在产品页左栏「产品参数库」按钮；返回只走底栏最右
//! 返回钮（返回产品），本页不设自有返回控件。参数卡用
//! 全站标准卡（std_list_card），单击选中、选中后在下方
//! 编辑与登记绑定。
//!
//! 本切片范围：参数实体（名称/值/单位/所属产品或全局/
//! 维护人/更新时间）与绑定记录（页面文本位置：页 + 原文
//! 片段锚点；Word/Excel 等材料引用：材料 + 定位说明）。
//! 变更影响报告与页面文本自动发现是后续切片，本页不做。
//! Word/Excel 材料只登记引用，本软件不自动改写 Office
//! 文件——页内明示，参数变更后由人按绑定清单改原件。
//!
//! 数据面直调 qimu-core Store（同 media_ui 的本地直调
//! 姿态）：参数是本机库数据，不走组织服务器。

use super::*;
use qimu_core::store_params::{ParamBindingRec, ParamRec};

pub(super) struct ParamsState {
    loaded: bool,
    lib_root: std::path::PathBuf,
    params: Vec<ParamRec>,
    /// (产品 id, 产品名)，表单与左栏筛选共用。
    products: Vec<(String, String)>,
    /// 左栏筛选："" 全部 / "global" 全局 / 产品 id。
    filter: String,
    selected: Option<String>,
    bindings: Vec<ParamBindingRec>,
    // 参数表单（新建与编辑共用；editing=None 为新建）。
    editing: Option<String>,
    form_open: bool,
    f_name: String,
    f_value: String,
    f_unit: String,
    /// "" = 全局，否则产品 id。
    f_product: String,
    // 页面绑定表单。
    page_query: String,
    page_candidates: Vec<(String, String)>,
    bind_page_id: String,
    bind_anchor: String,
    // 材料绑定表单。
    bind_material_product: String,
    materials: Vec<(String, String, String)>, // id, 标题, kind
    bind_material_id: String,
    bind_locator: String,
    error: Option<String>,
}

impl ParamsState {
    pub(super) fn new() -> Self {
        Self {
            loaded: false,
            lib_root: std::path::PathBuf::new(),
            params: Vec::new(),
            products: Vec::new(),
            filter: String::new(),
            selected: None,
            bindings: Vec::new(),
            editing: None,
            form_open: false,
            f_name: String::new(),
            f_value: String::new(),
            f_unit: String::new(),
            f_product: String::new(),
            page_query: String::new(),
            page_candidates: Vec::new(),
            bind_page_id: String::new(),
            bind_anchor: String::new(),
            bind_material_product: String::new(),
            materials: Vec::new(),
            bind_material_id: String::new(),
            bind_locator: String::new(),
            error: None,
        }
    }
}

impl App {
    pub(super) fn open_params_page(&mut self) {
        self.navigate_to(Page::Params);
        self.params_reload();
    }

    fn params_reload(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let store = local.store.lock().unwrap();
        match store.list_params() {
            Ok(list) => {
                self.params.params = list;
                self.params.error = None;
            }
            Err(e) => self.params.error = Some(e),
        }
        if let Ok(products) = store.list_products() {
            self.params.products = products
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect();
        }
        self.params.lib_root = local.root.clone();
        self.params.loaded = true;
        // 选中参数已不存在（被删/换库）则清选中与绑定。
        if let Some(sel) = self.params.selected.clone() {
            if self.params.params.iter().any(|p| p.id == sel) {
                if let Ok(b) = store.list_param_bindings(&sel) {
                    self.params.bindings = b;
                }
            } else {
                self.params.selected = None;
                self.params.bindings.clear();
            }
        }
    }

    fn params_select(&mut self, id: &str) {
        self.params.selected = Some(id.to_string());
        if let Some(local) = self.local.clone() {
            let store = local.store.lock().unwrap();
            match store.list_param_bindings(id) {
                Ok(b) => self.params.bindings = b,
                Err(e) => self.params.error = Some(e),
            }
        }
    }

    pub(super) fn params_nav_body(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(tr("范围"))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        let mut filter = self.params.filter.clone();
        if ui
            .selectable_label(filter.is_empty(), tr("全部参数"))
            .clicked()
        {
            filter = String::new();
        }
        if ui
            .selectable_label(filter == "global", tr("全局参数"))
            .clicked()
        {
            filter = "global".to_string();
        }
        for (id, name) in self.params.products.clone() {
            if ui.selectable_label(filter == id, name.as_str()).clicked() {
                filter = id.clone();
            }
        }
        self.params.filter = filter;
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(tr(
                "Word / Excel 材料只登记引用，本软件不会自动改写 Office 文件；参数变更后请按绑定清单手动修改原件。",
            ))
            .size(11.5)
            .line_height(Some(11.5 * 1.45))
            .color(palette_color(TEXT_WEAK)),
        );
    }

    pub(super) fn params_body(&mut self, ui: &mut egui::Ui) {
        let stale = match &self.local {
            Some(local) => local.root != self.params.lib_root,
            None => false,
        };
        if self.local.is_some() && (!self.params.loaded || stale) {
            self.params_reload();
        }
        body_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(std_title_text(tr("产品参数库")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default_enabled(ui, self.local.is_some(), tr("新建参数")).clicked() {
                        self.params.editing = None;
                        self.params.form_open = true;
                        self.params.f_name.clear();
                        self.params.f_value.clear();
                        self.params.f_unit.clear();
                        self.params.f_product = if self.params.filter.is_empty()
                            || self.params.filter == "global"
                        {
                            String::new()
                        } else {
                            self.params.filter.clone()
                        };
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "统一维护产品参数（名称 / 值 / 单位 / 所属产品或全局），并登记每个参数出现的位置：页面文本片段，或 Word / Excel 等材料的引用与定位。Office 文件不会被自动改写。",
                ))
                .size(12.0)
                .line_height(Some(12.0 * 1.45))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(10.0);

            if self.local.is_none() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(tr("当前没有打开的本地库"))
                            .size(13.5)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(tr("参数库保存在本机库中；打开一个本地库后即可维护。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
                return;
            }
            if let Some(e) = self.params.error.clone() {
                ui.label(
                    egui::RichText::new(e)
                        .size(12.5)
                        .color(palette_color(ROSE)),
                );
                ui.add_space(8.0);
            }

            egui::ScrollArea::vertical()
                .id_salt("params_body_scroll")
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.params.form_open {
                        self.params_form(ui);
                        ui.add_space(12.0);
                    }
                    self.params_cards(ui);
                    if self.params.selected.is_some() {
                        ui.add_space(14.0);
                        self.params_detail(ui);
                    }
                });
        });
    }

    fn params_form(&mut self, ui: &mut egui::Ui) {
        let title = if self.params.editing.is_some() {
            tr("编辑参数")
        } else {
            tr("新建参数")
        };
        std_list_card(ui, false, |ui| {
            ui.label(
                egui::RichText::new(title)
                    .size(13.5)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            egui::Grid::new("params_form_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label(tr("名称"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.params.f_name)
                            .hint_text(tr("如：额定容量"))
                            .desired_width(260.0),
                    );
                    ui.end_row();
                    ui.label(tr("值"));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.params.f_value)
                                .hint_text(tr("如：215"))
                                .desired_width(160.0),
                        );
                        ui.label(tr("单位"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.params.f_unit)
                                .hint_text(tr("如：kWh"))
                                .desired_width(90.0),
                        );
                    });
                    ui.end_row();
                    ui.label(tr("所属"));
                    let current = if self.params.f_product.is_empty() {
                        tr("全局参数").to_string()
                    } else {
                        self.params
                            .products
                            .iter()
                            .find(|(id, _)| *id == self.params.f_product)
                            .map(|(_, name)| name.clone())
                            .unwrap_or_else(|| tr("全局参数").to_string())
                    };
                    egui::ComboBox::from_id_salt("params_form_product")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.params.f_product,
                                String::new(),
                                tr("全局参数"),
                            );
                            for (id, name) in self.params.products.clone() {
                                ui.selectable_value(&mut self.params.f_product, id, name);
                            }
                        });
                    ui.end_row();
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if btn_default(ui, tr("保存")).clicked() {
                    self.params_save_form();
                }
                if btn_default(ui, tr("取消")).clicked() {
                    self.params.form_open = false;
                    self.params.editing = None;
                }
            });
        });
    }

    fn params_save_form(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let product_id = if self.params.f_product.is_empty() {
            None
        } else {
            Some(self.params.f_product.clone())
        };
        let maintainer = local.owner.display_name.clone();
        let result = {
            let store = local.store.lock().unwrap();
            match &self.params.editing {
                Some(id) => store.update_param(
                    id,
                    &self.params.f_name,
                    &self.params.f_value,
                    &self.params.f_unit,
                    product_id.as_deref(),
                    &maintainer,
                ),
                None => store.create_param(
                    &self.params.f_name,
                    &self.params.f_value,
                    &self.params.f_unit,
                    product_id.as_deref(),
                    &maintainer,
                ),
            }
        };
        match result {
            Ok(rec) => {
                self.params.form_open = false;
                self.params.editing = None;
                self.params_reload();
                self.params_select(&rec.id);
                self.say(tr("参数已保存").to_string());
            }
            Err(e) => self.params.error = Some(e),
        }
    }

    fn params_cards(&mut self, ui: &mut egui::Ui) {
        let filter = self.params.filter.clone();
        let visible: Vec<ParamRec> = self
            .params
            .params
            .iter()
            .filter(|p| {
                filter.is_empty()
                    || (filter == "global" && p.product_id.is_none())
                    || p.product_id.as_deref() == Some(filter.as_str())
            })
            .cloned()
            .collect();
        if visible.is_empty() {
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(tr("还没有参数，点右上角「新建参数」添加。"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
            return;
        }
        let mut clicked: Option<String> = None;
        for p in &visible {
            let selected = self.params.selected.as_deref() == Some(p.id.as_str());
            let resp = std_list_card(ui, selected, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(p.name.as_str())
                            .size(14.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.label(
                        egui::RichText::new(format!("{} {}", p.value, p.unit))
                            .size(14.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                });
                std_list_card_meta(ui, |ui| {
                    let scope = if p.product_id.is_none() {
                        tr("全局").to_string()
                    } else {
                        p.product_name.clone()
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {} {} · {} {} · {} {}",
                            scope,
                            tr("维护人"),
                            if p.maintainer.is_empty() { "—" } else { &p.maintainer },
                            tr("更新于"),
                            fmt_time(p.updated_ms),
                            tr("绑定"),
                            p.binding_count
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                });
            });
            if resp.response.interact(egui::Sense::click()).clicked() {
                clicked = Some(p.id.clone());
            }
            ui.add_space(8.0);
        }
        if let Some(id) = clicked {
            self.params_select(&id);
        }
    }

    fn params_detail(&mut self, ui: &mut egui::Ui) {
        let Some(sel) = self.params.selected.clone() else {
            return;
        };
        let Some(param) = self
            .params
            .params
            .iter()
            .find(|p| p.id == sel)
            .cloned()
        else {
            return;
        };
        ui.label(
            egui::RichText::new(format!("{}：{} {}", param.name, param.value, param.unit))
                .size(14.5)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(6.0);
        let mut deleted = false;
        ui.horizontal(|ui| {
            if btn_default(ui, tr("编辑参数")).clicked() {
                self.params.editing = Some(param.id.clone());
                self.params.form_open = true;
                self.params.f_name = param.name.clone();
                self.params.f_value = param.value.clone();
                self.params.f_unit = param.unit.clone();
                self.params.f_product = param.product_id.clone().unwrap_or_default();
            }
            if btn_danger(ui, tr("删除参数")).clicked() {
                if let Some(local) = self.local.clone() {
                    let store = local.store.lock().unwrap();
                    match store.delete_param(&param.id) {
                        Ok(_) => {
                            drop(store);
                            self.params.selected = None;
                            self.params.bindings.clear();
                            self.params_reload();
                            self.say(tr("参数已删除，其绑定记录一并删除").to_string());
                            deleted = true;
                        }
                        Err(e) => self.params.error = Some(e),
                    }
                }
            }
        });
        if deleted {
            return;
        }
        ui.add_space(12.0);

        // 已登记绑定。
        ui.label(
            egui::RichText::new(tr("绑定记录"))
                .size(13.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(6.0);
        if self.params.bindings.is_empty() {
            ui.label(
                egui::RichText::new(tr("还没有绑定记录。在下方登记它出现的页面或材料。"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        let mut delete_binding: Option<String> = None;
        for b in self.params.bindings.clone() {
            std_list_card(ui, false, |ui| {
                ui.horizontal(|ui| {
                    let (tag, main) = if b.kind == "page" {
                        (
                            tr("页面").to_string(),
                            if b.page_title.is_empty() {
                                tr("（页面已不存在）").to_string()
                            } else {
                                b.page_title.clone()
                            },
                        )
                    } else {
                        let kind_label = match b.material_kind.as_str() {
                            "word" => "Word",
                            "excel" => "Excel",
                            _ => tr("材料"),
                        };
                        (
                            kind_label.to_string(),
                            if b.material_title.is_empty() {
                                tr("（材料已不存在）").to_string()
                            } else {
                                b.material_title.clone()
                            },
                        )
                    };
                    chip(ui, &tag, palette_color(TEXT_MAIN), palette_color(PANEL_BG));
                    ui.label(
                        egui::RichText::new(main)
                            .size(13.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn_danger(ui, tr("删除绑定")).clicked() {
                            delete_binding = Some(b.id.clone());
                        }
                    });
                });
                let detail = if b.kind == "page" {
                    format!("{}：{}", tr("原文片段"), b.anchor_text)
                } else if b.locator.is_empty() {
                    tr("未填定位说明").to_string()
                } else {
                    format!("{}：{}", tr("定位"), b.locator)
                };
                ui.label(
                    egui::RichText::new(detail)
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
            ui.add_space(8.0);
        }
        if let Some(bid) = delete_binding {
            if let Some(local) = self.local.clone() {
                let store = local.store.lock().unwrap();
                match store.delete_param_binding(&bid) {
                    Ok(_) => {
                        drop(store);
                        self.params_reload();
                    }
                    Err(e) => self.params.error = Some(e),
                }
            }
        }

        ui.add_space(10.0);
        self.params_bind_page_form(ui, &param);
        ui.add_space(10.0);
        self.params_bind_material_form(ui, &param);
    }

    fn params_bind_page_form(&mut self, ui: &mut egui::Ui, param: &ParamRec) {
        std_list_card(ui, false, |ui| {
            ui.label(
                egui::RichText::new(tr("登记页面绑定"))
                    .size(13.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.params.page_query)
                        .hint_text(tr("按页标题/讲稿搜索页面"))
                        .desired_width(240.0),
                );
                if btn_default(ui, tr("搜索页面")).clicked() {
                    if let Some(local) = self.local.clone() {
                        let store = local.store.lock().unwrap();
                        match store.list_param_page_candidates(&self.params.page_query) {
                            Ok(list) => self.params.page_candidates = list,
                            Err(e) => self.params.error = Some(e),
                        }
                    }
                }
            });
            if !self.params.page_candidates.is_empty() {
                ui.add_space(6.0);
                let current = self
                    .params
                    .page_candidates
                    .iter()
                    .find(|(id, _)| *id == self.params.bind_page_id)
                    .map(|(_, title)| title.clone())
                    .unwrap_or_else(|| tr("选择页面").to_string());
                egui::ComboBox::from_id_salt("params_bind_page")
                    .selected_text(current)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        for (id, title) in self.params.page_candidates.clone() {
                            let label = if title.is_empty() {
                                tr("（无标题页）").to_string()
                            } else {
                                title
                            };
                            ui.selectable_value(&mut self.params.bind_page_id, id, label);
                        }
                    });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(tr("原文片段"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.params.bind_anchor)
                        .hint_text(format!("{} {}", param.value, param.unit))
                        .desired_width(260.0),
                );
            });
            ui.add_space(8.0);
            let ready = !self.params.bind_page_id.is_empty()
                && !self.params.bind_anchor.trim().is_empty();
            if btn_default_enabled(ui, ready, tr("登记绑定")).clicked() {
                if let Some(local) = self.local.clone() {
                    let by = local.owner.display_name.clone();
                    let store = local.store.lock().unwrap();
                    match store.create_param_page_binding(
                        &param.id,
                        &self.params.bind_page_id,
                        &self.params.bind_anchor,
                        "",
                        &by,
                    ) {
                        Ok(_) => {
                            drop(store);
                            self.params.bind_anchor.clear();
                            self.params_reload();
                            self.say(tr("页面绑定已登记").to_string());
                        }
                        Err(e) => self.params.error = Some(e),
                    }
                }
            }
        });
    }

    fn params_bind_material_form(&mut self, ui: &mut egui::Ui, param: &ParamRec) {
        std_list_card(ui, false, |ui| {
            ui.label(
                egui::RichText::new(tr("登记材料引用（Word / Excel）"))
                    .size(13.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr(
                    "只登记引用与定位，不会打开或改写 Office 文件；参数变更后请手动修改原件。",
                ))
                .size(11.5)
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(tr("产品"));
                let current = self
                    .params
                    .products
                    .iter()
                    .find(|(id, _)| *id == self.params.bind_material_product)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| tr("选择产品").to_string());
                let mut picked: Option<String> = None;
                egui::ComboBox::from_id_salt("params_bind_material_product")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (id, name) in self.params.products.clone() {
                            if ui
                                .selectable_label(
                                    self.params.bind_material_product == id,
                                    name.as_str(),
                                )
                                .clicked()
                            {
                                picked = Some(id);
                            }
                        }
                    });
                if let Some(pid) = picked {
                    self.params.bind_material_product = pid.clone();
                    self.params.bind_material_id.clear();
                    if let Some(local) = self.local.clone() {
                        let store = local.store.lock().unwrap();
                        match store.list_product_materials(&pid) {
                            Ok(mats) => {
                                self.params.materials = mats
                                    .into_iter()
                                    .map(|m| (m.id, m.title, m.kind))
                                    .collect();
                            }
                            Err(e) => self.params.error = Some(e),
                        }
                    }
                }
            });
            if !self.params.materials.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("材料"));
                    let current = self
                        .params
                        .materials
                        .iter()
                        .find(|(id, _, _)| *id == self.params.bind_material_id)
                        .map(|(_, title, _)| title.clone())
                        .unwrap_or_else(|| tr("选择材料").to_string());
                    egui::ComboBox::from_id_salt("params_bind_material")
                        .selected_text(current)
                        .width(320.0)
                        .show_ui(ui, |ui| {
                            for (id, title, _kind) in self.params.materials.clone() {
                                let label = if title.is_empty() {
                                    tr("（无标题材料）").to_string()
                                } else {
                                    title
                                };
                                ui.selectable_value(
                                    &mut self.params.bind_material_id,
                                    id,
                                    label,
                                );
                            }
                        });
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(tr("定位"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.params.bind_locator)
                        .hint_text(tr("如：第 3 页规格表 / Sheet1!B5"))
                        .desired_width(260.0),
                );
            });
            ui.add_space(8.0);
            let ready = !self.params.bind_material_id.is_empty();
            if btn_default_enabled(ui, ready, tr("登记引用")).clicked() {
                if let Some(local) = self.local.clone() {
                    let by = local.owner.display_name.clone();
                    let store = local.store.lock().unwrap();
                    match store.create_param_material_binding(
                        &param.id,
                        &self.params.bind_material_id,
                        &self.params.bind_locator,
                        "",
                        &by,
                    ) {
                        Ok(_) => {
                            drop(store);
                            self.params.bind_locator.clear();
                            self.params_reload();
                            self.say(tr("材料引用已登记").to_string());
                        }
                        Err(e) => self.params.error = Some(e),
                    }
                }
            }
        });
    }
}
