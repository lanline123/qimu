//! 企业内容中心（C 组织治理线，2026-12-19，我方新增）：
//! 标准库 / 部门库 / 产品库 / 官方演示厅 / 个人区五区视图
//! 与按内容类型的治理策略配置。五区派生自现有组织/部门
//! 模型与本机库内容（core `governance_zones`），不另起
//! 炉灶；策略存 core 治理策略表，管理员可配、普通成员
//! 只读可见（权限 core 再验）。本面只读本机库：组织下发
//! 到本机的内容与个人内容同屏分区分组；服务器侧策略下发
//! 与 B2 发布策略打通后经 core 读口统一生效。

use crate::*;
use super::*;
use qimu_core::governance::{
    can_configure_policy, FollowPolicy, GovernanceItem, GovernanceKind,
};

impl App {
    fn governance_actor(&self) -> (String, String) {
        // 未登录 = 本机库主人（与内容语言本地卡同一口径）；
        // 登录后按组织角色：super 全配、dept_admin 只配
        // 部门库、member 只读。
        match &self.user {
            None => ("super".to_string(), "本机".to_string()),
            Some(u) => {
                let name = {
                    let d = s(u, "display_name");
                    if d.is_empty() {
                        s(u, "username")
                    } else {
                        d
                    }
                };
                (self.role(), name)
            }
        }
    }

    fn governance_reload(&mut self) {
        let Some(local) = self.local.clone() else {
            self.settings.gov_zones = Some(Vec::new());
            return;
        };
        let store = local.store.lock().unwrap();
        match store.governance_zones() {
            Ok(zones) => self.settings.gov_zones = Some(zones),
            Err(e) => {
                self.msg = e;
                self.settings.gov_zones = Some(Vec::new());
            }
        }
    }

