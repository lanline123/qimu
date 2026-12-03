//! 公司公共资料分区与公司资料编解码。

use crate::*;
use super::*;

pub(crate) fn parse_company_materials(raw: &str) -> Vec<(String, String)> {
    if raw.trim().is_empty() {
        return vec![
            (
                "公司介绍 PDF".into(),
                "company-intro.pdf · 用于对外汇报附件".into(),
            ),
            ("品牌规范".into(), "brand-guidelines.pdf · VI / Logo 使用规范".into()),
            ("资质证书".into(), "营业执照与行业资质扫描件".into()),
        ];
    }
    if let Ok(arr) = serde_json::from_str::<Vec<Value>>(raw) {
        let list: Vec<(String, String)> = arr
            .iter()
            .filter_map(|v| {
                let name = s(v, "name");
                if name.trim().is_empty() {
                    None
                } else {
                    Some((name, s(v, "note")))
                }
            })
            .collect();
        if !list.is_empty() {
            return list;
        }
    }
    Vec::new()
}

pub(crate) fn encode_company_materials(items: &[(String, String)]) -> String {
    let list: Vec<Value> = items
        .iter()
        .map(|(n, note)| json!({ "name": n, "note": note }))
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
}

impl App {
    pub(crate) fn settings_company_profile(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        let users = self
            .org
            .get("users")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();

        settings_card(ui, |ui| {
            section_title(
                ui,
                "公司公共资料",
                "超级管理员维护；导出「公用版」时带入封面 / 尾页联系区。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            egui::Grid::new("company_grid")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    for (key, label, hint) in [
                        ("company_name", "公司名称", "例如：示例科技有限公司"),
                        ("phone", "公司电话", "例如：400-800-2026"),
                        ("website", "公司官网", "例如：www.example.com"),
                        ("address", "公司地址", "办公地址"),
                        ("gongzhonghao", "微信公众号", "公众号名称"),
                        ("qr_note", "二维码说明", "公用版导出时带入的二维码说明"),
                    ] {
                        ui.label(label);
                        let v = self
                            .settings
                            .company
                            .entry(key.to_string())
                            .or_default();
                        ui.add_enabled(
                            is_super,
                            egui::TextEdit::singleline(v)
                                .desired_width(340.0)
                                .hint_text(hint),
                        );
                        ui.end_row();
                    }
                });

            ui.add_space(12.0);
            ui.label(egui::RichText::new("其他公司材料").strong().size(13.5));
            ui.add_space(4.0);
            let mut materials = parse_company_materials(
                self.settings
                    .company
                    .get("materials_json")
                    .map(String::as_str)
                    .unwrap_or(""),
            );
            let mut remove_mat: Option<usize> = None;
            for (idx, (mname, mnote)) in materials.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(mname).strong().size(12.5));
                    ui.label(
                        egui::RichText::new(mnote)
                            .size(11.5)
                            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                            .color(palette_color(TEXT_WEAK)),
                    );
                    if is_super && ui.button("移除").clicked() {
                        remove_mat = Some(idx);
                    }
                });
            }
            if let Some(idx) = remove_mat {
                materials.remove(idx);
                self.settings
                    .company
                    .insert("materials_json".into(), encode_company_materials(&materials));
            }
            if is_super {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [150.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.company_mat_name)
                            .hint_text("材料名称"),
                    );
                    ui.add_sized(
                        [210.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.company_mat_note)
                            .hint_text("文件或版本说明"),
                    );
                    if btn_default_enabled(
                        ui,
                        !self.settings.company_mat_name.trim().is_empty(),
                        "添加材料",
                    )
                    .clicked()
                    {
                        materials.push((
                            self.settings.company_mat_name.trim().to_string(),
                            self.settings.company_mat_note.trim().to_string(),
                        ));
                        self.settings
                            .company
                            .insert("materials_json".into(), encode_company_materials(&materials));
                        self.settings.company_mat_name.clear();
                        self.settings.company_mat_note.clear();
                    }
                });
            }

            ui.add_space(12.0);
            let caretaker = self
                .settings
                .company
                .get("caretaker")
                .cloned()
                .unwrap_or_default();
            ui.label(
                egui::RichText::new(format!(
                    "公司资料管理员：{}",
                    if caretaker.is_empty() {
                        "未指定（由超管直接维护）"
                    } else {
                        &caretaker
                    }
                ))
                .strong()
                .size(13.0),
            );
            if is_super && !users.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(caretaker.is_empty(), "不指定")
                        .clicked()
                    {
                        self.settings.company.insert("caretaker".into(), String::new());
                    }
                    for u in &users {
                        if u.get("disabled").and_then(|v| v.as_bool()) == Some(true) {
                            continue;
                        }
                        let dname = s(u, "display_name");
                        if dname.is_empty() {
                            continue;
                        }
                        let active = caretaker == dname;
                        if ui
                            .selectable_label(
                                active,
                                if active {
                                    format!("✓ {dname}")
                                } else {
                                    dname.clone()
                                },
                            )
                            .clicked()
                        {
                            self.settings.company.insert("caretaker".into(), dname);
                        }
                    }
                });
            }

            if is_super {
                ui.add_space(14.0);
                if btn_primary(ui, tr("保存公司资料")).clicked()
                    && self.require_org_online("保存公司资料")
                {
                    let fields: Value = json!(self.settings.company);
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/company-profile".to_string(),
                        Some(json!({ "fields": fields })),
                        OrgWriteCtx::new("settings:company").say("公司公共资料已保存").mergeable(),
                    );
                }
            }
        });
    }
}
