//! 企业订阅、产品分发管理与本地迁移分区。

use crate::*;
use super::*;

/// 企业功能注册表（客户端侧，与服务器注册表同键）：渲染「企业订阅」页的
/// 功能开关列表，一行一个开关；后续新增企业功能只需在此加一行。
/// 元组 = (功能键, 显示名, 说明)。
pub(crate) const ENT_FEATURE_ROWS: &[(&str, &str, &str)] = &[
    (
        "migration",
        "本地迁移",
        "允许本组织成员把一台电脑上的启幕本地库经本服务器中继迁移到另一台电脑；需开通企业订阅后可用",
    ),
    (
        "products",
        "产品下发",
        "允许服务器管理员把产品资料下发到组织成员的启幕（下发产品与本地产品同墙显示、带云标签，可缓存到本地离线使用）；未开启时产品下发不可用，产品仅本地保存与分享",
    ),
];

/// 企业订阅是否已开通。`status` 是 GET /v1/enterprise/status 的缓存，
/// 其中 features 已是服务器算好的生效值；缺失键一律 false（fail-closed）。
pub(crate) fn enterprise_subscribed(status: &Value) -> bool {
    status
        .get("subscribed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 某企业功能是否已生效（服务器已把订阅与开关合成生效值回带）；
/// 缺失键一律 false（fail-closed）。
pub(crate) fn enterprise_feature_on(status: &Value, key: &str) -> bool {
    status
        .get("features")
        .and_then(|f| f.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 本机「产品功能」开关（用户口径 2026-11-30：产品功能要在
/// 设置里能开启关闭）。存 client-settings 的 products_enabled，
/// 缺省开——产品模块此前一直可用，缺省关会让老用户升级后
/// 产品入口凭空消失。关掉后工具栏页签与「视图」菜单不再列
/// 「产品」，navigate_to(Page::Products) 一律改落主页；本机
/// 已保存的产品数据不动。与服务器企业功能「产品下发」是
/// 两回事：下发决定服务器产品能不能同步下来，本开关决定
/// 本机要不要这个模块。
pub(crate) fn products_enabled() -> bool {
    client_settings()["products_enabled"]
        .as_bool()
        .unwrap_or(true)
}

impl App {
    pub(crate) fn settings_enterprise(&mut self, ui: &mut egui::Ui) {
        if !self.settings.ent_loaded {
            self.settings.ent_loaded = true;
            // Async P1-B: the first read rides the TM; the
            // fill-in applies it through the pre-submit
            // snapshot, so an edit made while the read was
            // in flight is never overwritten by it.
            self.settings.ent_snap = Some((
                self.settings.ent_subscribed,
                self.settings.ent_features.clone(),
                self.settings.ent_expires_ms,
            ));
            let _ = self.remote_submit_get(
                RemoteKind::SettingsEnterprise,
                "settings",
                "/v1/settings/enterprise".to_string(),
            );
        }

        settings_card(ui, |ui| {
            section_title(
                ui,
                "企业订阅",
                "订阅状态与功能开关存于组织服务器、对全组织生效；企业订阅由部署管理员维护。",
            );
            ui.checkbox(&mut self.settings.ent_subscribed, tr("开通企业订阅"));
            if self.settings.ent_expires_ms > 0 {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "订阅到期时间：{}",
                        fmt_time(self.settings.ent_expires_ms)
                    ))
                    .size(12.0)
                    .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(TEXT_WEAK)),
                );
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "企业功能开关",
                "后续企业功能都加到这一页；只有订阅开通时，下方开关才真正生效。",
            );
            if !self.settings.ent_subscribed {
                ui.horizontal(|ui| {
                    badge(ui, tr("需先开通企业订阅"), BadgeTone::Warn);
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("下方开关可以预先设置，但订阅开通前不会生效。"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(8.0);
            }
            for &(key, name, desc) in ENT_FEATURE_ROWS {
                let mut on = self
                    .settings
                    .ent_features
                    .get(key)
                    .copied()
                    .unwrap_or(false);
                if ui.checkbox(&mut on, tr(name)).changed() {
                    self.settings.ent_features.insert(key.to_string(), on);
                }
                let effective = self.settings.ent_subscribed && on;
                ui.label(
                    egui::RichText::new(if effective { "已生效" } else { "未生效" })
                        .size(11.5)
                        .color(palette_color(if effective {
                            CHIP_GREEN_FG
                        } else {
                            TEXT_WEAK
                        })),
                );
                ui.label(
                    egui::RichText::new(tr(desc))
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(8.0);
            }
            ui.add_space(4.0);
            if q_primary_button(ui, tr("保存企业订阅设置")).clicked()
                && self.require_org_online("保存企业订阅设置")
            {
                let features = Value::Object(
                    self.settings
                        .ent_features
                        .iter()
                        .map(|(k, v)| (k.clone(), json!(*v)))
                        .collect(),
                );
                self.org_write_submit(
                    OrgChannel::Rest,
                    "PUT",
                    "/v1/settings/enterprise".to_string(),
                    Some(json!({
                        "subscribed": self.settings.ent_subscribed,
                        "features": features
                    })),
                    OrgWriteCtx::new("settings:enterprise")
                        .say("企业订阅设置已保存")
                        .refresh(OrgRefresh::EntStatus)
                        .mergeable(),
                );
            }
        });

        ui.add_space(12.0);
        self.settings_pd_admin(ui);
    }

    /// Fetch (or refetch) the dispatched-product admin
    /// catalog (product module phase 2). The admin face is
    /// server-only: these paths match no local dispatch arm,
    /// so `call` falls through to the organization server,
    /// which super-gates every one of them.
    pub(crate) fn pd_admin_reload(&mut self) {
        // Async P1-B: both reads ride the TM; the fill-in
        // applies them (a products failure still lands in
        // the note, the folders read stays silent, as
        // synchronously). The many post-mutation callers of
        // this helper now converge a few frames later
        // instead of inside the click — the read itself was
        // never part of a write's confirmation.
        self.settings.pd_admin_loaded = true;
        self.settings.pd_admin_note = String::new();
        let _ = self.remote_submit_get(
            RemoteKind::SettingsPdProducts,
            "settings",
            "/v1/admin/products".to_string(),
        );
        let _ = self.remote_submit_get(
            RemoteKind::SettingsPdFolders,
            "settings",
            "/v1/product-folders".to_string(),
        );
    }

    /// The dispatch catalog's management card (product
    /// module phase 2): part of the enterprise settings
    /// page, under the feature switches — the `products`
    /// switch above decides whether members can pull this
    /// catalog at all; this card is where an administrator
    /// maintains what the catalog holds.
    fn settings_pd_admin(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(
                ui,
                "产品下发管理",
                "下发产品与成员的本地产品同墙显示、带云标签；下架只停止下发，不删除产品与材料，重新上架即恢复。",
            );
            if !self.org_online() {
                ui.label(
                    egui::RichText::new(tr("需要先连接组织服务器，并以超级管理员身份登录。"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            }
            if !self.settings.pd_admin_loaded {
                self.pd_admin_reload();
            }
            if !enterprise_feature_on(&self.enterprise_status, "products") {
                ui.label(note_rt(
                    tr("提示：「产品下发」尚未生效（需开通企业订阅并打开上方开关），成员端暂时拉不到本目录；目录本身可以先维护。"),
                    11.5,
                ));
                ui.add_space(6.0);
            }
            if !self.settings.pd_admin_note.is_empty() {
                let note = self.settings.pd_admin_note.clone();
                ui.label(
                    egui::RichText::new(note)
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(6.0);
            }
            let folders = self.settings.pd_admin_folders.clone();
            let folder_name = |fid: &str| -> String {
                folders
                    .iter()
                    .find(|f| s(f, "id") == fid)
                    .map(|f| s(f, "name"))
                    .unwrap_or_default()
            };
            ui.horizontal(|ui| {
                ui.label(format!(
                    "共 {} 个下发产品、{} 个下发文件夹",
                    self.settings.pd_admin_items.len(),
                    folders.len()
                ));
                if ui.button(tr("刷新")).clicked() {
                    self.pd_admin_reload();
                }
            });
            ui.add_space(10.0);

            // ---- create a dispatched product ----
            ui.label(
                mini_title_text(tr("新建下发产品")),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr("名称"));
                ui.add(egui::TextEdit::singleline(
                    &mut self.settings.pd_admin_new_name,
                ));
                ui.label(tr("简介"));
                ui.add(egui::TextEdit::singleline(
                    &mut self.settings.pd_admin_new_intro,
                ));
            });
            ui.horizontal(|ui| {
                ui.label(tr("文件夹"));
                egui::ComboBox::from_id_salt("pd_admin_new_folder")
                    .selected_text(if self.settings.pd_admin_new_folder.is_empty() {
                        "无文件夹".to_string()
                    } else {
                        folder_name(&self.settings.pd_admin_new_folder)
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.settings.pd_admin_new_folder,
                            String::new(),
                            "无文件夹",
                        );
                        for f in &folders {
                            ui.selectable_value(
                                &mut self.settings.pd_admin_new_folder,
                                s(f, "id"),
                                s(f, "name"),
                            );
                        }
                    });
                if q_primary_button(ui, tr("创建下发产品")).clicked()
                    && self.require_org_online("创建下发产品")
                {
                    if self.settings.pd_admin_new_name.trim().is_empty() {
                        self.msg = "产品名称不能为空".to_string();
                    } else {
                        let folder = self.settings.pd_admin_new_folder.clone();
                        let folder_val = if folder.is_empty() {
                            Value::Null
                        } else {
                            json!(folder)
                        };
                        let new_name_snap = self.settings.pd_admin_new_name.clone();
                        let new_intro_snap = self.settings.pd_admin_new_intro.clone();
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            "/v1/admin/products".to_string(),
                            Some(json!({
                                "name": self.settings.pd_admin_new_name.clone(),
                                "intro": self.settings.pd_admin_new_intro.clone(),
                                "folder_id": folder_val,
                            })),
                            OrgWriteCtx::new("pd-admin")
                                .say("下发产品已创建")
                                .refresh(OrgRefresh::PdReload)
                                .clear(OrgField::PdNewName, new_name_snap)
                                .clear(OrgField::PdNewIntro, new_intro_snap),
                        );
                    }
                }
            });
            ui.add_space(10.0);

            // ---- dispatched folders ----
            ui.label(
                mini_title_text(tr("下发文件夹")),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr("名称"));
                ui.add(egui::TextEdit::singleline(
                    &mut self.settings.pd_admin_folder_name,
                ));
                if q_primary_button(ui, tr("新建下发文件夹")).clicked()
                    && self.require_org_online("新建下发文件夹")
                {
                    if self.settings.pd_admin_folder_name.trim().is_empty() {
                        self.msg = "文件夹名称不能为空".to_string();
                    } else {
                        let folder_name_snap = self.settings.pd_admin_folder_name.clone();
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            "/v1/admin/product-folders".to_string(),
                            Some(json!({
                                "name": self.settings.pd_admin_folder_name.clone(),
                            })),
                            OrgWriteCtx::new("pd-admin")
                                .say("下发文件夹已创建")
                                .refresh(OrgRefresh::PdReload)
                                .clear(OrgField::PdFolderName, folder_name_snap),
                        );
                    }
                }
            });
            for f in &folders {
                let fid = s(f, "id");
                ui.horizontal(|ui| {
                    ui.label(s(f, "name"));
                    // Converge batch 3 (user ruling
                    // 2026-12-12): delete confirmation is
                    // the standard confirm modal for
                    // every seat; the row button only
                    // arms it (pd_admin_confirm names the
                    // row), the modal at the card's end
                    // asks and runs the delete.
                    if ui.button(tr("删除")).clicked() {
                        self.settings.pd_admin_confirm = format!("folder:{fid}");
                    }
                });
            }
            ui.add_space(10.0);

            // ---- the catalog itself ----
            ui.label(
                mini_title_text(tr("下发产品")),
            );
            ui.add_space(4.0);
            let items = self.settings.pd_admin_items.clone();
            if items.is_empty() {
                ui.label(
                    egui::RichText::new(tr("暂无下发产品。"))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            for item in &items {
                let pid = s(item, "id");
                let on = s(item, "status") != "off";
                let materials = item
                    .get("materials")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(s(item, "name"))
                            .size(13.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    if on {
                        badge(ui, tr("已下发"), BadgeTone::Ok);
                    } else {
                        badge(ui, tr("已下架"), BadgeTone::Warn);
                    }
                    ui.label(
                        egui::RichText::new(format!("{} 个材料", materials.len()))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    let fid = s(item, "folder_id");
                    if !fid.is_empty() {
                        ui.label(
                            egui::RichText::new(folder_name(&fid))
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
                if !s(item, "intro").is_empty() {
                    ui.label(
                        egui::RichText::new(s(item, "intro"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                ui.horizontal(|ui| {
                    if on {
                        if ui.button(tr("下架")).clicked() && self.require_org_online("下架产品")
                        {
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                format!("/v1/admin/products/{pid}/shelf"),
                                Some(json!({ "on": false })),
                                OrgWriteCtx::new("pd-admin")
                                    .say("产品已下架，不再下发")
                                    .refresh(OrgRefresh::PdReload),
                            );
                        }
                    } else if q_primary_button(ui, tr("重新上架")).clicked()
                        && self.require_org_online("上架产品")
                    {
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            format!("/v1/admin/products/{pid}/shelf"),
                            Some(json!({ "on": true })),
                            OrgWriteCtx::new("pd-admin")
                                .say("产品已重新上架")
                                .refresh(OrgRefresh::PdReload),
                        );
                    }
                    if self.settings.pd_admin_edit_id == pid {
                        if ui.button(tr("收起编辑")).clicked() {
                            self.settings.pd_admin_edit_id.clear();
                        }
                    } else if ui.button(tr("编辑")).clicked() {
                        self.settings.pd_admin_edit_id = pid.clone();
                        self.settings.pd_admin_edit_name = s(item, "name");
                        self.settings.pd_admin_edit_intro = s(item, "intro");
                        self.settings.pd_admin_edit_folder = s(item, "folder_id");
                    }
                    if self.settings.pd_admin_mat_for == pid {
                        if ui.button(tr("收起材料")).clicked() {
                            self.settings.pd_admin_mat_for.clear();
                        }
                    } else if ui.button(tr("材料")).clicked() {
                        self.settings.pd_admin_mat_for = pid.clone();
                        self.settings.pd_admin_mat_kind = "link".to_string();
                        self.settings.pd_admin_mat_ref_kind = "module_index".to_string();
                        self.settings.pd_admin_mat_title.clear();
                        self.settings.pd_admin_mat_ref.clear();
                    }
                    if ui.button(tr("删除")).clicked() {
                        self.settings.pd_admin_confirm = pid.clone();
                    }
                });

                // ---- edit panel ----
                if self.settings.pd_admin_edit_id == pid {
                    ui.horizontal(|ui| {
                        ui.label(tr("名称"));
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_edit_name,
                        ));
                        ui.label(tr("简介"));
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_edit_intro,
                        ));
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("文件夹"));
                        egui::ComboBox::from_id_salt(format!("pd_admin_edit_folder_{pid}"))
                            .selected_text(if self.settings.pd_admin_edit_folder.is_empty() {
                                "无文件夹".to_string()
                            } else {
                                folder_name(&self.settings.pd_admin_edit_folder)
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.settings.pd_admin_edit_folder,
                                    String::new(),
                                    "无文件夹",
                                );
                                for f in &folders {
                                    ui.selectable_value(
                                        &mut self.settings.pd_admin_edit_folder,
                                        s(f, "id"),
                                        s(f, "name"),
                                    );
                                }
                            });
                        if q_primary_button(ui, tr("保存修改")).clicked()
                            && self.require_org_online("保存下发产品修改")
                        {
                            if self.settings.pd_admin_edit_name.trim().is_empty() {
                                self.msg = "产品名称不能为空".to_string();
                            } else {
                                let folder = self.settings.pd_admin_edit_folder.clone();
                                let folder_val = if folder.is_empty() {
                                    Value::Null
                                } else {
                                    json!(folder)
                                };
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "PATCH",
                                    format!("/v1/admin/products/{pid}"),
                                    Some(json!({
                                        "name": self.settings.pd_admin_edit_name.clone(),
                                        "intro": self.settings.pd_admin_edit_intro.clone(),
                                        "folder_id": folder_val,
                                    })),
                                    OrgWriteCtx::new("pd-admin")
                                        .say("下发产品已更新")
                                        .refresh(OrgRefresh::PdReload)
                                        .clear(OrgField::PdEditId, pid.clone()),
                                );
                            }
                        }
                    });
                }

                // ---- dispatched cover image (line T4) ----
                if self.settings.pd_admin_edit_id == pid {
                    ui.horizontal(|ui| {
                        ui.label(tr("产品图片"));
                        if s(item, "cover_ref").starts_with("img:") {
                            ui.label(
                                egui::RichText::new(tr("已设置，随下发到达成员"))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        if ui.button(tr("上传产品图片…")).clicked()
                            && self.require_org_online("上传下发产品图片")
                        {
                            if let Some((_picked, bytes)) =
                                self.pd_pick_cover_image()
                            {
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!("/v1/admin/products/{pid}/cover"),
                                    Some(json!({
                                        "data_base64": b64e(&bytes),
                                    })),
                                    OrgWriteCtx::new("pd-admin")
                                        .say("产品图片已下发")
                                        .refresh(OrgRefresh::PdReload),
                                );
                            }
                        }
                        if s(item, "cover_ref").starts_with("img:")
                            && ui.button(tr("移除产品图片")).clicked()
                            && self.require_org_online("移除下发产品图片")
                        {
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                format!("/v1/admin/products/{pid}/cover"),
                                Some(json!({ "data_base64": "" })),
                                OrgWriteCtx::new("pd-admin")
                                    .say("产品图片已移除")
                                    .refresh(OrgRefresh::PdReload),
                            );
                        }
                    });
                }

                // ---- materials panel ----
                if self.settings.pd_admin_mat_for == pid {
                    // The product's own material file tree
                    // (line T4): folders in tree order with
                    // rename / delete, create under a chosen
                    // parent; materials below file into it.
                    let mat_folders = item
                        .get("material_folders")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let mat_folder_name = |fid: &str| -> String {
                        if fid.is_empty() {
                            return "未分组".to_string();
                        }
                        mat_folders
                            .iter()
                            .find(|f| s(f, "id") == fid)
                            .map(|f| s(f, "name"))
                            .unwrap_or_else(|| "未分组".to_string())
                    };
                    fn walk_mat_folders(
                        folders: &[Value],
                        parent: &str,
                        depth: usize,
                        out: &mut Vec<(String, String, usize)>,
                    ) {
                        for f in folders
                            .iter()
                            .filter(|f| s(f, "parent_id") == parent)
                        {
                            out.push((s(f, "id"), s(f, "name"), depth));
                            walk_mat_folders(
                                folders,
                                &s(f, "id"),
                                depth + 1,
                                out,
                            );
                        }
                    }
                    let mut mat_tree: Vec<(String, String, usize)> =
                        Vec::new();
                    walk_mat_folders(&mat_folders, "", 0, &mut mat_tree);
                    ui.label(mini_title_text(tr("材料文件夹")));
                    for (mfid, mfname, depth) in &mat_tree {
                        ui.horizontal(|ui| {
                            ui.add_space(*depth as f32 * 16.0);
                            ui.label(mfname);
                            let count = materials
                                .iter()
                                .filter(|m| s(m, "folder_id") == *mfid)
                                .count();
                            ui.label(
                                egui::RichText::new(format!("{count} 个材料"))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            if self.settings.pd_admin_mat_rename_for
                                == *mfid
                            {
                                ui.add(egui::TextEdit::singleline(
                                    &mut self
                                        .settings
                                        .pd_admin_mat_rename_draft,
                                ));
                                if q_primary_button(ui, tr("保存")).clicked()
                                    && self.require_org_online(
                                        "重命名材料文件夹",
                                    )
                                {
                                    let name = self
                                        .settings
                                        .pd_admin_mat_rename_draft
                                        .trim()
                                        .to_string();
                                    if name.is_empty() {
                                        self.msg =
                                            "文件夹名称不能为空".to_string();
                                    } else {
                                        self.settings
                                            .pd_admin_mat_rename_for
                                            .clear();
                                        self.org_write_submit(
                                            OrgChannel::Rest,
                                            "PATCH",
                                            format!(
                                                "/v1/admin/products/{pid}/material-folders/{mfid}"
                                            ),
                                            Some(json!({ "name": name })),
                                            OrgWriteCtx::new("pd-admin")
                                                .say("文件夹已重命名")
                                                .refresh(
                                                    OrgRefresh::PdReload,
                                                ),
                                        );
                                    }
                                }
                            } else if ui.button(tr("重命名")).clicked() {
                                self.settings.pd_admin_mat_rename_for =
                                    mfid.clone();
                                self.settings.pd_admin_mat_rename_draft =
                                    mfname.clone();
                            }
                            if ui.button(tr("删除文件夹")).clicked()
                                && self
                                    .require_org_online("删除材料文件夹")
                            {
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!(
                                        "/v1/admin/products/{pid}/material-folders/{mfid}/delete"
                                    ),
                                    None,
                                    OrgWriteCtx::new("pd-admin")
                                        .say("文件夹已删除，内容已上移")
                                        .refresh(OrgRefresh::PdReload),
                                );
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(
                                &mut self.settings.pd_admin_mat_folder_name,
                            )
                            .hint_text(tr("新文件夹名称")),
                        );
                        egui::ComboBox::from_id_salt(format!(
                            "pd_admin_mat_folder_parent_{pid}"
                        ))
                        .selected_text(mat_folder_name(
                            &self.settings.pd_admin_mat_folder_parent.clone(),
                        ))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self
                                    .settings
                                    .pd_admin_mat_folder_parent,
                                String::new(),
                                "未分组（根）",
                            );
                            for (mfid, mfname, depth) in &mat_tree {
                                ui.selectable_value(
                                    &mut self
                                        .settings
                                        .pd_admin_mat_folder_parent,
                                    mfid.clone(),
                                    format!(
                                        "{}{}",
                                        "　".repeat(*depth),
                                        mfname
                                    ),
                                );
                            }
                        });
                        if ui.button(tr("新建文件夹")).clicked()
                            && self.require_org_online("新建材料文件夹")
                        {
                            let name = self
                                .settings
                                .pd_admin_mat_folder_name
                                .trim()
                                .to_string();
                            if name.is_empty() {
                                self.msg = "文件夹名称不能为空".to_string();
                            } else {
                                let parent = self
                                    .settings
                                    .pd_admin_mat_folder_parent
                                    .clone();
                                self.settings
                                    .pd_admin_mat_folder_name
                                    .clear();
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!(
                                        "/v1/admin/products/{pid}/material-folders"
                                    ),
                                    Some(json!({
                                        "name": name,
                                        "parent_id": parent,
                                    })),
                                    OrgWriteCtx::new("pd-admin")
                                        .say("文件夹已新建")
                                        .refresh(OrgRefresh::PdReload),
                                );
                            }
                        }
                    });
                    for m in &materials {
                        let mid = s(m, "id");
                        let kind_label = match s(m, "kind").as_str() {
                            "ppt" => "演示",
                            "pdf" => "文档",
                            _ => "链接",
                        };
                        let title = s(m, "title");
                        let summary = match s(m, "kind").as_str() {
                            "ppt" => s(m, "ref_id"),
                            "pdf" => qimu_core::store_misc::product_material_display_path(&s(m, "path")),
                            _ => s(m, "url"),
                        };
                        ui.horizontal(|ui| {
                            ui.label(kind_label);
                            ui.label(if title.is_empty() {
                                "（无标题）".to_string()
                            } else {
                                title
                            });
                            ui.label(
                                egui::RichText::new(summary)
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.label(
                                egui::RichText::new(mat_folder_name(
                                    &s(m, "folder_id"),
                                ))
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            let mut move_target = s(m, "folder_id");
                            egui::ComboBox::from_id_salt(format!(
                                "pd_admin_mat_move_{mid}"
                            ))
                            .selected_text(tr("移动到…"))
                            .show_ui(ui, |ui| {
                                let mut pick = |ui: &mut egui::Ui,
                                                target: String,
                                                label: String| {
                                    if ui
                                        .selectable_value(
                                            &mut move_target,
                                            target.clone(),
                                            label,
                                        )
                                        .clicked()
                                        && self.require_org_online(
                                            "移动下发产品材料",
                                        )
                                    {
                                        self.org_write_submit(
                                            OrgChannel::Rest,
                                            "PATCH",
                                            format!(
                                                "/v1/admin/products/{pid}/materials/{mid}"
                                            ),
                                            Some(json!({
                                                "folder_id": target,
                                            })),
                                            OrgWriteCtx::new("pd-admin")
                                                .say("材料已移动")
                                                .refresh(
                                                    OrgRefresh::PdReload,
                                                ),
                                        );
                                    }
                                };
                                pick(ui, String::new(), "未分组".to_string());
                                for (mfid, mfname, depth) in &mat_tree {
                                    pick(
                                        ui,
                                        mfid.clone(),
                                        format!(
                                            "{}{}",
                                            "　".repeat(*depth),
                                            mfname
                                        ),
                                    );
                                }
                            });
                            if ui.button(tr("删除")).clicked()
                                && self.require_org_online("删除下发产品材料")
                            {
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!("/v1/admin/products/{pid}/materials/{mid}/delete"),
                                    None,
                                    OrgWriteCtx::new("pd-admin")
                                        .say("材料已删除")
                                        .refresh(OrgRefresh::PdReload),
                                );
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label(tr("类型"));
                        ui.selectable_value(
                            &mut self.settings.pd_admin_mat_kind,
                            "ppt".to_string(),
                            "演示",
                        );
                        ui.selectable_value(
                            &mut self.settings.pd_admin_mat_kind,
                            "pdf".to_string(),
                            "文档",
                        );
                        ui.selectable_value(
                            &mut self.settings.pd_admin_mat_kind,
                            "link".to_string(),
                            "链接",
                        );
                        if self.settings.pd_admin_mat_kind == "ppt" {
                            // Line R7a (D5): only the canonical
                            // targets remain — the legacy deck /
                            // index targets can no longer be
                            // created from this face either.
                            ui.label(tr("指向"));
                            ui.selectable_value(
                                &mut self.settings.pd_admin_mat_ref_kind,
                                "module_index".to_string(),
                                "新索引",
                            );
                            ui.selectable_value(
                                &mut self.settings.pd_admin_mat_ref_kind,
                                "module_version".to_string(),
                                "模块版本",
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("标题"));
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_mat_title,
                        ));
                        ui.label(match self.settings.pd_admin_mat_kind.as_str() {
                            "ppt" => tr("索引/版本 ID"),
                            "pdf" => tr("文件路径"),
                            _ => tr("URL"),
                        });
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_mat_ref,
                        ));
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("归档到"));
                        egui::ComboBox::from_id_salt(format!(
                            "pd_admin_mat_new_folder_{pid}"
                        ))
                        .selected_text(mat_folder_name(
                            &self.settings.pd_admin_mat_new_folder.clone(),
                        ))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings.pd_admin_mat_new_folder,
                                String::new(),
                                "未分组",
                            );
                            for (mfid, mfname, depth) in &mat_tree {
                                ui.selectable_value(
                                    &mut self
                                        .settings
                                        .pd_admin_mat_new_folder,
                                    mfid.clone(),
                                    format!(
                                        "{}{}",
                                        "　".repeat(*depth),
                                        mfname
                                    ),
                                );
                            }
                        });
                    });
                    if self.settings.pd_admin_mat_kind == "pdf" {
                        ui.label(note_rt(
                            tr("PDF 材料文件会上传到服务器，成员打开与缓存时随产品一同获取。"),
                            11.5,
                        ));
                    }
                    if q_primary_button(ui, tr("添加材料")).clicked()
                        && self.require_org_online("添加下发产品材料")
                    {
                        let kind = self.settings.pd_admin_mat_kind.clone();
                        let mut refr = self.settings.pd_admin_mat_ref.clone();
                        // A dispatched PDF travels by blob
                        // (product snapshot line): upload
                        // the file first and file the row
                        // under its blob form, never a
                        // path on the admin's disk.
                        if kind == "pdf"
                            && qimu_core::store_misc::product_material_blob_ref(&refr).is_none()
                        {
                            match std::fs::read(&refr) {
                                Ok(bytes) if !bytes.is_empty() => {
                                    let file_name = std::path::Path::new(&refr)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| "material.pdf".to_string());
                                    // P4 sync-registered: the
                                    // add seat's upload leg.
                                    match self.call(
                                        "POST",
                                        &format!("/v1/products/{pid}/materials/file"),
                                        Some(json!({
                                            "file_name": file_name,
                                            "data_base64": b64e(&bytes),
                                        })),
                                    ) {
                                        Ok(v) => refr = s(&v, "path"),
                                        Err(e) => {
                                            self.msg = format!("上传材料文件失败：{e}");
                                            refr.clear();
                                        }
                                    }
                                }
                                _ => {
                                    self.msg = "请选择本机上存在的 PDF 文件".into();
                                    refr.clear();
                                }
                            }
                        }
                        if !refr.is_empty() {
                        let mut body = match kind.as_str() {
                            "ppt" => json!({
                                "kind": "ppt",
                                "title": self.settings.pd_admin_mat_title.clone(),
                                "ref_kind": self.settings.pd_admin_mat_ref_kind.clone(),
                                "ref_id": refr,
                            }),
                            "pdf" => json!({
                                "kind": "pdf",
                                "title": self.settings.pd_admin_mat_title.clone(),
                                "path": refr,
                            }),
                            _ => json!({
                                "kind": "link",
                                "title": self.settings.pd_admin_mat_title.clone(),
                                "url": refr,
                            }),
                        };
                        body["folder_id"] = json!(
                            self.settings.pd_admin_mat_new_folder.clone()
                        );
                        let mat_title_snap = self.settings.pd_admin_mat_title.clone();
                        let mat_ref_snap = self.settings.pd_admin_mat_ref.clone();
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            format!("/v1/admin/products/{pid}/materials"),
                            Some(body),
                            OrgWriteCtx::new("pd-admin")
                                .say("材料已添加")
                                .refresh(OrgRefresh::PdReload)
                                .clear(OrgField::MatTitle, mat_title_snap)
                                .clear(OrgField::MatRef, mat_ref_snap),
                        );
                        }
                    }
                }
                ui.add_space(8.0);
            }

            // The armed delete's standard confirmation
            // (converge batch 3): one modal for the
            // folder and product rows above, replacing
            // their inline two-step buttons. Cancel /
            // close mark / backdrop / Esc disarm; the
            // confirm runs the same write the second
            // click used to.
            let armed = self.settings.pd_admin_confirm.clone();
            if !armed.is_empty() {
                let (title, body, confirm_label) =
                    if let Some(fid) = armed.strip_prefix("folder:") {
                        (
                            format!("{}「{}」？", tr("删除下发文件夹"), folder_name(fid)),
                            tr("其中的产品将移出分组，不会被删除。"),
                            tr("删除文件夹"),
                        )
                    } else {
                        let name = items
                            .iter()
                            .find(|item| s(item, "id") == armed)
                            .map(|item| s(item, "name"))
                            .unwrap_or_default();
                        (
                            format!("{}「{}」？", tr("删除下发产品"), name),
                            tr("该下发产品将被删除。"),
                            tr("删除"),
                        )
                    };
                match crate::modal_kit::confirm(
                    ui.ctx(),
                    egui::Id::new("pd-admin-delete"),
                    crate::modal_kit::ConfirmSpec::danger(&title, body, confirm_label),
                ) {
                    crate::modal_kit::ConfirmOutcome::Confirmed => {
                        self.settings.pd_admin_confirm.clear();
                        if let Some(fid) = armed.strip_prefix("folder:") {
                            if self.require_org_online("删除下发文件夹") {
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!("/v1/admin/product-folders/{fid}/delete"),
                                    None,
                                    OrgWriteCtx::new("pd-admin")
                                        .say("下发文件夹已删除（其中产品已移出分组）")
                                        .refresh(OrgRefresh::PdReload),
                                );
                            }
                        } else if self.require_org_online("删除下发产品") {
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                format!("/v1/admin/products/{armed}/delete"),
                                None,
                                OrgWriteCtx::new("pd-admin")
                                    .say("下发产品已删除")
                                    .refresh(OrgRefresh::PdReload),
                            );
                        }
                    }
                    crate::modal_kit::ConfirmOutcome::Cancelled => {
                        self.settings.pd_admin_confirm.clear();
                    }
                    _ => {}
                }
            }
        });
    }

    pub(crate) fn settings_local_migration(&mut self, ui: &mut egui::Ui) {
        if !self.settings.mig_status_loaded {
            self.settings.mig_status_loaded = true;
            if self.org_online() {
                self.reread_enterprise_status();
            }
        }
        settings_card(ui, |ui| {
            section_title(
                ui,
                "本地迁移",
                "把这台电脑上的启幕本地库（设置、资产与目录结构）经组织服务器中继，迁移到另一台电脑。",
            );
            // 常驻小字注明（用户 2026-11-30 令）：本地迁移是企业订阅
            // 功能之一，与下方五态门控提示并存、不替代。
            ui.label(note_rt(
                tr("本功能为企业订阅功能，需开启企业订阅后可用。"),
                11.5,
            ));
            ui.add_space(8.0);
            if self.user.is_none() && !self.org_online() {
                ui.label(
                    egui::RichText::new(tr("本地迁移需要先连接组织服务器。"))
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                if q_primary_button(ui, tr("去连接服务器")).clicked() {
                    self.select_settings_section("服务器");
                }
            } else if self.user.is_none() {
                ui.label(
                    egui::RichText::new(tr(
                        "本地迁移需要登录组织账号后使用，游客身份不能发起或接收迁移。",
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_MAIN)),
                );
            } else if !self
                .active
                .and_then(|i| self.conns.get(i))
                .is_some_and(|c| c.caps.is_some())
            {
                // Protocol attribution (2026-12-03): the
                // active server's /health carries no caps —
                // it predates the protocol mechanism, so its
                // enterprise surface does not exist and the
                // status read above 404'd into the same
                // not-subscribed shape. Blame the server's
                // age, not its subscription; a server WITH
                // caps falls through to the genuine
                // not-subscribed wording below.
                badge(ui, tr("服务器版本过低"), BadgeTone::Warn);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr(
                        "此功能需要较新的服务器版本支持。本服务器版本过低，请联系管理员更新服务器后再试。",
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_MAIN)),
                );
            } else if !enterprise_subscribed(&self.enterprise_status) {
                badge(ui, tr("需要企业订阅"), BadgeTone::Warn);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr(
                        "此功能需要开启企业订阅。本服务器尚未开通企业订阅，请联系管理员在「企业订阅」设置中开通。",
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_MAIN)),
                );
            } else if !enterprise_feature_on(&self.enterprise_status, "migration") {
                badge(ui, tr("服务器未开启"), BadgeTone::Warn);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr(
                        "服务器尚未开启本地迁移功能，请联系管理员在企业订阅设置中开启。",
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_MAIN)),
                );
            } else {
                self.mig_panel(ui);
            }
        });
    }

    /// The live migration panel (enterprise phase 2): idle
    /// entries, a running transfer's link / progress, the
    /// receive confirmation (design §6 — backup-then-overwrite,
    /// never a merge), and the terminal note. All run state
    /// lives in SettingsState and is fed by App::mig_poll; the
    /// transfer itself runs on the mig_* workers in main.rs.
    fn mig_panel(&mut self, ui: &mut egui::Ui) {
        badge(ui, tr("功能可用"), BadgeTone::Ok);
        ui.add_space(8.0);
        // Receive confirmation: a manifest is waiting and the
        // local library is not empty. Nothing has been written
        // anywhere yet; proceeding backs the current library up
        // first and aborts untouched if the backup fails.
        if let Some(manifest) = self.settings.mig_offer.clone() {
            let total = manifest
                .get("total_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let nblobs = manifest
                .get("blobs")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let (u, f, i) = self.settings.mig_offer_local.unwrap_or((0, 0, 0));
            ui.label(
                egui::RichText::new(format!(
                    "源机将迁入 {nblobs} 项内容（共 {}）。本机现有本地库（{u} 个模块 / {f} 个文件夹 / {i} 个索引）将被整体替换——迁移不做合并。开始前会先把本机库完整备份，备份失败则自动中止、现行库不受影响。",
                    mig_fmt_bytes(total)
                ))
                .size(12.5)
                .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if q_primary_button(ui, tr("先备份再接收")).clicked() {
                    self.mig_decide(true);
                }
                if ui.button(tr("取消")).clicked() {
                    self.mig_decide(false);
                }
            });
            return;
        }
        if self.settings.mig_running {
            if !self.settings.mig_phase.is_empty() {
                ui.label(
                    egui::RichText::new(self.settings.mig_phase.clone())
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(6.0);
            }
            if self.settings.mig_is_source && !self.settings.mig_link_out.is_empty() {
                let mut link = self.settings.mig_link_out.clone();
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut link)
                            .desired_width(520.0)
                            .interactive(false),
                    );
                    if ui.button(tr("复制链接")).clicked() {
                        ui.ctx()
                            .copy_text(self.settings.mig_link_out.clone());
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr(
                        "链接 30 分钟内有效、只能使用一次；接收端必须登录与源机相同的账号。",
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(6.0);
            }
            if let Some((done, total)) = self.settings.mig_progress {
                if total > 0 {
                    let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                    ui.label(
                        egui::RichText::new(format!(
                            "已传输 {} / {}",
                            mig_fmt_bytes(done),
                            mig_fmt_bytes(total)
                        ))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    ui.add_space(6.0);
                }
            }
            if ui.button(tr("取消迁移")).clicked() {
                self.mig_cancel();
            }
            return;
        }
        if !self.settings.mig_note.is_empty() {
            ui.label(
                egui::RichText::new(self.settings.mig_note.clone())
                    .size(12.5)
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            if ui.button(tr("关闭")).clicked() {
                self.mig_reset();
            }
            ui.add_space(10.0);
        }
        if q_primary_button(ui, tr("发起迁移（生成链接）")).clicked() {
            self.mig_start_source();
        }
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(tr(
                "接收迁移：把另一台电脑生成的链接粘贴到下面（需与对方登录同一账号）：",
            ))
            .size(12.5)
            .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.settings.mig_link_in)
                .desired_width(520.0)
                .hint_text("qimu-migration://…"),
        );
        ui.add_space(6.0);
        if ui.button(tr("接收迁移（输入链接）")).clicked() {
            self.mig_start_target();
        }
    }
}
