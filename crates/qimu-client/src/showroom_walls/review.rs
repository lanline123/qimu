//! 审核面。

use crate::*;
use super::*;

impl App {
    /// Review queue below the showroom wall for super admins.
    pub(crate) fn sr_review_body(&mut self, ui: &mut egui::Ui) {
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
                    ui.label(
                        egui::RichText::new(tr("待审队列"))
                            .size(15.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(10.0);
                    for sub in self.submissions_pending.clone() {
                        // Landing + audience, resolved before the row
                        // closure takes `self` mutably for its jumps.
                        let landing = format!(
                            "{} {} · {} {}",
                            tr("发布到"),
                            self.showroom_folder_label(&s(&sub, "folder_id")),
                            tr("公开范围"),
                            self.scope_label(&s(&sub, "scope"))
                        );
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&sub, "title")).strong());
                            ui.label(format!("提交人 {}", s(&sub, "submitter_name")));
                            ui.label(tr("提交包"));
                            ui.label(
                                egui::RichText::new(&landing)
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                            if ui.button(tr("查看内容")).clicked() {
                                // F1: the package preview lives in
                                // the approval queue as a detail
                                // frame — jump there with the frame
                                // already pushed.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.review.stack.push(ReviewFrame::Submission(
                                    SubmissionDetailState {
                                        sub_id: s(&sub, "id"),
                                        manifest: None,
                                        loaded: false,
                                        manifest_pending: false,
                                        load_error: String::new(),
                                        reject_open: false,
                                        reject_text: String::new(),
                                    },
                                ));
                            }
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿") {
                                self.review_submission_act(
                                    &s(&sub, "id"),
                                    "live",
                                    "",
                                    ReviewAfter::None,
                                );
                            }
                            if ui.button("驳回").clicked() {
                                // Rejection needs a reason — continue
                                // in the approval queue, whose
                                // submission cards carry the form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.sub_reject = Some((s(&sub, "id"), String::new()));
                            }
                        });
                    }
                    for item in self.showroom_pending.clone() {
                        let landing = format!(
                            "{} {} · {} {}",
                            tr("发布到"),
                            self.showroom_folder_label(&s(&item, "folder_id")),
                            tr("公开范围"),
                            self.scope_label(&s(&item, "scope"))
                        );
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&item, "title")).strong());
                            ui.label(format!("提交人 {}", s(&item, "submitted_by")));
                            ui.label(
                                egui::RichText::new(&landing)
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿")
                            {
                                // Async P2-C: the silent act —
                                // its landing refreshes
                                // unconditionally, as this
                                // seat's discarded call did.
                                self.review_act_silent(&s(&item, "id"));
                            }
                            if ui.button("驳回").clicked() {
                                // A rejection now requires a reason
                                // (server-enforced) — continue in the
                                // approval queue's detail frame, which
                                // carries the reason form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) = sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review
                                    .stack
                                    .push(ReviewFrame::Detail(ReviewDetailState {
                                        item_id: s(&item, "id"),
                                        reject_open: true,
                                        reject_text: String::new(),
                                        deck: None,
                                        deck_loaded: false,
                                        canon_rows: None,
                                    }));
                            }
                        });
                    }
                });
            });
    }
}
