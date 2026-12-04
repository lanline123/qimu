//! 组织管理、授权管理与服务器分区。

use crate::*;
use super::*;

impl App {
    pub(crate) fn settings_org(&mut self, ui: &mut egui::Ui) {
        let depts = self
            .org
            .get("departments")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let users = self
            .org
            .get("users")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let is_super = self.role() == "super";
        let my_dept_id = self.user.as_ref().map(|u| s(u, "dept_id")).unwrap_or_default();

        let dept_name_of = |id: &str| -> String {
            if id.is_empty() {
                return "全公司（未分部门）".into();
            }
            depts
                .iter()
                .find(|d| s(d, "id") == id)
                .map(|d| s(d, "name"))
                .unwrap_or_else(|| id.to_string())
        };

        let dept_within_client = |dept_id: &str, ancestor_id: &str| -> bool {
            if ancestor_id.is_empty() {
                return false;
            }
            let mut cur = dept_id.to_string();
            for _ in 0..=depts.len() {
                if cur == ancestor_id {
                    return true;
                }
                let next = depts
                    .iter()
                    .find(|d| s(d, "id") == cur)
                    .and_then(|d| d["parent_id"].as_str())
                    .map(|x| x.to_string());
                match next {
                    Some(p) => cur = p,
                    None => break,
                }
            }
            false
        };

        // Scope filter for dept_admin: limit to own dept subtree
        let visible_depts: Vec<Value> = if is_super {
            depts.clone()
        } else {
            depts
                .iter()
                .filter(|d| dept_within_client(&s(d, "id"), &my_dept_id))
                .cloned()
                .collect()
        };
        if !is_super && !my_dept_id.is_empty() {
            let valid_sel = self
                .settings
                .org_sel_dept
                .as_deref()
                .is_some_and(|id| dept_within_client(id, &my_dept_id));
            if !valid_sel {
                self.settings.org_sel_dept = Some(my_dept_id.clone());
            }
        }

        // Ordered tree walk
        let mut tree_rows: Vec<(Value, usize)> = Vec::new();
        fn walk_depts(
            all: &[Value],
            parent: Option<&str>,
            depth: usize,
            out: &mut Vec<(Value, usize)>,
        ) {
            for d in all {
                let p = d["parent_id"].as_str();
                if p == parent {
                    out.push((d.clone(), depth));
                    walk_depts(all, Some(&s(d, "id")), depth + 1, out);
                }
            }
        }
        if is_super {
            walk_depts(&depts, None, 0, &mut tree_rows);
            for d in &depts {
                if !tree_rows.iter().any(|(x, _)| s(x, "id") == s(d, "id")) {
                    tree_rows.push((d.clone(), 0));
                }
            }
        } else {
            for d in &visible_depts {
                let mut depth = 0;
                let mut cur = s(d, "id");
                while cur != my_dept_id && depth < 8 {
                    if let Some(p) = depts
                        .iter()
                        .find(|x| s(x, "id") == cur)
                        .and_then(|x| x["parent_id"].as_str())
                    {
                        cur = p.to_string();
                        depth += 1;
                    } else {
                        break;
                    }
                }
                tree_rows.push((d.clone(), depth));
            }
        }

        settings_card(ui, |ui| {
            section_title(
                ui,
                "部门组织树",
                if is_super {
                    "选择部门即可查看其成员、重命名或在所选部门下新建子部门。"
                } else {
                    "部门管理员可在本人管辖部门及子部门内维护组织。"
                },
            );
            if is_super
                && tree_row(
                    ui,
                    self.settings.org_sel_dept.is_none(),
                    0.0,
                    Some(ChromeIcon::Home),
                    &format!("全公司（共 {} 人）", users.len()),
                    13.0,
                )
                .clicked()
            {
                self.settings.org_sel_dept = None;
                self.settings.dept_rename.clear();
            }
            for (d, depth) in &tree_rows {
                let did = s(d, "id");
                let dname = s(d, "name");
                let direct_cnt = users.iter().filter(|u| s(u, "dept_id") == did).count();
                let total_cnt = users
                    .iter()
                    .filter(|u| dept_within_client(&s(u, "dept_id"), &did))
                    .count();
                let selected = self.settings.org_sel_dept.as_deref() == Some(did.as_str());
                let row_label = if total_cnt > direct_cnt {
                    format!("{dname}（直属 {direct_cnt} · 含下级 {total_cnt}）")
                } else {
                    format!("{dname}（{direct_cnt} 人）")
                };
                if tree_row(
                    ui,
                    selected,
                    *depth as f32 * 16.0,
                    Some(ChromeIcon::Directory),
                    &row_label,
                    12.5,
                )
                .clicked()
                {
                    self.settings.org_sel_dept = Some(did);
                    self.settings.dept_rename = dname;
                }
            }
            ui.add_space(10.0);
            if let Some(sel_id) = self.settings.org_sel_dept.clone() {
                if self.settings.dept_rename.is_empty() {
                    self.settings.dept_rename = dept_name_of(&sel_id);
                }
                ui.horizontal(|ui| {
                    ui.label(tr("重命名选中部门"));
                    ui.add_sized(
                        [200.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.dept_rename),
                    );
                    if btn_default_enabled(
                        ui,
                        !self.settings.dept_rename.trim().is_empty(),
                        tr("保存部门名"),
                    )
                    .clicked()
                        && self.require_org_online("重命名部门")
                    {
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            format!("/v1/org/departments/{sel_id}/rename"),
                            Some(json!({ "name": self.settings.dept_rename.trim() })),
                            OrgWriteCtx::new("org:departments")
                                .say("部门已重命名")
                                .refresh(OrgRefresh::All),
                        );
                    }
                });
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                let target_note = match &self.settings.org_sel_dept {
                    Some(pid) => format!("在「{}」下建子部门", dept_name_of(pid)),
                    None => "新建一级部门".into(),
                };
                ui.label(target_note);
                ui.add_sized(
                    [200.0, 26.0],
                    egui::TextEdit::singleline(&mut self.settings.dept_name)
                        .hint_text(tr("输入新部门名称")),
                );
                let can_create_dept = !self.settings.dept_name.trim().is_empty()
                    && (is_super || self.settings.org_sel_dept.is_some());
                if btn_default_enabled(ui, can_create_dept, tr("添加部门")).clicked()
                    && self.require_org_online("添加部门")
                {
                    let body = match &self.settings.org_sel_dept {
                        Some(pid) => json!({
                            "name": self.settings.dept_name.trim(),
                            "parent_id": pid,
                        }),
                        None => json!({ "name": self.settings.dept_name.trim() }),
                    };
                    let dept_name_snap = self.settings.dept_name.clone();
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "POST",
                        "/v1/org/departments".to_string(),
                        Some(body),
                        OrgWriteCtx::new("org:departments")
                            .say("部门已添加")
                            .refresh(OrgRefresh::All)
                            .clear(OrgField::DeptName, dept_name_snap),
                    );
                }
            });
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            let scope_title = match &self.settings.org_sel_dept {
                Some(did) => format!("成员列表 · {}", dept_name_of(did)),
                None => "成员列表 · 全公司".into(),
            };
            section_title(
                ui,
                &scope_title,
                "包含账号、姓名、所属部门、系统角色与启用状态。",
            );
            let filtered_users: Vec<Value> = users
                .iter()
                .filter(|u| match &self.settings.org_sel_dept {
                    Some(did) => dept_within_client(&s(u, "dept_id"), did),
                    None => true,
                })
                .cloned()
                .collect();

