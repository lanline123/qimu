//! 选页条：只余 #105 绑定选页（PickState::Bind）的上下文条。
//!
//! 索引发起的选页会话（选页 / 插入 / 更换模块 / 新建索引）
//! 随旧索引面于六阶段批次 2 整批删除（线 I-2）；绑定选页的
//! 会话本体在 content_drawer.rs，本文件只剩它在内容页上的条。

use super::*;

impl App {
    /// The context bar shown on the content page while a pick
    /// mode is active. Only the Bind session (the #105
    /// binding pick) still renders one: its confirm / cancel
    /// settle through the session's own pair in
    /// content_drawer.rs.
    pub(crate) fn pick_bar(&mut self, ui: &mut egui::Ui) {
        let Some(pick) = self.pick.clone() else {
            return;
        };
        // The Bind session's Esc inside a #31 frame (the
        // 2026-12-03 layering, completed on the 2026-12-04
        // report's sweep): the wall face consumes its own Esc
        // (content_wall), but inside a unit frame no face
        // consumed the key while the app-level back key stands
        // down for the whole session — Esc was dead in #31
        // too. The bar rides both mounts, so the arm keys on
        // the frame: on a unit frame the press steps the
        // session back one level (bind_pick_escape — deck
        // view, dive frame, then the session cancel), exactly
        // the back button's layering on this page; on the wall
        // the wall's own consumer keeps the key.
        if matches!(pick, PickState::Bind { .. })
            && matches!(self.content.stack.top(), ContentFrame::Unit(_))
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.bind_pick_escape();
            return;
        }
        let mut cancel = false;
        let mut bind_confirm = false;
        egui::Frame::NONE
            .fill(palette_color(CHIP_BLUE_BG))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let PickState::Bind {
                        light,
                        anchor,
                        selected,
                        blocks,
                        ..
                    } = &pick
                    {
                        // The unified bind session's bar
                        // (user ruling 2026-12-03): the
                        // anchor page it binds for, and the
                        // take so far — the page picks'
                        // effective set (the multi set when
                        // it holds anything, else the anchor
                        // alone) plus the whole blocks taken
                        // on the wall, one count.
                        let n = (if selected.is_empty() {
                            usize::from(anchor.is_some())
                        } else {
                            selected.len()
                        }) + blocks.len();
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("为第 {page} 页绑定 · 已选 {n} 项"),
                                &[
                                    ("page", (light.slot + 1).to_string().as_str()),
                                    ("n", n.to_string().as_str()),
                                ],
                            ))
                            .strong()
                            .size(13.0),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button("取消").clicked() {
                                    cancel = true;
                                }
                                if ui
                                    .add_enabled(
                                        n > 0,
                                        egui::Button::new(
                                            egui::RichText::new(tr("确认绑定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    bind_confirm = true;
                                }
                            },
                        );
                    }
                });
            });
        ui.add_space(10.0);
        // The Bind pick settles through its own pair: both
        // exits return to the stashed #105 light, confirm
        // after writing the bindings (content_drawer.rs).
        if cancel {
            self.cancel_bind_pick();
        } else if bind_confirm {
            self.confirm_bind_pick();
        }
    }
}
