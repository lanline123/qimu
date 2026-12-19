//! 数字一致性检查报告窗（B/C 细拆线 C，2026-12-19）— 我方新增。
//!
//! The report face for `qimu_core::numcheck`: two page texts
//! go in (the translation-link panel feeds it a linked
//! source/translation pair through core; [`App::open_numcheck`]
//! also takes any two texts directly), and the window lists
//! every model / price / power /
//! dimension / voltage / date / quantity fact that changed,
//! went missing, or appeared from nowhere, with the
//! surrounding page text so a human can find each one.
//!
//! Report-only, by the line's ruling: the window offers
//! 复制报告 and 关闭， nothing that edits either page. A
//! difference is a question for the translator, never an
//! auto-fix.

use super::*;
use qimu_core::numcheck::{compare_texts, DiffKind, NumCheckReport};

/// Standing state of the report window: which two pages were
/// compared (in the caller's own labels) and the verdict.
#[derive(Default)]
pub(crate) struct NumCheckUi {
    open: bool,
    source_label: String,
    target_label: String,
    report: Option<NumCheckReport>,
}

impl App {
    /// Run the check on two page texts and raise the report
    /// window. The seat the translation-link line calls per
    /// linked page pair once its table lands; the check
    /// itself is page-pair-agnostic (core `compare_texts`).
    #[allow(dead_code)] // any-two-texts seat; the panel uses open_numcheck_report
    pub(crate) fn open_numcheck(
        &mut self,
        source_label: impl Into<String>,
        source_text: &str,
        target_label: impl Into<String>,
        target_text: &str,
    ) {
        self.open_numcheck_report(
            source_label,
            target_label,
            compare_texts(source_text, target_text),
        );
    }

    /// Raise the report window with a verdict already
    /// computed — the translation-link panel's seat, where
    /// core read both pages' texts itself
    /// (`check_module_page_translation_numbers`).
    pub(crate) fn open_numcheck_report(
        &mut self,
        source_label: impl Into<String>,
        target_label: impl Into<String>,
        report: NumCheckReport,
    ) {
        self.numcheck_ui = NumCheckUi {
            open: true,
            source_label: source_label.into(),
            target_label: target_label.into(),
            report: Some(report),
        };
    }

    /// The report window, drawn every frame next to the other
    /// standing windows; closed (the common case) it is one
    /// bool check.
    pub(crate) fn numcheck_window(&mut self, ui: &mut egui::Ui) {
        if !self.numcheck_ui.open {
            return;
        }
        let Some(report) = self.numcheck_ui.report.clone() else {
            self.numcheck_ui.open = false;
            return;
        };
        let source_label = self.numcheck_ui.source_label.clone();
        let target_label = self.numcheck_ui.target_label.clone();
        let mut open = true;
        egui::Window::new(tr("数字一致性检查"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(640.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.label(
                    egui::RichText::new(format!("{source_label} ↔ {target_label}"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                let summary_color = if report.is_clean() {
                    palette_color(CHIP_GREEN_FG)
                } else {
                    palette_color(CHIP_ORANGE_FG)
                };
                ui.label(
                    egui::RichText::new(report.summary_zh())
                        .strong()
                        .size(14.0)
                        .color(summary_color),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("只报不改：差异需要人工确认，检查不会修改任何一页。"))
                        .size(12.0)
                        .color(palette_color(TEXT_FAINT)),
                );
                if !report.is_clean() {
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| {
                            for diff in &report.diffs {
                                let head_color = match diff.diff {
                                    DiffKind::Changed => palette_color(CHIP_ORANGE_FG),
                                    DiffKind::Missing | DiffKind::Extra => palette_color(TEXT_MAIN),
                                };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} · {}",
                                        diff.kind.label_zh(),
                                        diff.diff.label_zh()
                                    ))
                                    .strong()
                                    .size(13.0)
                                    .color(head_color),
                                );
                                if let Some(s) = &diff.source {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}：{}（{}）…{}…",
                                            tr("源"),
                                            s.raw,
                                            s.normalized,
                                            s.context
                                        ))
                                        .size(12.5)
                                        .color(palette_color(TEXT_MAIN)),
                                    );
                                }
                                if let Some(t) = &diff.target {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}：{}（{}）…{}…",
                                            tr("译"),
                                            t.raw,
                                            t.normalized,
                                            t.context
                                        ))
                                        .size(12.5)
                                        .color(palette_color(TEXT_MAIN)),
                                    );
                                }
                                ui.add_space(6.0);
                            }
                        });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr("复制报告")).clicked() {
                        ui.ctx()
                            .copy_text(report.to_text_zh(&source_label, &target_label));
                    }
                    if ui.button(tr("关闭")).clicked() {
                        self.numcheck_ui.open = false;
                    }
                });
            });
        if !open {
            self.numcheck_ui.open = false;
        }
    }
}
