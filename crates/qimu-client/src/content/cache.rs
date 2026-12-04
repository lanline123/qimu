use super::*;

// 内容缓存面：content_cache_body。

impl App {
    /// Content page · local cache management (prototype #6b
    /// wallCacheView): the same on-device cache the showroom 我的
    /// zone lists as cards, here as management rows — stats hero,
    /// capacity bar, and per-entry 打开 / 常驻 / 移除 actions on
    /// the existing cache machinery (open_cache / remove_cache /
    /// the persisted cache index). Pinning persists a flag on the
    /// entry; the client cache has no eviction pass yet, so today
    /// the flag is state (shown in the stats and the row badge),
    /// not yet a behavior difference.
    pub(crate) fn content_cache_body(&mut self, ui: &mut egui::Ui) {
        body_frame().show(ui, |ui| {
            ui.label(
                egui::RichText::new(tr("本地缓存"))
                    .strong()
                    .size(16.0)
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            let entries = self.cache_entries.clone();
            let used_bytes: i64 = entries.iter().map(|e| i(e, "bytes")).sum();
            let cap_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            let pinned = entries
                .iter()
                .filter(|e| e.get("pinned").and_then(|v| v.as_bool()) == Some(true))
                .count();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("已缓存条目 · {}", entries.len()))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!(
                        "总占用 {:.1} MB / 上限 {} MB",
                        used_bytes as f64 / 1_048_576.0,
                        cap_mb
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!("常驻条数 · {}", pinned))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
            ui.add_space(10.0);
            let pct = if cap_mb > 0 {
                (used_bytes as f64 / (cap_mb as f64 * 1024.0 * 1024.0)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let bar_w = ui.available_width().min(560.0);
            let (track, _) = ui.allocate_exact_size(egui::vec2(bar_w, 6.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(track, 3.0, palette_color(HOVER_BG));
            if pct > 0.0 {
                let fill_rect =
                    egui::Rect::from_min_size(track.min, egui::vec2(track.width() * pct, 6.0));
                ui.painter().rect_filled(fill_rect, 3.0, ACCENT);
            }
            ui.label(
                egui::RichText::new(format!(
                    "本地已用 {:.1} MB / 上限 {} MB",
                    used_bytes as f64 / 1_048_576.0,
                    cap_mb
                ))
                .size(11.5)
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(14.0);
            if entries.is_empty() {
                return;
            }
            // 0 open · 1 toggle pin · 2 remove — applied after the
            // render pass, like the review queue's action locals.
            let mut act: Option<(String, u8)> = None;
            egui::ScrollArea::vertical()
                .id_salt("content_cache")
                // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for e in &entries {
                        let key = s(e, "key");
                        let is_pinned = e.get("pinned").and_then(|v| v.as_bool()) == Some(true);
                        egui::Frame::NONE
                            .fill(palette_color(PANEL_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(s(e, "title"))
                                                .size(13.0)
                                                .strong()
                                                .color(palette_color(TEXT_MAIN)),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} 页 · {:.1} MB · 缓存于 {}{}",
                                                i(e, "page_count"),
                                                i(e, "bytes") as f64 / 1_048_576.0,
                                                fmt_time(i(e, "cached_ms")),
                                                match e
                                                    .get("blocks")
                                                    .and_then(|b| b.as_array())
                                                {
                                                    Some(b) if !b.is_empty() => {
                                                        format!(" · {} 个模块", b.len())
                                                    }
                                                    _ => String::new(),
                                                }
                                            ))
                                            .size(11.5)
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if btn_default(ui, tr("移除缓存")).clicked() {
                                                act = Some((key.clone(), 2));
                                            }
                                            if btn_default(
                                                ui,
                                                if is_pinned {
                                                    tr("取消常驻")
                                                } else {
                                                    tr("设为常驻")
                                                },
                                            )
                                            .clicked()
                                            {
                                                act = Some((key.clone(), 1));
                                            }
                                            if btn_default(ui, tr("打开")).clicked() {
                                                act = Some((key.clone(), 0));
                                            }
                                        },
                                    );
                                });
                                ui.add_space(6.0);
                                if is_pinned {
                                    chip(
                                        ui,
                                        tr("已缓存 · 常驻本地"),
                                        palette_color(ACCENT_DEEP),
                                        CHIP_BLUE_BG,
                                    );
                                } else {
                                    chip(
                                        ui,
                                        tr("已缓存"),
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                }
                            });
                        ui.add_space(8.0);
                    }
                });
            if let Some((key, what)) = act {
                match what {
                    0 => self.open_cache(&key),
                    2 => self.remove_cache(&key),
                    _ => {
                        if let Some(e) = self.cache_entries.iter_mut().find(|e| s(e, "key") == key)
                        {
                            let now = e.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
                            e["pinned"] = json!(!now);
                        }
                        save_cache_index(&self.cache_entries);
                    }
                }
            }
        });
    }

}
