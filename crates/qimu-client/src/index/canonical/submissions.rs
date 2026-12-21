use super::*;

impl App {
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
            ui.label(egui::RichText::new(if ledger { "我的组织发布" } else { "历史 · 提交图" }).strong().size(17.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(if ledger { "返回提交图" } else { "我的组织发布" }).clicked() {
                    ledger = !ledger;
                }
            });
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
}
