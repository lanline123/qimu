//! `92` 设置（Page::Settings）视图实现：按角色分区的本机偏好、个人资料、
//! 组织与授权、公司全局配置、内容语言、AI 翻译与术语库、缓存策略及备份。
//!
//! 子模块划分（2026-12-03 拆分，纯搬移、零行为改动）：
//! - `personal` — 个人偏好、演示偏好与个人资料三个分区的页面方法。
//! - `storage` — 离线缓存与数据目录、缓存策略、高级功能与备份分区。
//! - `org` — 组织管理、授权管理与服务器分区。
//! - `company` — 公司公共资料分区与公司资料编解码。
//! - `enterprise` — 企业订阅、产品分发管理与本地迁移分区。
//! - `lang` — 内容语言、语言优先级与 AI 翻译分区。
//! - `objstore` — 对象存储分区（服务端内容存储后端：
//!   本地 / 云桶池，super 专属）。
//! 新功能落点规矩：新分区页面方法按其分区归入对应子模块；跨分区共用的小件（卡片 / 标题 / 分区注册表 / `SettingsState`）留在 mod.rs，不新开文件。

use super::*;
use std::collections::BTreeMap;

mod personal;
mod storage;
mod org;
mod company;
mod enterprise;
mod lang;
mod objstore;
mod governance;
pub(crate) use personal::*;
pub(crate) use storage::*;
pub(crate) use org::*;
pub(crate) use company::*;
pub(crate) use enterprise::*;
#[cfg(test)]
use lang::parse_languages_list;
pub(crate) use objstore::*;
pub(crate) use governance::*;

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

fn settings_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    // Converge batch 3 (user ruling 2026-12-12): the
    // settings card wears the standard card's tokens --
    // it IS card_frame (CARD_BG / CARD_BORDER, CARD_RADIUS,
    // CARD_STROKE_W) with the settings face's own 16px
    // padding, where it used to hand-roll radius 10 and a
    // 1.0 stroke beside the tokens.
    card_frame()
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

fn section_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    // The title text is the title kit's section caliber
    // (widgets.rs, user ruling 2026-12-06); the subtitle
    // keeps the settings note form below the title.
    ui.label(section_title_text(tr(title)));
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

/// 设置分区按身份裁剪（身份模型 2026-12-20）：管理
/// 分区（组织管理/内容组与授权/审批队列/超级级治理）
/// 只在管理员身份下出现，管理员账号未显式切换时与
/// 普通成员同列；本地设置（内容语言/AI 翻译）是本地
/// 身份的自有设置，登录与否、任何角色恒显。
/// `stored_admin` 为显式切换存档，生效身份由
/// role_visibility 单源夹回判读。
pub(super) fn sections_for_context(
    signed_in: bool,
    role: &str,
    stored_admin: bool,
) -> Vec<&'static str> {
    if !signed_in {
        // 内容语言 rides along while signed out (V3,
        // server-dependence audit 2026-12-04): there the
        // list is a local setting — the local library holds
        // its own copy and answers its reads and writes
        // with no server at all. It stays last so this list
        // remains a subsequence of SETTINGS_SECTIONS_ALL.
        // AI 翻译 joins it on the same ground (localization
        // 甲案， user ruling 2026-12-04): signed out, the
        // section shows its LOCAL card — this machine's own
        // key and glossary — while the organization card
        // inside stays signed-in-only.
        return vec!["个人偏好", "演示偏好", "数据与备份", "离线缓存", "服务器", "本地迁移", "企业内容中心", "内容语言", "AI 翻译"];
    }
    let mut sections: Vec<&'static str> = vec![
        "个人偏好",
        "演示偏好",
        "数据与备份",
        "离线缓存",
        "服务器",
        "个人资料",
        "我的提交",
        "本地迁移",
    ];
    // 审核/治理分区走身份显隐单源（role_visibility）：
    // 本地身份下管理分区一律不显（管理员账号未切换
    // 也一样），切入管理员身份后按层级显——部门级
    // 治理与审批队列同档，超级级治理只归超级管理员。
    // 企业内容中心五区对所有登录角色可见（普通成员
    // 只读，管理员身份下可配），不是管理入口。
    let shows = |entry: AdvancedEntry| {
        advanced_entry_visible(true, role, stored_admin, entry)
    };
    if shows(AdvancedEntry::Governance) {
        sections.push("组织管理");
        sections.push("内容组与授权");
    }
    if shows(AdvancedEntry::Review) {
        sections.push("审批队列");
    }
    sections.push("企业内容中心");
    if shows(AdvancedEntry::GovernanceSuper) {
        sections.push("高级功能与备份");
        sections.push("企业订阅");
        sections.push("对象存储");
        // 公司公共资料 follows its write gate (audit G7):
        // the server PUT is super-only, so a dept head who
        // could open the section but never save through it
        // was a misaligned third door.
        sections.push("公司公共资料");
    }
    // 内容语言/AI 翻译是本地身份自有设置（未登录已有，
    // 见上方 signed-out 列）：登录后任何角色、任何身份
    // 恒显，不再因登录成普通成员反而消失。分区内的
    // 组织级配置卡另有其门。
    sections.extend(["内容语言", "AI 翻译"]);
    if shows(AdvancedEntry::Governance) {
        sections.push("离线缓存策略");
    }
    sections
}

