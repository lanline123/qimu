use super::*;

impl App {
    /// The export ledger face (line YQ): the restored
    /// 导出记录 tab, reading the canonical export ledger
    /// (schema 18) — every canonical export of this index
    /// that produced a file, recorded by the export seat.
    pub(super) fn canonical_exports_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(rows) = self.canonical_detail_rows(
            ui, &format!("/v1/module-indexes/{index_id}/exports"),
            "exports", "导出记录读取失败",
        ) else { return };
        let (pdf, pptx) = self.single_export_in_flight();
        let busy = self.export_batch.is_some() || pdf || pptx;
        let ready = !busy && self.canonical_index_has_pages(index_id);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("当前分支 · {}", self.index.canonical_branch));
            for (kind, label) in [("pptx", "导出 PPTX"), ("pdf", "导出 PDF")] {
                if btn_default_enabled(ui, ready, label).clicked() {
                    self.export_canon_seat(
                        kind, &None, &None, &None, &[], &Some(index_id.to_owned()), &None,
                    );
                }
            }
            if !ready {
                ui.label(if busy { "正在导出…" } else { "当前分支没有可导出的条目" });
            }
        });
        let filter_id = ui.id().with(("index-exports-filter", index_id));
        let mut filter = ui.data_mut(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
        if !rows.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("全部分支 · {} 条记录", rows.len()));
                ui.add(egui::TextEdit::singleline(&mut filter)
                    .desired_width(190.0).hint_text("搜索文件名、格式或分支"));
                if !filter.is_empty() && ui.small_button("清除").clicked() {
                    filter.clear();
                }
            });
            ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
        }
        let query = filter.trim().to_lowercase();
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("canonical-exports")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if rows.is_empty() {
                    index_notice(ui, "还没有导出记录", "将当前分支保存为 PPTX 或 PDF 后，这里会显示文件名、保存时间和大小。");
                    return;
                }
                let mut matched = false;
                for row in &rows {
                    if !s(row, "file_name").to_lowercase().contains(&query)
                        && !s(row, "kind").to_lowercase().contains(&query)
                        && !s(&row["snapshot"], "branch").to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    matched = true;
                    let created = row
                        .get("created_ms")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let kind = s(row, "kind").to_uppercase();
                    let bytes = row
                        .get("byte_count")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let size = if bytes >= 1_048_576 {
                        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
                    } else if bytes >= 1024 {
                        format!("{:.1} KB", bytes as f64 / 1024.0)
                    } else {
                        format!("{bytes} B")
                    };
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 12,
                            right: 12,
                            top: 10,
                            bottom: 10,
                        })
                        .corner_radius(6)
                        .fill(palette_color(PANEL_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(kind).strong());
                                let name = s(row, "file_name");
                                ui.label(&name);
                                if ui.small_button("复制文件名").clicked() {
                                    ui.ctx().copy_text(name);
                                }
                            });
                            ui.label(egui::RichText::new(format!("{} · {}", fmt_time(created), size))
                                .color(palette_color(TEXT_WEAK)));
                            let snapshot = &row["snapshot"];
                            if let Some(entries) = snapshot["entries"].as_array() {
                                let commit = s(snapshot, "commit_id");
                                let title = format!("版本快照 · {} · {} · {} 个条目",
                                    s(snapshot, "branch"), commit.chars().take(8).collect::<String>(),
                                    entries.len());
                                egui::CollapsingHeader::new(title)
                                    .id_salt(("export-snapshot", s(row, "id")))
                                    .show(ui, |ui| {
                                        for (position, entry) in entries.iter().enumerate() {
                                            let number = s(entry, "number");
                                            let version = s(entry, "version_id");
                                            let module = s(entry, "module_id");
                                            let name = if s(entry, "module_name").is_empty() {
                                                module.clone()
                                            } else {
                                                s(entry, "module_name")
                                            };
                                            ui.label(format!("{}. {} · {} · {} · {} 页",
                                                position + 1, name,
                                                if number.is_empty() { &version } else { &number },
                                                s(entry, "language"), i(entry, "page_count")))
                                                .on_hover_text(format!("模块 {module} · 版本 {version}"));
                                        }
                                        if !commit.is_empty() && btn_default(ui, "查看原提交").clicked() {
                                            actions.push(CanonicalAction::OpenHistoryList);
                                            actions.push(CanonicalAction::OpenHistory(commit.clone()));
                                        }
                                    });
                            } else {
                                empty_note(ui, "这条记录没有保存版本快照。");
                            }
                        });
                    ui.add_space(8.0);
                }
                if !matched {
                    empty_note(ui, "没有匹配的导出记录，请修改或清除搜索条件。");
                }
            });
    }
}
