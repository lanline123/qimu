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
        let _ = actions;
        // The create entry (line T7): this face read the
        // ledger only; creating starts here too — the
        // picker chooses the index or presentation, the
        // standing dialog takes the rest. The toolbar
        // seat remains for a face selection.
        if ui.button("新建投稿").clicked() {
            self.canonical_open_submission_pick();
        }
        ui.add_space(6.0);
        let mine = self.call("GET", "/v1/submissions?mine=1", None);
        let items = match &mine {
            Ok(v) => v
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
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
                        "投稿记录保存在组织服务器上，登录并连接服务器后在这里查看。",
                    );
                    return;
                }
                if rows.is_empty() {
                    empty_note(ui, "这个索引还没有投稿记录。点「新建投稿」或顶部工具栏的投稿图标提交后，记录会留在这里。");
                    return;
                }
                for item in &rows {
                    let state = s(item, "state");
                    let state_label = match state.as_str() {
                        "pending_dept" => "待部门审核",
                        "pending_admin" => "待管理员审核",
                        "pending" => "待审核",
                        "landed" => "已落地",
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
                        .corner_radius(10)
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
        let _ = actions;
        let rows = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/exports"),
                None,
            )
            .ok()
            .and_then(|v| v.get("exports").and_then(Value::as_array).cloned())
            .unwrap_or_default();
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
                    empty_note(ui, "这个索引还没有导出记录。用底栏对它导出 PPTX 或 PDF 后，记录会留在这里。");
                    return;
                }
                for row in &rows {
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
                    // C17 记录行（原型 .rec，线 YZ2）：panel 底、
                    // line 边、radius 6、padding 10/12；时间贴右
                    // （.sp 占位），行间距 8。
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
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(kind).strong());
                                ui.label(s(row, "file_name"));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} · {}",
                                                fmt_time(created),
                                                size
                                            ))
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    },
                                );
                            });
                        });
                    ui.add_space(8.0);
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
        let lineage = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/lineage"),
                None,
            )
            .ok()
            .and_then(|v| v.get("lineage").cloned())
            .unwrap_or(Value::Null);
        let source = lineage.get("source").cloned().unwrap_or(Value::Null);
        let derived = lineage
            .get("derived")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("canonical-lineage")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if source.is_null() && derived.is_empty() {
                    empty_note(ui, "这个索引没有来源记录，也还没有派生出其他索引。用「固定到演示」把它固定成本机演示时，会在这里留下来源与派生记录。");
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
                                                    .corner_radius(8)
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
        // 高级入口显隐（role_visibility 矩阵）：合并面
        // 打开期间切到成员角色，面即收起回工作面；
        // 切回管理员从分支菜单重新进入，入口未删。
        if !self.shows_advanced(AdvancedEntry::BranchMerge) {
            self.index.canonical_merge = None;
            return;
        }
        let target_branch = self.index.canonical_branch.clone();
        ui.label(panel_title_text(format!("合并分支到「{target_branch}」")));
        let branches = self
            .call_work("GET", &format!("/v1/module-indexes/{index_id}/branches"), None)
            .ok()
            .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
            .unwrap_or_default();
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
