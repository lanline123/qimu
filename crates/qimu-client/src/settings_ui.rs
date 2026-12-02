//! `92` 设置（Page::Settings）视图实现：按角色分区的本机偏好、个人资料、
//! 组织与授权、公司全局配置、内容语言、AI 翻译与术语库、缓存策略及备份。

use super::*;

fn role_label(role: &str) -> &'static str {
    match role {
        "super" => "超级管理员",
        "dept_admin" => "部门管理员",
        _ => "普通成员",
    }
}

fn cap_label(cap: &str) -> &'static str {
    match cap {
        "view" => "查看",
        "use" => "使用",
        "publish" => "发布",
        "manage" => "管理",
        other => {
            let _ = other;
            "查看"
        }
    }
}

pub(super) fn cache_policy_mode(policy: &Value) -> &'static str {
    match policy.get("mode").and_then(|v| v.as_str()) {
        Some("manual") => "manual",
        Some("forbid") => "forbid",
        Some("allow") => "allow",
        _ => {
            if policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
                "forbid"
            } else {
                "allow"
            }
        }
    }
}

pub(super) fn cache_policy_label(mode: &str) -> &'static str {
    match mode {
        "manual" => "仅手动缓存",
        "forbid" => "禁止本地缓存",
        _ => "允许被动缓存",
    }
}

pub(super) fn can_enable_auto_cache(policy: &Value) -> bool {
    cache_policy_mode(policy) != "forbid"
}

/// 企业功能注册表（客户端侧，与服务器注册表同键）：渲染「企业订阅」页的
/// 功能开关列表，一行一个开关；后续新增企业功能只需在此加一行。
/// 元组 = (功能键, 显示名, 说明)。
pub(super) const ENT_FEATURE_ROWS: &[(&str, &str, &str)] = &[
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
pub(super) fn enterprise_subscribed(status: &Value) -> bool {
    status
        .get("subscribed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 某企业功能是否已生效（服务器已把订阅与开关合成生效值回带）；
/// 缺失键一律 false（fail-closed）。
pub(super) fn enterprise_feature_on(status: &Value, key: &str) -> bool {
    status
        .get("features")
        .and_then(|f| f.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn parse_languages_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|x: &String| x == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    if out.is_empty() {
        out.push("中文".into());
    }
    out
}

fn parse_company_materials(raw: &str) -> Vec<(String, String)> {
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

fn encode_company_materials(items: &[(String, String)]) -> String {
    let list: Vec<Value> = items
        .iter()
        .map(|(n, note)| json!({ "name": n, "note": note }))
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
}

fn settings_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(palette_color(CARD_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(CARD_BORDER)))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            // Fill the content area edge to edge (user ruling
            // 2026-11-30): st_main_body's frame already holds
            // the 22px side margins, so the card takes the full
            // available width — no capped, left-hanging column.
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// 设置页小字行距倍数（用户口径 2026-11-30：设置内的小字
/// 提示/说明文字行距统一为 1.5 倍）。经分叉版 epaint 的
/// TextFormat::line_height 落地：行高 = 字号 × 本倍数，文字
/// 在行高内垂直居中（CSS 式）。本文件既有的弱色小字（11.5 /
/// 12.0 两档）已逐处挂上；新写的小字一律走 note_rt，不要再
/// 手写无行距的弱色小字。
pub(super) const SETTINGS_NOTE_LINE_HEIGHT: f32 = 1.5;

/// 设置页共用小字提示样式：弱色（TEXT_WEAK）小字 + 1.5 倍
/// 行距（见 SETTINGS_NOTE_LINE_HEIGHT）。字号由调用方给
/// （现行小字为 11.5 / 12.0 两档）。
pub(super) fn note_rt(text: impl Into<String>, size: f32) -> egui::RichText {
    egui::RichText::new(text)
        .size(size)
        .color(palette_color(TEXT_WEAK))
        .line_height(Some(size * SETTINGS_NOTE_LINE_HEIGHT))
}

/// 本机「产品功能」开关（用户口径 2026-11-30：产品功能要在
/// 设置里能开启关闭）。存 client-settings 的 products_enabled，
/// 缺省开——产品模块此前一直可用，缺省关会让老用户升级后
/// 产品入口凭空消失。关掉后工具栏页签与「视图」菜单不再列
/// 「产品」，navigate_to(Page::Products) 一律改落主页；本机
/// 已保存的产品数据不动。与服务器企业功能「产品下发」是
/// 两回事：下发决定服务器产品能不能同步下来，本开关决定
/// 本机要不要这个模块。
pub(super) fn products_enabled() -> bool {
    client_settings()["products_enabled"]
        .as_bool()
        .unwrap_or(true)
}

fn section_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(
        egui::RichText::new(tr(title))
            .strong()
            .size(15.5)
            .color(palette_color(TEXT_MAIN)),
    );
    if !subtitle.is_empty() {
        ui.add_space(3.0);
        ui.label(
            egui::RichText::new(tr(subtitle))
                .size(12.0)
                .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
        );
    }
    ui.add_space(10.0);
}

fn readonly_admin_notice(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        badge(ui, tr("由超级管理员维护"), BadgeTone::Warn);
        ui.label(
            egui::RichText::new(tr("部门管理员当前只读查看，无权修改公司级全局配置。"))
                .size(12.0)
                .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
        );
    });
    ui.add_space(8.0);
}

pub(super) fn sections_for_context(signed_in: bool, role: &str) -> Vec<&'static str> {
    if !signed_in {
        return vec!["个人偏好", "演示偏好", "离线缓存", "服务器", "本地迁移"];
    }
    let mut sections: Vec<&'static str> = vec![
        "个人偏好",
        "演示偏好",
        "离线缓存",
        "服务器",
        "个人资料",
        "我的提交",
        "本地迁移",
    ];
    if role != "member" {
        sections.push("组织管理");
        sections.push("内容组与授权");
        sections.push("审批队列");
    }
    if role == "super" {
        sections.push("高级功能与备份");
        sections.push("企业订阅");
    }
    if role != "member" {
        sections.extend(["公司公共资料", "内容语言", "AI 翻译", "离线缓存策略"]);
    }
    sections
}

/// The full canonical settings-section list: the union of
/// every context list `sections_for_context` can return, in
/// its own build order (the super role sees exactly this
/// order). Settings sub-numbers are assigned by
/// `settings_section_no` in sidebar navigation order
/// (92.1–92.16, renumber 2026-12-01) — NOT down this
/// list. The number follows the section's identity, never
/// its position in a context-visible list: a section a
/// context hides keeps its number, and the sections
/// after it never shift up.
pub(super) const SETTINGS_SECTIONS_ALL: &[&str] = &[
    "个人偏好",
    "演示偏好",
    "离线缓存",
    "服务器",
    "个人资料",
    "我的提交",
    "本地迁移",
    "组织管理",
    "内容组与授权",
    "审批队列",
    "高级功能与备份",
    "企业订阅",
    "公司公共资料",
    "内容语言",
    "AI 翻译",
    "离线缓存策略",
];

/// A settings section's page sub-number, "92.1"–"92.16"
/// by the section's place in the sidebar's navigation
/// order (the `st_nav_body` groups: 本机与偏好 / 账号与
/// 提交 / 组织与审批 / 公司全局设置 / 企业功能 — renumber
/// 2026-12-01, which numbers peer sections in navigation
/// order). The mapping is by identity: a section a
/// context hides keeps its number, and no visible list
/// position ever renumbers a section. None for a name
/// the table does not hold.
pub(super) fn settings_section_no(name: &str) -> Option<String> {
    let no = match name {
        "个人偏好" => "92.1",
        "演示偏好" => "92.2",
        "离线缓存" => "92.3",
        "服务器" => "92.4",
        "个人资料" => "92.5",
        "我的提交" => "92.6",
        "组织管理" => "92.7",
        "内容组与授权" => "92.8",
        "审批队列" => "92.9",
        "高级功能与备份" => "92.10",
        "公司公共资料" => "92.11",
        "内容语言" => "92.12",
        "AI 翻译" => "92.13",
        "离线缓存策略" => "92.14",
        "企业订阅" => "92.15",
        "本地迁移" => "92.16",
        _ => return None,
    };
    Some(no.to_string())
}

