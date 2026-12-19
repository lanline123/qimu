//! 内容健康检查 (line C, 我方新增): the read-only report face
//! over qimu-core's `health` module. Entry is the settings
//! storage card beside 媒体压缩; the report itself is the
//! shared modal (modal_kit) with the shared group header /
//! badge / button components — no new page, no new chrome.
//! The check reads the LOCAL library only (未登录零服务器
//! 访问 stands: nothing here fetches), writes nothing, and
//! every finding that names a live object carries a 定位
//! jump to that object's own face (#31 / #20 / product
//! detail, the search drill's landings verbatim).

use super::*;
use qimu_core::health::{
    HealthCategory, HealthConfig, HealthItem, HealthReport, HealthTargetKind,
    HEALTH_DEFAULT_STALE_DAYS,
};

pub(super) struct HealthState {
    pub(super) open: bool,
    /// 长期无人维护 threshold in days (default 180, editable
    /// in the report; re-running re-reads with the new value).
    pub(super) stale_days: i64,
    pub(super) report: Option<HealthReport>,
    pub(super) error: Option<String>,
}

impl HealthState {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            stale_days: HEALTH_DEFAULT_STALE_DAYS,
            report: None,
            error: None,
        }
    }
}

impl local_store::LocalStore {
    fn content_health(&self, stale_days: i64) -> Result<HealthReport, String> {
        let store = self.lock_timed("content_health");
        store.content_health_report(
            HealthConfig { stale_days },
            client_now_ms(),
        )
    }
}

impl App {
    /// Open the report and run the check at once (the entry
    /// card's button). A missing local library is said plainly
    /// inside the report, never a silent empty list.
    pub(super) fn open_health_report(&mut self) {
        self.health.open = true;
        self.run_health_check();
    }

    fn run_health_check(&mut self) {
        match self.local.clone() {
            Some(local) => match local.content_health(self.health.stale_days) {
                Ok(report) => {
                    self.health.stale_days = report.stale_days;
                    self.health.report = Some(report);
                    self.health.error = None;
                }
                Err(e) => {
                    self.health.report = None;
                    self.health.error = Some(e);
                }
            },
            None => {
                self.health.report = None;
                self.health.error = Some(tr("本地库未打开，无法检查").to_string());
            }
        }
    }

    /// One finding's 定位 jump: close the report, land on the
    /// object's own face (search_drill's landings).
    fn health_jump(&mut self, item: &HealthItem) {
        self.health.open = false;
        match item.target_kind {
            HealthTargetKind::Module => {
                self.navigate_to(Page::Content);
                self.close_unit_detail();
                self.open_unit_detail(&item.target_id);
            }
            HealthTargetKind::Index => {
                self.page = Page::Index;
                self.index.canonical_selected_id = Some(item.target_id.clone());
                self.index.canonical_history = None;
                self.index.canonical_pins_open = false;
                self.index.canonical_pick_open = false;
                self.change_version = None;
                self.page_ref.target.leave_workspace();
            }
            HealthTargetKind::Product => {
                self.open_shared_product(&item.target_id);
            }
            HealthTargetKind::None => {}
        }
    }

    pub(super) fn health_dialog_ui(&mut self, ctx: &egui::Context) {
        if !self.health.open {
            return;
        }
        // Clone the report out so the rows render while the
        // actions (jump / re-run / close) apply after the draw.
        let report = self.health.report.clone();
        let error = self.health.error.clone();
        let mut stale_days = self.health.stale_days;
        let mut jump: Option<HealthItem> = None;
        let mut rerun = false;
        let dialog = crate::modal_kit::show(
            ctx,
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("content-health"),
                tr("内容健康检查"),
                ChromeIcon::Fix,
            )
            .subtitle(tr("只读报告：只列问题与定位，不自动修复或删除任何内容。"))
            .width(680.0),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr("长期无人维护阈值（天）"))
                            .size(12.5)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add(
                        egui::DragValue::new(&mut stale_days)
                            .range(1..=3650)
                            .speed(1.0),
                    );
                    if btn_default(ui, tr("重新检查")).clicked() {
                        rerun = true;
                    }
                });
                ui.add_space(8.0);
                if let Some(error) = &error {
                    empty_note(ui, &format!("{}：{error}", tr("检查失败")));
                    return;
                }
                let Some(report) = &report else {
                    empty_note(ui, tr("尚未检查"));
                    return;
                };
                ui.label(
                    egui::RichText::new(format!(
                        "{}：{} {} · {} {} · {} {} · {} {} · {} {}",
                        tr("已检查"),
                        report.scanned.modules,
                        tr("个模块"),
                        report.scanned.indexes,
                        tr("个索引"),
                        report.scanned.products,
                        tr("个产品"),
                        report.scanned.index_entries,
                        tr("条索引引用"),
                        tr("共发现"),
                        report.counts.total(),
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("content-health-report")
                    .max_height(520.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if report.items.is_empty() {
                            empty_note(ui, tr("未发现问题"));
                        }
                        for category in HealthCategory::ALL {
                            let rows: Vec<&HealthItem> = report
                                .items
                                .iter()
                                .filter(|i| i.category == category)
                                .collect();
                            if rows.is_empty() {
                                continue;
                            }
                            let title = format!(
                                "{}（{}）",
                                tr(category.label()),
                                rows.len()
                            );
                            group_header(ui, &title, None, 0, |_| {});
                            for item in rows {
                                ui.horizontal_top(|ui| {
                                    badge(
                                        ui,
                                        tr(category.label()),
                                        match category {
                                            HealthCategory::BrokenReference
                                            | HealthCategory::ProductMissing => {
                                                BadgeTone::Bad
                                            }
                                            HealthCategory::Expired
                                            | HealthCategory::LanguageStale => {
                                                BadgeTone::Warn
                                            }
                                            _ => BadgeTone::Neutral,
                                        },
                                    );
                                    ui.vertical(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&item.title)
                                                    .size(13.0)
                                                    .color(palette_color(TEXT_MAIN)),
                                            )
                                            .wrap(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&item.detail)
                                                    .size(11.5)
                                                    .color(palette_color(TEXT_WEAK)),
                                            )
                                            .wrap(),
                                        );
                                    });
                                    if item.target_kind != HealthTargetKind::None
                                        && btn_weak(ui, tr("定位")).clicked()
                                    {
                                        jump = Some((*item).clone());
                                    }
                                });
                                ui.add_space(4.0);
                            }
                            ui.add_space(8.0);
                        }
                    });
            },
        );
        self.health.stale_days = stale_days;
        if let Some(item) = jump {
            self.health_jump(&item);
            return;
        }
        if rerun {
            self.run_health_check();
            return;
        }
        if dialog.should_close() {
            self.health.open = false;
        }
    }
}
