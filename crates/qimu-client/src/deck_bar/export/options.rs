use super::*;

impl PptxExportTarget {
    fn display_name(&self) -> String {
        match self {
            Self::Showroom(item) => s(item, "title"),
            Self::Canonical { stem, .. } | Self::RemoteVersion { stem, .. } => stem.clone(),
            Self::RemoteIndex { title, .. } => title.clone(),
            Self::WallBatch(items) => craft_i18n::fmt(
                tr("批量导出 · {n} 份演示文稿"),
                &[("n", &items.len().to_string())],
            ),
        }
    }
}

impl PptxExportDialog {
    pub(super) fn options_ui(&mut self, ui: &mut egui::Ui) {
        use ExportImageQuality::*;
        let name = self.target.display_name();
        if !name.trim().is_empty() {
            ui.add(egui::Label::new(title_note_text(&name)).truncate())
                .on_hover_text(name);
            ui.add_space(10.0);
        }
        ui.spacing_mut().item_spacing.y = 7.0;
        crate::modal_kit::section_label(ui, tr("图片品质"));
        choices(
            ui,
            &mut self.quality,
            &[
                (Original, tr("原始品质"), tr("保持现有画质")),
                (Ppi220, tr("高清"), tr("220 PPI · 打印")),
                (Ppi150, tr("标准"), tr("150 PPI · 分享")),
            ],
        );
        ui.small(if self.quality == Original {
            tr("直接使用当前图片，已压缩的图片不会恢复原图。")
        } else {
            tr("仅按需压缩 JPEG，保留 PNG、裁剪图和组合内图片。")
        }).on_hover_text(tr("优先复用合格的压缩副本，否则按需生成；无法安全压缩的图片保持不变，完成后会报告保留张数与原因。"));
        ui.add_space(6.0);
        crate::modal_kit::section_label(ui, tr("模板版式"));
        choices(
            ui,
            &mut self.keep_layouts,
            &[
                (false, tr("精简版式"), tr("仅保留用到的版式")),
                (true, tr("保留完整模板"), tr("保留所用母版的全部版式")),
            ],
        );
        ui.add_space(8.0);
    }
}

fn choices<T: Copy + Eq>(ui: &mut egui::Ui, current: &mut T, items: &[(T, &str, &str)]) {
    let mut next = *current;
    let mut draw = |ui: &mut egui::Ui, &(value, title, detail): &(T, &str, &str)| {
        if option_card(ui, title, detail, value == *current) {
            next = value;
        }
    };
    let min_width = items
        .iter()
        .map(|&(_, title, detail)| {
            let measure = |text: &str, size| {
                ui.painter()
                    .layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), ACCENT)
                    .size()
                    .x
            };
            (measure(title, 14.0) + 48.0).max(measure(detail, 12.0) + 28.0)
        })
        .fold(0.0, f32::max);
    let gaps = ui.spacing().item_spacing.x * (items.len() - 1) as f32;
    if ui.available_width() < min_width * items.len() as f32 + gaps {
        for item in items {
            draw(ui, item);
        }
    } else {
        ui.columns(items.len(), |cols| {
            for (col, item) in cols.iter_mut().zip(items) {
                draw(col, item);
            }
        });
    }
    if *current != next {
        *current = next;
        ui.ctx().request_repaint();
    }
}

