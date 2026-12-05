// ----------------------------------------------------------------
// #20 index VERSION-history face — commits, the history
// tab and branch semver helpers of an index. Not the Undo
// history: that is `page_history.rs` (page-reference
// operations).
// ----------------------------------------------------------------
use super::*;

impl App {
    pub(super) fn index_detail_tabs(&self, ui: &mut egui::Ui, st: &mut IndexDetailState) {
        let views = [
            IndexDetailView::Wall,
            IndexDetailView::Commits,
            IndexDetailView::Versions,
            IndexDetailView::Exports,
            IndexDetailView::Lineage,
        ];
        let selected = views.iter().position(|view| *view == st.view).unwrap_or(0);
        if let Some(next) = segmented(
            ui,
            &["条目图墙", "提交图", "历史版本", "导出记录", "派生关系"],
            selected,
            SegStyle::Soft,
        ) {
            st.view = views[next];
        }
    }

    pub(super) fn index_history_view(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        egui::ScrollArea::vertical()
            .id_salt((&st.index_id, st.view as usize))
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to the detail
            // faces 2026-12-02): the detail mount's narrowed
            // frame margin leaves a 12pt gap and this 10pt
            // reserve parks the floating scroll bar in it
            // (12 + 10 = the page's 22px right line). Every
            // face below lays out against this area's
            // interior width, which the reserve holds at
            // exactly its pre-change value, so their right
            // edges keep the line unchanged.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| match st.view {
                IndexDetailView::Commits => self.index_commit_graph(ui, st),
                IndexDetailView::Versions => self.index_published_versions(ui, st, action),
                IndexDetailView::Exports => Self::index_export_records(ui, st, action),
                IndexDetailView::Lineage => self.index_detail_lineage(ui, st, action),
                IndexDetailView::Wall => {}
            });
        // The lineage face renders under `&self`, so its
        // feedback lines queue in temp data (lin_toast);
        // drain the slot into the toast channel now that
        // the face has rendered.
        if st.view == IndexDetailView::Lineage {
            let queued: Option<String> = ui.data_mut(|data| {
                data.remove_temp(egui::Id::new(("lin-toast", st.index_id.as_str())))
            });
            if let Some(text) = queued {
                self.say(text);
            }
        }
    }

    /// The all-branch commit list behind the commit-graph
    /// face: one `commits` GET per branch of the detail's
    /// branch list, merged by commit id (the per-branch
    /// parent walks share ancestors past fork points) and
    /// sorted newest first. The payload rides in
    /// `st.commit_graph` as `{ "commits": [...], "heads":
    /// { branch: commit_id } }` — each branch's head is its
    /// response's first commit, recorded at load because a
    /// time sort alone cannot be trusted to surface a tip.
    fn load_commit_graph(
        &self,
        index_id: &str,
        detail: &Value,
        current_branch: &str,
    ) -> Result<Value, String> {
        let mut branches: Vec<String> = detail["branches"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|b| b.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if branches.is_empty() {
            branches.push(if current_branch.is_empty() {
                "main".to_string()
            } else {
                current_branch.to_string()
            });
        }
        let mut commits: Vec<Value> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut heads = serde_json::Map::new();
        for branch in &branches {
            let response = self.call_work(
                "GET",
                &format!(
                    "/v1/indexes/{index_id}/commits?branch={}",
                    query_component(branch)
                ),
                None,
            )?;
            let list = response["commits"].as_array().cloned().unwrap_or_default();
            if let Some(head) = list.first() {
                heads.insert(branch.clone(), json!(s(head, "id")));
            }
            for commit in list {
                let cid = s(&commit, "id");
                if !seen.contains(&cid) {
                    seen.push(cid);
                    commits.push(commit);
                }
            }
        }
        commits.sort_by(|a, b| {
            i(b, "created_ms")
                .cmp(&i(a, "created_ms"))
                .then_with(|| s(a, "branch").cmp(&s(b, "branch")))
                .then_with(|| s(a, "id").cmp(&s(b, "id")))
        });
        Ok(json!({ "commits": commits, "heads": heads }))
    }

    /// #20.1.2 历史 · 提交图 — the prototype #7 section
    /// `renderIdxGraph`: every branch's commits in one
    /// time-ordered list over a two-lane graph cell (main
    /// lane in accent, branch lane in amber), tag and branch
    /// badges on the message line, a `{hash} · {author} ·
    /// {date} · {diff}` sub-line, and the selected commit's
    /// detail card with 从此提交拉分支 / 打 tag 发布.
    fn index_commit_graph(&mut self, ui: &mut egui::Ui, st: &mut IndexDetailState) {
        // Prototype section header (h2, 18px / 700) — the
        // same header shape the lineage face uses.
        ui.label(
            egui::RichText::new("历史 · 提交图")
                .size(18.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let graph = match st.commit_graph.get_or_insert_with(|| {
            self.load_commit_graph(&st.index_id, &st.detail, &st.branch)
        }) {
            Ok(graph) => graph,
            Err(error) => {
                let error = error.clone();
                ui.label(
                    egui::RichText::new(format!("提交记录暂无法读取：{error}"))
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            }
        };
        let commits: &[Value] = graph["commits"].as_array().map_or(&[], Vec::as_slice);
        if commits.is_empty() {
            ui.label(egui::RichText::new("暂无提交。").color(palette_color(TEXT_WEAK)));
            return;
        }
        let heads: std::collections::HashMap<String, String> = graph["heads"]
            .as_object()
            .map(|map| {
                map.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        // Tags span all branches in the detail payload; join
        // them onto commits by commit id.
        let mut tags_of: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if let Some(tags) = st.detail["tags"].as_array() {
            for tag in tags {
                tags_of
                    .entry(s(tag, "commit_id"))
                    .or_default()
                    .push(s(tag, "name"));
            }
        }
        let by_id: std::collections::HashMap<String, &Value> =
            commits.iter().map(|c| (s(c, "id"), c)).collect();
        let selected_id = st
            .selected_commit
            .clone()
            .filter(|id| by_id.contains_key(id))
            .or_else(|| commits.first().map(|c| s(c, "id")))
            .unwrap_or_default();
        // Rows are contiguous (the lanes run through), so
        // the list itself carries no item spacing; restore
        // it before the detail card.
        let spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let focus_id = egui::Id::new(("cg-focus", st.index_id.as_str()));
        for commit in commits {
            let id = s(commit, "id");
            let branch = s(commit, "branch");
            let is_main = branch == "main";
            let is_selected = id == selected_id;
            let parent = commit["parent_id"]
                .as_str()
                .and_then(|pid| by_id.get(pid).copied());
            let diff = commit_diff_text(commit, commit["parent_id"].as_str(), parent);
            let sub_text = format!(
                "{} · {} · {} · {}",
                commit_short_id(&id),
                s(commit, "author"),
                fmt_time(i(commit, "created_ms")),
                diff,
            );
            let avail = ui.available_width();
            // Row geometry follows the prototype .cg-row:
            // padding 9/10, a 52-wide graph cell, a 12 gap.
            let body_w = (avail - 84.0).max(80.0);
            let msg_galley = ui.painter().layout(
                s(commit, "message"),
                egui::FontId::proportional(14.0),
                palette_color(TEXT_MAIN),
                body_w,
            );
            let sub_galley = ui.painter().layout(
                sub_text.clone(),
                egui::FontId::proportional(12.5),
                palette_color(TEXT_WEAK),
                body_w,
            );
            let row_h =
                (9.0 + msg_galley.size().y + 2.0 + sub_galley.size().y + 9.0).max(56.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(avail, row_h), egui::Sense::hover());
            let resp = ui
                .interact(
                    rect,
                    ui.make_persistent_id(("cg-row", &id)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let painter = ui.painter();
            if is_selected {
                painter.rect_filled(rect, 6.0, palette_color(ACCENT_SOFT));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, ACCENT),
                    egui::StrokeKind::Inside,
                );
            } else if resp.hovered() {
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
            }
            // Lanes: the main lane (x = cell 14, accent at
            // half strength) runs the full row height on
            // every row; a branch commit also carries the
            // amber lane segment (x = cell 38) and sits its
            // dot on it, exactly as the prototype cell does.
            let cell_x = rect.left() + 10.0;
            let main_x = cell_x + 14.0;
            painter.line_segment(
                [
                    egui::pos2(main_x, rect.top()),
                    egui::pos2(main_x, rect.bottom()),
                ],
                egui::Stroke::new(2.0, ACCENT.gamma_multiply(0.5)),
            );
            let dot_x = if is_main {
                main_x
            } else {
                let branch_x = cell_x + 38.0;
                painter.line_segment(
                    [
                        egui::pos2(branch_x, rect.top()),
                        egui::pos2(branch_x, rect.bottom()),
                    ],
                    egui::Stroke::new(
                        2.0,
                        palette_color(CHIP_ORANGE_FG).gamma_multiply(0.45),
                    ),
                );
                branch_x
            };
            // Prototype .cg-dot2: top 12px + radius 6px = top + 18px.
            let dot_center = egui::pos2(dot_x, rect.top() + 18.0);
            painter.circle_filled(
                dot_center,
                6.0,
                if is_main {
                    ACCENT
                } else {
                    palette_color(CHIP_ORANGE_FG)
                },
            );
            painter.circle_stroke(
                dot_center,
                6.0,
                egui::Stroke::new(2.0, palette_color(PANEL_BG)),
            );
            let body_rect = egui::Rect::from_min_max(
                egui::pos2(cell_x + 52.0 + 12.0, rect.top() + 9.0),
                egui::pos2(rect.right() - 10.0, rect.bottom() - 9.0),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(s(commit, "message"))
                            .size(14.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    if let Some(names) = tags_of.get(&id) {
                        for name in names {
                            badge(ui, &format!("V{name}"), BadgeTone::Neutral);
                        }
                    }
                    if !is_main {
                        badge(ui, &format!("分支 {branch}"), BadgeTone::Warn);
                    }
                });
                ui.label(
                    egui::RichText::new(sub_text)
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
            if resp.clicked() {
                st.selected_commit = Some(id.clone());
            }
            // A selection arriving from another face (a
            // version's 查看提交) scrolls its row into view —
            // once per change, never as a scroll trap.
            if is_selected {
                let last_focus: Option<String> =
                    ui.data_mut(|data| data.get_temp(focus_id));
                if last_focus.as_deref() != Some(id.as_str()) {
                    ui.data_mut(|d| d.insert_temp(focus_id, id.clone()));
                    if !ui.is_rect_visible(rect) {
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                }
            }
        }
        ui.spacing_mut().item_spacing.y = spacing_y;
        // Detail card (prototype renderCommitDetail):
        // 提交 {hash} · {msg}
        // diff：{diff}
        // 条目快照：{count} 条目 · 分支：{branch} · {tag状态}
        // [从此提交拉分支] [打 tag 发布]
        let Some(commit) = by_id.get(&selected_id).copied() else {
            return;
        };
        let id = s(commit, "id");
        let branch = s(commit, "branch");
        let commit_tags = tags_of.get(&id).cloned().unwrap_or_default();
        let is_head = heads.get(&branch).is_some_and(|head| head == &id);
        let parent = commit["parent_id"]
            .as_str()
            .and_then(|pid| by_id.get(pid).copied());
        let diff = commit_diff_text(commit, commit["parent_id"].as_str(), parent);
        let entry_count = commit["entries"].as_array().map_or(0, Vec::len);
        let tags_line = if commit_tags.is_empty() {
            "未打 tag".to_string()
        } else {
            format!(
                "tag：{}",
                commit_tags
                    .iter()
                    .map(|name| format!("V{name}"))
                    .collect::<Vec<_>>()
                    .join("、")
            )
        };
        let short_id = commit_short_id(&id);
        let mut open_branch_modal = false;
        let mut open_tag_modal = false;
        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            // Span the full face width like the commit rows and
            // the prototype's block-level .commit-detail; without
            // an explicit width the frame shrink-wraps to its
            // widest line (user report 2026-12-01).
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(format!("提交 {short_id} · {}", s(commit, "message")))
                    .strong()
                    .size(13.5),
            );
            ui.label(format!("diff：{diff}"));
            ui.label(format!(
                "条目快照：{entry_count} 条目 · 分支：{branch} · {tags_line}"
            ));
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("从此提交拉分支").size(12.5))
                            .fill(palette_color(BTN_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0, 28.0)),
                    )
                    .clicked()
                {
                    open_branch_modal = true;
                }
                if ui
                    .add_enabled(
                        is_head && commit_tags.is_empty(),
                        egui::Button::new(egui::RichText::new("打 tag 发布").size(12.5))
                            .fill(palette_color(BTN_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0, 28.0)),
                    )
                    .on_disabled_hover_text(if !commit_tags.is_empty() {
                        "该提交已有 tag"
                    } else {
                        "只能给分支的最新提交打 tag"
                    })
                    .clicked()
                {
                    open_tag_modal = true;
                }
            });
        });
        if open_branch_modal {
            st.more_action = Some(IndexMoreAction::Branch {
                name: String::new(),
                from: branch,
                from_commit: Some(id),
                at: short_id,
            });
        } else if open_tag_modal {
            super::index_controls::open_publish_tag_dialog(st, branch);
        }
    }

    /// #20.1.3 历史版本 — 版本带 · 发布版本（tag），采用标准卡（std_card）网格呈现，
    /// 对齐原型 #idxVerBandSec：封面缩略图、V版本号、当前发布版/历史版本·只读徽标、
    /// 分支标签、发布时间·作者、提交哈希与条目/页数统计；单击选中、双击打开快照、
    /// 右键及顶部选中动作栏支持查看快照/查看提交/与当前版对比/导出当时整稿。
    fn index_published_versions(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let tags: Vec<Value> = st.detail["tags"].as_array().cloned().unwrap_or_default();
        // Reuse the all-branch commit graph so every tag carries author / time / message / entry count.
        let mut commit_map: std::collections::HashMap<String, Value> =
            std::collections::HashMap::new();
        if !tags.is_empty() {
            if let Ok(graph) = st.commit_graph.get_or_insert_with(|| {
                self.load_commit_graph(&st.index_id, &st.detail, &st.branch)
            }) {
                if let Some(list) = graph["commits"].as_array() {
                    for c in list {
                        commit_map.insert(s(c, "id"), c.clone());
                    }
                }
            }
        }

        let cur_branch = if st.branch.is_empty() {
            "main".to_string()
        } else {
            st.branch.clone()
        };
        let mut branch_set: Vec<String> = Vec::new();
        for tag in &tags {
            let b = s(tag, "branch");
            if !b.is_empty() && !branch_set.contains(&b) {
                branch_set.push(b);
            }
        }
        let multi_branch = branch_set.len() > 1;

        #[derive(Clone)]
        struct TagCardItem {
            key: String,
            name: String,
            label: String,
            branch: String,
            commit_id: String,
            is_branch_latest: bool,
            is_cur_branch: bool,
            created_ms: i64,
            author: String,
            message: String,
            raw_entries: usize,
        }

        let mut latest_by_branch: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for b in &branch_set {
            if let Some(sv) = latest_branch_semver(&st.detail, b) {
                latest_by_branch.insert(b.clone(), sv.to_string());
            }
        }

        let mut items: Vec<TagCardItem> = tags
            .iter()
            .filter_map(|tag| {
                let name = s(tag, "name");
                let branch = s(tag, "branch");
                let commit_id = s(tag, "commit_id");
                if st.versions_branch_only && multi_branch && branch != cur_branch {
                    return None;
                }
                let id = s(tag, "id");
                let key = if id.is_empty() {
                    format!("{branch}:{name}:{commit_id}")
                } else {
                    id
                };
                let commit = commit_map.get(&commit_id);
                let created_ms = commit.map_or(0, |c| i(c, "created_ms"));
                let author = commit.map(|c| s(c, "author")).unwrap_or_default();
                let message = commit.map(|c| s(c, "message")).unwrap_or_default();
                let raw_entries = commit
                    .and_then(|c| c["entries"].as_array())
                    .map_or(0, Vec::len);
                let is_branch_latest = latest_by_branch
                    .get(&branch)
                    .is_some_and(|top| top == &name);
                Some(TagCardItem {
                    key,
                    label: format!("V{name}"),
                    name,
                    is_cur_branch: branch == cur_branch,
                    branch,
                    commit_id,
                    is_branch_latest,
                    created_ms,
                    author,
                    message,
                    raw_entries,
                })
            })
            .collect();

        items.sort_by(|a, b| {
            let rank = |it: &TagCardItem| {
                if it.branch == cur_branch {
                    0u8
                } else if it.branch == "main" {
                    1
                } else {
                    2
                }
            };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.branch.cmp(&b.branch))
                .then_with(|| semver_key(&b.name).cmp(&semver_key(&a.name)))
                .then_with(|| b.created_ms.cmp(&a.created_ms))
                .then_with(|| b.name.cmp(&a.name))
        });

        // Lazily fetch at most 2 tag snapshots per frame so cover thumbnails and
        // exact entry/page counts populate smoothly without blocking the UI.
        let mut fetched_now = 0usize;
        let mut pending_more = false;
        for it in &items {
            if st.tag_snapshots.contains_key(&it.commit_id) {
                continue;
            }
            if fetched_now < 2 {
                let res = self.fetch_snapshot(&st.index_id, &it.commit_id);
                st.tag_snapshots.insert(it.commit_id.clone(), res);
                fetched_now += 1;
            } else {
                pending_more = true;
                break;
            }
        }
        if pending_more {
            ui.ctx().request_repaint();
        }

        let head_id = s(&st.detail["head"], "id");
        let selected_item = st
            .selected_tag
            .as_ref()
            .and_then(|sel| items.iter().find(|it| &it.key == sel))
            .cloned();

        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("版本带 · 发布版本（tag）")
                    .size(18.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if multi_branch {
                    let toggle_lbl = if st.versions_branch_only {
                        format!("仅看分支 {cur_branch}")
                    } else {
                        "全部分支".to_string()
                    };
                    if hist_btn(ui, &toggle_lbl, false).clicked() {
                        st.versions_branch_only = !st.versions_branch_only;
                    }
                }
                if let Some(sel) = &selected_item {
                    if hist_btn(ui, "导出当时整稿", false).clicked() {
                        *action = Some(IndexDetailAction::ExportCommitSnapshot {
                            commit_id: sel.commit_id.clone(),
                            label: sel.label.clone(),
                        });
                    }
                    if !head_id.is_empty()
                        && head_id != sel.commit_id
                        && hist_btn(ui, "与当前版对比", false).clicked()
                    {
                        *action = Some(IndexDetailAction::OpenCompare {
                            a: sel.commit_id.clone(),
                            b: head_id.clone(),
                        });
                    }
                    if hist_btn(ui, "查看提交", false).clicked() {
                        *action = Some(IndexDetailAction::FocusCommit {
                            branch: sel.branch.clone(),
                            id: sel.commit_id.clone(),
                        });
                    }
                    if hist_btn(ui, "查看快照", true).clicked() {
                        *action = Some(IndexDetailAction::OpenSnapshot {
                            commit_id: sel.commit_id.clone(),
                            label: sel.label.clone(),
                        });
                    }
                }
            });
        });
        ui.add_space(10.0);

        if items.is_empty() {
            ui.label(
                egui::RichText::new("暂无已发布版本（可在提交图或工具栏打 tag 发布）。")
                    .color(palette_color(TEXT_WEAK)),
            );
            return;
        }

        let avail = ui.available_width();
        let per_row = ((avail + 12.0) / 292.0).floor().max(1.0);
        let per_row_n = (per_row as usize).max(1);
        let card_w = ((avail + 12.0) / per_row - 15.0).floor().max(3.0);
        let cover_h = card_w * 9.0 / 16.0;
        let card_h = cover_h + CARD_BODY_H + 34.0;

        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
        for row in items.chunks(per_row_n) {
            ui.horizontal_top(|ui| {
                for it in row {
                    let (cover_vid, entry_count, page_count) = match st.tag_snapshots.get(&it.commit_id) {
                        Some(Ok(data)) => super::index_snapshot::snapshot_summary(data),
                        _ => (String::new(), it.raw_entries, 0),
                    };
                    let selected = st.selected_tag.as_deref() == Some(it.key.as_str());
                    let short_commit = commit_short_id(&it.commit_id);
                    let time_str = if it.created_ms > 0 {
                        fmt_time(it.created_ms)
                    } else {
                        String::new()
                    };
                    let line1 = match (time_str.is_empty(), it.author.is_empty()) {
                        (false, false) => format!("{time_str} · {}", it.author),
                        (false, true) => time_str.clone(),
                        (true, false) => it.author.clone(),
                        (true, true) => format!("分支 {}", it.branch),
                    };
                    let line2 = format!("提交 {short_commit} · {entry_count} 条目");

                    let resp = self.std_card(
                        ui,
                        StdCard {
                            width: card_w,
                            min_height: card_h,
                            title: &it.label,
                            cover: &cover_vid,
                            cover_page: 0,
                            selected,
                            scope: None,
                            variant: CardVariant::Normal,
                        },
                        |_app, ui| {
                            card_tag_row(ui, (page_count > 0).then_some(page_count as i64), |ui| {
                                if it.is_branch_latest && it.is_cur_branch {
                                    chip(
                                        ui,
                                        "当前发布版",
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                } else if it.is_branch_latest {
                                    chip(
                                        ui,
                                        "分支最新",
                                        palette_color(ACCENT_DEEP),
                                        CHIP_BLUE_BG,
                                    );
                                } else {
                                    chip(
                                        ui,
                                        "历史版本 · 只读",
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                                if it.branch != "main" {
                                    chip(
                                        ui,
                                        &format!("分支 {}", it.branch),
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&line1)
                                        .size(11.0)
                                        .color(palette_color(TEXT_WEAK)),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&line2)
                                        .size(11.0)
                                        .color(palette_color(TEXT_FAINT)),
                                )
                                .truncate(),
                            );
                        },
                    );

                    let mut tip_lines = vec![format!("{} · 分支 {}", it.label, it.branch)];
                    if !it.message.is_empty() {
                        tip_lines.push(format!("提交：{short_commit} · {}", it.message));
                    } else {
                        tip_lines.push(format!("提交：{short_commit}"));
                    }
                    if !time_str.is_empty() || !it.author.is_empty() {
                        tip_lines.push(format!("发布：{line1}"));
                    }
                    if page_count > 0 {
                        tip_lines.push(format!("快照：{entry_count} 条目 · {page_count} 页"));
                    } else {
                        tip_lines.push(format!("快照：{entry_count} 条目"));
                    }
                    tip_lines.push("单击选中 · 双击查看当时整页图墙".to_string());

                    let click = ui
                        .interact(
                            resp.response.rect,
                            ui.make_persistent_id(("ver_band_card", &it.key)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip_lines.join("\n"));

                    if click.double_clicked() {
                        st.selected_tag = Some(it.key.clone());
                        *action = Some(IndexDetailAction::OpenSnapshot {
                            commit_id: it.commit_id.clone(),
                            label: it.label.clone(),
                        });
                    } else if click.clicked() {
                        st.selected_tag = Some(it.key.clone());
                    }

                    click.context_menu(|ui| {
                        if ui.button("查看快照").clicked() {
                            *action = Some(IndexDetailAction::OpenSnapshot {
                                commit_id: it.commit_id.clone(),
                                label: it.label.clone(),
                            });
                            ui.close();
                        }
                        if ui.button("查看提交").clicked() {
                            *action = Some(IndexDetailAction::FocusCommit {
                                branch: it.branch.clone(),
                                id: it.commit_id.clone(),
                            });
                            ui.close();
                        }
                        if !head_id.is_empty()
                            && head_id != it.commit_id
                            && ui.button("与当前版对比").clicked()
                        {
                            *action = Some(IndexDetailAction::OpenCompare {
                                a: it.commit_id.clone(),
                                b: head_id.clone(),
                            });
                            ui.close();
                        }
                        if ui.button("导出当时整稿").clicked() {
                            *action = Some(IndexDetailAction::ExportCommitSnapshot {
                                commit_id: it.commit_id.clone(),
                                label: it.label.clone(),
                            });
                            ui.close();
                        }
                    });
                }
            });
        }
    }

    fn index_export_records(
        ui: &mut egui::Ui,
        st: &IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        ui.heading("导出记录");
        let Some(exports) = st
            .exports
            .as_ref()
            .and_then(|list| list["exports"].as_array())
        else {
            ui.label(egui::RichText::new("导出记录暂无法读取。").color(palette_color(TEXT_WEAK)));
            return;
        };
        if exports.is_empty() {
            return;
        }
        for record in exports {
            let edition = match record["kind"].as_str() {
                Some("personal") => "个人版",
                Some("company" | "public") => "公用版",
                _ => "导出",
            };
            let coordinate = match record["tag"].as_str() {
                Some(tag) => format!("{} · V{tag}", s(record, "branch")),
                None => s(record, "branch"),
            };
            card_frame().show(ui, |ui| {
                // Full-width like every other block on the face;
                // see the commit detail card above.
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(edition).strong());
                    ui.label(coordinate);
                    ui.label(format!("{} 页", i(record, "page_count")));
                    ui.label(
                        egui::RichText::new(fmt_time(i(record, "created_ms")))
                            .color(palette_color(TEXT_WEAK)),
                    );
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("查看提交").size(12.5))
                                .fill(palette_color(BTN_BG))
                                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                        )
                        .clicked()
                    {
                        *action = Some(IndexDetailAction::FocusCommit {
                            branch: s(record, "branch"),
                            id: s(record, "commit_id"),
                        });
                    }
                });
                ui.label(
                    egui::RichText::new(format!("提交 {}", s(record, "commit_id")))
                        .small()
                        .color(palette_color(TEXT_WEAK)),
                );
            });
        }
    }
}