            if filtered_users.is_empty() {
                ui.label(
                    egui::RichText::new(tr("该范围暂无成员。"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }

            let mut toggle_disable: Option<(String, bool)> = None;
            let mut begin_edit_user: Option<Value> = None;
            for u in &filtered_users {
                let uid = s(u, "id");
                let uname = s(u, "username");
                let dname = s(u, "display_name");
                let urole = s(u, "role");
                let udept = s(u, "dept_id");
                let disabled = u.get("disabled").and_then(|v| v.as_bool()) == Some(true);
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{dname} ({uname})"))
                                    .strong()
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            badge(
                                ui,
                                role_label(&urole),
                                match urole.as_str() {
                                    "super" => BadgeTone::Warn,
                                    "dept_admin" => BadgeTone::Info,
                                    _ => BadgeTone::Neutral,
                                },
                            );
                            ui.label(
                                egui::RichText::new(dept_name_of(&udept))
                                    .size(11.5)
                                    .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            if disabled {
                                badge(ui, "已停用", BadgeTone::Bad);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_super && uid != self.my_id {
                                        if ui
                                            .button(if disabled {
                                                tr("启用")
                                            } else {
                                                tr("停用")
                                            })
                                            .clicked()
                                        {
                                            toggle_disable = Some((uid.clone(), !disabled));
                                        }
                                        if ui.button("调整部门 / 角色").clicked() {
                                            begin_edit_user = Some(u.clone());
                                        }
                                    } else if !is_super
                                        && uid != self.my_id
                                        && s(u, "role") == "member"
                                    {
                                        // Dept admin (audit G5): the
                                        // roster reaching this page is
                                        // already scoped to their
                                        // subtree server-side, and the
                                        // server re-checks the permit
                                        // on the write itself — plain
                                        // members only.
                                        if ui
                                            .button(if disabled {
                                                tr("启用")
                                            } else {
                                                tr("停用")
                                            })
                                            .clicked()
                                        {
                                            toggle_disable = Some((uid.clone(), !disabled));
                                        }
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
            if let Some((uid, next_disabled)) = toggle_disable {
                if self.require_org_online(if next_disabled { "停用账号" } else { "启用账号" })
                {
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "POST",
                        format!("/v1/org/users/{uid}/disable"),
                        Some(json!({ "disabled": next_disabled })),
                        OrgWriteCtx::new("org:users")
                            .say(if next_disabled {
                                "账号已停用"
                            } else {
                                "账号已启用"
                            })
                            .refresh(OrgRefresh::All),
                    );
                }
            }
            if let Some(u) = begin_edit_user {
                self.settings.edit_user_id = s(&u, "id");
                self.settings.edit_user_dept = s(&u, "dept_id");
                self.settings.edit_user_role = s(&u, "role");
            }

            if is_super && !self.settings.edit_user_id.is_empty() {
                let target_label = users
                    .iter()
                    .find(|u| s(u, "id") == self.settings.edit_user_id)
                    .map(|u| format!("{} ({})", s(u, "display_name"), s(u, "username")))
                    .unwrap_or_else(|| self.settings.edit_user_id.clone());
                ui.add_space(8.0);
                egui::Frame::NONE
                    .fill(palette_color(CARD_BG))
                    .stroke(egui::Stroke::new(1.0, ACCENT))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("正在调整：{target_label}"));
                            egui::ComboBox::from_id_salt("edit_user_dept")
                                .selected_text(dept_name_of(&self.settings.edit_user_dept))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.settings.edit_user_dept,
                                        String::new(),
                                        "无（未分配部门）",
                                    );
                                    for d in &depts {
                                        ui.selectable_value(
                                            &mut self.settings.edit_user_dept,
                                            s(d, "id"),
                                            s(d, "name"),
                                        );
                                    }
                                });
                            egui::ComboBox::from_id_salt("edit_user_role")
                                .selected_text(role_label(&self.settings.edit_user_role))
                                .show_ui(ui, |ui| {
                                    for (rk, rl) in [
                                        ("member", "普通成员"),
                                        ("dept_admin", "部门管理员"),
                                        ("super", "超级管理员"),
                                    ] {
                                        ui.selectable_value(
                                            &mut self.settings.edit_user_role,
                                            rk.into(),
                                            rl,
                                        );
                                    }
                                });
                            if btn_primary(ui, "保存调整").clicked()
                                && self.require_org_online("调整成员部门与角色")
                            {
                                let uid = self.settings.edit_user_id.clone();
                                let dept_arg = if self.settings.edit_user_dept.trim().is_empty() {
                                    Value::Null
                                } else {
                                    json!(self.settings.edit_user_dept)
                                };
                                self.org_write_submit(
                                    OrgChannel::Rest,
                                    "POST",
                                    format!("/v1/org/users/{uid}/update"),
                                    Some(json!({
                                        "dept_id": dept_arg,
                                        "role": self.settings.edit_user_role,
                                    })),
                                    OrgWriteCtx::new("org:users")
                                        .say("成员部门与角色已更新")
                                        .refresh(OrgRefresh::All)
                                        .clear(OrgField::EditUserId, uid.clone()),
                                );
                            }
                            if btn_weak(ui, "取消").clicked() {
                                self.settings.edit_user_id.clear();
                            }
                        });
                    });
            }

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(if is_super {
                    tr("创建新成员账号")
                } else {
                    // A dept_admin's form is the relay model's
                    // "add an employee to my department" door:
                    // role and department are already clamped to
                    // member + own subtree above and server-side.
                    tr("添加本部门员工")
                })
                .strong()
                .size(13.5),
            );
            ui.add_space(6.0);
            if !is_super {
                self.settings.user_role_pick = "member".into();
                if self.settings.user_dept_pick.is_empty() {
                    self.settings.user_dept_pick = my_dept_id.clone();
                }
            } else if self.settings.user_role_pick.is_empty() {
                self.settings.user_role_pick = "member".into();
            }
            egui::Grid::new("create_user_grid")
                .num_columns(4)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label("登录账号");
                    ui.add_sized(
                        [160.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.user_name)
                            .hint_text("例如：zhangsan"),
                    );
                    ui.label("显示姓名");
                    ui.add_sized(
                        [160.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.user_display)
                            .hint_text("例如：张三"),
                    );
                    ui.end_row();
                    ui.label("初始密码");
                    ui.add_sized(
                        [160.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.user_password)
                            .password(true)
                            .hint_text("至少 8 位"),
                    );
                    ui.label("所属部门");
                    egui::ComboBox::from_id_salt("new_user_dept")
                        .selected_text(dept_name_of(&self.settings.user_dept_pick))
                        .show_ui(ui, |ui| {
                            if is_super {
                                ui.selectable_value(
                                    &mut self.settings.user_dept_pick,
                                    String::new(),
                                    "无（全公司根）",
                                );
                            }
                            for d in &visible_depts {
                                ui.selectable_value(
                                    &mut self.settings.user_dept_pick,
                                    s(d, "id"),
                                    s(d, "name"),
                                );
                            }
                        });
                    ui.end_row();
                    if is_super {
                        ui.label("系统角色");
                        egui::ComboBox::from_id_salt("new_user_role")
                            .selected_text(role_label(&self.settings.user_role_pick))
                            .show_ui(ui, |ui| {
                                for (rk, rl) in [
                                    ("member", "普通成员"),
                                    ("dept_admin", "部门管理员"),
                                    ("super", "超级管理员"),
                                ] {
                                    ui.selectable_value(
                                        &mut self.settings.user_role_pick,
                                        rk.into(),
                                        rl,
                                    );
                                }
                            });
                        ui.label("");
                        ui.label("");
                        ui.end_row();
                    }
                });
            ui.add_space(8.0);
            let can_create = !self.settings.user_name.trim().is_empty()
                && !self.settings.user_display.trim().is_empty()
                && self.settings.user_password.chars().count() >= 8;
            if btn_primary(ui, tr("创建账号"))
                .on_disabled_hover_text("需填账号、姓名与至少 8 位密码")
                .clicked()
            {
                if !can_create {
                    self.say("请填写账号、姓名，并设置至少 8 位密码");
                } else if self.require_org_online("创建账号") {
                    let dept_arg = if self.settings.user_dept_pick.trim().is_empty() {
                        Value::Null
                    } else {
                        json!(self.settings.user_dept_pick)
                    };
                    let name_snap = self.settings.user_name.clone();
                    let display_snap = self.settings.user_display.clone();
                    let password_snap = self.settings.user_password.clone();
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "POST",
                        "/v1/org/users".to_string(),
                        Some(json!({
                            "username": self.settings.user_name.trim(),
                            "display_name": self.settings.user_display.trim(),
                            "password": self.settings.user_password,
                            "dept_id": dept_arg,
                            "role": if is_super { self.settings.user_role_pick.as_str() } else { "member" },
                        })),
                        OrgWriteCtx::new("org:users")
                            .say("账号已创建")
                            .refresh(OrgRefresh::All)
                            .clear(OrgField::UserName, name_snap)
                            .clear(OrgField::UserDisplay, display_snap)
                            .clear(OrgField::UserPassword, password_snap),
                    );
                }
            }
        });
    }

    pub(crate) fn settings_grants(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        if !self.settings.grants_loaded {
            self.settings.grants_loaded = true;
            // Async P1-B: the first read rides the TM; the
            // fill-in (`on_settings_read_landed`) sets
            // `self.grants`, and a failure leaves the standing
            // list, as the synchronous read did.
            let _ = self.remote_submit_get(
                RemoteKind::SettingsGrants,
                "settings",
                "/v1/grants".to_string(),
            );
        }
        let depts = self
            .org
            .get("departments")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let users = self
            .org
            .get("users")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        if self.settings.grant_group.is_empty() {
            if let Some(first) = self.groups.first() {
                self.settings.grant_group = s(first, "id");
            }
        }
        if self.settings.grant_subject_type.is_empty() {
            self.settings.grant_subject_type = "dept".into();
        }
        if self.settings.grant_capability.is_empty() {
            self.settings.grant_capability = "view".into();
        }

        let subject_label = |stype: &str, sid: &str| -> String {
            if stype == "dept" {
                let dname = depts
                    .iter()
                    .find(|d| s(d, "id") == sid)
                    .map(|d| s(d, "name"))
                    .unwrap_or_else(|| sid.to_string());
                format!("部门 · {dname}")
            } else {
                let uname = users
                    .iter()
                    .find(|u| s(u, "id") == sid)
                    .map(|u| format!("{} ({})", s(u, "display_name"), s(u, "username")))
                    .unwrap_or_else(|| sid.to_string());
                format!("个人 · {uname}")
            }
        };

        settings_card(ui, |ui| {
            section_title(ui, "内容组", "模块与索引按内容组隔离；部门默认向下继承授权。");
            if !is_super {
                readonly_admin_notice(ui);
            }
            ui.horizontal_wrapped(|ui| {
                for g in &self.groups {
                    badge(ui, &s(g, "name"), BadgeTone::Info);
                }
            });
            if is_super {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("新内容组");
                    ui.add_sized(
                        [220.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.group_name)
                            .hint_text("例如：研发与方案"),
                    );
                    if btn_default_enabled(
                        ui,
                        !self.settings.group_name.trim().is_empty(),
                        tr("添加内容组"),
                    )
                    .clicked()
                        && self.require_org_online("添加内容组")
                    {
                        let group_name_snap = self.settings.group_name.clone();
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            "/v1/groups".to_string(),
                            Some(json!({ "name": self.settings.group_name.trim() })),
                            OrgWriteCtx::new("org:groups")
                                .say("内容组已添加")
                                .refresh(OrgRefresh::All)
                                .clear(OrgField::GroupName, group_name_snap),
                        );
                    }
                });
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("内容组授权清单"))
                        .strong()
                        .size(15.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("刷新授权列表")).clicked() {
                        // Async P1-B: same fill-in as the first
                        // read; its failure surfaces as the
                        // message, as the synchronous read's did.
                        let _ = self.remote_submit_get(
                            RemoteKind::SettingsGrantsRefresh,
                            "settings",
                            "/v1/grants".to_string(),
                        );
                    }
                });
            });
            ui.add_space(8.0);
            if self.grants.is_empty() {
                ui.label(
                    egui::RichText::new(tr("暂无授权记录。"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            for g in &self.grants {
                let gname = self.group_name(&s(g, "group_id"));
                let stype = s(g, "subject_type");
                let sid = s(g, "subject_id");
                let cap = s(g, "capability");
                ui.horizontal(|ui| {
                    badge(ui, &gname, BadgeTone::Neutral);
                    ui.label("→");
                    ui.label(subject_label(&stype, &sid));
                    badge(ui, cap_label(&cap), BadgeTone::Ok);
                });
            }
            if is_super {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("grant_group")
                        .selected_text(if self.settings.grant_group.is_empty() {
                            "选择内容组".into()
                        } else {
                            self.group_name(&self.settings.grant_group)
                        })
                        .show_ui(ui, |ui| {
                            for g in &self.groups {
                                ui.selectable_value(
                                    &mut self.settings.grant_group,
                                    s(g, "id"),
                                    s(g, "name"),
                                );
                            }
                        });
                    let prev_type = self.settings.grant_subject_type.clone();
                    egui::ComboBox::from_id_salt("grant_st")
                        .selected_text(if self.settings.grant_subject_type == "user" {
                            "个人"
                        } else {
                            "部门"
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings.grant_subject_type,
                                "dept".into(),
                                "部门",
                            );
                            ui.selectable_value(
                                &mut self.settings.grant_subject_type,
                                "user".into(),
                                "个人",
                            );
                        });
                    if self.settings.grant_subject_type != prev_type {
                        self.settings.grant_subject_id.clear();
                    }
                    let picked_text = if self.settings.grant_subject_id.is_empty() {
                        if self.settings.grant_subject_type == "user" {
                            "选择成员".into()
                        } else {
                            "选择部门".into()
                        }
                    } else {
                        subject_label(
                            &self.settings.grant_subject_type,
                            &self.settings.grant_subject_id,
                        )
                    };
                    egui::ComboBox::from_id_salt("grant_subject_pick")
                        .selected_text(picked_text)
                        .show_ui(ui, |ui| {
                            if self.settings.grant_subject_type == "user" {
                                for u in &users {
                                    ui.selectable_value(
                                        &mut self.settings.grant_subject_id,
                                        s(u, "id"),
                                        format!("{} ({})", s(u, "display_name"), s(u, "username")),
                                    );
                                }
                            } else {
                                for d in &depts {
                                    ui.selectable_value(
                                        &mut self.settings.grant_subject_id,
                                        s(d, "id"),
                                        s(d, "name"),
                                    );
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("grant_cap")
                        .selected_text(cap_label(&self.settings.grant_capability))
                        .show_ui(ui, |ui| {
                            for (v, l) in [
                                ("view", "查看"),
                                ("use", "使用"),
                                ("publish", "发布"),
                                ("manage", "管理"),
                            ] {
                                ui.selectable_value(
                                    &mut self.settings.grant_capability,
                                    v.into(),
                                    l,
                                );
                            }
                        });
                    if btn_default_enabled(
                        ui,
                        !self.settings.grant_subject_id.trim().is_empty()
                            && !self.settings.grant_group.is_empty(),
                        tr("添加授权"),
                    )
                    .clicked()
                        && self.require_org_online("添加授权")
                    {
                        self.org_write_submit(
                            OrgChannel::Rest,
                            "POST",
                            "/v1/grants".to_string(),
                            Some(json!({
                                "group_id": self.settings.grant_group,
                                "subject_type": self.settings.grant_subject_type,
                                "subject_id": self.settings.grant_subject_id,
                                "capability": self.settings.grant_capability,
                            })),
                            OrgWriteCtx::new("org:grants")
                                .say("已添加授权")
                                .refresh(OrgRefresh::GrantsFlag),
                        );
                    }
                });
            }
        });
    }
}

impl App {
    /// 设置 → 服务器：saved connections, add-by-login, LAN discovery.
    pub(crate) fn settings_servers(&mut self, ui: &mut egui::Ui) {
        // What an account is for (user ruling 2026-11-25): the
        // account is the ticket into the organization, never a
        // sync channel for local material.
        ui.label(
            egui::RichText::new("关于账号")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("登录账号用于访问组织已公开的内容，并使用提交、审批、群组与分享等组织功能。启幕不做云同步：你的素材与文件夹只保存在本机电脑；服务器目录可通过侧边栏的「同步服务器目录」按需同步到本地，同步后断开服务器也能使用。")
                .size(11.5)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("已保存的服务器")
                .strong()
                .size(16.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(6.0);
        if self.conns.is_empty() {
            ui.label(
                egui::RichText::new("暂无保存的服务器。在下方手动添加，或搜索局域网服务器。")
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        let mut action: Option<(usize, &'static str)> = None;
        for i in 0..self.conns.len() {
            let c = self.conns[i].clone();
            let is_active = self.active == Some(i);
            egui::Frame::NONE
                .fill(palette_color(CARD_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&c.name)
                                .strong()
                                .size(13.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        if is_active {
                            ui.label(
                                egui::RichText::new("当前")
                                    .size(11.0)
                                    .color(palette_color(ACCENT_DEEP)),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("删除").clicked() {
                                action = Some((i, "delete"));
                            }
                            if c.token.is_some() && ui.button("断开").clicked() {
                                action = Some((i, "disconnect"));
                            }
                            // 关闭服务器 (user ruling 2026-11-25):
                            // shown on every card and never greyed
                            // for permission — the click prompts
                            // when the identity cannot close it
                            // (button-state standard).
                            if ui.button("关闭服务器").clicked() {
                                action = Some((i, "shutdown"));
                            }
                            if !is_active && ui.button("设为当前").clicked() {
                                action = Some((i, "activate"));
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let (status, color) = match c.status {
                        ConnStatus::Connected => ("已连接", palette_color(CHIP_GREEN_FG)),
                        ConnStatus::Failed => ("连接失败", palette_color(ROSE)),
                        ConnStatus::LoggedOut => ("未登录", palette_color(TEXT_WEAK)),
                        ConnStatus::Anonymous => {
                            ("匿名连接", egui::Color32::from_rgb(0x2F, 0x6B, 0xF5))
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(if c.anon {
                                format!("{} · 匿名", c.url)
                            } else {
                                format!("{} · {}", c.url, c.username)
                            })
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                        );
                        ui.label(egui::RichText::new(status).size(11.5).color(color));
                    });
                    // Protocol soft hint (2026-12-03): the
                    // server declares the minimum client
                    // protocol it accepts; when this client is
                    // below it, say so on the connection's
                    // card. A hint only — login is never
                    // blocked client-side; the server enforces
                    // the floor on writes, in wording an old
                    // client can read.
                    if let Some(min) = c.min_client_api {
                        if min > CLIENT_API_VERSION {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "此服务器要求客户端协议版本不低于 {min}（本机为 {CLIENT_API_VERSION}），部分操作可能被服务器拒绝，请更新客户端。"
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                });
            ui.add_space(8.0);
        }
        if let Some((i, op)) = action {
            match op {
                "activate" => self.activate(i),
                "disconnect" => self.disconnect_conn(i),
                "shutdown" => self.ask_shutdown_server(i),
                "delete" => {
                    if i < self.conns.len() {
                        let was_active = self.active == Some(i);
                        self.conns.remove(i);
                        if was_active {
                            // The active identity's server is gone:
                            // reset the account context (the old code
                            // kept the deleted server's user object
                            // and every org surface on screen), then
                            // re-enter through the first still-connected
                            // saved server, if any — activate()
                            // revalidates it and loads that account.
                            self.active = None;
                            self.user = None;
                            self.token = None;
                            self.clear_account_state();
                            if let Some(j) = (0..self.conns.len())
                                .find(|&j| self.conns[j].status == ConnStatus::Connected)
                            {
                                self.activate(j);
                            }
                        } else if let Some(a) = self.active {
                            if a > i {
                                self.active = Some(a - 1);
                            }
                        }
                        self.persist_conns();
                        self.msg = "已删除该服务器".into();
                    }
                }
                _ => {}
            }
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new("添加服务器")
                .strong()
                .size(16.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(6.0);
        let mut fetch_name = false;
        egui::Grid::new("add_server_grid")
            .num_columns(2)
            .spacing([10.0, 10.0])
            .show(ui, |ui| {
                ui.label("服务器地址");
                ui.add_sized(
                    [380.0, 30.0],
                    egui::TextEdit::singleline(&mut self.add_url)
                        .hint_text("http://192.168.1.10:8730"),
                );
                ui.end_row();
                ui.label("服务器名称");
                ui.horizontal(|ui| {
                    ui.set_width(380.0);
                    ui.add_sized(
                        [282.0, 30.0],
                        egui::TextEdit::singleline(&mut self.add_name)
                            .hint_text("自定义名称，或从服务器获取"),
                    );
                    fetch_name = ui
                        .add_enabled(
                            !self.add_url.trim().is_empty(),
                            egui::Button::new("获取名称")
                                .corner_radius(6)
                                .min_size(egui::vec2(90.0, 30.0)),
                        )
                        .clicked();
                });
                ui.end_row();
                ui.label("账号");
                ui.add_sized(
                    [380.0, 30.0],
                    egui::TextEdit::singleline(&mut self.add_user),
                );
                ui.end_row();
                ui.label("密码");
                ui.add_sized(
                    [380.0, 30.0],
                    egui::TextEdit::singleline(&mut self.add_pass).password(true),
                );
                ui.end_row();
            });
        if fetch_name {
            self.fetch_add_server_name();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.add_url.trim().is_empty(),
                    egui::Button::new(
                        egui::RichText::new("登录并添加").color(egui::Color32::WHITE),
                    )
                    .fill(ACCENT)
                    .corner_radius(6)
                    .min_size(egui::vec2(120.0, 30.0)),
                )
                .clicked()
            {
                self.add_server_login();
            }
            if ui
                .add_enabled(
                    !self.add_url.trim().is_empty(),
                    egui::Button::new(egui::RichText::new("匿名添加"))
                        .corner_radius(6)
                        .min_size(egui::vec2(120.0, 30.0)),
                )
                .clicked()
            {
                self.add_server_anon();
            }
        });
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("局域网发现")
                    .strong()
                    .size(16.0)
                    .color(palette_color(TEXT_MAIN)),
            );
            if self.disc_scanning {
                ui.label(
                    egui::RichText::new("搜索中…")
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            } else if ui.button("搜索局域网服务器").clicked() {
                self.start_discovery();
            }
        });
        ui.add_space(6.0);
        if self.discovered.is_empty() {
            ui.label(
                egui::RichText::new("点「搜索局域网服务器」自动发现同一局域网内的启幕服务器。")
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
        }
        let mut use_server: Option<(String, String)> = None;
        for d in self.discovered.clone() {
            let name = s(&d, "name");
            let url = s(&d, "url");
            let ver = s(&d, "version");
            egui::Frame::NONE
                .fill(palette_color(CARD_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(if name.is_empty() {
                                "启幕服务器"
                            } else {
                                &name
                            })
                            .size(13.0)
                            .color(palette_color(TEXT_MAIN)),
                        );
                        ui.label(
                            egui::RichText::new(format!("{url} · v{ver}"))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("添加并登录").clicked() {
                                use_server = Some((url.clone(), name.clone()));
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
        if let Some((url, name)) = use_server {
            self.add_url = url;
            self.add_name = if name.is_empty() {
                "启幕服务器".to_string()
            } else {
                name
            };
            self.msg =
                "服务器名称和地址已填入上方表单：输入账号密码点「登录并添加」，或点「匿名添加」浏览公开内容"
                    .into();
        }
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("软件更新")
                .strong()
                .size(16.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("当前版本 v{}", env!("CARGO_PKG_VERSION")))
                    .size(11.5)
                    .color(palette_color(TEXT_WEAK)),
            );
            if ui.button("检查更新").clicked() {
                self.check_update(true);
            }
        });
        ui.label(
            egui::RichText::new(match self.update_channel() {
                UpdateChannel::LanMirror => "更新通道：组织服务器镜像（已登录）",
                UpdateChannel::Github => "更新通道：GitHub 发布（未登录）",
            })
            .size(11.5)
            .color(palette_color(TEXT_WEAK)),
        );
        if let Some(note) = &self.upd_note {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(note.clone())
                    .size(11.5)
                    .color(palette_color(ACCENT_DEEP)),
            );
        }
    }
}
