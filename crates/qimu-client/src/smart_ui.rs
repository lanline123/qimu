//! AI 快速组装面 (B/C 批 C 线, 我方新增): 首页内嵌表单。
//! 输入拜访需求 -> 组装计划 (选中理由可见, 可逐个移除) ->
//! 生成普通本地索引, 之后在索引面人工调整。AI 只在已登录且
//! 渠道已配置、用户显式点击时调用 (后台线程, 不冻界面);
//! 其余降级关键词检索并明示。候选只读本地库, 未登录零服务器访问。

use super::*;
use qimu_core::smart_assemble::{assemble_plan, collect_candidates, create_index_from_plan, AssemblePlan, VisitBrief};
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub(super) struct SmartAssembleState {
    pub(super) open: bool,
    customer: String,
    industry: String,
    focus: String,
    minutes: String,
    index_name: String,
    plan: Option<AssemblePlan>,
    busy: Option<Receiver<AssemblePlan>>,
}

impl App {
    pub(super) fn home_smart_ui(&mut self, ui: &mut egui::Ui) {
        // 收后台 AI/降级组装结果
        if let Some(rx) = &self.smart.busy {
            match rx.try_recv() {
                Ok(plan) => {
                    self.smart.plan = Some(plan);
                    self.smart.busy = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.smart.busy = None;
                    self.msg = tr("组装失败: 后台任务中断").to_string();
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label(mini_title_text(tr("AI 快速组装")));
            if self.smart.plan.as_ref().is_some_and(|p| p.degraded) {
                badge(ui, tr("关键词降级"), BadgeTone::Warn);
            }
            if btn_weak(ui, if self.smart.open { tr("收起") } else { tr("展开") }).clicked() {
                self.smart.open = !self.smart.open;
            }
        });
        if !self.smart.open {
            return;
        }
        ui.label(
            egui::RichText::new(tr("填拜访需求, 从本地已审核模块中选编排成新索引; AI 只选不编造, 生成后可人工调整。未登录/未配 AI 渠道时降级关键词检索。"))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(6.0);
        let field = |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).size(12.5));
                ui.add(
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .desired_width(320.0)
                        .margin(egui::vec2(9.0, 6.0)),
                );
            });
        };
        field(ui, tr("客户"), &mut self.smart.customer, tr("如: 某电池厂"));
        field(ui, tr("行业"), &mut self.smart.industry, tr("如: 锂电池"));
        field(ui, tr("重点"), &mut self.smart.focus, tr("如: PACK 产线安全"));
        field(ui, tr("时长(分钟)"), &mut self.smart.minutes, "30");
        field(ui, tr("索引名"), &mut self.smart.index_name, tr("留空自动命名"));
        ui.add_space(6.0);
        let busy = self.smart.busy.is_some();
        if btn_default_enabled(ui, !busy, if busy { tr("组装中…") } else { tr("开始组装") }).clicked() {
            self.smart_start();
        }
        let Some(plan) = self.smart.plan.clone() else { return };
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(&plan.notice)
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        if plan.picks.is_empty() {
            ui.label(tr("没有选到模块: 换个关键词, 或先导入/正式化模块。"));
            return;
        }
        ui.label(mini_title_text(format!(
            "{} · {} {} · {} {}",
            tr("组装计划"),
            plan.picks.len(),
            tr("个模块"),
            plan.total_pages,
            tr("页")
        )));
        let mut remove: Option<usize> = None;
        for (i, pick) in plan.picks.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}. {}", i + 1, pick.module_name));
                badge(ui, &format!("{} {}", pick.page_count, tr("页")), BadgeTone::Neutral);
                ui.label(
                    egui::RichText::new(&pick.reason)
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                if btn_weak(ui, tr("移除")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            if let Some(p) = &mut self.smart.plan {
                let removed = p.picks.remove(i);
                p.total_pages = p.total_pages.saturating_sub(removed.page_count);
            }
            return;
        }
        ui.add_space(6.0);
        if q_primary_button(ui, tr("生成索引")).clicked() {
            self.smart_create();
        }
    }

    fn smart_start(&mut self) {
        let Some(local) = self.local.clone() else {
            self.msg = tr("本地库未打开, 无法组装").to_string();
            return;
        };
        let brief = VisitBrief {
            customer: self.smart.customer.trim().to_string(),
            industry: self.smart.industry.trim().to_string(),
            focus: self.smart.focus.trim().to_string(),
            minutes: self.smart.minutes.trim().parse().unwrap_or(0),
            language: String::new(),
        };
        // 未登录零服务器访问: 未登录不调 AI, 降级本地关键词检索。
        let allow_ai = self.token.is_some();
        let (tx, rx) = std::sync::mpsc::channel();
        self.smart.busy = Some(rx);
        self.smart.plan = None;
        std::thread::spawn(move || {
            // 先在锁内取候选+渠道配置, 放锁后再调 AI (网络不占库锁)。
            let (candidates, settings) = {
                let store = local.store.lock().unwrap();
                (
                    collect_candidates(&store, &brief.language).unwrap_or_default(),
                    qimu_core::translate::AiSettings::load(&store),
                )
            };
            let plan = assemble_plan(&settings, &candidates, &brief, allow_ai);
            let _ = tx.send(plan);
        });
    }

    fn smart_create(&mut self) {
        let Some(plan) = self.smart.plan.clone() else { return };
        let Some(local) = self.local.clone() else {
            self.msg = tr("本地库未打开, 无法生成").to_string();
            return;
        };
        let name = if self.smart.index_name.trim().is_empty() {
            let who = if self.smart.customer.trim().is_empty() {
                tr("拜访").to_string()
            } else {
                self.smart.customer.trim().to_string()
            };
            format!("{who} {}", tr("拜访演示"))
        } else {
            self.smart.index_name.trim().to_string()
        };
        let result = {
            let mut store = local.store.lock().unwrap();
            create_index_from_plan(&mut store, &name, &plan)
        };
        match result {
            Ok(index_id) => {
                self.msg = format!("{}: {name}", tr("已生成索引, 可在索引面人工调整"));
                self.smart.plan = None;
                self.index.canonical_selected_id = Some(index_id);
                self.navigate_to(Page::Index);
            }
            Err(e) => {
                self.msg = format!("{}: {e}", tr("生成索引失败"));
            }
        }
    }
}