impl App {
    /// 按登录身份与权限裁剪的 `92` 设置分区列表（§2.6）。
    pub(super) fn settings_sections(&self) -> Vec<&'static str> {
        sections_for_context(self.user.is_some(), &self.role())
    }

    fn select_settings_section(&mut self, name: &str) {
        let sections = self.settings_sections();
        if let Some(pos) = sections.iter().position(|x| *x == name) {
            self.settings.section = pos;
        }
    }

    pub(super) fn st_nav_body(&mut self, ui: &mut egui::Ui) {
        let sections = self.settings_sections();
        if self.settings.section >= sections.len() {
            self.settings.section = 0;
        }
        let current = sections[self.settings.section];
        ui.label(
            egui::RichText::new(tr("设置分区"))
                .size(13.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let groups: &[(&str, &[(&str, ChromeIcon)])] = &[
            (
                "本机与偏好",
                &[
                    ("个人偏好", ChromeIcon::Theme),
                    ("演示偏好", ChromeIcon::Presenter),
                    ("离线缓存", ChromeIcon::Download),
                ],
            ),
            (
                "账号与提交",
                &[
                    ("服务器", ChromeIcon::Globe),
                    ("个人资料", ChromeIcon::Clipboard),
                    ("我的提交", ChromeIcon::Clipboard),
                ],
            ),
            (
                "组织与审批",
                &[
                    ("组织管理", ChromeIcon::Lineage),
                    ("内容组与授权", ChromeIcon::Directory),
                    ("审批队列", ChromeIcon::Active),
                ],
            ),
            (
                "公司全局设置",
                &[
                    ("高级功能与备份", ChromeIcon::Clipboard),
                    ("公司公共资料", ChromeIcon::Home),
                    ("内容语言", ChromeIcon::All),
                    ("AI 翻译", ChromeIcon::Split),
                    ("离线缓存策略", ChromeIcon::Download),
                ],
            ),
            (
                "企业功能",
                &[
                    ("企业订阅", ChromeIcon::Settings),
                    ("本地迁移", ChromeIcon::Export),
                ],
            ),
        ];
        for (caption, items) in groups {
            let visible: Vec<(&str, ChromeIcon)> = items
                .iter()
                .copied()
                .filter(|(name, _)| sections.iter().any(|x| *x == *name))
                .collect();
            if visible.is_empty() {
                continue;
            }
            if !caption.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(tr(caption))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            for (name, icon) in visible {
                let resp = tree_row(ui, current == name, 0.0, Some(icon), tr(name), 12.5);
                if name == "审批队列" {
                    let pending = self.showroom_pending.len() + self.submissions_pending.len();
                    let warn = pending > 0;
                    let fg = if warn {
                        palette_color(CHIP_ORANGE_FG)
                    } else {
                        palette_color(TEXT_WEAK)
                    };
                    let font = egui::FontId::new(10.5, egui::FontFamily::Proportional);
                    let galley = ui.painter().layout_no_wrap(pending.to_string(), font, fg);
                    let w = galley.size().x + 10.0;
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(resp.rect.max.x - w - 8.0, resp.rect.center().y - 8.0),
                        egui::vec2(w, 16.0),
                    );
                    ui.painter().galley(
                        egui::pos2(
                            rect.center().x - galley.size().x / 2.0,
                            rect.center().y - galley.size().y / 2.0,
                        ),
                        galley,
                        fg,
                    );
                }
                if resp.clicked() {
                    if let Some(pos) = sections.iter().position(|x| *x == name) {
                        self.settings.section = pos;
                    }
                }
            }
        }
        if sections.iter().any(|x| *x == "组织管理") {
            let depts = self
                .org
                .get("departments")
                .and_then(|d| d.as_array())
                .cloned()
                .unwrap_or_default();
            let user_count = self
                .org
                .get("users")
                .and_then(|u| u.as_array())
                .map_or(0, |a| a.len());
            let mut jump_org: Option<Option<String>> = None;
            ui.add_space(10.0);
            egui::CollapsingHeader::new(
                egui::RichText::new(format!("{} · {} 人", tr("公司组织架构"), user_count))
                    .size(12.5),
            )
            .default_open(false)
            .show(ui, |ui| {
                if depts.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("暂无部门"))
                            .size(12.0)
                            .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                for d in &depts {
                    let did = s(d, "id");
                    if tree_row(
                        ui,
                        self.settings.org_sel_dept.as_deref() == Some(did.as_str()),
                        0.0,
                        Some(ChromeIcon::Directory),
                        &s(d, "name"),
                        12.5,
                    )
                    .clicked()
                    {
                        jump_org = Some(Some(did));
                    }
                }
                ui.add_space(4.0);
                let add_sub = egui::Button::new(
                    egui::RichText::new(tr("＋ 在所选部门下新建子部门"))
                        .size(12.5)
                        .color(egui::Color32::WHITE),
                )
                .fill(ACCENT)
                .corner_radius(6);
                if ui
                    .add_sized([ui.available_width(), 30.0], add_sub)
                    .clicked()
                {
                    jump_org = Some(self.settings.org_sel_dept.clone());
                }
                if self.role() == "super" {
                    let add_root = egui::Button::new(
                        egui::RichText::new(tr("＋ 新建一级部门"))
                            .size(12.5)
                            .color(palette_color(TEXT_MAIN)),
                    )
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6);
                    if ui
                        .add_sized([ui.available_width(), 30.0], add_root)
                        .clicked()
                    {
                        jump_org = Some(None);
                    }
                }
            });
            if let Some(dept_sel) = jump_org {
                self.settings.org_sel_dept = dept_sel;
                self.select_settings_section("组织管理");
            }
        }
    }

    pub(super) fn st_main_body(&mut self, ui: &mut egui::Ui) {
        let sections = self.settings_sections();
        if self.settings.section >= sections.len() {
            self.settings.section = 0;
        }
        let current = sections[self.settings.section];
        egui::Frame::NONE
            .fill(palette_color(APP_BG))
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 20,
                bottom: 16,
            })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading(tr(current));
                    ui.add_space(14.0);
                    match current {
                        "个人偏好" => self.settings_personal_prefs(ui),
                        "演示偏好" => self.settings_present_prefs(ui),
                        "离线缓存" => self.settings_offline_cache(ui),
                        "服务器" => self.settings_servers(ui),
                        "个人资料" => self.settings_profile(ui),
                        "我的提交" => self.my_submissions_body(ui),
                        "组织管理" => self.settings_org(ui),
                        "内容组与授权" => self.settings_grants(ui),
                        "审批队列" => self.review_queue_body(ui),
                        "高级功能与备份" => self.settings_advanced_and_backup(ui),
                        "公司公共资料" => self.settings_company_profile(ui),
                        "内容语言" => self.settings_languages(ui),
                        "AI 翻译" => self.settings_ai(ui),
                        "离线缓存策略" => self.settings_cache_policy(ui),
                        "企业订阅" => self.settings_enterprise(ui),
                        "本地迁移" => self.settings_local_migration(ui),
                        _ => {}
                    }
                });
            });
    }

    fn settings_personal_prefs(&mut self, ui: &mut egui::Ui) {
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
                if self.user.is_some() && self.role() != "member" {
                    let label = if self.settings.contact_picker_open {
                        "收起公司通讯录"
                    } else {
                        "从公司通讯录添加"
                    };
                    if ui.button(tr(label)).clicked() {
                        self.settings.contact_picker_open = !self.settings.contact_picker_open;
                        if self.settings.contact_picker_open && !self.settings.org_contacts_loaded {
                            self.settings.org_contacts_loaded = true;
                            if let Ok(resp) = self.call("GET", "/v1/org/contacts", None) {
                                self.settings.org_contacts =
                                    resp["users"].as_array().cloned().unwrap_or_default();
                            }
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
                    egui::RichText::new(tr("授权中心地址"))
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
                    save_client_settings(json!({ "stats_center_url": url }));
                    self.say(tr("授权中心地址已保存"));
                }
            });
            ui.add_space(4.0);
            ui.label(note_rt(
                tr("组织服务器的连接统计不受此开关影响；关闭握手或地址为空时，客户端功能没有任何区别。"),
                11.5,
            ));
        });
    }

    fn settings_present_prefs(&mut self, ui: &mut egui::Ui) {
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

    fn settings_offline_cache(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(
                ui,
                "我的离线缓存",
                "管理本机自动缓存开关及已用容量；个人开关不得突破管理员策略上限。",
            );
            let policy_mode = cache_policy_mode(&self.cache_policy);
            let allow_auto = can_enable_auto_cache(&self.cache_policy);
            let cap_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            let used_bytes: i64 = self.cache_entries.iter().map(|e| i(e, "bytes")).sum();
            let used_mb = used_bytes as f64 / 1_048_576.0;
            let pct = if cap_mb > 0 {
                (used_bytes as f64 / (cap_mb as f64 * 1024.0 * 1024.0)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "管理员策略：{}",
                        cache_policy_label(policy_mode)
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                badge(
                    ui,
                    &format!("上限 {} MB", cap_mb),
                    if policy_mode == "forbid" {
                        BadgeTone::Bad
                    } else {
                        BadgeTone::Info
                    },
                );
            });
            ui.add_space(8.0);
            let bar_w = ui.available_width().min(560.0);
            let (track, _) = ui.allocate_exact_size(egui::vec2(bar_w, 8.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(track, 4.0, palette_color(HOVER_BG));
            if pct > 0.0 {
                let fill_rect =
                    egui::Rect::from_min_size(track.min, egui::vec2(track.width() * pct, 8.0));
                ui.painter().rect_filled(fill_rect, 4.0, ACCENT);
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "已缓存 {} 条 · 本地已用 {:.1} MB / 上限 {} MB",
                    self.cache_entries.len(),
                    used_mb,
                    cap_mb
                ))
                .size(12.0)
                .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let toggle_label = if self.cache_auto && allow_auto {
                    "关闭自动缓存"
                } else {
                    "开启自动缓存我用过的稿件"
                };
                if btn_default_enabled(ui, allow_auto, tr(toggle_label)).clicked() {
                    self.cache_auto = !self.cache_auto;
                    save_client_settings(json!({ "auto_cache": self.cache_auto }));
                    self.say(if self.cache_auto {
                        if policy_mode == "manual" {
                            "已开启自动缓存偏好（当前管理员策略为「仅手动缓存」，打开稿件时不会被动触发）"
                        } else {
                            "已开启自动缓存我用过的稿件"
                        }
                    } else {
                        "已关闭自动缓存"
                    });
                }
                if !self.cache_entries.is_empty() && btn_danger(ui, tr("清空本地缓存")).clicked()
                {
                    let keys: Vec<String> =
                        self.cache_entries.iter().map(|e| s(e, "key")).collect();
                    for k in keys {
                        self.remove_cache(&k);
                    }
                    self.say("已清空本机全部离线缓存");
                }
            });
            if !allow_auto {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("管理员已禁止本地离线缓存，无法开启自动缓存。"))
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(ROSE)),
                );
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "放映临时缓存",
                "服务器下发的稿件首次放映时拆页缓存在本机（不进本地库），之后直接放映；总量超限时自动清除最久未用的，也可在此手动清空。",
            );
            let (temp_decks, temp_bytes) = crate::temp_cache::usage();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "已缓存 {} 份 · {:.1} MB",
                        temp_decks,
                        temp_bytes as f64 / 1_048_576.0
                    ))
                    .size(12.0)
                    .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(TEXT_WEAK)),
                );
                if temp_decks > 0 && btn_danger(ui, tr("清除放映缓存")).clicked() {
                    crate::temp_cache::clear_all();
                    self.say("已清除放映临时缓存");
                }
            });
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            self.cache_path_ui(ui);
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "本地库备份",
                "把本机库（qimu.db 与内容文件）完整复制到选定目录作为离线冷备。",
            );
            ui.horizontal(|ui| {
                if btn_primary(ui, tr("选择目录立即备份本地库…")).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        let ts = qimu_core::auth::now_ms();
                        let dest = dir.join(format!("qimu-local-backup-{ts}"));
                        match self.local.as_ref() {
                            Some(local) => match local.backup_to(&dest) {
                                Ok(files) => {
                                    let note = format!(
                                        "备份完成：{}（含 {} 个文件）",
                                        dest.display(),
                                        files
                                    );
                                    self.settings.local_backup_note = note.clone();
                                    save_client_settings(json!({ "last_local_backup": note }));
                                    self.say("本地库已备份");
                                }
                                Err(e) => {
                                    self.settings.local_backup_note = format!("备份失败：{e}");
                                    self.say(format!("本地库备份失败：{e}"));
                                }
                            },
                            None => self.say("本地库尚未打开，无法备份"),
                        }
                    }
                }
            });
            if self.settings.local_backup_note.is_empty() {
                if let Some(saved) = client_settings()
                    .get("last_local_backup")
                    .and_then(|v| v.as_str())
                {
                    self.settings.local_backup_note = saved.to_string();
                }
            }
            if !self.settings.local_backup_note.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(&self.settings.local_backup_note)
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        });
    }

    /// 缓存路径（本机设置）、本地库诊断、数据目录搬迁与旧库处置。
    pub(super) fn cache_path_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("缓存路径（本机设置）")
                .strong()
                .size(15.5)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "离线缓存的加密快照保存在这个目录，装在本机的所有账号共用；与管理员下发的缓存策略无关。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(8.0);
        let effective = cache_dir();
        let total_bytes: u64 = dir_manifest(&effective).iter().map(|(_, n)| n).sum();
        ui.label(
            egui::RichText::new(format!(
                "当前生效：{} · {} 条缓存 · {:.1} MB",
                effective.display(),
                self.cache_entries.len(),
                total_bytes as f64 / 1_048_576.0
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        let user_set = client_settings()
            .get("cache_dir")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if !user_set {
            if let Some(p) = platform_cache_resolved() {
                if p == effective {
                    ui.label(
                        egui::RichText::new(
                            "未手动指定路径：当前使用平台默认位置（Windows 优先 D 盘、macOS 优先非系统卷）。",
                        )
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.cache_dir_input),
            );
            if ui.button("保存路径").clicked() {
                let p = std::path::PathBuf::from(self.cache_dir_input.trim());
                if p.as_os_str().is_empty() {
                    self.msg = "缓存路径不能为空".into();
                } else {
                    match std::fs::create_dir_all(&p) {
                        Ok(()) => {
                            save_client_settings(json!({ "cache_dir": p.to_string_lossy() }));
                            self.cache_entries = load_cache_index();
                            self.msg = "缓存路径已保存，新缓存将写入新目录".into();
                        }
                        Err(e) => self.msg = format!("缓存路径不可用：{e}"),
                    }
                }
            }
            if ui.button("恢复默认").clicked() {
                save_client_settings(json!({ "cache_dir": Value::Null }));
                self.cache_dir_input = default_cache_dir().to_string_lossy().into_owned();
                self.cache_entries = load_cache_index();
                self.msg = "缓存路径已恢复默认".into();
            }
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("本地库")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let local_diag = match &self.local {
            Some(local) => {
                let (units, folders, indexes) = local.counts();
                format!(
                    "已打开：{} · 所有者 {} · 内容块 {} · 目录 {} · 索引 {}",
                    local.root.display(),
                    local.owner.display_name,
                    units,
                    folders,
                    indexes
                )
            }
            None => match &self.local_open_error {
                Some(e) => format!(
                    "本地库打开失败：{e}（库根 {}）",
                    local_store::library_dir().display()
                ),
                None => format!(
                    "本地库打开失败（原因见控制台日志）；库根解析为 {}",
                    local_store::library_dir().display()
                ),
            },
        };
        // A failed local library is an error state, not a
        // footnote (hole 3, 2026-11-30 librescue line): while
        // it lasts, the walls are server-fed and the user's
        // local content is invisible — this line renders as
        // an error, and startup raises the same failure as a
        // modal (see App::new).
        let local_failed = self.local.is_none();
        ui.label(
            egui::RichText::new(local_diag)
                .size(if local_failed { 12.5 } else { 11.5 })
                .line_height(Some(
                    (if local_failed { 12.5 } else { 11.5 }) * SETTINGS_NOTE_LINE_HEIGHT,
                ))
                .color(palette_color(if local_failed { ROSE } else { TEXT_WEAK })),
        );
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("数据目录")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "本地库（内容块、索引、页面与演示数据）存放的目录。改选新目录后，本次运行继续使用当前目录不受影响；软件会在下次启动时把当前库完整复制到新目录并核对内容，核对通过才切换，失败则继续使用当前目录并给出提示。新目录里已有其他启幕库时不会覆盖或合并，保存会被拒绝。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(4.0);
        let resolution = local_store::library_resolution();
        let origin_note = match resolution.origin {
            local_store::LibraryOrigin::Bootstrap => "来自配置文件",
            local_store::LibraryOrigin::LegacySetting => "来自既有设置",
            local_store::LibraryOrigin::Env => "来自环境变量 QIMU_DATA_DIR",
            local_store::LibraryOrigin::Standard => "标准目录",
            local_store::LibraryOrigin::Migrated => "本次启动由旧版库搬迁而来",
            local_store::LibraryOrigin::FallbackSource => "旧库搬迁未成，暂按原目录使用",
        };
        let current_root = self
            .local
            .as_ref()
            .map(|l| l.root.display().to_string())
            .unwrap_or_else(|| resolution.dir.display().to_string());
        ui.label(
            egui::RichText::new(format!(
                "当前生效：{}（{}）；配置文件：{}",
                current_root,
                origin_note,
                local_store::bootstrap_path().display()
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.label(
            egui::RichText::new(format!(
                "{}：{}",
                tr("数据根目录（设置、日志与临时缓存）"),
                crate::qimu_home().display()
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        if let Some(pend) = local_store::read_bootstrap().pending_relocate {
            ui.label(
                egui::RichText::new(format!(
                    "已登记下次启动搬迁到：{}（重启软件后执行）",
                    pend.to
                ))
                .size(11.5)
                .color(palette_color(ACCENT_DEEP)),
            );
        }
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("自定义数据根目录")
                .strong()
                .size(12.5)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "上面这个数据根目录默认按规则选定（Windows 有 D 盘时用 D:\\QimuData，否则用个人目录下的 .qimu）。在这里指定一个自定义根目录后，它的优先级最高：保存后下次启动生效；新目录为空时，下次启动会先把当前根目录的数据完整搬迁过去并核对，失败则继续使用当前目录。恢复默认后按默认规则解析，留在自定义目录里的数据不会自动搬回。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        match custom_data_root() {
            Some(c) => {
                let live = c == qimu_home();
                ui.label(
                    egui::RichText::new(format!(
                        "{}：{}{}",
                        tr("自定义数据根目录"),
                        c.display(),
                        if live { "（当前生效）" } else { "（下次启动生效）" }
                    ))
                    .size(11.5)
                    .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(ACCENT_DEEP)),
                );
            }
            None => {
                ui.label(
                    egui::RichText::new("未设置自定义数据根目录，当前按默认规则解析。")
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.data_root_input),
            );
            if ui.button("选择目录…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.data_root_input = p.to_string_lossy().into_owned();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("保存自定义").clicked() {
                let target = std::path::PathBuf::from(self.data_root_input.trim());
                if target.as_os_str().is_empty() {
                    self.msg = "自定义数据根目录不能为空".into();
                } else {
                    self.apply_custom_root_change(target);
                }
            }
            if ui.button("恢复默认").clicked() {
                match set_custom_data_root(None) {
                    Ok(()) => {
                        self.data_root_input = String::new();
                        self.say("已清除自定义数据根目录：下次启动按默认规则解析；留在原自定义目录里的数据不会自动搬回，如需继续使用请重新设为自定义");
                    }
                    Err(e) => self.say(e),
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.data_dir_input),
            );
            if ui.button("选择目录…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.data_dir_input = p.to_string_lossy().into_owned();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("保存并搬迁").clicked() {
                let target = std::path::PathBuf::from(self.data_dir_input.trim());
                if target.as_os_str().is_empty() {
                    self.msg = "数据目录不能为空".into();
                } else {
                    self.apply_data_dir_change(target);
                }
            }
            if ui.button("恢复默认目录").clicked() {
                self.apply_data_dir_change(local_store::standard_library_dir());
            }
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("旧库处置（升级搬迁后）")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let policy = local_store::read_bootstrap().policy();
        ui.horizontal(|ui| {
            for (val, label) in [
                (local_store::OldLibraryPolicy::Ask, "询问"),
                (local_store::OldLibraryPolicy::Delete, "删除"),
                (local_store::OldLibraryPolicy::Keep, "不删除"),
            ] {
                if ui.radio(policy == val, label).clicked() && policy != val {
                    let mut b = local_store::read_bootstrap();
                    b.old_library_policy = Some(val);
                    local_store::write_bootstrap(&b);
                    self.msg = format!("旧库处置已设为「{label}」");
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "升级时旧库被搬到标准目录、且新库核对通过并启用之后，怎么处置原来的旧库：「询问」每次弹窗问你（默认）；「删除」直接删；「不删除」一直保留。搬迁未成功时旧库就是正在使用的库，任何设置下都不会删。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
    }

    pub(super) fn apply_data_dir_change(&mut self, target: std::path::PathBuf) {
        let current = self
            .local
            .as_ref()
            .map(|l| l.root.clone())
            .unwrap_or_else(local_store::library_dir);
        if target == current {
            self.say("所选目录就是当前数据目录，无需搬迁");
            return;
        }
        if target.starts_with(&current) || current.starts_with(&target) {
            self.say("新目录不能位于当前数据目录之内，也不能包含当前数据目录");
            return;
        }
        if target.exists() && !target.is_dir() {
            self.say("所选路径是一个文件，不能用作数据目录");
            return;
        }
        if local_store::probe_library(&target)
            .map(|c| c.has_content())
            .unwrap_or(false)
        {
            self.say("新目录里已有另一个启幕库，不会覆盖或合并；请换一个空目录");
            return;
        }
        let mut b = local_store::read_bootstrap();
        b.pending_relocate = Some(local_store::PendingRelocate {
            from: current.to_string_lossy().into_owned(),
            to: target.to_string_lossy().into_owned(),
        });
        local_store::write_bootstrap(&b);
        self.say(format!(
            "已登记：下次启动时把数据目录从 {} 搬迁到 {}；搬迁在启动时执行并核对内容，失败则继续使用当前目录。本次运行不受影响",
            current.display(),
            target.display()
        ));
    }

    /// Register a user-custom data root (user ruling 2026-12-02:
    /// a custom root outranks every default). Only the pointer
    /// is written here; the root itself is adopted — and, when
    /// empty, filled by the verified migration — at the next
    /// launch, so this run is unaffected.
    pub(super) fn apply_custom_root_change(&mut self, target: std::path::PathBuf) {
        let current = qimu_home();
        if target != current {
            if target.starts_with(&current) || current.starts_with(&target) {
                self.say("新目录不能位于当前数据根目录之内，也不能包含当前数据根目录");
                return;
            }
            if target.exists() && !target.is_dir() {
                self.say("所选路径是一个文件，不能用作数据目录");
                return;
            }
            // A non-empty directory carrying none of the root's
            // marks is somebody else's folder: adopting it as
            // the root would leave the current data behind and
            // start over beside it. A directory that does look
            // like a qimu root may be adopted as-is.
            if dir_has_content(&target)
                && !target.join("client-settings.json").exists()
                && !target.join("bootstrap.json").exists()
                && !target.join("library").is_dir()
            {
                self.say("所选目录非空且不像是启幕的数据目录，不会用作数据根目录；请换一个空目录");
                return;
            }
        }
        match set_custom_data_root(Some(&target)) {
            Ok(()) => {
                self.data_root_input = target.to_string_lossy().into_owned();
                if target == current {
                    self.say(format!(
                        "已保存自定义数据根目录：{}（就是当前目录，下次启动继续使用）",
                        target.display()
                    ));
                } else {
                    self.say(format!(
                        "已登记自定义数据根目录：{}；下次启动时生效，若该目录为空，会先把当前数据完整搬迁过去并核对，失败则继续使用当前目录。本次运行不受影响",
                        target.display()
                    ));
                }
            }
            Err(e) => self.say(e),
        }
    }

    fn settings_profile(&mut self, ui: &mut egui::Ui) {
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
            match self.call("PUT", "/v1/me/profile", Some(json!({ "fields": fields }))) {
                Ok(_) => self.say("个人资料已保存"),
                Err(e) => self.msg = e,
            }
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
                            match self.call(
                                "POST",
                                "/v1/me/password",
                                Some(json!({
                                    "current_password": self.settings.pw_old,
                                    "new_password": self.settings.pw_new,
                                })),
                            ) {
                                Ok(_) => {
                                    self.settings.pw_old.clear();
                                    self.settings.pw_new.clear();
                                    self.settings.pw_new2.clear();
                                    self.settings.pw_status = "密码已修改".into();
                                    self.say("密码已修改");
                                }
                                Err(e) => {
                                    self.settings.pw_status = format!("修改失败：{e}");
                                }
                            }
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

    fn settings_org(&mut self, ui: &mut egui::Ui) {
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
                        match self.call(
                            "POST",
                            &format!("/v1/org/departments/{sel_id}/rename"),
                            Some(json!({ "name": self.settings.dept_rename.trim() })),
                        ) {
                            Ok(_) => {
                                self.say("部门已重命名");
                                self.refresh_all();
                            }
                            Err(e) => self.msg = e,
                        }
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
                    match self.call("POST", "/v1/org/departments", Some(body)) {
                        Ok(_) => {
                            self.settings.dept_name.clear();
                            self.say("部门已添加");
                            self.refresh_all();
                        }
                        Err(e) => self.msg = e,
                    }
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
                                            .button(if disabled { "启用" } else { "停用" })
                                            .clicked()
                                        {
                                            toggle_disable = Some((uid.clone(), !disabled));
                                        }
                                        if ui.button("调整部门 / 角色").clicked() {
                                            begin_edit_user = Some(u.clone());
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
                    match self.call(
                        "POST",
                        &format!("/v1/org/users/{uid}/disable"),
                        Some(json!({ "disabled": next_disabled })),
                    ) {
                        Ok(_) => {
                            self.say(if next_disabled {
                                "账号已停用"
                            } else {
                                "账号已启用"
                            });
                            self.refresh_all();
                        }
                        Err(e) => self.msg = e,
                    }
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
                                match self.call(
                                    "POST",
                                    &format!("/v1/org/users/{uid}/update"),
                                    Some(json!({
                                        "dept_id": dept_arg,
                                        "role": self.settings.edit_user_role,
                                    })),
                                ) {
                                    Ok(_) => {
                                        self.settings.edit_user_id.clear();
                                        self.say("成员部门与角色已更新");
                                        self.refresh_all();
                                    }
                                    Err(e) => self.msg = e,
                                }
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
            ui.label(egui::RichText::new("创建新成员账号").strong().size(13.5));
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
                    match self.call(
                        "POST",
                        "/v1/org/users",
                        Some(json!({
                            "username": self.settings.user_name.trim(),
                            "display_name": self.settings.user_display.trim(),
                            "password": self.settings.user_password,
                            "dept_id": dept_arg,
                            "role": if is_super { self.settings.user_role_pick.as_str() } else { "member" },
                        })),
                    ) {
                        Ok(_) => {
                            self.settings.user_name.clear();
                            self.settings.user_display.clear();
                            self.settings.user_password.clear();
                            self.say("账号已创建");
                            self.refresh_all();
                        }
                        Err(e) => self.msg = e,
                    }
                }
            }
        });
    }

    fn settings_grants(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        if !self.settings.grants_loaded {
            self.settings.grants_loaded = true;
            if let Ok(v) = self.call("GET", "/v1/grants", None) {
                self.grants = v
                    .get("grants")
                    .and_then(|g| g.as_array())
                    .cloned()
                    .unwrap_or_default();
            }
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
            section_title(ui, "内容组", "内容块与索引按内容组隔离；部门默认向下继承授权。");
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
                        match self.call(
                            "POST",
                            "/v1/groups",
                            Some(json!({ "name": self.settings.group_name.trim() })),
                        ) {
                            Ok(_) => {
                                self.settings.group_name.clear();
                                self.say("内容组已添加");
                                self.refresh_all();
                            }
                            Err(e) => self.msg = e,
                        }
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
                        match self.call("GET", "/v1/grants", None) {
                            Ok(v) => {
                                self.grants = v
                                    .get("grants")
                                    .and_then(|g| g.as_array())
                                    .cloned()
                                    .unwrap_or_default();
                            }
                            Err(e) => self.msg = e,
                        }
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
                        match self.call(
                            "POST",
                            "/v1/grants",
                            Some(json!({
                                "group_id": self.settings.grant_group,
                                "subject_type": self.settings.grant_subject_type,
                                "subject_id": self.settings.grant_subject_id,
                                "capability": self.settings.grant_capability,
                            })),
                        ) {
                            Ok(_) => {
                                self.say("已添加授权");
                                self.settings.grants_loaded = false;
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                });
            }
        });
    }

    fn settings_advanced_and_backup(&mut self, ui: &mut egui::Ui) {
        if !self.settings.sub_ttl_loaded {
            self.settings.sub_ttl_loaded = true;
            if let Ok(v) = self.call("GET", "/v1/settings/submissions", None) {
                if let Some(d) = v.get("pending_ttl_days").and_then(|x| x.as_i64()) {
                    self.settings.sub_ttl_days = d;
                }
                if let Some(b) = v.get("self_maint_enabled").and_then(|x| x.as_bool()) {
                    self.settings.pub_self_maint = b;
                }
                if let Some(m) = v.get("default_publish_mode").and_then(|x| x.as_str()) {
                    self.settings.pub_default_mode = m.to_string();
                }
                if let Some(m) = v.get("minor_edit_mode").and_then(|x| x.as_str()) {
                    self.settings.pub_minor_mode = m.to_string();
                }
            }
        }
        if !self.settings.server_backup_loaded {
            self.settings.server_backup_loaded = true;
            if let Ok(v) = self.call("GET", "/v1/admin/backup", None) {
                self.settings.server_backup_info = Some(v);
            }
        }

        settings_card(ui, |ui| {
            section_title(
                ui,
                "高级功能 · 成员自维护与投稿策略",
                "控制成员自维护与申请公开总开关、默认审核策略及待审投稿过期保留期限。",
            );
            ui.checkbox(
                &mut self.settings.pub_self_maint,
                tr("开启成员自维护与申请公开功能"),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(tr("默认公开方式"));
                let mode_idx = usize::from(self.settings.pub_default_mode == "auto");
                if let Some(sel) =
                    segmented(ui, &["需要审批", "免审直发"], mode_idx, SegStyle::Soft)
                {
                    self.settings.pub_default_mode =
                        if sel == 1 { "auto" } else { "review" }.into();
                }
                ui.add_space(16.0);
                ui.label(tr("非实质修改"));
                let minor_idx = usize::from(self.settings.pub_minor_mode == "direct");
                if let Some(sel) =
                    segmented(ui, &["跟随审批", "免审直改"], minor_idx, SegStyle::Soft)
                {
                    self.settings.pub_minor_mode =
                        if sel == 1 { "direct" } else { "follow" }.into();
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(tr("待审投稿保留天数"));
                ui.add(egui::DragValue::new(&mut self.settings.sub_ttl_days).range(0..=3650));
                ui.label(tr("天"));
                if btn_primary(ui, tr("保存全局与投稿设置")).clicked()
                    && self.require_org_online("保存投稿设置")
                {
                    match self.call(
                        "PUT",
                        "/v1/settings/submissions",
                        Some(json!({
                            "pending_ttl_days": self.settings.sub_ttl_days,
                            "self_maint_enabled": self.settings.pub_self_maint,
                            "default_publish_mode": self.settings.pub_default_mode,
                            "minor_edit_mode": self.settings.pub_minor_mode,
                        })),
                    ) {
                        Ok(_) => self.say("全局高级功能与投稿设置已保存"),
                        Err(e) => self.msg = e,
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "待审投稿超过保留天数仍未审批的，服务器会自动清理其暂存文件，提交记录标记为「已过期」（记录保留，提交人可重新提交）。设为 0 表示永不过期。",
                )
                .size(11.5)
                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "备份与主机",
                "对组织服务器数据库与文件目录执行一致性快照备份（存于服务器数据目录 backups/ 下）。",
            );
            if let Some(info) = &self.settings.server_backup_info {
                let host = s(info, "host_name");
                let data_dir = s(info, "data_dir");
                let last_ms = i(info, "last_at_ms");
                let last_path = s(info, "last_path");
                let last_files = i(info, "last_files");
                ui.label(
                    egui::RichText::new(format!("主机名：{host} · 数据目录：{data_dir}"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                if last_ms > 0 {
                    ui.label(
                        egui::RichText::new(format!(
                            "最近服务器备份：{} · 路径 {}（含 {} 个文件）",
                            fmt_time(last_ms),
                            last_path,
                            last_files
                        ))
                        .size(11.5)
                        .color(palette_color(CHIP_GREEN_FG)),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(tr("尚未通过界面触发过服务器备份。"))
                            .size(11.5)
                            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
            ui.add_space(8.0);
            if btn_default(ui, tr("立即备份服务器一次")).clicked()
                && self.require_org_online("立即备份服务器")
            {
                match self.call("POST", "/v1/admin/backup", Some(json!({}))) {
                    Ok(v) => {
                        let path = s(&v, "path");
                        let files = i(&v, "files");
                        self.settings.server_backup_info = Some(json!({
                            "host_name": s(&v, "host_name"),
                            "data_dir": self.settings.server_backup_info.as_ref().map(|x| s(x, "data_dir")).unwrap_or_default(),
                            "last_at_ms": i(&v, "at_ms"),
                            "last_path": path,
                            "last_files": files,
                        }));
                        self.say("服务器备份已完成");
                    }
                    Err(e) => self.msg = e,
                }
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "媒体压缩",
                "查看本机库内全部图片的体积、引用与压缩状态，逐图选择压衍生（供导出使用，原件不变）或压原件。",
            );
            ui.horizontal(|ui| {
                if btn_primary(ui, tr("打开媒体压缩")).clicked() {
                    self.open_media_page();
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr("在独立页中管理，不离开本机库。"))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
        });
    }

    fn settings_company_profile(&mut self, ui: &mut egui::Ui) {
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
                    match self.call("PUT", "/v1/company-profile", Some(json!({ "fields": fields })))
                    {
                        Ok(_) => self.say("公司公共资料已保存"),
                        Err(e) => self.msg = e,
                    }
                }
            }
        });
    }

    /// The language manager's read (language priority, user
    /// ruling 2026-12-02): the organization server's list
    /// while a session is attached, the local library's own
    /// list otherwise — the one-list-per-store channel rule
    /// #105's add-language already follows. Refreshes the
    /// manager's working copy, the in-use code set and the
    /// shared loaded options in one pass.
    fn lang_mgmt_reload(&mut self) {
        let v = if self.token.is_some() {
            self.call("GET", "/v1/settings/languages", None)
        } else {
            self.call_work("GET", "/v1/settings/languages", None)
        };
        if let Ok(v) = v {
            self.apply_languages_payload(&v);
            if let Some(arr) = v.get("languages").and_then(|x| x.as_array()) {
                self.settings.lang_mgmt = Some(
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect(),
                );
            }
            self.settings.lang_mgmt_used = v
                .get("used_codes")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
        }
    }

    /// Write the manager's list back through the same
    /// channel, then re-read what actually stands (a write
    /// can be refused — a removal by a non-super server
    /// role — and the card must show the truth, not the
    /// intent).
    fn lang_mgmt_save(&mut self, names: Vec<String>) {
        let put = if self.token.is_some() {
            self.call(
                "PUT",
                "/v1/settings/languages",
                Some(json!({ "languages": names })),
            )
        } else {
            self.call_work(
                "PUT",
                "/v1/settings/languages",
                Some(json!({ "languages": names })),
            )
        };
        match put {
            Ok(_) => self.lang_mgmt_reload(),
            Err(e) => {
                self.msg = e;
                self.lang_mgmt_reload();
            }
        }
    }

    /// 设置 → 外观与语言 → 内容语言管理 (language priority,
    /// user ruling 2026-12-02): the global content-language
    /// list managed as an ORDER — position 1 is the primary
    /// language (badged as such; there is no separate
    /// switch), and #30 / #31 / #105 choose what they
    /// display by walking this order. Additions append at
    /// the end; rows drag to reorder; a language with
    /// content (pages marked with it, renditions in it,
    /// #105 bindings into it) cannot be deleted, an unused
    /// one can. #105's 新增语言 is the same list's other
    /// door.
    fn settings_lang_priority(&mut self, ui: &mut egui::Ui) {
        if self.settings.lang_mgmt.is_none() {
            self.lang_mgmt_reload();
        }
        let mut names = self.settings.lang_mgmt.clone().unwrap_or_default();
        let used = self.settings.lang_mgmt_used.clone();
        let mut drag = self.settings.lang_mgmt_drag;
        let mut add_name: Option<String> = None;
        let mut remove_idx: Option<usize> = None;
        let mut refuse_idx: Option<usize> = None;
        let mut main_idx: Option<usize> = None;
        let mut drag_swap: Option<(usize, usize)> = None;
        let mut drag_ended = false;
        settings_card(ui, |ui| {
            section_title(
                ui,
                "内容语言管理",
                "清单顺序即显示优先级：第 1 位是主要语言，#30、#31、#105 按顺序取内容块拥有的第一种语言显示。拖动排序，有内容的语言不能删除。",
            );
            let mut row_rects: Vec<egui::Rect> = Vec::new();
            for (idx, name) in names.iter().enumerate() {
                let in_use = used.contains(&lang_code_of(name));
                let frame = egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let handle = ui.add(
                                egui::Label::new(
                                    egui::RichText::new("≡")
                                        .size(13.0)
                                        .color(palette_color(TEXT_WEAK)),
                                )
                                .sense(egui::Sense::drag()),
                            );
                            if handle.drag_started() {
                                drag = Some(idx);
                            }
                            ui.label(
                                egui::RichText::new(name)
                                    .strong()
                                    .size(13.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            if idx == 0 {
                                badge(ui, tr("主要语言"), BadgeTone::Ok);
                            }
                            if in_use {
                                badge(ui, tr("已有内容"), BadgeTone::Info);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(tr("删除")).clicked() {
                                        if in_use {
                                            refuse_idx = Some(idx);
                                        } else {
                                            remove_idx = Some(idx);
                                        }
                                    }
                                    if idx > 0 && ui.button(tr("设为主要")).clicked() {
                                        main_idx = Some(idx);
                                    }
                                },
                            );
                        });
                    });
                row_rects.push(frame.response.rect);
                ui.add_space(4.0);
            }
            // Drag reorder: while a row is held, crossing
            // another row's band moves the held entry there;
            // the write lands when the drag ends.
            if let Some(d) = drag {
                if ui.input(|i| i.pointer.primary_down()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        for (j, r) in row_rects.iter().enumerate() {
                            if j != d && pos.y >= r.min.y && pos.y <= r.max.y {
                                drag_swap = Some((d, j));
                            }
                        }
                    }
                } else {
                    drag_ended = true;
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [220.0, 28.0],
                    egui::TextEdit::singleline(&mut self.settings.lang_mgmt_input)
                        .hint_text(tr("输入语言名称，如：越南语")),
                );
                if ui.button(tr("添加到清单")).clicked() {
                    add_name = Some(self.settings.lang_mgmt_input.trim().to_string());
                }
            });
        });
        self.settings.lang_mgmt_drag = drag;
        if let Some((from, to)) = drag_swap {
            if from < names.len() && to < names.len() {
                let n = names.remove(from);
                names.insert(to, n);
                self.settings.lang_mgmt = Some(names.clone());
                self.settings.lang_mgmt_drag = Some(to);
                self.settings.lang_mgmt_dirty = true;
            }
        }
        if drag_ended {
            self.settings.lang_mgmt_drag = None;
            if self.settings.lang_mgmt_dirty {
                self.settings.lang_mgmt_dirty = false;
                self.lang_mgmt_save(names.clone());
            }
        }
        if let Some(idx) = refuse_idx {
            self.say(craft_i18n::fmt(
                tr("「{name}」已有内容，不能删除"),
                &[("name", &names.get(idx).cloned().unwrap_or_default())],
            ));
        }
        if let Some(idx) = remove_idx {
            if idx < names.len() {
                let removed = names.remove(idx);
                self.lang_mgmt_save(names.clone());
                self.say(craft_i18n::fmt(tr("已从清单移除「{name}」"), &[("name", &removed)]));
            }
        }
        if let Some(idx) = main_idx {
            if idx > 0 && idx < names.len() {
                let n = names.remove(idx);
                names.insert(0, n);
                self.lang_mgmt_save(names.clone());
                self.say(tr("已设为主要语言"));
            }
        }
        if let Some(nm) = add_name {
            if nm.is_empty() {
                self.say(tr("先输入要添加的语言名称"));
            } else if names
                .iter()
                .any(|x| x == &nm || lang_code_of(x) == lang_code_of(&nm))
            {
                self.say(craft_i18n::fmt(tr("「{name}」已在清单中"), &[("name", &nm)]));
            } else {
                names.push(nm.clone());
                self.settings.lang_mgmt_input.clear();
                self.lang_mgmt_save(names);
                self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &nm)]));
            }
        }
    }

    fn settings_languages(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        let mut langs = parse_languages_list(&self.settings.languages_text);
        let mut save_langs = false;

        settings_card(ui, |ui| {
            section_title(
                ui,
                "内容语言清单",
                "内容块逐页绑定与整页语言切换的可选目标语言均取自这里；移除语言的既有绑定记录保留，恢复后重新可见。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            let mut remove_idx: Option<usize> = None;
            for (idx, lang) in langs.iter().enumerate() {
                let is_zh = matches!(lang.as_str(), "中文" | "简体中文" | "zh");
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(lang)
                                    .strong()
                                    .size(13.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(if is_zh {
                                    "原文语言 · 逐页绑定的出发点"
                                } else {
                                    "已启用 · 块内绑定与整页切换可选"
                                })
                                .size(11.5)
                                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                                .color(palette_color(TEXT_WEAK)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_zh {
                                        badge(ui, "原文", BadgeTone::Ok);
                                    } else {
                                        if is_super && ui.button("移除").clicked() {
                                            remove_idx = Some(idx);
                                        }
                                        badge(ui, "已启用", BadgeTone::Info);
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
            if let Some(idx) = remove_idx {
                let removed = langs.remove(idx);
                self.settings.languages_text = langs.join(", ");
                save_langs = true;
                self.say(craft_i18n::fmt(tr("已从清单移除「{name}」"), &[("name", &removed)]));
            }

            if is_super {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [220.0, 28.0],
                        egui::TextEdit::singleline(&mut self.settings.lang_input)
                            .hint_text(tr("输入语言名称，如：越南语")),
                    );
                    if btn_primary(ui, tr("添加到清单")).clicked() {
                        let nm = self.settings.lang_input.trim().to_string();
                        if nm.is_empty() {
                            self.say(tr("先输入要添加的语言名称"));
                        } else if langs.iter().any(|x| x == &nm) {
                            self.say(craft_i18n::fmt(tr("「{name}」已在清单中"), &[("name", &nm)]));
                        } else {
                            langs.push(nm.clone());
                            self.settings.languages_text = langs.join(", ");
                            self.settings.lang_input.clear();
                            save_langs = true;
                            self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &nm)]));
                        }
                    }
                });
                let presets: Vec<&str> = ["英语", "日语", "法语", "德语", "韩语", "西班牙语", "葡萄牙语", "俄语", "阿拉伯语"]
                    .into_iter()
                    .filter(|p| !langs.iter().any(|x| x == p))
                    .collect();
                if !presets.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for p in presets {
                            if ui.button(format!("＋ {p}")).clicked() {
                                langs.push(p.to_string());
                                self.settings.languages_text = langs.join(", ");
                                save_langs = true;
                                self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &p.to_string())]));
                            }
                        }
                    });
                }
            }
        });

        if save_langs && self.require_org_online("保存内容语言") {
            match self.call(
                "PUT",
                "/v1/settings/languages",
                Some(json!({ "languages": langs })),
            ) {
                Ok(_) => self.refresh_all(),
                Err(e) => self.msg = e,
            }
        }
    }

    fn settings_ai(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        if !self.settings.ai_loaded {
            self.settings.ai_loaded = true;
            if is_super {
                if let Ok(v) = self.call("GET", "/v1/settings/ai", None) {
                    self.settings.ai_provider = s(&v, "provider");
                    self.settings.ai_endpoint = s(&v, "endpoint");
                    self.settings.ai_model = s(&v, "model");
                    self.settings.ai_has_key =
                        v.get("has_key").and_then(|x| x.as_bool()).unwrap_or(false);
                }
            }
            if let Ok(v) = self.call("GET", "/v1/settings/glossary", None) {
                if let Some(pairs) = v.get("pairs").and_then(|x| x.as_array()) {
                    self.settings.glossary_text = pairs
                        .iter()
                        .map(|pr| format!("{}={}", s(pr, "src"), s(pr, "dst")))
                        .collect::<Vec<_>>()
                        .join("\n");
                }
            }
        }

        settings_card(ui, |ui| {
            section_title(
                ui,
                "AI 翻译服务",
                "译文一律先生成草稿待人工校对，不会自动发布或覆盖现有绑定。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            if let Some(st) = &self.ai_status {
                let prov = s(st, "provider");
                let configured = st.get("configured").and_then(|v| v.as_bool()) == Some(true);
                let model = s(st, "model");
                ui.horizontal(|ui| {
                    badge(
                        ui,
                        if configured {
                            "服务已配置就绪"
                        } else {
                            "当前使用本地占位 (stub)"
                        },
                        if configured {
                            BadgeTone::Ok
                        } else {
                            BadgeTone::Warn
                        },
                    );
                    ui.label(
                        egui::RichText::new(if model.is_empty() {
                            format!("提供方：{prov}")
                        } else {
                            format!("提供方：{prov} · 模型：{model}")
                        })
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                    );
                    if ui.button(tr("刷新状态")).clicked() {
                        if let Ok(v) = self.call("GET", "/v1/ai/status", None) {
                            self.ai_status = Some(v);
                            self.say("AI 服务状态已刷新");
                        }
                    }
                });
                ui.add_space(10.0);
            }

            if is_super {
                egui::Grid::new("ai_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label("提供方");
                        egui::ComboBox::from_id_salt("ai_provider")
                            .selected_text(self.settings.ai_provider.clone())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.settings.ai_provider,
                                    "stub".into(),
                                    "stub（本地占位）",
                                );
                                ui.selectable_value(
                                    &mut self.settings.ai_provider,
                                    "openai-compat".into(),
                                    "OpenAI 兼容接口",
                                );
                            });
                        ui.end_row();
                        ui.label("接口地址");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_endpoint)
                                .hint_text("https://api.openai.com"),
                        );
                        ui.end_row();
                        ui.label("模型");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_model)
                                .hint_text("例如：gpt-4o-mini"),
                        );
                        ui.end_row();
                        ui.label("API 密钥");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_key).password(true),
                        );
                        ui.end_row();
                    });
                ui.label(
                    egui::RichText::new(if self.settings.ai_has_key {
                        "密钥：已设置（留空保存则不更换）"
                    } else {
                        "密钥：未设置"
                    })
                    .small()
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(8.0);
                if btn_primary(ui, tr("保存 AI 设置")).clicked()
                    && self.require_org_online("保存 AI 设置")
                {
                    let mut body = json!({
                        "provider": self.settings.ai_provider,
                        "endpoint": self.settings.ai_endpoint,
                        "model": self.settings.ai_model,
                    });
                    if !self.settings.ai_key.is_empty() {
                        body["api_key"] = json!(self.settings.ai_key);
                    }
                    match self.call("PUT", "/v1/settings/ai", Some(body)) {
                        Ok(_) => {
                            if !self.settings.ai_key.is_empty() {
                                self.settings.ai_has_key = true;
                                self.settings.ai_key.clear();
                            }
                            if let Ok(st) = self.call("GET", "/v1/ai/status", None) {
                                self.ai_status = Some(st);
                            }
                            self.say("AI 设置已保存");
                        }
                        Err(e) => self.msg = e,
                    }
                }
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            let pair_count = self
                .settings
                .glossary_text
                .lines()
                .filter(|l| l.contains('='))
                .count();
            section_title(
                ui,
                &format!("公司术语库（共 {pair_count} 条）"),
                "每行一条：源词=译词；若希望专有名词不译，可写成「源词=源词」。翻译时强制校验参照。",
            );
            if is_super {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [150.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.glossary_src)
                            .hint_text("源词（如：启幕）"),
                    );
                    ui.label("=");
                    ui.add_sized(
                        [150.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.glossary_dst)
                            .hint_text("译词（如：Qimu）"),
                    );
                    if btn_default_enabled(
                        ui,
                        !self.settings.glossary_src.trim().is_empty()
                            && !self.settings.glossary_dst.trim().is_empty(),
                        tr("＋ 加入术语表"),
                    )
                    .clicked()
                    {
                        let line = format!(
                            "{}={}",
                            self.settings.glossary_src.trim(),
                            self.settings.glossary_dst.trim()
                        );
                        if !self.settings.glossary_text.is_empty()
                            && !self.settings.glossary_text.ends_with('\n')
                        {
                            self.settings.glossary_text.push('\n');
                        }
                        self.settings.glossary_text.push_str(&line);
                        self.settings.glossary_src.clear();
                        self.settings.glossary_dst.clear();
                    }
                });
                ui.add_space(8.0);
                ui.add_sized(
                    [480.0, 140.0],
                    egui::TextEdit::multiline(&mut self.settings.glossary_text),
                );
                ui.add_space(8.0);
                if btn_primary(ui, tr("保存术语表")).clicked()
                    && self.require_org_online("保存术语表")
                {
                    let pairs: Vec<Value> = self
                        .settings
                        .glossary_text
                        .lines()
                        .filter_map(|l| {
                            let (a, b) = l.split_once('=')?;
                            let a = a.trim();
                            let b = b.trim();
                            if a.is_empty() || b.is_empty() {
                                return None;
                            }
                            Some(json!({ "src": a, "dst": b }))
                        })
                        .collect();
                    match self.call(
                        "PUT",
                        "/v1/settings/glossary",
                        Some(json!({ "pairs": pairs })),
                    ) {
                        Ok(_) => self.say("术语表已保存"),
                        Err(e) => self.msg = e,
                    }
                }
            } else {
                ui.add_enabled(
                    false,
                    egui::TextEdit::multiline(&mut self.settings.glossary_text)
                        .desired_width(480.0)
                        .desired_rows(6),
                );
            }
        });
    }

    fn settings_cache_policy(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        settings_card(ui, |ui| {
            section_title(
                ui,
                "离线缓存总策略（服务器下发）",
                "控制全公司终端的缓存模式与本地容量上限；个人自动缓存开关不得突破此策略。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            let cur_mode = cache_policy_mode(&self.cache_policy).to_string();
            let mut next_mode = cur_mode.clone();
            let mut max_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);

            ui.horizontal(|ui| {
                ui.label(tr("缓存模式"));
                for (val, label) in [
                    ("allow", "允许被动缓存"),
                    ("manual", "仅手动缓存"),
                    ("forbid", "禁止本地缓存"),
                ] {
                    if ui
                        .add_enabled(is_super, egui::RadioButton::new(next_mode == val, tr(label)))
                        .clicked()
                    {
                        next_mode = val.to_string();
                    }
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(tr("容量上限（MB）"));
                let dv = ui.add_enabled(
                    is_super,
                    egui::DragValue::new(&mut max_mb).range(0..=102_400),
                );
                let changed_cap = dv.changed();
                let mode_changed = next_mode != cur_mode;
                if is_super
                    && (btn_primary(ui, tr("保存策略")).clicked() || mode_changed)
                    && self.require_org_online("保存缓存策略")
                {
                    let allowed = next_mode != "forbid";
                    match self.call(
                        "PUT",
                        "/v1/settings/cache-policy",
                        Some(json!({
                            "allowed": allowed,
                            "mode": next_mode,
                            "max_mb": max_mb
                        })),
                    ) {
                        Ok(_) => {
                            self.cache_policy = json!({
                                "allowed": allowed,
                                "mode": next_mode,
                                "max_mb": max_mb
                            });
                            if !allowed && self.cache_auto {
                                self.cache_auto = false;
                                save_client_settings(json!({ "auto_cache": false }));
                            }
                            self.say("离线缓存策略已保存");
                        }
                        Err(e) => self.msg = e,
                    }
                } else if changed_cap {
                    self.cache_policy["max_mb"] = json!(max_mb);
                }
            });
        });
    }

    fn settings_enterprise(&mut self, ui: &mut egui::Ui) {
        if !self.settings.ent_loaded {
            self.settings.ent_loaded = true;
            if let Ok(v) = self.call("GET", "/v1/settings/enterprise", None) {
                if let Some(b) = v.get("subscribed").and_then(|x| x.as_bool()) {
                    self.settings.ent_subscribed = b;
                }
                if let Some(obj) = v.get("features").and_then(|x| x.as_object()) {
                    self.settings.ent_features = obj
                        .iter()
                        .map(|(k, val)| (k.clone(), val.as_bool().unwrap_or(false)))
                        .collect();
                }
                if let Some(ms) = v.get("expires_ms").and_then(|x| x.as_i64()) {
                    self.settings.ent_expires_ms = ms;
                }
            }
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
            if btn_primary(ui, tr("保存企业订阅设置")).clicked()
                && self.require_org_online("保存企业订阅设置")
            {
                let features = Value::Object(
                    self.settings
                        .ent_features
                        .iter()
                        .map(|(k, v)| (k.clone(), json!(*v)))
                        .collect(),
                );
                match self.call(
                    "PUT",
                    "/v1/settings/enterprise",
                    Some(json!({
                        "subscribed": self.settings.ent_subscribed,
                        "features": features
                    })),
                ) {
                    Ok(_) => {
                        self.reread_enterprise_status();
                        self.say("企业订阅设置已保存");
                    }
                    Err(e) => self.msg = e,
                }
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
    fn pd_admin_reload(&mut self) {
        self.settings.pd_admin_loaded = true;
        self.settings.pd_admin_note = String::new();
        match self.call("GET", "/v1/admin/products", None) {
            Ok(v) => {
                if let Some(arr) = v.get("products").and_then(|x| x.as_array()) {
                    self.settings.pd_admin_items = arr.clone();
                }
            }
            Err(e) => self.settings.pd_admin_note = e,
        }
        if let Ok(v) = self.call("GET", "/v1/product-folders", None) {
            if let Some(arr) = v.get("folders").and_then(|x| x.as_array()) {
                self.settings.pd_admin_folders = arr
                    .iter()
                    .filter(|f| s(f, "origin") == "admin")
                    .cloned()
                    .collect();
            }
        }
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
                egui::RichText::new(tr("新建下发产品"))
                    .size(13.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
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
                if btn_primary(ui, tr("创建下发产品")).clicked()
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
                        match self.call(
                            "POST",
                            "/v1/admin/products",
                            Some(json!({
                                "name": self.settings.pd_admin_new_name.clone(),
                                "intro": self.settings.pd_admin_new_intro.clone(),
                                "folder_id": folder_val,
                            })),
                        ) {
                            Ok(_) => {
                                self.settings.pd_admin_new_name.clear();
                                self.settings.pd_admin_new_intro.clear();
                                self.pd_admin_reload();
                                self.say("下发产品已创建");
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                }
            });
            ui.add_space(10.0);

            // ---- dispatched folders ----
            ui.label(
                egui::RichText::new(tr("下发文件夹"))
                    .size(13.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr("名称"));
                ui.add(egui::TextEdit::singleline(
                    &mut self.settings.pd_admin_folder_name,
                ));
                if btn_primary(ui, tr("新建下发文件夹")).clicked()
                    && self.require_org_online("新建下发文件夹")
                {
                    if self.settings.pd_admin_folder_name.trim().is_empty() {
                        self.msg = "文件夹名称不能为空".to_string();
                    } else {
                        match self.call(
                            "POST",
                            "/v1/admin/product-folders",
                            Some(json!({
                                "name": self.settings.pd_admin_folder_name.clone(),
                            })),
                        ) {
                            Ok(_) => {
                                self.settings.pd_admin_folder_name.clear();
                                self.pd_admin_reload();
                                self.say("下发文件夹已创建");
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                }
            });
            for f in &folders {
                let fid = s(f, "id");
                ui.horizontal(|ui| {
                    ui.label(s(f, "name"));
                    let key = format!("folder:{fid}");
                    if self.settings.pd_admin_confirm == key {
                        if btn_danger(ui, tr("确认删除文件夹")).clicked()
                            && self.require_org_online("删除下发文件夹")
                        {
                            self.settings.pd_admin_confirm.clear();
                            match self.call(
                                "POST",
                                &format!("/v1/admin/product-folders/{fid}/delete"),
                                None,
                            ) {
                                Ok(_) => {
                                    self.pd_admin_reload();
                                    self.say("下发文件夹已删除（其中产品已移出分组）");
                                }
                                Err(e) => self.msg = e,
                            }
                        }
                    } else if ui.button(tr("删除")).clicked() {
                        self.settings.pd_admin_confirm = key;
                    }
                });
            }
            ui.add_space(10.0);

            // ---- the catalog itself ----
            ui.label(
                egui::RichText::new(tr("下发产品"))
                    .size(13.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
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
                            match self.call(
                                "POST",
                                &format!("/v1/admin/products/{pid}/shelf"),
                                Some(json!({ "on": false })),
                            ) {
                                Ok(_) => {
                                    self.pd_admin_reload();
                                    self.say("产品已下架，不再下发");
                                }
                                Err(e) => self.msg = e,
                            }
                        }
                    } else if btn_primary(ui, tr("重新上架")).clicked()
                        && self.require_org_online("上架产品")
                    {
                        match self.call(
                            "POST",
                            &format!("/v1/admin/products/{pid}/shelf"),
                            Some(json!({ "on": true })),
                        ) {
                            Ok(_) => {
                                self.pd_admin_reload();
                                self.say("产品已重新上架");
                            }
                            Err(e) => self.msg = e,
                        }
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
                        self.settings.pd_admin_mat_ref_kind = "deck".to_string();
                        self.settings.pd_admin_mat_title.clear();
                        self.settings.pd_admin_mat_ref.clear();
                    }
                    if self.settings.pd_admin_confirm == pid {
                        if btn_danger(ui, tr("确认删除")).clicked()
                            && self.require_org_online("删除下发产品")
                        {
                            self.settings.pd_admin_confirm.clear();
                            match self.call(
                                "POST",
                                &format!("/v1/admin/products/{pid}/delete"),
                                None,
                            ) {
                                Ok(_) => {
                                    self.pd_admin_reload();
                                    self.say("下发产品已删除");
                                }
                                Err(e) => self.msg = e,
                            }
                        }
                    } else if ui.button(tr("删除")).clicked() {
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
                        if btn_primary(ui, tr("保存修改")).clicked()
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
                                match self.call(
                                    "PATCH",
                                    &format!("/v1/admin/products/{pid}"),
                                    Some(json!({
                                        "name": self.settings.pd_admin_edit_name.clone(),
                                        "intro": self.settings.pd_admin_edit_intro.clone(),
                                        "folder_id": folder_val,
                                    })),
                                ) {
                                    Ok(_) => {
                                        self.settings.pd_admin_edit_id.clear();
                                        self.pd_admin_reload();
                                        self.say("下发产品已更新");
                                    }
                                    Err(e) => self.msg = e,
                                }
                            }
                        }
                    });
                }

                // ---- materials panel ----
                if self.settings.pd_admin_mat_for == pid {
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
                            "pdf" => s(m, "path"),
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
                            if ui.button(tr("删除")).clicked()
                                && self.require_org_online("删除下发产品材料")
                            {
                                match self.call(
                                    "POST",
                                    &format!("/v1/admin/products/{pid}/materials/{mid}/delete"),
                                    None,
                                ) {
                                    Ok(_) => {
                                        self.pd_admin_reload();
                                        self.say("材料已删除");
                                    }
                                    Err(e) => self.msg = e,
                                }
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
                            ui.label(tr("指向"));
                            ui.selectable_value(
                                &mut self.settings.pd_admin_mat_ref_kind,
                                "deck".to_string(),
                                "演示",
                            );
                            ui.selectable_value(
                                &mut self.settings.pd_admin_mat_ref_kind,
                                "index".to_string(),
                                "索引",
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("标题"));
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_mat_title,
                        ));
                        ui.label(match self.settings.pd_admin_mat_kind.as_str() {
                            "ppt" => tr("演示/索引 ID"),
                            "pdf" => tr("文件路径"),
                            _ => tr("URL"),
                        });
                        ui.add(egui::TextEdit::singleline(
                            &mut self.settings.pd_admin_mat_ref,
                        ));
                    });
                    if self.settings.pd_admin_mat_kind == "pdf" {
                        ui.label(note_rt(
                            tr("PDF 材料是路径引用：成员打开时按其本机上的该路径读文件。"),
                            11.5,
                        ));
                    }
                    if btn_primary(ui, tr("添加材料")).clicked()
                        && self.require_org_online("添加下发产品材料")
                    {
                        let kind = self.settings.pd_admin_mat_kind.clone();
                        let refr = self.settings.pd_admin_mat_ref.clone();
                        let body = match kind.as_str() {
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
                        match self.call(
                            "POST",
                            &format!("/v1/admin/products/{pid}/materials"),
                            Some(body),
                        ) {
                            Ok(_) => {
                                self.settings.pd_admin_mat_title.clear();
                                self.settings.pd_admin_mat_ref.clear();
                                self.pd_admin_reload();
                                self.say("材料已添加");
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                }
                ui.add_space(8.0);
            }
        });
    }

    fn settings_local_migration(&mut self, ui: &mut egui::Ui) {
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
                if btn_primary(ui, tr("去连接服务器")).clicked() {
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
                    "源机将迁入 {nblobs} 项内容（共 {}）。本机现有本地库（{u} 个内容块 / {f} 个文件夹 / {i} 个索引）将被整体替换——迁移不做合并。开始前会先把本机库完整备份，备份失败则自动中止、现行库不受影响。",
                    mig_fmt_bytes(total)
                ))
                .size(12.5)
                .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if btn_primary(ui, tr("先备份再接收")).clicked() {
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
        if btn_primary(ui, tr("发起迁移（生成链接）")).clicked() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_policy_mode_handles_legacy_and_explicit_modes() {
        assert_eq!(
            cache_policy_mode(&json!({ "allowed": true, "max_mb": 500 })),
            "allow"
        );
        assert_eq!(
            cache_policy_mode(&json!({ "allowed": false, "max_mb": 500 })),
            "forbid"
        );
        assert_eq!(
            cache_policy_mode(&json!({ "allowed": true, "mode": "manual", "max_mb": 500 })),
            "manual"
        );
        assert!(!can_enable_auto_cache(&json!({ "allowed": false })));
        assert!(can_enable_auto_cache(&json!({
            "allowed": true,
            "mode": "manual"
        })));
    }

    #[test]
    fn parse_languages_list_dedupes_and_defaults() {
        assert_eq!(
            parse_languages_list("中文, 英语, 中文, 法语"),
            vec!["中文", "英语", "法语"]
        );
        assert_eq!(parse_languages_list("  "), vec!["中文"]);
    }

    #[test]
    fn sections_for_context_respects_role_boundaries() {
        let anon = sections_for_context(false, "member");
        assert_eq!(
            anon,
            vec!["个人偏好", "演示偏好", "离线缓存", "服务器", "本地迁移"]
        );

        let member = sections_for_context(true, "member");
        assert!(member.contains(&"个人资料"));
        assert!(member.contains(&"个人偏好"));
        assert!(!member.contains(&"组织管理"));
        assert!(!member.contains(&"公司公共资料"));
        assert!(member.contains(&"本地迁移"));
        assert!(!member.contains(&"企业订阅"));

        let dept = sections_for_context(true, "dept_admin");
        assert!(dept.contains(&"组织管理"));
        assert!(dept.contains(&"公司公共资料"));
        assert!(!dept.contains(&"高级功能与备份"));

        let sup = sections_for_context(true, "super");
        assert!(sup.contains(&"高级功能与备份"));
        assert!(sup.contains(&"企业订阅"));
        assert!(sup.contains(&"本地迁移"));
        assert!(sup.contains(&"离线缓存策略"));
        assert!(sup.contains(&"AI 翻译"));
    }

    #[test]
    fn settings_section_numbers_follow_identity_not_position() {
        // The super role sees the canonical list itself, in
        // canonical order — the 92.1..92.16 sub-numbers run
        // in sidebar navigation order instead (see
        // settings_section_no), by identity either way.
        assert_eq!(
            sections_for_context(true, "super"),
            SETTINGS_SECTIONS_ALL.to_vec()
        );
        // Every other context's list is a subsequence of the
        // canonical list: sections a context hides keep their
        // numbers, and the visible ones never renumber.
        for (signed_in, role) in [(false, "member"), (true, "member"), (true, "dept_admin")] {
            let positions: Vec<usize> = sections_for_context(signed_in, role)
                .iter()
                .map(|name| {
                    SETTINGS_SECTIONS_ALL
                        .iter()
                        .position(|x| x == name)
                        .expect("every section is in the canonical list")
                })
                .collect();
            assert!(positions.windows(2).all(|w| w[0] < w[1]));
        }
        assert_eq!(settings_section_no("个人偏好"), Some("92.1".to_string()));
        assert_eq!(settings_section_no("审批队列"), Some("92.9".to_string()));
        assert_eq!(
            settings_section_no("离线缓存策略"),
            Some("92.14".to_string())
        );
        assert_eq!(settings_section_no("企业订阅"), Some("92.15".to_string()));
        assert_eq!(settings_section_no("本地迁移"), Some("92.16".to_string()));
        assert_eq!(settings_section_no("不存在的分区"), None);
    }

    #[test]
    fn enterprise_status_helpers_fail_closed_on_missing_keys() {
        let on = json!({ "subscribed": true, "features": { "migration": true } });
        assert!(enterprise_subscribed(&on));
        assert!(enterprise_feature_on(&on, "migration"));
        assert!(!enterprise_feature_on(&on, "unknown"));

        let empty = json!({});
        assert!(!enterprise_subscribed(&empty));
        assert!(!enterprise_feature_on(&empty, "migration"));

        let partial = json!({ "subscribed": false, "features": {} });
        assert!(!enterprise_subscribed(&partial));
        assert!(!enterprise_feature_on(&partial, "migration"));
    }

    #[test]
    fn encode_and_parse_company_materials_roundtrips() {
        let orig = vec![
            ("品牌手册".to_string(), "v2.pdf".to_string()),
            ("资质认证".to_string(), "2026".to_string()),
        ];
        let json_str = encode_company_materials(&orig);
        assert_eq!(parse_company_materials(&json_str), orig);
    }
}


