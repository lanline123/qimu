//! 索引插入排序：条目插入序的确认面（自 index.rs 纯搬移）。

use super::*;

impl App {
    pub(super) fn insert_order_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut state: InsertOrderState,
    ) -> Option<Overlay> {
        let mut open = true;
        let mut confirmed = false;
        let mut close = false;
        let width = (screen.width() - 64.0).clamp(560.0, 1120.0);
        egui::Window::new("调整顺序")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width - 112.0);
                        ui.label(
                            egui::RichText::new("调整顺序")
                                .strong()
                                .size(19.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{} 项", state.cards.len()))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                        );
                        if dlg_close_x(ui) {
                            close = true;
                        }
                    });
                });
                ui.add_space(12.0);

                let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
                egui::ScrollArea::vertical()
                    .id_salt("insert-order-cards")
                    .max_height((screen.height() - 190.0).max(220.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if state.cards.is_empty() {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    egui::RichText::new("还没有卡片，可返回选择内容块。")
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            });
                            return;
                        }

                        let gap = 14.0;
                        let min_card_w = 210.0;
                        let cols = ((ui.available_width() + gap) / (min_card_w + gap))
                            .floor()
                            .clamp(1.0, 5.0) as usize;
                        let card_w = ((ui.available_width() - gap * (cols - 1) as f32)
                            / cols as f32)
                            .max(120.0);
                        let mut pos = 0;
                        for row in state.cards.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                for (col, card) in row.iter().enumerate() {
                                    let card_pos = pos;
                                    pos += 1;
                                    let item = self.units.iter().find(|item| {
                                        s(
                                            &item.get("unit").cloned().unwrap_or(json!({})),
                                            "id",
                                        ) == card.pick.unit_id
                                    });
                                    let unit = item
                                        .map(|item| item.get("unit").cloned().unwrap_or(json!({})))
                                        .unwrap_or(json!({}));
                                    let title = s(&unit, "name");
                                    let title = if title.is_empty() {
                                        card.pick.unit_id.clone()
                                    } else {
                                        title
                                    };
                                    let maintainer = s(&unit, "maintainer");
                                    let latest = item
                                        .and_then(|item| item.get("renditions"))
                                        .and_then(|r| r.as_array())
                                        .and_then(|arr| {
                                            arr.iter().find(|r| {
                                                s(
                                                    &r.get("rendition")
                                                        .cloned()
                                                        .unwrap_or(json!({})),
                                                    "id",
                                                ) == card.pick.rendition_id
                                            })
                                        })
                                        .and_then(|r| r.get("latest"))
                                        .cloned()
                                        .unwrap_or(json!({}));
                                    let variant = self.card_mine(&maintainer);
                                    let outer = self.std_card(
                                        ui,
                                        StdCard {
                                            width: card_w,
                                            min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                            title: &title,
                                            cover: &card.pick.version_id,
                                            cover_page: 0,
                                            selected: true,
                                            scope: None,
                                            variant,
                                        },
                                        |_, ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                if latest.is_object() {
                                                    chip(
                                                        ui,
                                                        &format!("v{}", s(&latest, "semver")),
                                                        palette_color(ACCENT_DEEP),
                                                        CHIP_BLUE_BG,
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(craft_i18n::fmt(
                                                            tr("{n} 页"),
                                                            &[(
                                                                "n",
                                                                i(&latest, "page_count")
                                                                    .to_string()
                                                                    .as_str(),
                                                            )],
                                                        ))
                                                        .small()
                                                        .color(palette_color(TEXT_WEAK)),
                                                    );
                                                } else {
                                                    ui.label(
                                                        egui::RichText::new(tr("暂无版本"))
                                                            .small()
                                                            .color(palette_color(TEXT_WEAK)),
                                                    );
                                                }
                                            });
                                            ui.horizontal(|ui| {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        chip(
                                                            ui,
                                                            &craft_i18n::fmt(
                                                                tr("第 {n} 项"),
                                                                &[(
                                                                    "n",
                                                                    (card_pos + 1)
                                                                        .to_string()
                                                                        .as_str(),
                                                                )],
                                                            ),
                                                            palette_color(CHIP_GREEN_FG),
                                                            CHIP_GREEN_BG,
                                                        );
                                                    },
                                                );
                                            });
                                        },
                                    );
                                    let rect = outer.response.rect;
                                    card_rects.push((card_pos, rect));
                                    if state.drag == Some(card.id) {
                                        ui.painter().rect_filled(
                                            rect,
                                            6.0,
                                            palette_color(APP_BG).gamma_multiply(0.55),
                                        );
                                    }
                                    if col + 1 < row.len() {
                                        ui.add_space(gap);
                                    }
                                }
                            });
                            ui.add_space(gap);
                        }

                        let now = ui.input(|i| i.time);
                        let primary_down = ui.input(|i| i.pointer.primary_down());
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            state.drag = None;
                            state.press = None;
                        }
                        if let Some(dragged) = state.drag {
                            if primary_down {
                                if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                                    state.drop = card_rects
                                        .iter()
                                        .map(|(pos, rect)| {
                                            (
                                                rect.center().distance_sq(pointer),
                                                *pos + usize::from(pointer.x > rect.center().x),
                                            )
                                        })
                                        .min_by(|a, b| a.0.total_cmp(&b.0))
                                        .map(|(_, target)| target)
                                        .unwrap_or(state.cards.len());
                                }
                                let seam = if state.drop < card_rects.len() {
                                    Some((card_rects[state.drop].1.left() - gap * 0.5, card_rects[state.drop].1))
                                } else {
                                    card_rects.last().map(|(_, rect)| (rect.right() + gap * 0.5, *rect))
                                };
                                if let Some((x, rect)) = seam {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(x, rect.top() + 3.0),
                                            egui::pos2(x, rect.bottom() - 3.0),
                                        ],
                                        egui::Stroke::new(2.0, palette_color(ACCENT)),
                                    );
                                }
                                if let Some(press) = &state.press {
                                    if let Some(pointer) = ui.input(|i| {
                                        i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                                    }) {
                                        let clip = ui.clip_rect();
                                        let mut top_left = pointer - press.grab;
                                        top_left.x = top_left.x.clamp(
                                            clip.left(),
                                            (clip.right() - press.size.x).max(clip.left()),
                                        );
                                        top_left.y = top_left.y.clamp(
                                            clip.top(),
                                            (clip.bottom() - press.size.y).max(clip.top()),
                                        );
                                        let ghost =
                                            egui::Rect::from_min_size(top_left, press.size);
                                        paint_drag_ghost(ui, ghost, &press.title, 1);
                                    }
                                }
                            } else {
                                state.move_card(dragged, state.drop);
                                state.drag = None;
                                state.press = None;
                            }
                        } else {
                            let mut cancel = false;
                            let mut arm = None;
                            if let Some(press) = &mut state.press {
                                match press.gate.update(ui.ctx()) {
                                    LongPressStep::Keep => {}
                                    LongPressStep::Cancel => cancel = true,
                                    LongPressStep::Arm => arm = Some((press.id, press.pos)),
                                }
                            }
                            if cancel {
                                state.press = None;
                            }
                            if let Some((id, drop)) = arm {
                                state.drop = drop;
                                state.drag = Some(id);
                            }
                            if state.press.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                                if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                                    if let Some((pos, rect)) = card_rects
                                        .iter()
                                        .find(|(_, rect)| rect.contains(origin))
                                        .copied()
                                    {
                                        let card = &state.cards[pos];
                                        let item = self.units.iter().find(|item| {
                                            s(
                                                &item.get("unit").cloned().unwrap_or(json!({})),
                                                "id",
                                            ) == card.pick.unit_id
                                        });
                                        let unit = item
                                            .map(|item| item.get("unit").cloned().unwrap_or(json!({})))
                                            .unwrap_or(json!({}));
                                        let title = s(&unit, "name");
                                        let title = if title.is_empty() {
                                            card.pick.unit_id.clone()
                                        } else {
                                            title
                                        };
                                        state.press = Some(InsertOrderPress {
                                            id: card.id,
                                            pos,
                                            title,
                                            gate: LongPressGate::start(now, origin),
                                            grab: origin - rect.min,
                                            size: rect.size(),
                                        });
                                    }
                                }
                            }
                        }
                    });
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("确定")
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(6)
                            .min_size(egui::vec2(76.0, 30.0)),
                        )
                        .clicked()
                    {
                        confirmed = true;
                    }
                    if btn_weak(ui, "取消").clicked() {
                        close = true;
                    }
                });
            });
        if confirmed {
            if let Some(PickState::Insert { selected, .. }) = &mut self.pick {
                *selected = state.picks();
            }
            None
        } else if open && !close {
            Some(Overlay::InsertOrder(state))
        } else {
            None
        }
    }

}