fn option_card(ui: &mut egui::Ui, title: &str, detail: &str, selected: bool) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 66.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::RadioButton,
            ui.is_enabled(),
            selected,
            format!("{title} {detail}"),
        )
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hot = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.11);
    let active = ui
        .ctx()
        .animate_bool_with_time(response.id.with("selected"), selected, 0.16);
    let painter = ui.painter_at(rect);
    let fill = palette_color(FIELD_BG)
        .lerp_to_gamma(palette_color(HOVER_BG), hot)
        .lerp_to_gamma(palette_color(SEL_BG), active);
    let border = palette_color(FIELD_BORDER).lerp_to_gamma(ACCENT, active.max(hot * 0.55));
    painter.rect_filled(rect, 10, fill);
    painter.rect_stroke(
        rect,
        10,
        egui::Stroke::new(1.0 + active * 0.5, border),
        egui::StrokeKind::Inside,
    );
    let center = rect.right_top() + egui::vec2(-19.0, 21.0);
    painter.circle_stroke(
        center,
        6.5,
        egui::Stroke::new(1.4, palette_color(TEXT_WEAK).lerp_to_gamma(ACCENT, active)),
    );
    painter.circle_filled(center, 4.0 * active, ACCENT);
    for (label, y, size, color) in [
        (title, 21.0, 14.0, TEXT_MAIN),
        (detail, 45.0, 12.0, TEXT_WEAK),
    ] {
        painter.text(
            rect.left_top() + egui::vec2(13.0, y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(size),
            palette_color(color),
        );
    }
    paint_focus_ring(ui, &response, 10.0);
    response.clicked()
}

fn savings(original: u64, estimated: u64) -> Option<u64> {
    if estimated >= original {
        return None;
    }
    let percent = (u128::from(original - estimated) * 100 / u128::from(original)) as u64;
    (percent > 0).then_some(percent)
}

impl PptxEstimateUi {
    // One action per state: calculate, stop, or retry.
    pub(super) fn ui(&self, ui: &mut egui::Ui) -> bool {
        let ready = matches!(self.result, Some(Ok(_)));
        let progress =
            ui.ctx()
                .animate_bool_with_time(ui.scope_id().with("size-ready"), ready, 0.2);
        let mut clicked = false;
        egui::Frame::new()
            .fill(palette_color(FIELD_BG).lerp_to_gamma(palette_color(ACCENT_SOFT), progress))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(13, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(28.0);
                    if self.pending.is_some() {
                        ui.add(egui::Spinner::new().size(16.0));
                        ui.label(tr("正在计算大小…"));
                    } else if let Some(Ok(result)) = &self.result {
                        ui.label(tr("预计大小"));
                        ui.label(
                            egui::RichText::new(crate::migration::mig_fmt_bytes(
                                result.estimated_bytes,
                            ))
                            .strong()
                            .size(16.0),
                        );
                        if let Some(n) = savings(result.original_bytes, result.estimated_bytes) {
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("节省 {n}%"),
                                    &[("n", &n.to_string())],
                                ))
                                .color(palette_color(ACCENT_DEEP)),
                            );
                        }
                    } else if self.result.is_some() {
                        ui.label(tr("未能估算导出大小"));
                    } else {
                        ui.label(tr("文件大小"));
                    }
                    if !ready {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let action = if self.pending.is_some() {
                                tr("停止预估")
                            } else if self.result.is_some() {
                                tr("重试")
                            } else {
                                tr("预估导出大小")
                            };
                            clicked = btn_default(ui, action).clicked();
                        });
                    }
                });
                match &self.result {
                    Some(Ok(result)) => {
                        if result.original_bytes != result.estimated_bytes {
                            ui.small(craft_i18n::fmt(
                                tr("原始品质约 {size}"),
                                &[(
                                    "size",
                                    &crate::migration::mig_fmt_bytes(result.original_bytes),
                                )],
                            ));
                        }
                        if result.image_quality_degraded > 0 {
                            ui.small(craft_i18n::fmt(
                                tr("其中 {n} 张图片此前已压缩，导出时沿用现有画质，未放大。"),
                                &[("n", &result.image_quality_degraded.to_string())],
                            ));
                        }
                        if result.safety_kept_reasons.iter().any(|(_, n)| *n > 0) {
                            ui.small(safety_kept_notice(&result.safety_kept_reasons));
                        }
                    }
                    Some(Err(error)) => {
                        ui.small(humanize_estimate_error(error));
                    }
                    None => {}
                }
            });
        clicked
    }
}

#[test]
fn savings_only_reports_whole_percent_reductions() {
    assert_eq!(savings(0, 0), None);
    assert_eq!(savings(10, 11), None);
    assert_eq!(savings(1000, 999), None);
    assert_eq!(savings(6000, 3000), Some(50));
    assert_eq!(savings(u64::MAX, 1), Some(99));
}
