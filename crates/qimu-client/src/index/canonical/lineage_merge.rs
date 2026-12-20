//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// The selected index's stored + resolved head entries,
    /// refetched for action application.
    /// The submissions face (line YQ): this index's records
    /// in the NEW submission system — the restored 提交图
    /// tab, rebuilt on canonical data per the user's
    /// 2026-12-07 14:05 correction (old-engine retirement
    /// means reworking capabilities onto the new engine,
    /// never deleting them). The records live on the org
    /// server (the submission ledger is server-side), so
    /// the face reads MY submissions and keeps the ones
    /// whose source_index_id is this index; unconnected, it
    /// says so instead of inventing rows.
    pub(super) fn canonical_submissions_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let key = ui.id().with(("commit-graph-ledger", index_id));
        let mut ledger = ui.data_mut(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut ledger, false, "分支与提交");
            ui.selectable_value(&mut ledger, true, "我的组织发布");
        });
        ui.data_mut(|d| d.insert_temp(key, ledger));
        ui.separator();
        if !ledger {
            self.canonical_commit_graph(ui, index_id, actions);
            return;
        }
        // The create entry (line T7): this face read the
        // ledger only; creating starts here too — the
        // picker chooses the index or presentation, the
        // standing dialog takes the rest. The toolbar
        // seat remains for a face selection.
        if ui.button("发布到组织").clicked() {
            self.canonical_open_submission_pick();
        }
        ui.add_space(6.0);
        // Cache key carries a token hash, never the token
        // itself (audit B12).
        let token_hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.token.hash(&mut hasher);
            hasher.finish()
        };
        let key = egui::Id::new((&self.server, token_hash, self.active, index_id, self.org_online()));
        let refresh = btn_default(ui, "刷新发布记录").clicked();
        // Failures expire in 3 s, successes stand 30 s (B12):
        // a transient disconnect must not pin the error face.
        if refresh || !self.index.submission_ledger.as_ref().is_some_and(|(scope, when, result)| {
            *scope == key && canonical_cache_fresh(result.is_ok(), when.elapsed().as_secs(), 30)
        }) {
            let result = self.call("GET", "/v1/submissions?mine=1", None);
            self.index.submission_ledger = Some((key, std::time::Instant::now(), result));
        }
        let Some((_, _, mine)) = &self.index.submission_ledger else { return };
        let items = mine.as_ref().ok()
            .and_then(|v| v["items"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let rows: Vec<&Value> = items
            .iter()
            .filter(|item| {
                item.get("source_index_id").and_then(Value::as_str) == Some(index_id)
            })
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("canonical-submissions")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if mine.is_err() {
                    empty_note(
                        ui,
                        "发布记录保存在组织服务器上，登录并连接服务器后在这里查看。",
                    );
                    return;
                }
                if rows.is_empty() {
                    empty_note(ui, "这个索引还没有发布记录。点「发布到组织」或顶部工具栏的发布图标提交审核后，记录会留在这里。");
                    return;
                }
                for item in &rows {
                    let state = s(item, "state");
                    let state_label = match state.as_str() {
                        "pending_dept" => "待部门审核",
                        "pending_admin" => "待管理员审核",
                        "pending" => "待审核",
                        "landed" => match s(item, "publication_state").as_str() {
                            "live" => "已审核 · 已上架",
                            "removed" => "已审核 · 已下架",
                            "offline" => "已审核 · 未上架",
                            _ => "已落地",
                        },
                        "rejected" => "已驳回",
                        "expired" => "已过期",
                        _ => "未知状态",
                    };
                    let created = item
                        .get("created_ms")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let mut meta = fmt_time(created);
                    let scope = s(item, "scope");
                    if !scope.is_empty() {
                        meta.push_str(&format!(" · 范围 {scope}"));
                    }
                    let pages = item
                        .get("page_count")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    if pages > 0 {
                        meta.push_str(&format!(" · {pages} 页"));
                    }
                    let reviewed_by = s(item, "reviewed_by");
                    if !reviewed_by.is_empty() {
                        meta.push_str(&format!(" · 审核 {reviewed_by}"));
                    }
                    let review_note = s(item, "review_note");
                    // C27 提交图行（原型 .cg-row，线 YZ2）：左轨
                    // 52（竖线＋12px 圆点）、正文题 14px、meta
                    // 12.5px muted、radius 10。已落地走主线
                    // （accent）；未落地的走支线（amber 线＋amber
                    // 点）。选中态（accent 边＋soft 底）是行形态
                    // 的一部分，但本面无选中交互（口径不改），行
                    // 常为未选中态。
                    let branch = state != "landed";
                    let title = s(item, "title");
                    let row_resp = egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 10,
                            top: 9,
                            bottom: 9,
                        })
                        .corner_radius(6)
                        .fill(egui::Color32::TRANSPARENT)
                        .stroke(egui::Stroke::new(1.0, egui::Color32::TRANSPARENT))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_top(|ui| {
                                // Rail reserve (52 wide); the rail
                                // itself is painted into the row rect
                                // after layout, below.
                                ui.allocate_space(egui::vec2(52.0, 0.0));
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(title).strong().size(14.0));
                                        ui.label(
                                            egui::RichText::new(state_label)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                    ui.label(
                                        egui::RichText::new(meta)
                                            .size(12.5)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                    if !review_note.is_empty() {
                                        ui.label(
                                            egui::RichText::new(format!("审核意见：{review_note}"))
                                                .size(12.5)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                });
                            });
                        })
                        .response;
                    // The rail: the main line always runs (accent,
                    // .5); a branch row adds the amber line and
                    // wears the amber dot. Lines span the cell (the
                    // row's content box); the dot sits 12px below
                    // the cell top, ringed in panel color.
                    let rect = row_resp.rect;
                    let painter = ui.painter();
                    let cell_left = rect.left() + 10.0;
                    let rail_top = rect.top() + 9.0;
                    let rail_bottom = rect.bottom() - 9.0;
                    let accent = palette_color(ACCENT);
                    painter.line_segment(
                        [
                            egui::pos2(cell_left + 14.0, rail_top),
                            egui::pos2(cell_left + 14.0, rail_bottom),
                        ],
                        egui::Stroke::new(2.0, accent.gamma_multiply(0.5)),
                    );
                    let (dot_x, dot_color) = if branch {
                        let amber = palette_color(CHIP_ORANGE_FG);
                        painter.line_segment(
                            [
                                egui::pos2(cell_left + 38.0, rail_top),
                                egui::pos2(cell_left + 38.0, rail_bottom),
                            ],
                            egui::Stroke::new(2.0, amber.gamma_multiply(0.45)),
                        );
                        (cell_left + 38.0, amber)
                    } else {
                        (cell_left + 14.0, accent)
                    };
                    let dot_center = egui::pos2(dot_x, rail_top + 12.0 + 6.0);
                    painter.circle_filled(dot_center, 6.0, dot_color);
                    painter.circle_stroke(
                        dot_center,
                        5.0,
                        egui::Stroke::new(2.0, palette_color(PANEL_BG)),
                    );
                }
            });
    }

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

    /// The lineage face (line YQ): the restored 派生关系
    /// tab, reading the canonical lineage ledger
    /// (schema 18) — where this index came from and what
    /// was derived from it, between canonical indexes.
    pub(super) fn canonical_lineage_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let lineage = match self.call_work(
            "GET", &format!("/v1/module-indexes/{index_id}/lineage"), None,
        ) {
            Ok(v) if v["lineage"].is_object() => v["lineage"].clone(),
            Ok(_) => {
                index_notice(ui, "派生关系读取失败", "未收到完整的派生数据，请稍后重试。");
                return;
            }
            Err(e) => {
                index_notice(ui, "派生关系读取失败", &e);
                return;
            }
        };
        let source = lineage.get("source").cloned().unwrap_or(Value::Null);
        let derived = lineage
            .get("derived")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            if btn_default(ui, "以主分支为模板新建索引").clicked() {
                match self.call_work("GET", &format!("/v1/module-indexes/{index_id}"), None) {
                    Ok(data) if s(&data["index"], "id") == index_id => {
                        self.canonical_open_template_session(&data["index"]);
                    }
                    _ => self.msg = "无法读取来源索引，请重新打开后再试。".to_owned(),
                }
            }
            if btn_default(ui, "将主分支固定到本机演示").clicked() {
                self.fix_index_local_presentation(index_id);
            }
        });
        ui.add_space(6.0);
        let graph = self.canonical_commit_graph_cached(ui, index_id, false);
        egui::ScrollArea::vertical()
            .id_salt(("canonical-lineage", index_id))
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                match graph.as_ref() {
                    Ok(data) => index_branch_tree(
                        ui, index_id, &self.index.canonical_branch, data, actions,
                    ),
                    Err(e) => empty_note(ui, &format!("分支图读取失败：{e}")),
                }
                if source.is_null() && derived.is_empty() {
                    index_notice(ui, "还没有从此索引派生的其他索引", "通过模板创建新索引，或将主分支固定到本机演示后，可以在这里查看并打开派生索引。");
                    return;
                }
                // C28 仓库关系图（原型 .repo-graph，线 YZ2）：
                // panel 底、line 边、radius 6、padding 14；主线
                // 点 14px＋76px accent 连线（当前节点 amber）；
                // 分支行 panel2 底 radius 8。数据仍走 lineage
                // 台账，只改呈现形态；来源节点的点击与派生行
                // 的「打开」与旧面同一动作。
                let current_name = self
                    .index
                    .canonical_index_names
                    .get(index_id)
                    .cloned()
                    .unwrap_or_default();
                let graph_title = if current_name.is_empty() {
                    "仓库".to_string()
                } else {
                    format!("仓库 · {current_name}")
                };
                let accent = palette_color(ACCENT);
                let amber = palette_color(CHIP_ORANGE_FG);
                let panel = palette_color(PANEL_BG);
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(14))
                    .corner_radius(6)
                    .fill(panel)
                    .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(egui::RichText::new(graph_title).strong().size(15.0));
                        ui.add_space(10.0);
                        // Mainline: [source] — link — [current].
                        // The current node wears the amber dot.
                        let mut link_rects: Vec<egui::Rect> = Vec::new();
                        let mut source_node_rect: Option<egui::Rect> = None;
                        ui.horizontal_top(|ui| {
                            if !source.is_null() {
                                source_node_rect = Some(paint_repo_node(
                                    ui,
                                    &s(&source, "name"),
                                    accent,
                                    panel,
                                ));
                                link_rects.push(ui.allocate_space(egui::vec2(76.0, 14.0)).1);
                            }
                            let cur_tag = if current_name.is_empty() {
                                "当前索引".to_string()
                            } else {
                                current_name.clone()
                            };
                            paint_repo_node(ui, &cur_tag, amber, panel);
                        });
                        for link in &link_rects {
                            ui.painter().line_segment(
                                [link.left_center(), link.right_center()],
                                egui::Stroke::new(2.0, accent.gamma_multiply(0.55)),
                            );
                        }
                        // The source node opens the source index
                        // (the old face's 「打开来源索引」 button,
                        // now on the node — the prototype's own
                        // graph interaction). The node is an
                        // explicit affordance too (line ZI): hand
                        // cursor + hover tip on the node, and the
                        // button itself is restored on the meta
                        // row below. The node shares the button's
                        // gate (line ZI2): a source no longer in
                        // the library is not clickable — no hand
                        // cursor, no hover tip, no landing.
                        let src_exists = source
                            .get("exists")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if !source.is_null() && !src_exists {
                            empty_note(ui, "来源索引已不可用，仅保留派生时的名称。");
                        }
                        if let Some(node_rect) = source_node_rect {
                            let src_id = s(&source, "index_id");
                            if src_exists {
                                let resp = ui.interact(
                                    node_rect,
                                    ui.id().with(("lineage-source-node", src_id.clone())),
                                    egui::Sense::click(),
                                );
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if resp.on_hover_text("打开来源索引").clicked() {
                                    actions.push(CanonicalAction::SelectIndex(src_id));
                                }
                            }
                        }
                        if !source.is_null() {
                            let kind_label = match s(&source, "kind").as_str() {
                                "frozen" => "固定到演示（本地固定）",
                                "template" => "从模板创建",
                                _ => "派生",
                            };
                            let created = source
                                .get("created_ms")
                                .and_then(Value::as_i64)
                                .unwrap_or_default();
                            // `src_exists` is hoisted above the node
                            // block (line ZI2) so the node click and
                            // the explicit button share one gate.
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "来源：{} · {}",
                                        kind_label,
                                        fmt_time(created)
                                    ))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        // The old face's explicit
                                        // seat, restored (line ZI):
                                        // same `btn_default` caliber
                                        // as the derived rows' 「打开」,
                                        // gated on the source still
                                        // existing — the same gate the
                                        // YQ original used.
                                        if src_exists
                                            && btn_default(ui, "打开来源索引").clicked()
                                        {
                                            actions.push(CanonicalAction::SelectIndex(s(
                                                &source, "index_id",
                                            )));
                                        }
                                    },
                                );
                            });
                        }
                        if !derived.is_empty() {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("派生出").strong().size(13.5));
                            ui.add_space(4.0);
                            // Tree column: 20px margin, 2px rail,
                            // rows offset 14px from the rail.
                            let tree_rect = ui
                                .horizontal_top(|ui| {
                                    ui.allocate_space(egui::vec2(20.0, 0.0));
                                    ui.vertical(|ui| {
                                        for (i, child) in derived.iter().enumerate() {
                                            if i > 0 {
                                                ui.add_space(10.0);
                                            }
                                            let kind_label = match s(child, "kind").as_str() {
                                                "frozen" => "固定到演示（本地固定）",
                                                "template" => "从模板创建",
                                                _ => "派生",
                                            };
                                            let created = child
                                                .get("created_ms")
                                                .and_then(Value::as_i64)
                                                .unwrap_or_default();
                                            ui.horizontal_top(|ui| {
                                                ui.allocate_space(egui::vec2(14.0, 0.0));
                                                egui::Frame::new()
                                                    .inner_margin(egui::Margin {
                                                        left: 12,
                                                        right: 12,
                                                        top: 8,
                                                        bottom: 8,
                                                    })
                                                    .corner_radius(6)
                                                    .fill(palette_color(HOVER_BG))
                                                    .stroke(egui::Stroke::new(
                                                        1.0,
                                                        palette_color(LINE_34),
                                                    ))
                                                    .show(ui, |ui| {
                                                        ui.set_min_width(ui.available_width());
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                egui::RichText::new(s(
                                                                    child, "name",
                                                                ))
                                                                .strong()
                                                                .size(13.0),
                                                            );
                                                            ui.label(
                                                                egui::RichText::new(format!(
                                                                    "{} · {}",
                                                                    kind_label,
                                                                    fmt_time(created)
                                                                ))
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                            );
                                                            ui.with_layout(
                                                                egui::Layout::right_to_left(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    let exists = child
                                                                        .get("exists")
                                                                        .and_then(Value::as_bool)
                                                                        .unwrap_or(false);
                                                                    if exists
                                                                        && btn_default(ui, "打开")
                                                                            .clicked()
                                                                    {
                                                                        actions.push(
                                                                            CanonicalAction::SelectIndex(
                                                                                s(child, "index_id"),
                                                                            ),
                                                                        );
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    });
                                            });
                                        }
                                    })
                                    .response
                                    .rect
                                })
                                .inner;
                            // The tree rail (2px line) at the
                            // column's left edge.
                            ui.painter().line_segment(
                                [
                                    egui::pos2(tree_rect.left() + 1.0, tree_rect.top()),
                                    egui::pos2(tree_rect.left() + 1.0, tree_rect.bottom()),
                                ],
                                egui::Stroke::new(2.0, palette_color(LINE_34)),
                            );
                        }
                    });
            });
    }

    /// One merge view's display line (line YU): module
    /// name, the entry's strategy and pinned number, and
    /// its language — the facts a ruling is made from. A
    /// null view (the side does not hold the entry) reads
    /// as deleted.
    fn canonical_merge_view_line(
        &mut self,
        view: &Value,
        module_names: &std::collections::HashMap<String, String>,
    ) -> String {
        if view.is_null() {
            return "（已删除）".to_string();
        }
        let module_id = s(view, "module_id");
        let name = module_names
            .get(&module_id)
            .cloned()
            .unwrap_or(module_id);
        let version_id = s(view, "version_id");
        let number = self
            .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
            .ok()
            .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
            .unwrap_or_default();
        let strategy = if entry_policy_is_latest(&s(view, "policy_json")) {
            "保持最新".to_string()
        } else if number.is_empty() {
            "固定版本".to_string()
        } else {
            format!("固定 {number}")
        };
        format!("{name} · {strategy} · {}", s(view, "language"))
    }

    /// The branch-merge face (line YU): merge another
    /// branch of this index into the working branch at
    /// entry granularity. The face is a thin shell over
    /// core's three-way plan — pick the source branch, see
    /// what settles automatically, rule on every conflict
    /// （听当前分支 / 听来源分支 / 都不要）, then land the
    /// merge as ONE commit through the merge door, which
    /// re-plans inside its own transaction: what executes
    /// is never this stale preview, and a head that moved
    /// since surfaces as a refusal, not a wrong landing.
    pub(super) fn canonical_merge_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        // 本地库操作恒显（身份模型 2026-12-20）：
        // 分支合并面不随身份/角色收起；判读单源
        // role_visibility，此处保留同一读法。
        if !self.shows_advanced(AdvancedEntry::BranchMerge) {
            self.index.canonical_merge = None;
            return;
        }
        let target_branch = self.index.canonical_branch.clone();
        ui.label(panel_title_text(format!("合并分支到「{target_branch}」")));
        let Some(branches) = self.canonical_detail_rows(
            ui, &format!("/v1/module-indexes/{index_id}/branches"),
            "branches", "分支列表读取失败",
        ) else { return };
        let others: Vec<String> = branches
            .iter()
            .filter_map(|b| b.get(0).and_then(Value::as_str).map(str::to_string))
            .filter(|name| name != &target_branch)
            .collect();
        // Load the standing pick's plan once; a failed load
        // is remembered as a failed plan, not retried per
        // frame.
        let needs_plan = self.index.canonical_merge.as_ref().is_some_and(|m| {
            m.plan.is_none() && !m.source_branch.is_empty()
        });
        if needs_plan {
            let source = self
                .index
                .canonical_merge
                .as_ref()
                .map(|m| m.source_branch.clone())
                .unwrap_or_default();
            let plan = self
                .call_work(
                    "POST",
                    &format!("/v1/module-indexes/{index_id}/branches/merge-plan"),
                    Some(json!({
                        "target_branch": target_branch,
                        "source_branch": source,
                    })),
                )
                .ok()
                .and_then(|v| v.get("plan").cloned())
                .unwrap_or_else(|| json!({ "load_failed": true }));
            if let Some(merge) = &mut self.index.canonical_merge {
                merge.plan = Some(plan);
            }
        }
        let state = self.index.canonical_merge.clone().unwrap_or(CanonicalIndexMerge {
            source_branch: String::new(),
            plan: None,
            resolutions: std::collections::HashMap::new(),
        });
        egui::ScrollArea::vertical()
            .id_salt("canonical-merge")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if others.is_empty() {
                    empty_note(ui, "这个索引还没有其他分支。新建分支并在上面改动后，可以回到这里把改动合并进当前分支。");
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(title_note_text("来源分支：".to_string()));
                    for name in &others {
                        if canonical_pill_button(ui, name, state.source_branch == *name) {
                            actions.push(CanonicalAction::MergePickSource(name.clone()));
                        }
                    }
                });
                ui.add_space(8.0);
                if state.source_branch.is_empty() {
                    empty_note(ui, "先选一个来源分支，下方会列出能自动合并的条目和需要你裁决的冲突。");
                    return;
                }
                let Some(plan) = &state.plan else {
                    ui.label(title_note_text("正在读取合并预览…".to_string()));
                    return;
                };
                if plan.get("load_failed").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "合并预览读取失败，稍后再试。");
                    return;
                }
                if plan.get("up_to_date").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "来源分支的改动已经都在当前分支里了，没有需要合并的内容。");
                    return;
                }
                let auto_count = plan
                    .get("auto_entries")
                    .and_then(Value::as_array)
                    .map_or(0, |list| list.len());
                let conflicts = plan
                    .get("conflicts")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                ui.label(title_note_text(format!(
                    "可自动合并 {auto_count} 条 · 冲突 {} 条",
                    conflicts.len()
                )));
                ui.add_space(8.0);
                for conflict in &conflicts {
                    let kind = s(conflict, "kind");
                    let kind_label = match kind.as_str() {
                        "ModifiedBoth" => "两边都改了这一条",
                        "DeletedVsModified" => "一边删了这一条、一边改了它",
                        "OrderBoth" => "两边把这一条挪到了不同位置",
                        "SlotCollision" => "两条新条目占了同一个版本位",
                        _ => "冲突",
                    };
                    ui.label(egui::RichText::new(kind_label).strong());
                    let entry_id = s(conflict, "entry_id");
                    let target_view = conflict.get("target").cloned().unwrap_or(Value::Null);
                    let source_view = conflict.get("source").cloned().unwrap_or(Value::Null);
                    ui.label(title_note_text(format!(
                        "当前分支：{}",
                        self.canonical_merge_view_line(&target_view, module_names)
                    )));
                    ui.label(title_note_text(format!(
                        "来源分支：{}",
                        self.canonical_merge_view_line(&source_view, module_names)
                    )));
                    let ruled = state.resolutions.get(&entry_id).cloned();
                    ui.horizontal(|ui| {
                        for (choice, label) in [
                            ("target", "听当前分支"),
                            ("source", "听来源分支"),
                            ("drop", "都不要"),
                        ] {
                            if canonical_pill_button(
                                ui,
                                label,
                                ruled.as_deref() == Some(choice),
                            ) {
                                actions.push(CanonicalAction::MergeResolve {
                                    entry_id: entry_id.clone(),
                                    choice: choice.to_string(),
                                });
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
                let unruled = conflicts
                    .iter()
                    .filter(|c| !state.resolutions.contains_key(&s(c, "entry_id")))
                    .count();
                ui.horizontal(|ui| {
                    if btn_default_enabled(ui, unruled == 0, "执行合并").clicked() {
                        actions.push(CanonicalAction::MergeExecute);
                    }
                    if unruled > 0 {
                        ui.label(title_note_text(format!("还有 {unruled} 条冲突未裁决")));
                    }
                    // Line YZ: no in-face back button here
                    // (ruling 2026-12-06 17:50 — the page-level
                    // back lives only on the bottom fixed bar;
                    // the merge face leaves through the header's
                    // 条目图墙 pill, like every other face).
                });
            });
    }
}

/// Derive the fork tree from first parents. A merge parent contributes
/// history, but does not change where the receiving branch forked.
fn index_branch_tree(
    ui: &mut egui::Ui,
    index_id: &str,
    current: &str,
    graph: &Value,
    actions: &mut Vec<CanonicalAction>,
) {
    use std::collections::{BTreeMap, HashMap, HashSet};
    let heads: BTreeMap<&str, &str> = graph["branches"].as_array().into_iter().flatten()
        .filter_map(|pair| Some((pair[0].as_str()?, pair[1].as_str().unwrap_or_default())))
        .collect();
    let commits: HashMap<&str, &Value> = graph["commits"].as_array().into_iter().flatten()
        .filter_map(|row| Some((row["id"].as_str()?, row))).collect();
    let mut parents = HashMap::new();
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for (&branch, &head) in &heads {
        let mut id = head;
        let mut visited = HashSet::new();
        while let Some(row) = commits.get(id) {
            if !visited.insert(id) { break; }
            let owner = row["branch"].as_str().unwrap_or_default();
            if owner != branch && heads.contains_key(owner) {
                parents.insert(branch, owner);
                children.entry(owner).or_default().push(branch);
                break;
            }
            id = row["parent_commit_id"].as_str().unwrap_or_default();
        }
    }
    let mut active = HashSet::new();
    let mut ancestor = current;
    while active.insert(ancestor) {
        let Some(parent) = parents.get(ancestor) else { break };
        ancestor = parent;
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("索引分支 · {}", heads.len()));
        if ui.small_button("新建分支").clicked() {
            actions.push(CanonicalAction::OpenBranchCreate {
                existing: heads.keys().map(|name| name.to_string()).collect(),
            });
        }
    });
    let focus = ui.id().with(("branch-tree-focus", index_id));
    let reposition = ui.data_mut(|d| d.get_temp::<String>(focus)).as_deref() != Some(current);
    let mut seen = HashSet::new();
    let mut nodes: HashMap<&str, egui::Pos2> = HashMap::new();
    let mut stack = Vec::new();
    for root in heads.keys().copied().filter(|name| !parents.contains_key(name))
        .chain(heads.keys().copied())
    {
        stack.push((root, 0usize));
        while let Some((name, depth)) = stack.pop() {
            if !seen.insert(name) { continue; }
            if let Some(subs) = children.get(name) {
                stack.extend(subs.iter().rev().map(|child| (*child, depth + 1)));
            }
            let head = heads[name];
            let is_current = name == current;
            let tint = palette_color(if active.contains(name) { ACCENT } else { LINE_34 });
            let indent = (depth as f32 * 22.0).min(ui.available_width() * 0.4);
            let (dot, response) = ui.horizontal(|ui| {
                ui.add_space(indent);
                let dot = ui.allocate_space(egui::vec2(14.0, 14.0)).1.center();
                let label = if is_current { format!("{name}  ·  当前") } else { name.to_owned() };
                let response = ui.selectable_label(is_current, label);
                if response.clicked() && !is_current {
                    actions.push(CanonicalAction::SwitchBranch(name.to_owned()));
                    actions.push(CanonicalAction::OpenLineageFace);
                }
                if head.is_empty() {
                    ui.weak("暂无提交");
                } else if ui.small_button(head.chars().take(8).collect::<String>())
                    .on_hover_text("查看分支最新提交").clicked() {
                    actions.push(CanonicalAction::OpenHistoryList);
                    actions.push(CanonicalAction::OpenHistory(head.to_owned()));
                }
                (dot, response)
            }).inner;
            if let Some(&parent) = parents.get(name).and_then(|p| nodes.get(*p)) {
                let bend = egui::pos2(parent.x, dot.y);
                let stroke = egui::Stroke::new(1.5, tint);
                ui.painter().line_segment([parent, bend], stroke);
                ui.painter().line_segment([bend, dot], stroke);
            }
            ui.painter().circle_filled(dot, if is_current { 6.0 } else { 4.0 }, tint);
            nodes.insert(name, dot);
            if is_current && reposition {
                response.scroll_to_me(Some(egui::Align::Center));
                ui.data_mut(|d| d.insert_temp(focus, current.to_owned()));
            }
        }
    }
    ui.separator();
}
