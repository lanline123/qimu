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
            .show(ui, |ui| match st.view {
                IndexDetailView::Commits => {
                    self.index_commit_graph(ui, st, action);
                    ui.separator();
                    self.index_merge_ui(ui, st, action);
                }
                IndexDetailView::Versions => Self::index_published_versions(ui, st, action),
                IndexDetailView::Exports => Self::index_export_records(ui, st, action),
                IndexDetailView::Lineage => self.index_detail_lineage(ui, st, action),
                IndexDetailView::Wall => {}
            });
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
    /// detail card with 从此提交拉分支 / 打 tag 发布. Merges
    /// are single-parent in the data, so no merge curves are
    /// drawn — the lanes and badges carry the branch story.
    fn index_commit_graph(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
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
        // The detail's head is the current branch's tip.
        let current_head = s(&st.detail["head"], "id");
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
            let resp = ui.interact(
                rect,
                ui.make_persistent_id(("cg-row", &id)),
                egui::Sense::click(),
            );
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
            let dot_center = egui::pos2(dot_x, rect.top() + 9.0 + 18.0);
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
                    if id == current_head {
                        badge(ui, "当前", BadgeTone::Info);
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
        // Detail card (prototype renderCommitDetail): the
        // commit's diff and snapshot line, then the two
        // actions. Both existing routes fork/tag a branch
        // HEAD, so each button arms only on its branch's
        // head commit — forking from an older commit is a
        // recorded candidate, never a silent reroute.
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
        let suggestion = next_tag_name(&st.detail, &branch);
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
        let parent_line = match commit["parent_id"].as_str() {
            Some(pid) => format!("父提交：{}", commit_short_id(pid)),
            None => "父提交：无（初始提交）".to_string(),
        };
        let mut branch_intent: Option<String> = None;
        let mut tag_intent: Option<String> = None;
        // Snapshot + compare entries (snapshot design §2)
        // are computed out of the borrowed commit before
        // the card closure runs: the closure reports
        // clicks into plain locals, and the state writes
        // land after it.
        let cid = id.clone();
        let snap_label = super::index_snapshot::commit_label(
            &st.detail,
            &st.commits.clone().unwrap_or(Value::Null),
            &cid,
        );
        let pick = st.compare_pick.clone();
        let mut open_snapshot = false;
        let mut open_compare_from: Option<String> = None;
        let mut toggle_pick = false;
        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "提交 {} · {}",
                    commit_short_id(&id),
                    s(commit, "message")
                ))
                .strong()
                .size(13.5),
            );
            ui.label(format!("diff：{diff}"));
            ui.label(format!(
                "条目快照：{entry_count} 条目 · 分支：{branch} · {tags_line}"
            ));
            ui.label(format!("提交 ID：{id}"));
            ui.label(parent_line.clone());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("查看快照").size(12.5))
                            .fill(palette_color(BTN_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0, 28.0)),
                    )
                    .clicked()
                {
                    open_snapshot = true;
                }
                match pick.as_deref() {
                    Some(p) if p != cid => {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("与起点对比").size(12.5))
                                    .fill(palette_color(BTN_BG))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        palette_color(FIELD_BORDER),
                                    ))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            open_compare_from = Some(p.to_string());
                        }
                    }
                    _ => {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(if pick.as_deref() == Some(cid.as_str()) {
                                        "已设为对比起点（点击取消）"
                                    } else {
                                        "设为对比起点"
                                    })
                                    .size(12.5),
                                )
                                .fill(palette_color(BTN_BG))
                                .stroke(egui::Stroke::new(
                                    1.0,
                                    palette_color(FIELD_BORDER),
                                ))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            toggle_pick = true;
                        }
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut st.new_branch_name)
                        .desired_width(150.0)
                        .hint_text("新分支名"),
                );
                let name_ok = !st.new_branch_name.trim().is_empty();
                let clicked = ui
                    .add_enabled(is_head && name_ok, egui::Button::new("从此提交拉分支"))
                    .on_disabled_hover_text(if !is_head {
                        "只能从分支的最新提交拉分支"
                    } else {
                        "先填写新分支名"
                    })
                    .clicked();
                if clicked {
                    branch_intent = Some(st.new_branch_name.trim().to_string());
                }
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut st.tag_name)
                        .desired_width(150.0)
                        .hint_text(format!("tag 名，如 {suggestion}")),
                );
                let clicked = ui
                    .add_enabled(
                        is_head && commit_tags.is_empty(),
                        egui::Button::new("打 tag 发布"),
                    )
                    .on_disabled_hover_text(if !commit_tags.is_empty() {
                        "该提交已有 tag"
                    } else {
                        "只能给分支的最新提交打 tag"
                    })
                    .clicked();
                if clicked {
                    let typed = st.tag_name.trim();
                    tag_intent = Some(if typed.is_empty() {
                        suggestion.clone()
                    } else {
                        typed.to_string()
                    });
                }
            });
        });
        if let Some(name) = branch_intent {
            match self.call_work(
                "POST",
                &format!("/v1/indexes/{}/branches", st.index_id),
                Some(json!({ "name": name, "from": branch })),
            ) {
                Ok(_) => {
                    self.msg = format!(
                        "已从提交 {} 拉出分支「{name}」。",
                        commit_short_id(&id)
                    );
                    st.new_branch_name.clear();
                    *action = Some(IndexDetailAction::Reload);
                }
                Err(e) => self.msg = format!("拉分支失败：{e}"),
            }
        }
        if let Some(name) = tag_intent {
            match self.call_work(
                "POST",
                &format!("/v1/indexes/{}/tags", st.index_id),
                Some(json!({ "branch": branch, "name": name })),
            ) {
                Ok(_) => {
                    self.msg = format!(
                        "已在提交 {} 打 tag V{name} 并发布。",
                        commit_short_id(&id)
                    );
                    st.tag_name.clear();
                    *action = Some(IndexDetailAction::Reload);
                }
                Err(e) => self.msg = format!("打 tag 失败：{e}"),
            }
        }
        if open_snapshot {
            *action = Some(IndexDetailAction::OpenSnapshot {
                commit_id: cid.clone(),
                label: snap_label,
            });
        }
        if let Some(p) = open_compare_from {
            *action = Some(IndexDetailAction::OpenCompare {
                a: p,
                b: cid.clone(),
            });
        }
        if toggle_pick {
            st.compare_pick = if pick.as_deref() == Some(cid.as_str()) {
                None
            } else {
                Some(cid)
            };
        }
    }

    fn index_published_versions(
        ui: &mut egui::Ui,
        st: &IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        ui.heading("历史版本");
        let tags = st.detail["tags"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if tags.is_empty() {
            return;
        }
        for tag in tags {
            card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!("V{}", s(tag, "name")))
                            .strong()
                            .color(palette_color(ACCENT_DEEP)),
                    );
                    ui.label(s(tag, "branch"));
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
                            branch: s(tag, "branch"),
                            id: s(tag, "commit_id"),
                        });
                    }
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("查看快照").size(12.5))
                                .fill(palette_color(BTN_BG))
                                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                        )
                        .clicked()
                    {
                        *action = Some(IndexDetailAction::OpenSnapshot {
                            commit_id: s(tag, "commit_id"),
                            label: format!("V{}", s(tag, "name")),
                        });
                    }
                });
                ui.label(
                    egui::RichText::new(s(tag, "commit_id"))
                        .small()
                        .color(palette_color(TEXT_WEAK)),
                );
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

/// The tag name the detail's 打 tag button falls back to
/// when its input is empty: the branch's highest existing
/// version bumped one minor (the prototype auto-names the
/// same way), or 1.0.0 when the branch has no tags yet.
/// Shared with the deck bar's 打 tag 发布新版本 button,
/// which always posts this suggestion (it has no name
/// input of its own).
pub(super) fn next_tag_name(detail: &Value, branch: &str) -> String {
    let mut best: Option<(u64, u64, u64)> = None;
    if let Some(tags) = detail["tags"].as_array() {
        for tag in tags {
            if s(tag, "branch") != branch {
                continue;
            }
            let name = s(tag, "name");
            let parts: Vec<&str> = name.split('.').collect();
            if parts.len() == 3 {
                if let (Ok(major), Ok(minor), Ok(patch)) = (
                    parts[0].parse::<u64>(),
                    parts[1].parse::<u64>(),
                    parts[2].parse::<u64>(),
                ) {
                    let version = (major, minor, patch);
                    if best.is_none_or(|current| version > current) {
                        best = Some(version);
                    }
                }
            }
        }
    }
    match best {
        Some((major, minor, _)) => format!("{major}.{}.0", minor + 1),
        None => "1.0.0".to_string(),
    }
}