/// Short display id for a commit: the `cmt_` prefix is
/// storage noise, the first 8 characters identify the
/// commit in every list (the detail card shows the full
/// id). Mirrors the prototype's short hashes.
pub(super) fn commit_short_id(id: &str) -> String {
    id.strip_prefix("cmt_")
        .unwrap_or(id)
        .chars()
        .take(8)
        .collect()
}

/// The prototype's prose diff has no data source; the
/// honest equivalent is computed from the commit's entry
/// snapshot against its parent's, keyed exactly as core's
/// merge keys entries (`unit:rendition` plus an occurrence
/// suffix). A parent outside the merged list (beyond the
/// 500-commit walk) degrades to the snapshot size alone.
fn commit_diff_text(
    commit: &Value,
    parent_id: Option<&str>,
    parent: Option<&Value>,
) -> String {
    let entries: &[Value] = commit["entries"].as_array().map_or(&[], Vec::as_slice);
    let Some(parent) = parent else {
        return if parent_id.is_some() {
            format!("{} 条目快照", entries.len())
        } else {
            format!("初始提交 · {} 条目", entries.len())
        };
    };
    let parent_entries: &[Value] =
        parent["entries"].as_array().map_or(&[], Vec::as_slice);
    fn keys(rows: &[Value]) -> Vec<String> {
        let mut counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        rows.iter()
            .map(|entry| {
                let base = format!("{}:{}", s(entry, "unit_id"), s(entry, "rendition_id"));
                let n = counts.entry(base.clone()).or_default();
                let key = format!("{base}#{n}");
                *n += 1;
                key
            })
            .collect()
    }
    let (ours, theirs) = (keys(entries), keys(parent_entries));
    let mut added = 0;
    let mut changed = 0;
    for (position, key) in ours.iter().enumerate() {
        match theirs.iter().position(|k| k == key) {
            None => added += 1,
            Some(found) if parent_entries[found] != entries[position] => changed += 1,
            _ => {}
        }
    }
    let removed = theirs.iter().filter(|key| !ours.contains(key)).count();
    let mut parts: Vec<String> = Vec::new();
    if added > 0 {
        parts.push(format!("新增 {added} 条目"));
    }
    if removed > 0 {
        parts.push(format!("移除 {removed} 条目"));
    }
    if changed > 0 {
        parts.push(format!("变更 {changed} 条目"));
    }
    if parts.is_empty() {
        "条目无变化".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Highest valid `X.Y.Z` tag version on `branch` in an index detail payload.
pub(super) fn latest_branch_semver(detail: &Value, branch: &str) -> Option<qimu_core::SemVer> {
    detail["tags"]
        .as_array()?
        .iter()
        .filter(|tag| s(tag, "branch") == branch)
        .filter_map(|tag| qimu_core::SemVer::parse(&s(tag, "name")).ok())
        .max()
}

fn hist_btn(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let text = egui::RichText::new(label).size(12.5).color(if primary {
        egui::Color32::WHITE
    } else {
        palette_color(TEXT_MAIN)
    });
    let btn = egui::Button::new(text)
        .fill(if primary { ACCENT } else { palette_color(BTN_BG) })
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 28.0));
    let btn = if primary {
        btn
    } else {
        btn.stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
    };
    ui.add(btn)
}