    fn governance_jump(&mut self, item: &GovernanceItem) {
        match item.item_kind.as_str() {
            "module" => {
                self.navigate_to(Page::Content);
                self.close_unit_detail();
                self.open_unit_detail(&item.id);
            }
            "index" => {
                self.page = Page::Index;
                self.index.canonical_selected_id = Some(item.id.clone());
                self.index.canonical_history = None;
                self.index.canonical_pins_open = false;
                self.index.canonical_pick_open = false;
                self.change_version = None;
                self.page_ref.target.leave_workspace();
            }
            "product" => {
                self.navigate_to(Page::Products);
                self.open_product_detail(&item.id);
            }
            "showroom" => {
                if let Some(it) = self
                    .showroom_live
                    .iter()
                    .find(|x| s(x, "id") == item.id)
                    .cloned()
                {
                    self.open_showroom_deck(&it);
                } else {
                    self.navigate_to(Page::Showroom);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn settings_governance(&mut self, ui: &mut egui::Ui) {
        if self.settings.gov_zones.is_none() {
            self.governance_reload();
        }
        let zones = self.settings.gov_zones.clone().unwrap_or_default();
        let (actor_role, actor_name) = self.governance_actor();

        section_title(
            ui,
            "企业内容中心",
            "标准库 / 部门库 / 产品库 / 官方演示厅 / 个人区五区，按内容类型治理；策略管理员可配、普通成员只读。",
        );
        ui.horizontal(|ui| {
            if ui.button(tr("刷新")).clicked() {
                self.governance_reload();
            }
            ui.label(note_rt(
                "本机库视图：组织下发到本机的内容与个人内容按现有部门/来源分区分组。",
                12.0,
            ));
        });
        ui.add_space(10.0);

        if zones.is_empty() {
            settings_card(ui, |ui| {
                ui.label(note_rt("本地库不可用，暂时无法呈现企业内容中心。", 12.0));
            });
            return;
        }
        if self.settings.gov_zone_sel >= zones.len() {
            self.settings.gov_zone_sel = 0;
        }

        // 五区选择行（区名 + 条数 + 生效策略）。
        ui.horizontal_wrapped(|ui| {
            for (i, zone) in zones.iter().enumerate() {
                let label = format!(
                    "{}（{}）· {}",
                    tr(zone.kind.zone_label()),
                    zone.items.len(),
                    tr(zone.policy.label())
                );
                if ui
                    .selectable_label(self.settings.gov_zone_sel == i, label)
                    .clicked()
                {
                    self.settings.gov_zone_sel = i;
                }
            }
        });
        ui.add_space(10.0);

        let zone = zones[self.settings.gov_zone_sel].clone();
        let kind: GovernanceKind = zone.kind;
        let can_edit = can_configure_policy(&actor_role, kind);

        // 治理策略卡（标准卡）。
        settings_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(section_title_text(format!(
                    "{} · {}",
                    tr(kind.zone_label()),
                    tr("治理策略")
                )));
                badge(
                    ui,
                    tr(zone.policy.label()),
                    if zone.policy == FollowPolicy::Frozen {
                        BadgeTone::Bad
                    } else if zone.policy == FollowPolicy::Mandatory {
                        BadgeTone::Warn
                    } else {
                        BadgeTone::Info
                    },
                );
                if !zone.policy_configured {
                    badge(ui, tr("默认（沿现行为）"), BadgeTone::Neutral);
                }
            });
            ui.add_space(4.0);
            ui.label(note_rt(tr(kind.zone_note()), 12.0));
            ui.label(note_rt(tr(zone.policy.note()), 12.0));
            ui.add_space(8.0);
            if can_edit {
                let mut pick: Option<FollowPolicy> = None;
                ui.horizontal_wrapped(|ui| {
                    for policy in FollowPolicy::ALL {
                        if ui
                            .selectable_label(zone.policy == policy, tr(policy.label()))
                            .clicked()
                            && zone.policy != policy
                        {
                            pick = Some(policy);
                        }
                    }
                });
                if let Some(policy) = pick {
                    self.governance_apply_policy(kind, Some(policy), &actor_role, &actor_name);
                }
                if zone.policy_configured
                    && ui.button(tr("恢复默认策略")).clicked()
                {
                    self.governance_apply_policy(kind, None, &actor_role, &actor_name);
                }
            } else {
                ui.horizontal(|ui| {
                    badge(ui, tr("只读"), BadgeTone::Warn);
                    ui.label(note_rt(
                        "当前角色只能查看本区治理策略，配置由管理员维护。",
                        12.0,
                    ));
                });
            }
        });
        ui.add_space(12.0);

        // 本区条目（部门库已按部门名分组排序，行内标部门）。
        section_title(
            ui,
            kind.zone_label(),
            &format!("共 {} 项，点击「打开」定位到对应页面。", zone.items.len()),
        );
        if zone.items.is_empty() {
            settings_card(ui, |ui| {
                ui.label(note_rt("本区暂无内容。", 12.0));
            });
            return;
        }
        let mut jump: Option<GovernanceItem> = None;
        for item in &zone.items {
            settings_card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(&item.title).size(13.5),
                        );
                        let mut sub = item.subtitle.clone();
                        if !item.dept_name.is_empty() {
                            sub = format!("{} · {}", item.dept_name, sub);
                        }
                        if item.updated_ms > 0 {
                            sub = format!("{} · {}", sub, fmt_time(item.updated_ms));
                        }
                        ui.label(note_rt(sub, 11.5));
                    });
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button(tr("打开")).clicked() {
                                jump = Some(item.clone());
                            }
                        },
                    );
                });
            });
            ui.add_space(6.0);
        }
        if let Some(item) = jump {
            self.governance_jump(&item);
        }
    }

    fn governance_apply_policy(
        &mut self,
        kind: GovernanceKind,
        policy: Option<FollowPolicy>,
        actor_role: &str,
        actor_name: &str,
    ) {
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法保存治理策略".into();
            return;
        };
        let result = {
            let store = local.store.lock().unwrap();
            match policy {
                Some(p) => store
                    .set_governance_policy(actor_role, actor_name, kind, p)
                    .map(|_| ()),
                None => store
                    .reset_governance_policy(actor_role, kind)
                    .map(|_| ()),
            }
        };
        match result {
            Ok(()) => {
                self.msg = format!(
                    "{}治理策略已更新：{}",
                    kind.zone_label(),
                    policy
                        .unwrap_or_else(|| kind.default_policy())
                        .label()
                );
                self.governance_reload();
            }
            Err(e) => self.msg = e,
        }
    }
}
