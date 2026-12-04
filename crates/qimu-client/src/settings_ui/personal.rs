//! 个人偏好、演示偏好与个人资料三个分区的页面方法。

use crate::*;
use super::*;

impl App {
    pub(crate) fn settings_personal_prefs(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(ui, "外观与语言", "控制本机客户端的主题外观与界面显示语言。");
            egui::Grid::new("personal_prefs_grid")
                .num_columns(2)
                .spacing([18.0, 12.0])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("界面主题"))
                            .size(13.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    let cur_theme = usize::from(LIGHT_THEME.get());
                    if let Some(sel) =
                        segmented(ui, &["深色模式", "浅色模式"], cur_theme, SegStyle::Soft)
                    {
                        let light = sel == 1;
                        LIGHT_THEME.set(light);
                        apply_modern_style(ui.ctx());
                        save_client_settings(
                            json!({ "theme": if light { "light" } else { "dark" } }),
                        );
                        ui.ctx().request_repaint();
                        self.say(if light {
                            "已切换为浅色模式"
                        } else {
                            "已切换为深色模式"
                        });
                    }
                    ui.end_row();

                    ui.label(
                        egui::RichText::new(tr("界面语言"))
                            .size(13.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    let cur_lang = usize::from(ENGLISH_UI.get());
                    if let Some(sel) =
                        segmented(ui, &["中文", "English"], cur_lang, SegStyle::Soft)
                    {
                        let english = sel == 1;
                        ENGLISH_UI.set(english);
                        save_client_settings(
                            json!({ "locale": if english { "en-us" } else { "zh-hans" } }),
                        );
                        ui.ctx().request_repaint();
                        self.say(if english {
                            "Interface language switched to English"
                        } else {
                            "界面语言已切换为中文"
                        });
                    }
                    ui.end_row();
                });
        });

        ui.add_space(12.0);
        self.settings_lang_priority(ui);

        ui.add_space(12.0);
        self.settings_base_languages(ui);

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "个人通讯录",
                "把常打交道的同事加入常用联系人，分享演示稿时一步直达。",
            );
            let mut remove_idx: Option<usize> = None;
            ui.horizontal_wrapped(|ui| {
                if self.my_contacts.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("还没有常用联系人。"))
                            .size(12.0)
                            .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                            .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    for (idx, name) in self.my_contacts.iter().enumerate() {
                        egui::Frame::NONE
                            .fill(palette_color(HOVER_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                            .corner_radius(12)
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(name)
                                            .size(12.5)
                                            .color(palette_color(TEXT_MAIN)),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("×")
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_WEAK)),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text(tr("移除联系人"))
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                            });
                    }
                }
            });
            if let Some(idx) = remove_idx {
                let removed = self.my_contacts.remove(idx);
                save_client_settings(json!({ "my_contacts": self.my_contacts }));
                self.say(format!("已从个人通讯录移除「{removed}」"));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [260.0, 28.0],
                    egui::TextEdit::singleline(&mut self.settings.contact_input)
                        .hint_text(tr("输入同事姓名或账号添加")),
                );
                if ui.button(tr("添加到通讯录")).clicked() {
                    let name = self.settings.contact_input.trim().to_string();
                    if name.is_empty() {
                        self.say("请先输入联系人名称");
                    } else if self.my_contacts.iter().any(|x| x == &name) {
                        self.say(format!("「{name}」已在个人通讯录中"));
                    } else {
                        self.my_contacts.push(name.clone());
                        self.settings.contact_input.clear();
                        save_client_settings(json!({ "my_contacts": self.my_contacts }));
                        self.say(format!("已把「{name}」加入个人通讯录"));
                    }
                }
                // M4 (settings-home alignment): the company
                // contacts picker reads organization data
                // (/v1/org/contacts) — an anonymous session has
                // no source for it (the server's auth gate
                // refuses guests), so the picker only renders
                // for a real signed-in account.
                if self.user.is_some() && !self.anon_active() && self.role() != "member" {
                    let label = if self.settings.contact_picker_open {
                        "收起公司通讯录"
                    } else {
                        "从公司通讯录添加"
                    };
                    if ui.button(tr(label)).clicked() {
                        self.settings.contact_picker_open = !self.settings.contact_picker_open;
                        if self.settings.contact_picker_open && !self.settings.org_contacts_loaded {
                            self.settings.org_contacts_loaded = true;
                            // Async P1-B: the picker's first
                            // read rides the TM; the fill-in
                            // sets the contacts (a failure
                            // leaves the standing list, as
                            // the synchronous read did).
                            let _ = self.remote_submit_get(
                                RemoteKind::SettingsOrgContacts,
                                "settings",
                                "/v1/org/contacts".to_string(),
                            );
                        }
                    }
                }
            });
            if self.settings.contact_picker_open {
                ui.add_space(8.0);
                let mut add_person: Option<String> = None;
                let mut rem_person: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    if self.settings.org_contacts.is_empty() {
                        ui.label(
                            egui::RichText::new(tr("暂无可添加的公司成员（需要组织连接且有权限）。"))
                                .size(11.5)
                                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    for c in &self.settings.org_contacts {
                        let dname = s(c, "display_name");
                        let uname = s(c, "username");
                        let label = if dname.is_empty() { uname } else { dname };
                        if label.is_empty() {
                            continue;
                        }
                        let active = self.my_contacts.iter().any(|x| x == &label);
                        let btn_text = if active {
                            format!("✓ {label}")
                        } else {
                            format!("＋ {label}")
                        };
                        if ui.selectable_label(active, btn_text).clicked() {
                            if active {
                                rem_person = Some(label);
                            } else {
                                add_person = Some(label);
                            }
                        }
                    }
                });
                if let Some(p) = add_person {
                    self.my_contacts.push(p.clone());
                    save_client_settings(json!({ "my_contacts": self.my_contacts }));
                    self.say(format!("已把「{p}」加入个人通讯录"));
                } else if let Some(p) = rem_person {
                    self.my_contacts.retain(|x| x != &p);
                    save_client_settings(json!({ "my_contacts": self.my_contacts }));
                    self.say(format!("已从个人通讯录移除「{p}」"));
                }
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "产品功能",
                "控制本机是否启用「产品」模块；这是本机开关，与服务器的企业订阅设置互相独立。",
            );
            let mut on = products_enabled();
            if ui.checkbox(&mut on, tr("开启产品功能")).changed() {
                save_client_settings(json!({ "products_enabled": on }));
                self.say(if on {
                    "产品功能已开启"
                } else {
                    "产品功能已关闭"
                });
            }
            ui.add_space(6.0);
            ui.label(note_rt(
                tr("关闭后，工具栏与「视图」菜单不再显示「产品」入口；本机已保存的产品数据不会被删除，重新开启即可继续使用。"),
                11.5,
            ));
            ui.add_space(4.0);
            ui.label(note_rt(
                tr("「服务器下发」需开启企业订阅（产品下发）：在「企业订阅」设置中开通订阅并打开「产品下发」开关后，服务器下发的产品才会同步到本机。"),
                11.5,
            ));
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "局域网分享",
                "同一局域网内、没有服务器也能互相分享：两台启幕同时开着即可。开启后本机在后台静默待命，不打扰使用；关闭后本机不会被附近设备发现，你发出的局域网分享对方也无法保存。",
            );
            let mut on = self.lan_share_on;
            if ui.checkbox(&mut on, tr("开启局域网分享")).changed() {
                self.lan_share_on = on;
                self.lan_service.set_enabled(on);
                save_client_settings(json!({ "lan_share": on }));
                self.say(if on {
                    "局域网分享已开启"
                } else {
                    "局域网分享已关闭"
                });
            }
            ui.add_space(4.0);
            let status = if self.lan_share_on {
                format!(
                    "本机「{}」· 附近已发现 {} 台开启的设备",
                    self.lan_service.device_name(),
                    self.lan_service.peer_count(),
                )
            } else {
                "当前已关闭".to_string()
            };
            ui.label(
                egui::RichText::new(status)
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.label(
                egui::RichText::new(tr(
                    "首次开启时，系统防火墙可能询问是否允许启幕联网，请允许。",
                ))
                .size(11.5)
                .color(palette_color(TEXT_WEAK)),
            );
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(ui, "关于与更新", "");
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("启幕桌面端 v{}", env!("CARGO_PKG_VERSION")))
                        .size(13.0)
                        .color(palette_color(TEXT_MAIN)),
                );
                if ui.button(tr("检查局域网更新")).clicked() {
                    self.check_update(true);
                }
            });
            if let Some(note) = &self.upd_note {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(note.clone())
                        .size(12.0)
                        .color(palette_color(ACCENT_DEEP)),
                );
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "安装统计",
                "用于统计启幕的安装量与活跃度：开启后，客户端在启动时向授权中心发送一次握手，只包含本机安装编号、客户端版本与操作系统，不包含任何内容、账号或组织数据。握手是纯统计旁路，失败或关闭都不影响任何功能。",
            );
            let mut on = stats_hello_enabled();
            if ui.checkbox(&mut on, tr("安装统计握手")).changed() {
                save_client_settings(json!({ "stats_hello_enabled": on }));
                self.say(if on {
                    tr("安装统计握手已开启")
                } else {
                    tr("安装统计握手已关闭")
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("授权中心地址（直连）"))
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_sized(
                    [320.0, 28.0],
                    egui::TextEdit::singleline(&mut self.settings.stats_center_input)
                        .hint_text(tr("未设置时握手通道保持静默")),
                );
                if ui.button(tr("保存")).clicked() {
                    let url = self.settings.stats_center_input.trim().to_string();
                    // M1: the direct channel's key is
                    // `stats_center_url_direct`; the legacy
                    // same-named key is cleared in the same
                    // save so the rename migrates in one step
                    // (the reader's fallback covers profiles
                    // that never re-save).
                    save_client_settings(json!({
                        "stats_center_url_direct": url,
                        "stats_center_url": Value::Null,
                    }));
                    self.say(tr("授权中心地址（直连）已保存"));
                }
            });
            ui.add_space(4.0);
            ui.label(note_rt(
                tr("组织服务器的连接统计不受此开关影响；关闭握手或地址为空时，客户端功能没有任何区别。"),
                11.5,
            ));
        });
    }

    pub(crate) fn settings_present_prefs(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(
                ui,
                "放映打开方式",
                "播放、普通视图、演示者视图打开稿件时使用的呈现引擎。",
            );
            ui.horizontal(|ui| {
                for (val, label) in [
                    (PresentEngine::Builtin, "内置放映"),
                    (PresentEngine::DeckCraft, "DeckCraft"),
                    (PresentEngine::PowerPoint, "PowerPoint"),
                ] {
                    if ui.radio(self.present_engine == val, label).clicked()
                        && self.present_engine != val
                    {
                        self.present_engine = val;
                        save_client_settings(json!({ "present_engine": val.key() }));
                        self.say(format!("放映打开方式已设为「{label}」"));
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "「内置放映」在启幕内放映（默认）；「DeckCraft」用 DeckCraft 桌面应用打开；「PowerPoint」把稿件写到缓存目录并用 PowerPoint 打开，播放与演示者视图会自动开始放映。所选应用不可用时会明确提示，不会自动改用其他方式。",
                )
                .size(11.5)
                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(10.0);
            if ui
                .checkbox(&mut self.dc_auto_quit, tr("放映结束自动关闭 DeckCraft"))
                .changed()
            {
                save_client_settings(json!({ "deckcraft_auto_quit": self.dc_auto_quit }));
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "撤回步数",
                "Ctrl+Z 撤回 / Ctrl+Y 重做的操作步数（仅限本机库内操作）。",
            );
            ui.horizontal(|ui| {
                ui.label(tr("保留历史步数"));
                let resp = ui.add(egui::DragValue::new(&mut self.undo_limit).range(0..=200));
                ui.label(tr("步"));
                if resp.changed() {
                    save_client_settings(json!({ "undo_limit": self.undo_limit }));
                    let limit = self.undo_limit.max(0) as usize;
                    while self.undo_stack.len() > limit {
                        self.undo_stack.remove(0);
                    }
                    while self.redo_stack.len() > limit {
                        self.redo_stack.remove(0);
                    }
                    self.say(if self.undo_limit <= 0 {
                        "撤回已关闭".to_string()
                    } else {
                        format!("撤回步数已设为 {} 步", self.undo_limit)
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "移动、并入、删除、组合、粘贴与文件夹操作等可按 Ctrl+Z 逐步撤回，按 Ctrl+Y（或 Ctrl+Shift+Z）重做刚撤回的操作（本次运行内有效）。设为 0 关闭撤回与重做；调小步数会立即丢弃最早的记录。",
                )
                .size(11.5)
                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
        });
    }

    pub(crate) fn settings_profile(&mut self, ui: &mut egui::Ui) {
        let mut save_clicked = false;
        settings_card(ui, |ui| {
            section_title(
                ui,
                "个人资料（对外绑定字段）",
                "封面 / 尾页中的个人占位字段；导出「个人版」时自动替换为本人信息。",
            );
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    egui::Grid::new("profile_grid")
                        .num_columns(2)
                        .spacing([14.0, 12.0])
                        .show(ui, |ui| {
                            for (key, label, hint) in [
                                ("name", "姓名", "汇报人姓名"),
                                ("title", "职务", "例如：客户经理"),
                                ("english_name", "英文名", "例如：James Dai"),
                                ("phone", "手机号", "联系电话"),
                                ("email", "邮箱", "工作邮箱"),
                                ("wechat", "微信二维码", "微信号或二维码说明"),
                                ("linkedin", "领英 LinkedIn", "主页链接（选填）"),
                                ("x", "X (Twitter)", "@账号（选填）"),
                                ("facebook", "Facebook", "主页链接（选填）"),
                                ("instagram", "Instagram", "@账号（选填）"),
                                ("youtube", "YouTube", "频道链接（选填）"),
                                ("tiktok", "TikTok", "@账号（选填）"),
                                ("weibo", "微博", "账号名称（选填）"),
                            ] {
                                ui.label(
                                    egui::RichText::new(label)
                                        .size(12.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                let v = self
                                    .settings
                                    .profile
                                    .entry(key.to_string())
                                    .or_default();
                                ui.add_sized(
                                    [320.0, 30.0],
                                    egui::TextEdit::singleline(v)
                                        .hint_text(hint)
                                        .margin(egui::vec2(8.0, 6.0)),
                                );
                                ui.end_row();
                            }
                            ui.label("");
                            if btn_primary(ui, tr("保存资料")).clicked() {
                                save_clicked = true;
                            }
                            ui.end_row();
                        });
                });
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("个人绑定预览").strong().size(15.0));
                    ui.add_space(8.0);
                    let p = &self.settings.profile;
                    let get = |k: &str| p.get(k).cloned().unwrap_or_default();
                    let dname = self
                        .user
                        .as_ref()
                        .map(|u| s(u, "display_name"))
                        .unwrap_or_default();
                    let pname = if get("name").is_empty() {
                        dname
                    } else {
                        get("name")
                    };
                    egui::Frame::NONE
                        .fill(egui::Color32::WHITE)
                        .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_size(egui::vec2(290.0, 175.0));
                            let (bar, _) = ui
                                .allocate_exact_size(egui::vec2(140.0, 8.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                bar,
                                0.0,
                                egui::Color32::from_rgb(0x1F, 0x38, 0x64),
                            );
                            ui.add_space(10.0);
                            let eng = get("english_name");
                            let head = if eng.is_empty() {
                                format!("汇报人：{} · {}", pname, get("title"))
                            } else {
                                format!("汇报人：{} ({}) · {}", pname, eng, get("title"))
                            };
                            ui.label(
                                egui::RichText::new(head)
                                    .size(11.5)
                                    .strong()
                                    .color(egui::Color32::from_rgb(0x22, 0x22, 0x22)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(format!("{} · {}", get("phone"), get("email")))
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(0x55, 0x55, 0x55)),
                            );
                            let social: Vec<String> = [
                                ("LinkedIn", "linkedin"),
                                ("X", "x"),
                                ("微信", "wechat"),
                            ]
                            .iter()
                            .filter_map(|(k, fk)| {
                                let val = get(fk);
                                (!val.is_empty()).then(|| format!("{k}: {val}"))
                            })
                            .collect();
                            if !social.is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(social.join(" · "))
                                        .size(10.5)
                                        .color(egui::Color32::from_rgb(0x66, 0x77, 0x88)),
                                );
                            }
                            ui.add_space(10.0);
                            let (img, _) = ui
                                .allocate_exact_size(egui::vec2(84.0, 56.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                img,
                                4.0,
                                egui::Color32::from_rgb(0xD8, 0xE0, 0xEA),
                            );
                            ui.painter().text(
                                img.center(),
                                egui::Align2::CENTER_CENTER,
                                if get("wechat").is_empty() {
                                    "二维码占位"
                                } else {
                                    "微信名片"
                                },
                                egui::FontId::proportional(10.0),
                                egui::Color32::from_rgb(0x47, 0x55, 0x69),
                            );
                        });
                });
            });
        });

        if save_clicked {
            let fields: Value = json!(self.settings.profile);
            self.org_write_submit(
                OrgChannel::Rest,
                "PUT",
                "/v1/me/profile".to_string(),
                Some(json!({ "fields": fields })),
                OrgWriteCtx::new("settings:me").say("个人资料已保存").mergeable(),
            );
        }

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "修改登录密码",
                "修改当前账号密码；修改成功后会自动退出其他设备上的登录会话。",
            );
            let anon = self.anon_active();
            if anon {
                ui.label(
                    egui::RichText::new(tr("匿名连接无需设置或修改密码。"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            } else {
                egui::Grid::new("pw_change_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(tr("当前密码"));
                        ui.add_sized(
                            [260.0, 28.0],
                            egui::TextEdit::singleline(&mut self.settings.pw_old).password(true),
                        );
                        ui.end_row();
                        ui.label(tr("新密码"));
                        ui.add_sized(
                            [260.0, 28.0],
                            egui::TextEdit::singleline(&mut self.settings.pw_new)
                                .password(true)
                                .hint_text(tr("至少 8 位")),
                        );
                        ui.end_row();
                        ui.label(tr("确认新密码"));
                        ui.add_sized(
                            [260.0, 28.0],
                            egui::TextEdit::singleline(&mut self.settings.pw_new2).password(true),
                        );
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if btn_default(ui, tr("确认修改密码")).clicked()
                        && self.require_org_online("修改密码")
                    {
                        if self.settings.pw_new.chars().count() < 8 {
                            self.settings.pw_status = "新密码至少需要 8 位".into();
                        } else if self.settings.pw_new != self.settings.pw_new2 {
                            self.settings.pw_status = "两次输入的新密码不一致".into();
                        } else {
                            let pw_old_snap = self.settings.pw_old.clone();
                            let pw_new_snap = self.settings.pw_new.clone();
                            let pw_new2_snap = self.settings.pw_new2.clone();
                            self.org_write_submit(
                                OrgChannel::Rest,
                                "POST",
                                "/v1/me/password".to_string(),
                                Some(json!({
                                    "current_password": self.settings.pw_old,
                                    "new_password": self.settings.pw_new,
                                })),
                                OrgWriteCtx::new("settings:me")
                                    .say("密码已修改")
                                    .shape(OrgShape::Password)
                                    .clear(OrgField::PwOld, pw_old_snap)
                                    .clear(OrgField::PwNew, pw_new_snap)
                                    .clear(OrgField::PwNew2, pw_new2_snap),
                            );
                        }
                    }
                    if !self.settings.pw_status.is_empty() {
                        ui.label(
                            egui::RichText::new(&self.settings.pw_status)
                                .size(12.0)
                                .color(if self.settings.pw_status.starts_with("修改失败")
                                    || self.settings.pw_status.contains("不一致")
                                    || self.settings.pw_status.contains("至少")
                                {
                                    palette_color(ROSE)
                                } else {
                                    palette_color(CHIP_GREEN_FG)
                                }),
                        );
                    }
                });
            }
        });
    }
}