/// The full canonical settings-section list: the union of
/// every context list `sections_for_context` can return, in
/// its own build order (the super admin identity sees
/// exactly this order). Settings sub-numbers are assigned by
/// `settings_section_no` in sidebar navigation order
/// (92.1–92.16, renumber 2026-12-01) — NOT down this
/// list. The number follows the section's identity, never
/// its position in a context-visible list: a section a
/// context hides keeps its number, and the sections
/// after it never shift up.
pub(super) const SETTINGS_SECTIONS_ALL: &[&str] = &[
    "个人偏好",
    "演示偏好",
    "数据与备份",
    "离线缓存",
    "服务器",
    "个人资料",
    "我的提交",
    "本地迁移",
    "组织管理",
    "内容组与授权",
    "审批队列",
    "企业内容中心",
    "高级功能与备份",
    "企业订阅",
    "对象存储",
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
        "对象存储" => "92.17",
        "企业内容中心" => "92.18",
        "数据与备份" => "92.19",
        _ => return None,
    };
    Some(no.to_string())
}

impl App {
    /// 按登录身份与权限裁剪的 `92` 设置分区列表（§2.6）。
    pub(super) fn settings_sections(&self) -> Vec<&'static str> {
        sections_for_context(
            self.user.is_some(),
            &self.role(),
            self.stored_admin_identity(),
        )
    }

    pub(super) fn select_settings_section(&mut self, name: &str) {
        let sections = self.settings_sections();
        if let Some(pos) = sections.iter().position(|x| *x == name) {
            self.settings.section = pos;
        }
    }

    /// The settings surfaces' TM fill-in (async P1-B): every
    /// settings first read lands here. The flag-guarded
    /// first reads keep the synchronous failure shape —
    /// defaults stand, no complaint — except where the
    /// synchronous version itself reported (the manual
    /// grants refresh, the pd-admin note). Editable cards
    /// apply through their pre-submit snapshot: if the
    /// user has touched the card since submission, the
    /// landed read is dropped rather than overwriting the
    /// edit (see `ent_snap` / `ai_snap` / `sub_snap`).
    pub(super) fn on_settings_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::SettingsGrants | RemoteKind::SettingsGrantsRefresh => {
                match ev.outcome {
                    Ok(v) => {
                        self.grants = v
                            .get("grants")
                            .and_then(|g| g.as_array())
                            .cloned()
                            .unwrap_or_default();
                    }
                    Err(e) => {
                        if ev.kind == RemoteKind::SettingsGrantsRefresh {
                            self.msg = e.into_string();
                        }
                    }
                }
            }
            RemoteKind::SettingsEnterprise => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.ent_snap.as_ref().is_some_and(|snap| {
                        snap.0 == self.settings.ent_subscribed
                            && snap.1 == self.settings.ent_features
                            && snap.2 == self.settings.ent_expires_ms
                    });
                    if untouched {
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
            }
            RemoteKind::SettingsPdProducts => match ev.outcome {
                Ok(v) => {
                    if let Some(arr) = v.get("products").and_then(|x| x.as_array()) {
                        self.settings.pd_admin_items = arr.clone();
                    }
                }
                Err(e) => self.settings.pd_admin_note = e.into_string(),
            },
            RemoteKind::SettingsPdFolders => {
                if let Ok(v) = ev.outcome {
                    if let Some(arr) = v.get("folders").and_then(|x| x.as_array()) {
                        self.settings.pd_admin_folders = arr
                            .iter()
                            .filter(|f| s(f, "origin") == "admin")
                            .cloned()
                            .collect();
                    }
                }
            }
            RemoteKind::SettingsSubmissions => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.sub_snap.as_ref().is_some_and(|snap| {
                        snap.0 == self.settings.sub_ttl_days
                            && snap.1 == self.settings.pub_self_maint
                            && snap.2 == self.settings.pub_default_mode
                            && snap.3 == self.settings.pub_minor_mode
                    });
                    if untouched {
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
            }
            RemoteKind::SettingsBackup => {
                if let Ok(v) = ev.outcome {
                    self.settings.server_backup_info = Some(v);
                }
            }
            RemoteKind::SettingsAi => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.ai_snap.as_ref().is_some_and(|snap| {
                        snap.0 == self.settings.ai_provider
                            && snap.1 == self.settings.ai_endpoint
                            && snap.2 == self.settings.ai_model
                            && snap.3 == self.settings.ai_has_key
                    });
                    if untouched {
                        self.settings.ai_provider = s(&v, "provider");
                        self.settings.ai_endpoint = s(&v, "endpoint");
                        self.settings.ai_model = s(&v, "model");
                        self.settings.ai_has_key =
                            v.get("has_key").and_then(|x| x.as_bool()).unwrap_or(false);
                    }
                }
            }
            RemoteKind::SettingsGlossary => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.ai_snap.as_ref().is_some_and(|snap| {
                        snap.4 == self.settings.glossary_text
                    });
                    if untouched {
                        if let Some(pairs) = v.get("pairs").and_then(|x| x.as_array()) {
                            self.settings.glossary_text = pairs
                                .iter()
                                .map(|pr| format!("{}={}", s(pr, "src"), s(pr, "dst")))
                                .collect::<Vec<_>>()
                                .join("\n");
                        }
                    }
                }
            }
            RemoteKind::SettingsAiStatus => {
                if let Ok(v) = ev.outcome {
                    self.ai_status = Some(v);
                    self.say("AI 服务状态已刷新");
                }
            }
            RemoteKind::SettingsAiLocal => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.loc_ai_snap.as_ref().is_some_and(|snap| {
                        snap.0 == self.settings.loc_ai_provider
                            && snap.1 == self.settings.loc_ai_endpoint
                            && snap.2 == self.settings.loc_ai_model
                            && snap.3 == self.settings.loc_ai_has_key
                    });
                    if untouched {
                        self.settings.loc_ai_provider = s(&v, "provider");
                        self.settings.loc_ai_endpoint = s(&v, "endpoint");
                        self.settings.loc_ai_model = s(&v, "model");
                        self.settings.loc_ai_has_key =
                            v.get("has_key").and_then(|x| x.as_bool()).unwrap_or(false);
                    }
                }
            }
            RemoteKind::SettingsGlossaryLocal => {
                if let Ok(v) = ev.outcome {
                    let untouched = self.settings.loc_ai_snap.as_ref().is_some_and(|snap| {
                        snap.4 == self.settings.loc_glossary_text
                    });
                    if untouched {
                        if let Some(pairs) = v.get("pairs").and_then(|x| x.as_array()) {
                            self.settings.loc_glossary_text = pairs
                                .iter()
                                .map(|pr| format!("{}={}", s(pr, "src"), s(pr, "dst")))
                                .collect::<Vec<_>>()
                                .join("\n");
                        }
                    }
                }
            }
            RemoteKind::SettingsStorage => {
                if let Ok(v) = ev.outcome {
                    // 与 AI 卡同理：回填只在卡还保持着提交
                    // 时的原样时才套用（快照比对），迟到的
                    // 读永不覆盖在途的编辑。
                    let untouched = self
                        .settings
                        .obj_snap
                        .as_ref()
                        .is_some_and(|snap| *snap == self.obj_state_digest());
                    if untouched {
                        self.apply_obj_storage_payload(&v);
                    }
                }
            }
            RemoteKind::SettingsStorageTest => {
                self.settings.obj_test_pending = false;
                match ev.outcome {
                    Ok(v) => {
                        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                        self.settings.obj_test_report = Some(v);
                        if ok {
                            self.say("连通性测试通过");
                        } else {
                            self.say("连通性测试未通过");
                        }
                    }
                    Err(e) => {
                        self.settings.obj_test_report = Some(json!({
                            "ok": false,
                            "steps": [],
                            "error": e.into_string(),
                        }));
                    }
                }
            }
            RemoteKind::SettingsStorageMigrationStart => {
                self.settings.obj_migration_pending = false;
                match ev.outcome {
                    Ok(v) => {
                        self.apply_obj_migration_payload(&v);
                        self.say("全量迁移已开始");
                    }
                    Err(e) => {
                        // 开始被拒（如当前生效后端仍是本地
                        // 存储）：原因原文进分区回显位，
                        // 形态与任务级失败一致。
                        self.settings.obj_migration = Some(json!({
                            "state": "failed",
                            "error": e.into_string(),
                        }));
                        self.settings.obj_migration_poll_after = None;
                    }
                }
            }
            RemoteKind::SettingsStorageMigration => {
                self.settings.obj_migration_pending = false;
                match ev.outcome {
                    Ok(v) => {
                        self.apply_obj_migration_payload(&v);
                    }
                    Err(_) => {
                        // 轮询/首读失败不覆盖已知的最近
                        // 状态；下一次轮询推后 5 秒，
                        // 避免对着不可达的服务器热重试
                        // （渲染侧只在状态为运行中时才
                        // 真的再提交）。
                        self.settings.obj_migration_poll_after = Some(
                            std::time::Instant::now() + std::time::Duration::from_secs(5),
                        );
                    }
                }
            }
            RemoteKind::SettingsOrgContacts => {
                if let Ok(resp) = ev.outcome {
                    self.settings.org_contacts =
                        resp["users"].as_array().cloned().unwrap_or_default();
                }
            }
            RemoteKind::SettingsLanguages => {
                let languages_landed_ok = matches!(ev.outcome, Ok(_));
                match ev.outcome {
                    Ok(v) => {
                        self.settings.lang_mgmt_state = CallState::Idle;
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
                    Err(e) => {
                        self.settings.lang_mgmt_state = CallState::Failed {
                            err: e,
                            retry: None,
                        };
                        self.settings.lang_mgmt_retry_after =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                    }
                }
                // Base-language notice feed (user ruling
                // 2026-12-05 01:37): every languages
                // landing chains a fresh base-order read —
                // a language that entered the list through
                // ANY door (this card, #105's add, a
                // translation target, an import) has been
                // appended to the base table's end by the
                // store side, and the base fill-in below
                // diffs it into the one merged light
                // notice. A gated or refused chain simply
                // does not land; the settings card's own
                // read retries at its own cadence.
                if languages_landed_ok {
                    let _ = self.remote_submit_read_fresh(
                        RemoteKind::SettingsBaseLanguages,
                        "settings",
                        "/v1/settings/base-languages".to_string(),
                        self.token.is_none(),
                    );
                }
            }
            RemoteKind::SettingsBaseLanguages => {
                match ev.outcome {
                    Ok(v) => {
                        self.settings.base_mgmt_state = CallState::Idle;
                        let codes: Vec<String> = v
                            .get("codes")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let names: Vec<String> = v
                            .get("names")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let pairs: Vec<(String, String)> = codes
                            .iter()
                            .cloned()
                            .zip(names.iter().cloned())
                            .collect();
                        self.settings.base_mgmt = Some(pairs.clone());
                        // The not-yet-ranked section's fill
                        // (line P): canonical content
                        // languages the base table does not
                        // name. An older peer that does not
                        // send the fields reads as none.
                        let unsorted_codes: Vec<String> = v
                            .get("unsorted_codes")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let unsorted_names: Vec<String> = v
                            .get("unsorted_names")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.settings.base_unsorted = unsorted_codes
                            .iter()
                            .cloned()
                            .zip(unsorted_names.iter().cloned())
                            .collect();
                        // The one merged light notice: codes
                        // this client has not seen in the
                        // base table before were appended
                        // to its end by whichever door
                        // brought the language in. The
                        // FIRST read only seeds the known
                        // set — a library already full of
                        // languages is not news.
                        if self.base_known.is_empty() {
                            self.base_known = codes.clone();
                        } else {
                            let fresh: Vec<String> = pairs
                                .iter()
                                .filter(|(c, _)| !self.base_known.contains(c))
                                .map(|(_, n)| n.clone())
                                .collect();
                            if !fresh.is_empty() && self.base_lang_notice.is_none() {
                                self.base_lang_notice = Some(fresh);
                            }
                            self.base_known = codes;
                        }
                    }
                    Err(e) => {
                        self.settings.base_mgmt_state = CallState::Failed {
                            err: e,
                            retry: None,
                        };
                        self.settings.base_mgmt_retry_after =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn st_nav_body(&mut self, ui: &mut egui::Ui) {
        let sections = self.settings_sections();
        if self.settings.section >= sections.len() {
            self.settings.section = 0;
        }
        let current = sections[self.settings.section];
        ui.label(mini_title_text(tr("设置分区")));
        ui.add_space(4.0);
        let groups: &[(&str, &[(&str, ChromeIcon)])] = &[
            (
                "本机与偏好",
                &[
                    ("个人偏好", ChromeIcon::Theme),
                    ("演示偏好", ChromeIcon::Presenter),
                    ("内容语言", ChromeIcon::All),
                    ("数据与备份", ChromeIcon::Directory),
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
                    ("企业内容中心", ChromeIcon::Directory),
                ],
            ),
            (
                "公司全局设置",
                &[
                    ("高级功能与备份", ChromeIcon::Clipboard),
                    ("公司公共资料", ChromeIcon::Home),
                    ("AI 翻译", ChromeIcon::Split),
                    ("离线缓存策略", ChromeIcon::Download),
                    ("对象存储", ChromeIcon::Globe),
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
                egui::ScrollArea::vertical()
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                    ui.label(title_text(tr(current)));
                    ui.add_space(14.0);
                    match current {
                        "个人偏好" => self.settings_personal_prefs(ui),
                        "演示偏好" => self.settings_present_prefs(ui),
                        "数据与备份" => self.settings_data_backup(ui),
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
                        "对象存储" => self.settings_objstore(ui),
                        "本地迁移" => self.settings_local_migration(ui),
                        "企业内容中心" => self.settings_governance(ui),
                        _ => {}
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_policy_requires_a_mode_and_preserves_manual_settings() {
        for mode in ["allow", "manual", "forbid"] {
            assert_eq!(cache_policy_mode(&json!({ "mode": mode })), mode);
        }
        assert_eq!(cache_policy_mode(&json!({})), "forbid");
        assert_eq!(cache_policy_mode(&json!({ "mode": "unknown" })), "forbid");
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
    fn sections_for_context_respects_identity_boundaries() {
        // 未登录即纯本地身份：本地分区齐全，无管理分区。
        let anon = sections_for_context(false, "member", false);
        assert_eq!(
            anon,
            vec!["个人偏好", "演示偏好", "数据与备份", "离线缓存", "服务器", "本地迁移", "企业内容中心", "内容语言", "AI 翻译"]
        );
        // 未登录即便残留管理员身份存档也不显管理分区。
        assert_eq!(sections_for_context(false, "super", true), anon);

        // 普通成员（本地身份）：无管理分区；本地设置
        // 内容语言/AI 翻译恒显（登录不再使其消失）。
        let member = sections_for_context(true, "member", false);
        assert!(member.contains(&"个人资料"));
        assert!(member.contains(&"个人偏好"));
        assert!(member.contains(&"内容语言"));
        assert!(member.contains(&"AI 翻译"));
        assert!(member.contains(&"企业内容中心"));
        assert!(!member.contains(&"组织管理"));
        assert!(!member.contains(&"审批队列"));
        assert!(!member.contains(&"公司公共资料"));
        assert!(member.contains(&"本地迁移"));
        assert!(!member.contains(&"企业订阅"));
        // 成员残留 admin 存档被夹回，分区不变。
        assert_eq!(sections_for_context(true, "member", true), member);

        // 管理员账号未显式切换（本地身份）：与普通成员
        // 同列，管理分区不显。
        assert_eq!(sections_for_context(true, "dept_admin", false), member);
        assert_eq!(sections_for_context(true, "super", false), member);

        // 切入管理员身份后按层级显管理分区。
        let dept = sections_for_context(true, "dept_admin", true);
        assert!(dept.contains(&"组织管理"));
        assert!(dept.contains(&"审批队列"));
        assert!(!dept.contains(&"公司公共资料"));
        assert!(!dept.contains(&"高级功能与备份"));

        let sup = sections_for_context(true, "super", true);
        assert!(sup.contains(&"高级功能与备份"));
        assert!(sup.contains(&"企业订阅"));
        assert!(sup.contains(&"本地迁移"));
        assert!(sup.contains(&"离线缓存策略"));
        assert!(sup.contains(&"AI 翻译"));
    }

    #[test]
    fn settings_section_numbers_follow_identity_not_position() {
        // The super admin identity sees the canonical list
        // itself, in canonical order — the 92.1..92.16
        // sub-numbers run in sidebar navigation order
        // instead (see settings_section_no), by identity
        // either way.
        assert_eq!(
            sections_for_context(true, "super", true),
            SETTINGS_SECTIONS_ALL.to_vec()
        );
        // Every other context's list is a subsequence of the
        // canonical list: sections a context hides keep
        // their numbers, and the visible ones never
        // renumber.
        for (signed_in, role, stored_admin) in [
            (false, "member", false),
            (true, "member", false),
            (true, "dept_admin", false),
            (true, "dept_admin", true),
            (true, "super", false),
        ] {
            let positions: Vec<usize> =
                sections_for_context(signed_in, role, stored_admin)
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
        assert_eq!(settings_section_no("数据与备份"), Some("92.19".to_string()));
        assert_eq!(settings_section_no("离线缓存"), Some("92.3".to_string()));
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
    /// 企业内容中心（C 组织治理线）：五区缓存（None=未读，
    /// 进分区时读本机库）与当前选区下标。
    pub(super) gov_zones: Option<Vec<qimu_core::governance::GovernanceZone>>,
    pub(super) gov_zone_sel: usize,
    pub(super) ai_provider: String,
    pub(super) ai_endpoint: String,
    pub(super) ai_model: String,
    pub(super) ai_key: String,
    pub(super) ai_has_key: bool,
    pub(super) ai_loaded: bool,
    /// AI 翻译本地卡 (AI-translation localization, user
    /// ruling 2026-12-04, 甲案）: this machine's own AI
    /// configuration — read from and written to the LOCAL
    /// library through the local dispatcher's settings/ai
    /// arm, never the organization server. The organization
    /// card keeps the ai_* fields above and its REST route.
    /// Same echo discipline as the server card: ai_key's
    /// local twin only ever holds what the user just typed;
    /// has_key carries the standing truth.
    pub(super) loc_ai_provider: String,
    pub(super) loc_ai_endpoint: String,
    pub(super) loc_ai_model: String,
    pub(super) loc_ai_key: String,
    pub(super) loc_ai_has_key: bool,
    pub(super) loc_ai_loaded: bool,
    pub(super) loc_glossary_text: String,
    pub(super) loc_glossary_src: String,
    pub(super) loc_glossary_dst: String,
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
    // 材料文件夹树（T4 服务器材料树）：下发产品自有文件树的
    // 新建/改名草稿与新材料归档目标。
    pub(super) pd_admin_mat_folder_name: String,
    pub(super) pd_admin_mat_folder_parent: String,
    pub(super) pd_admin_mat_new_folder: String,
    pub(super) pd_admin_mat_rename_for: String,
    pub(super) pd_admin_mat_rename_draft: String,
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
    // 内容语言管理（语言优先级，用户 2026-12-02 裁定）：
    // 外观与语言里的有序清单编辑面——工作副本、已有内容
    // 的语言代码集、新增输入与拖动排序的进行态。
    pub(super) lang_mgmt: Option<Vec<String>>,
    pub(super) lang_mgmt_used: Vec<String>,
    pub(super) lang_mgmt_input: String,
    pub(super) lang_mgmt_drag: Option<usize>,
    pub(super) lang_mgmt_dirty: bool,
    /// Async P1-B: the language manager's first-read slot
    /// and its failure retry point (the synchronous read
    /// retried on every frame while it kept failing; the
    /// TM version retries at a human cadence instead).
    pub(super) lang_mgmt_state: CallState<()>,
    pub(super) lang_mgmt_retry_after: Option<std::time::Instant>,
    // 基准语言排序（用户 2026-12-05 01:37 裁定）：与内容
    // 语言优先级分开的一张排序表，只管条目对偶集合的
    // 基准版本与回落呈现。工作副本是 (代码, 显示名) 对，
    // 顺序即基准序；读槽与失败重试点照 lang_mgmt 的形状；
    // 排序拖拽的进行态住在可复用的 SortRowsState 里。
    pub(super) base_mgmt: Option<Vec<(String, String)>>,
    pub(super) base_mgmt_state: CallState<()>,
    pub(super) base_mgmt_retry_after: Option<std::time::Instant>,
    pub(super) base_sort: SortRowsState,
    /// Languages that exist as canonical content (module
    /// page groups) but hold no rank in the base table
    /// yet — the base card's not-yet-ranked section
    /// (line P), filled from the same read payload's
    /// `unsorted_*` fields. Joining one is an explicit
    /// save through the base write; the card opening
    /// alone never writes.
    pub(super) base_unsorted: Vec<(String, String)>,
    /// Async P1-B: pre-submit snapshots of the editable
    /// settings cards whose first reads now land
    /// asynchronously — a fill-in applies only while the
    /// card still holds exactly the values it held at
    /// submission, so a late read can never overwrite an
    /// edit the user made while it was in flight (the
    /// synchronous read made the race impossible; the
    /// snapshot is what keeps it impossible).
    pub(super) ent_snap: Option<(bool, BTreeMap<String, bool>, i64)>,
    pub(super) ai_snap: Option<(String, String, String, bool, String)>,
    pub(super) loc_ai_snap: Option<(String, String, String, bool, String)>,
    pub(super) sub_snap: Option<(i64, bool, String, String)>,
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
    /// stats_center_url_direct client-settings key — the
    /// DIRECT channel's key, renamed (alignment M1) so it is
    /// never mistaken for the org server's own settings-table
    /// stats_center_url, which serves the relay channel.
    pub(super) stats_center_input: String,
    pub(super) contact_picker_open: bool,
    pub(super) org_contacts: Vec<Value>,
    pub(super) org_contacts_loaded: bool,
    pub(super) backup_job: Option<storage::BackupJob>,
    pub(super) local_backup_note: String,
    pub(super) cache_usage: Option<(std::path::PathBuf, Result<u64, String>)>,
    pub(super) cache_scan: Option<std::sync::mpsc::Receiver<(std::path::PathBuf, Result<u64, String>)>>,
    pub(super) server_backup_info: Option<Value>,
    pub(super) server_backup_loaded: bool,
    // 对象存储分区（objstore.rs）：服务端存储设置的工作
    // 副本与回填状态。obj_type 为总开关（local / cloud），
    // obj_read_mode 为读取路径（proxy / direct）；桶列表
    // 是 ObjBucketForm 工作副本（密钥只存输入缓冲，见
    // objstore.rs 文件头纪律）；obj_snap 是首读回填的
    // 提交前快照（工作态规范串）。
    pub(super) obj_loaded: bool,
    pub(super) obj_type: String,
    pub(super) obj_read_mode: String,
    pub(super) obj_cache_max_mb: i64,
    pub(super) obj_active_backend: String,
    pub(super) obj_cloud_effective: bool,
    pub(super) obj_ineffective_reason: String,
    pub(super) obj_env_managed: bool,
    pub(super) obj_buckets: Vec<ObjBucketForm>,
    pub(super) obj_draft: Option<ObjBucketForm>,
    pub(super) obj_draft_index: Option<usize>,
    pub(super) obj_confirm_delete: Option<usize>,
    pub(super) obj_test_report: Option<Value>,
    pub(super) obj_test_label: String,
    pub(super) obj_test_pending: bool,
    pub(super) obj_save_error: String,
    pub(super) obj_snap: Option<String>,
    // 全量迁移（F 线）：服务端后台任务的最近一份状态
    // 载荷（开始回带与轮询共用），计数全部来自服务端、
    // 客户端不估算；obj_migration_pending 是一班开始/
    // 轮询在途标记，obj_migration_poll_after 是下一次
    // 轮询的到期点（运行中才有值）。
    pub(super) obj_migration: Option<Value>,
    pub(super) obj_migration_pending: bool,
    pub(super) obj_migration_poll_after: Option<std::time::Instant>,
}