#[derive(Default)]
pub(super) struct SettingsState {
    pub(super) section: usize,
    pub(super) ai_provider: String,
    pub(super) ai_endpoint: String,
    pub(super) ai_model: String,
    pub(super) ai_key: String,
    pub(super) ai_has_key: bool,
    pub(super) ai_loaded: bool,
    /// Pending-submission retention days & global self-maintenance policy
    /// (server setting, super-only section 「高级功能与备份」); loaded on first open.
    pub(super) sub_ttl_days: i64,
    pub(super) sub_ttl_loaded: bool,
    pub(super) pub_self_maint: bool,
    pub(super) pub_default_mode: String,
    pub(super) pub_minor_mode: String,
    // 企业订阅设置页草稿与本地迁移面板状态（企业一期）。
    pub(super) ent_loaded: bool,
    pub(super) ent_subscribed: bool,
    pub(super) ent_features: BTreeMap<String, bool>,
    pub(super) ent_expires_ms: i64,
    // 产品下发管理（二期）：企业订阅页内维护服务器下发目录。
    pub(super) pd_admin_loaded: bool,
    pub(super) pd_admin_note: String,
    pub(super) pd_admin_items: Vec<Value>,
    pub(super) pd_admin_folders: Vec<Value>,
    pub(super) pd_admin_new_name: String,
    pub(super) pd_admin_new_intro: String,
    pub(super) pd_admin_new_folder: String,
    pub(super) pd_admin_folder_name: String,
    pub(super) pd_admin_edit_id: String,
    pub(super) pd_admin_edit_name: String,
    pub(super) pd_admin_edit_intro: String,
    pub(super) pd_admin_edit_folder: String,
    pub(super) pd_admin_mat_for: String,
    pub(super) pd_admin_mat_kind: String,
    pub(super) pd_admin_mat_ref_kind: String,
    pub(super) pd_admin_mat_title: String,
    pub(super) pd_admin_mat_ref: String,
    pub(super) pd_admin_confirm: String,
    pub(super) mig_status_loaded: bool,
    // 本地迁移面板运行态（二期）：链接输入/输出、阶段与进度、
    // 待确认的接收清单、终局说明。worker 在 main.rs 的 mig_* 方法。
    pub(super) mig_link_in: String,
    pub(super) mig_link_out: String,
    pub(super) mig_link_expires_ms: i64,
    pub(super) mig_running: bool,
    pub(super) mig_is_source: bool,
    pub(super) mig_phase: String,
    pub(super) mig_progress: Option<(u64, u64)>,
    pub(super) mig_offer: Option<Value>,
    pub(super) mig_offer_local: Option<(usize, usize, usize)>,
    pub(super) mig_note: String,
    pub(super) mig_backup_path: String,
    pub(super) glossary_text: String,
    pub(super) glossary_src: String,
    pub(super) glossary_dst: String,
    pub(super) profile: BTreeMap<String, String>,
    pub(super) company: BTreeMap<String, String>,
    pub(super) company_mat_name: String,
    pub(super) company_mat_note: String,
    pub(super) languages_text: String,
    pub(super) lang_input: String,
    // 内容语言管理（语言优先级，用户 2026-12-02 裁定）：
    // 外观与语言里的有序清单编辑面——工作副本、已有内容
    // 的语言代码集、新增输入与拖动排序的进行态。
    pub(super) lang_mgmt: Option<Vec<String>>,
    pub(super) lang_mgmt_used: Vec<String>,
    pub(super) lang_mgmt_input: String,
    pub(super) lang_mgmt_drag: Option<usize>,
    pub(super) lang_mgmt_dirty: bool,
    pub(super) dept_name: String,
    pub(super) dept_rename: String,
    pub(super) org_sel_dept: Option<String>,
    pub(super) user_name: String,
    pub(super) user_display: String,
    pub(super) user_password: String,
    pub(super) user_dept_pick: String,
    pub(super) user_role_pick: String,
    pub(super) edit_user_id: String,
    pub(super) edit_user_dept: String,
    pub(super) edit_user_role: String,
    pub(super) group_name: String,
    pub(super) grants_loaded: bool,
    pub(super) grant_group: String,
    pub(super) grant_subject_type: String,
    pub(super) grant_subject_id: String,
    pub(super) grant_capability: String,
    pub(super) pw_old: String,
    pub(super) pw_new: String,
    pub(super) pw_new2: String,
    pub(super) pw_status: String,
    pub(super) contact_input: String,
    /// Settings 「安装统计」 card: the staged license-center
    /// URL text (stats line C); saving writes the
    /// stats_center_url client-settings key.
    pub(super) stats_center_input: String,
    pub(super) contact_picker_open: bool,
    pub(super) org_contacts: Vec<Value>,
    pub(super) org_contacts_loaded: bool,
    pub(super) local_backup_note: String,
    pub(super) server_backup_info: Option<Value>,
    pub(super) server_backup_loaded: bool,
}
impl App {
    /// 设置 → 服务器：saved connections, add-by-login, LAN discovery.
    pub(super) fn settings_servers(&mut self, ui: &mut egui::Ui) {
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
