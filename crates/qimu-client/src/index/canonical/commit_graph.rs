use super::*;
use std::collections::HashMap;

pub(super) fn release_tag(row: &Value) -> Option<&str> {
    row["tag"]
        .as_str()
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
}

/// The tag the named branch holds on this commit, if any.
/// Tags are per (branch, commit): a commit created on main
/// and tagged from dev has a dev tag the branch-blind `tag`
/// field cannot attribute, so branch-scoped faces (history
/// list, tag picker) must ask per branch or they read the
/// commit as untagged on the very branch that tagged it.
pub(super) fn release_tag_for<'a>(row: &'a Value, branch: &str) -> Option<&'a str> {
    if let Some(tags) = row["tags"].as_array() {
        return tags.iter()
            .find(|t| t["branch"].as_str() == Some(branch))
            .and_then(|t| t["tag"].as_str())
            .map(str::trim)
            .filter(|tag| !tag.is_empty());
    }
    // Older server without the per-branch list: only the
    // commit's own branch can claim the plain tag field.
    if row["branch"].as_str() == Some(branch) {
        release_tag(row)
    } else {
        None
    }
}

// Keep the full graph for ancestry and publishing. Only the rows rendered
// as versions are filtered, including in the topology view.
fn tagged_rows(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .filter(|row| release_tag(row).is_some())
        .collect()
}

fn tagged_ancestor<'a>(by_id: &HashMap<&'a str, &'a Value>, mut id: &'a str) -> Option<&'a str> {
    for _ in 0..by_id.len() {
        let row = by_id.get(id)?;
        if release_tag(row).is_some() {
            return Some(id);
        }
        id = row["parent_commit_id"].as_str()?;
    }
    None
}

impl App {
    /// Shared commit-graph read (audit B5): one cached copy
    /// for the graph / lineage / compare faces instead of a
    /// synchronous re-read every frame (or every 3 s).
    /// Successes stand 30 s, failures 3 s; the graph face's
    /// refresh button forces a re-read. The cache key holds
    /// a hash of the session token, never the token itself.
    pub(super) fn canonical_commit_graph_cached(
        &self,
        ui: &mut egui::Ui,
        index_id: &str,
        force_refresh: bool,
    ) -> std::sync::Arc<Result<Value, String>> {
        self.canonical_panel_cached(ui, index_id, "commit-graph", force_refresh)
    }

    pub(super) fn canonical_panel_cached(
        &self,
        ui: &mut egui::Ui,
        index_id: &str,
        panel: &str,
        force_refresh: bool,
    ) -> std::sync::Arc<Result<Value, String>> {
        type Cached = (std::time::Instant, std::sync::Arc<Result<Value, String>>);
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.token.hash(&mut hasher);
        // A busy local store yields no stamp; keying on that
        // None would flip the cache key back and forth and
        // force a synchronous re-read on contended frames.
        // Reuse the last stamp seen for this session instead.
        let stamp_key = egui::Id::new(("graph-stamp", &self.server, hasher.finish(), self.active));
        let stamp = match self.local_change_stamp() {
            Some(stamp) => {
                ui.data_mut(|d| d.insert_temp(stamp_key, stamp));
                Some(stamp)
            }
            None => ui.data_mut(|d| d.get_temp::<(u64, i64)>(stamp_key)),
        };
        let key = egui::Id::new((
            "graph-data",
            panel,
            &self.server,
            hasher.finish(),
            self.active,
            index_id,
            &self.index.canonical_branch,
            stamp,
        ));
        let cached = ui.data_mut(|d| d.get_temp::<Cached>(key));
        match cached {
            Some((when, result))
                if !force_refresh
                    && canonical_cache_fresh(result.is_ok(), when.elapsed().as_secs(), 30) =>
            {
                result
            }
            _ => {
                let result = std::sync::Arc::new(self.call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/{panel}"),
                    None,
                ));
                ui.data_mut(|d| d.insert_temp(key, (std::time::Instant::now(), result.clone())));
                result
            }
        }
    }

    fn full_commit_topology(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let refresh = ui.small_button("刷新提交图").clicked();
        let response = self.canonical_commit_graph_cached(ui, index_id, refresh);
        let graph = match response.as_ref() {
            Ok(graph) => graph,
            Err(error) => {
                empty_note(
                    ui,
                    &format!("无法读取提交图，请检查连接或服务器版本。{error}"),
                );
                return;
            }
        };
        let Some(rows) = graph["commits"].as_array() else {
            empty_note(ui, "服务器未返回提交列表");
            return;
        };
        let by_id: HashMap<_, _> = rows
            .iter()
            .filter_map(|row| Some((row["id"].as_str()?, row)))
            .collect();
        let rows = tagged_rows(rows);
        let current = self.index.canonical_branch.clone();
        let mut branches = Vec::new();
        let mut heads: HashMap<String, Vec<String>> = HashMap::new();
        for pair in graph["branches"].as_array().into_iter().flatten() {
            let Some(name) = pair[0].as_str() else {
                continue;
            };
            branches.push(name.to_string());
            if let Some(head) = pair[1].as_str() {
                heads.entry(head.into()).or_default().push(name.to_string());
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{} 个标签版本 · {} 条分支",
                rows.len(),
                branches.len()
            ));
            if ui.button(format!("从 {current} 新建分支")).clicked() {
                actions.push(CanonicalAction::OpenBranchCreate {
                    existing: branches.clone(),
                });
            }
            if branches.len() > 1 && ui.button("合并分支").clicked() {
                actions.push(CanonicalAction::OpenMergeFace);
            }
        });
        if rows.is_empty() {
            // The 打 Tag entry only exists when the server
            // supports commit actions; pointing an old-server
            // user at it sends them to a seat that is not
            // there (audit fix).
            empty_note(
                ui,
                if graph["commit_actions"] == true {
                    "暂无已打 Tag 的版本。请返回提交列表，选择「打 Tag」。"
                } else {
                    "暂无已打 Tag 的版本。当前服务端版本不支持打 Tag，请升级服务端后再试。"
                },
            );
            return;
        }
        let published = s(graph, "published");
        let mut positions = HashMap::new();
        let mut lanes = HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            let next = lanes.len();
            let lane = *lanes.entry(s(row, "branch")).or_insert(next);
            positions.insert(s(row, "id"), (lane, i));
        }
        let colors = [
            palette_color(ACCENT),
            palette_color(CHIP_GREEN_FG),
            egui::Color32::from_rgb(157, 115, 213),
            egui::Color32::from_rgb(209, 135, 61),
        ];
        let color = |lane: usize| colors[lane % colors.len()];
        let width = (lanes.len() as f32 * 19.0 + 12.0).max(34.0);
        let height = 82.0;
        egui::ScrollArea::both()
            .id_salt(("commits", index_id))
            .show(ui, |ui| {
                let origin = ui.cursor().min;
                let point = |lane: usize, i: usize| {
                    origin + egui::vec2(11.0 + lane as f32 * 19.0, i as f32 * height + 23.0)
                };
                let size = egui::vec2(
                    ui.available_width().max(width + 365.0),
                    rows.len() as f32 * height,
                );
                ui.allocate_space(size);
                for (i, row) in rows.iter().enumerate() {
                    let lane = lanes[&s(row, "branch")];
                    let node = point(lane, i);
                    for key in ["parent_commit_id", "merge_parent_id"] {
                        let Some(ancestor) =
                            row[key].as_str().and_then(|id| tagged_ancestor(&by_id, id))
                        else {
                            continue;
                        };
                        let Some(&(other, j)) = positions.get(ancestor) else {
                            continue;
                        };
                        let end = point(other, j);
                        let stroke = egui::Stroke::new(
                            1.8,
                            color(if key == "merge_parent_id" {
                                other
                            } else {
                                lane
                            }),
                        );
                        let bend = if key == "merge_parent_id" {
                            egui::pos2(end.x, node.y + 18.0)
                        } else {
                            egui::pos2(node.x, end.y - 18.0)
                        };
                        ui.painter().line_segment([node, bend], stroke);
                        ui.painter().line_segment([bend, end], stroke);
                    }
                }
                for (i, row) in rows.iter().enumerate() {
                    let id = s(row, "id");
                    let branch = s(row, "branch");
                    let lane = lanes[&branch];
                    let node = point(lane, i);
                    let rect = egui::Rect::from_min_size(
                        origin + egui::vec2(width, i as f32 * height),
                        egui::vec2(size.x - width, height - 3.0),
                    );
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    ui.painter().circle_filled(node, 5.0, color(lane));
                    if id == published || heads.contains_key(&id) {
                        ui.painter()
                            .circle_stroke(node, 8.0, egui::Stroke::new(1.5, color(lane)));
                    }
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(&id), |ui| {
                        ui.horizontal(|ui| {
                            ui.colored_label(color(lane), &branch);
                            if id == published {
                                ui.strong("已发布");
                            }
                            let message = s(row, "message");
                            let short = release_tag(row).unwrap_or_default();
                            if ui
                                .add(
                                    egui::Label::new(format!("{short}  {message}"))
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(format!("{message}\n{id}"))
                                .clicked()
                            {
                                actions.push(CanonicalAction::OpenHistoryList);
                                actions.push(CanonicalAction::OpenHistory(id.clone()));
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button("快照").clicked() {
                                actions.push(CanonicalAction::OpenHistoryList);
                                actions.push(CanonicalAction::OpenHistory(id.clone()));
                            }
                            for (key, text) in [
                                ("parent_commit_id", "查看差异"),
                                ("merge_parent_id", "对比合并来源"),
                            ] {
                                if let Some(parent) = row[key].as_str() {
                                    if ui.small_button(text).clicked() {
                                        actions.push(CanonicalAction::OpenHistoryList);
                                        actions.push(CanonicalAction::ToggleComparePick(
                                            parent.into(),
                                        ));
                                        actions
                                            .push(CanonicalAction::ToggleComparePick(id.clone()));
                                        actions.push(CanonicalAction::OpenCompare);
                                    }
                                }
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    s(row, "author"),
                                    fmt_time(row["created_ms"].as_i64().unwrap_or_default())
                                ))
                                .weak(),
                            );
                        });
                        ui.horizontal(|ui| {
                            for name in heads.get(&id).into_iter().flatten() {
                                if ui
                                    .selectable_label(name == &current, format!("分支头 · {name}"))
                                    .on_hover_text("切换到此分支")
                                    .clicked()
                                {
                                    actions.push(CanonicalAction::SwitchBranch(name.clone()));
                                }
                            }
                        });
                    });
                }
            });
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(10).collect()
}

fn delta_label(commit: &Value) -> String {
    let Some(count) = commit["entry_count"].as_i64() else {
        return String::new();
    };
    let previous = i(commit, "previous_count");
    if commit["parent_commit_id"].is_null() {
        format!("初始提交 · {count} 个条目")
    } else if count != previous {
        format!("条目 {previous} → {count}")
    } else if commit["merge_parent_id"].is_string() {
        format!("合并分支 · {count} 个条目")
    } else {
        format!("{count} 个条目")
    }
}

fn diff_summary(diff: &Value) -> String {
    let mut parts = Vec::new();
    for (key, label) in [
        ("added", "新增"),
        ("removed", "移除"),
        ("moved", "移动"),
        ("slot_changes", "版本或策略变更"),
        ("page_order_changes", "页序调整"),
    ] {
        let n = diff[key].as_array().map_or(0, Vec::len);
        if n > 0 {
            parts.push(format!("{label} {n}"));
        }
    }
    if parts.is_empty() {
        "条目无变化".into()
    } else {
        parts.join(" · ")
    }
}

fn commit_row(
    ui: &mut egui::Ui,
    row: &Value,
    selected: bool,
    published: bool,
    heads: Option<&Vec<String>>,
) -> bool {
    use egui::{vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let painter = ui.painter();
    let branch = s(row, "branch");
    let side = branch != "main";
    let amber = palette_color(CHIP_ORANGE_FG);
    if selected || r.has_focus() {
        painter.rect_filled(rect, 6.0, SEL_BG);
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    } else if r.hovered() {
        painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
    }
    let at = |x, y| rect.min + vec2(x, y);
    for (x, color) in [(24.0, ACCENT), (48.0, amber)] {
        if x == 48.0 && !side {
            continue;
        }
        painter.line_segment(
            [at(x, 0.0), at(x, 58.0)],
            Stroke::new(2.0, color.gamma_multiply(0.5)),
        );
    }
    let dot = at(if side { 48.0 } else { 24.0 }, 26.0);
    painter.circle_filled(dot, 6.0, if side { amber } else { ACCENT });
    painter.circle_stroke(dot, 5.0, Stroke::new(2.0, palette_color(PANEL_BG)));

    let msg = s(row, "message");
    let title = if msg.trim().is_empty() {
        "未填写提交说明"
    } else {
        &msg
    };
    let tag = release_tag(row).unwrap_or_default().to_owned();
    let mut chips = Vec::new();
    if !tag.is_empty() {
        chips.push((tag, palette_color(TEXT_MAIN), palette_color(APP_BG)));
    }
    if side {
        chips.push((format!("分支 {branch}"), CHIP_ORANGE_BG, amber));
    }
    if published {
        chips.push((
            "已发布".to_string(),
            CHIP_GREEN_BG,
            palette_color(CHIP_GREEN_FG),
        ));
    }
    let title_galley = painter.layout_no_wrap(
        title.to_owned(),
        FontId::proportional(14.0),
        palette_color(TEXT_MAIN),
    );
    let available = (rect.width() - 84.0).max(1.0);
    let badge_width = chips
        .iter()
        .map(|(label, _, _)| {
            painter
                .layout_no_wrap(label.clone(), FontId::proportional(11.0), Color32::WHITE)
                .size()
                .x
                + 20.0
        })
        .sum::<f32>();
    let limit = (available - badge_width).max(available * 0.4);
    let title_width = title_galley.size().x.min(limit);
    let top = at(74.0, 9.0);
    painter
        .with_clip_rect(Rect::from_min_size(top, vec2(title_width, 20.0)))
        .galley(top, title_galley, palette_color(TEXT_MAIN));
    let mut x = 74.0 + title_width + 6.0;
    let clip = painter.with_clip_rect(rect.shrink(4.0));
    for (label, bg, fg) in chips {
        let text = painter.layout_no_wrap(label, FontId::proportional(11.0), fg);
        let chip = Rect::from_min_size(at(x, 9.0), vec2(text.size().x + 14.0, 18.0));
        clip.rect_filled(chip, 6.0, bg);
        clip.galley(chip.center() - text.size() * 0.5, text, fg);
        x = chip.right() + 6.0;
    }
    let id = s(row, "id");
    let meta = format!(
        "{} · {} · {} · {}",
        short_id(&id),
        s(row, "author"),
        fmt_time(i(row, "created_ms")),
        delta_label(row)
    );
    clip.text(
        at(74.0, 39.0),
        Align2::LEFT_CENTER,
        &meta,
        FontId::proportional(12.5),
        palette_color(TEXT_FAINT),
    );
    let tip = match heads {
        Some(names) => format!("{title}\\n{meta}\\n分支头 · {}", names.join("、")),
        None => format!("{title}\\n{meta}"),
    };
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

impl App {
    pub(super) fn canonical_commit_graph(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let key = ui
            .id()
            .with(("selected-commit", index_id, &self.server, self.active));
        let topology = key.with("topology");
        let mut full = ui
            .data_mut(|d| d.get_temp::<bool>(topology))
            .unwrap_or(false);
        let refresh_key = key.with("refresh");
        let mut refresh = ui
            .data_mut(|d| d.remove_temp::<bool>(refresh_key))
            .unwrap_or(false);
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(
                    full,
                    if full {
                        "返回提交列表"
                    } else {
                        "分支拓扑"
                    },
                )
                .clicked()
            {
                full = !full;
                ui.data_mut(|d| d.insert_temp(topology, full));
            }
            if !full && ui.small_button("刷新").clicked() {
                refresh = true;
            }
        });
        if full {
            self.full_commit_topology(ui, index_id, actions);
            return;
        }
        let response = self.canonical_commit_graph_cached(ui, index_id, refresh);
        let graph = match response.as_ref() {
            Ok(g) => g,
            Err(e) => return empty_note(ui, &format!("提交图读取失败：{e}")),
        };
        let Some(rows) = graph["commits"].as_array().filter(|r| !r.is_empty()) else {
            return empty_note(ui, "编辑条目后，首次提交将显示在这里。");
        };
        let all_rows = rows;
        if graph["commit_actions"] == true {
            self.commit_tag_picker(ui, index_id, all_rows, key, refresh_key);
        }
        let rows = tagged_rows(all_rows);
        if rows.is_empty() {
            // Same split as the topology empty state: with
            // commit actions the picker above is the way in;
            // without them there is no entry to point at, so
            // name the server upgrade instead (audit fix).
            return empty_note(
                ui,
                if graph["commit_actions"] == true {
                    "暂无已打 Tag 的版本。可在上方选择「打 Tag」。"
                } else {
                    "暂无已打 Tag 的版本。当前服务端版本不支持打 Tag，请升级服务端后再试。"
                },
            );
        }
        let mut heads: HashMap<String, Vec<String>> = HashMap::new();
        let mut branches = Vec::new();
        let mut head = None;
        for pair in graph["branches"].as_array().into_iter().flatten() {
            let Some(name) = pair[0].as_str() else {
                continue;
            };
            branches.push(name.to_owned());
            if let Some(id) = pair[1].as_str() {
                if name == self.index.canonical_branch {
                    head = Some(id);
                }
                heads
                    .entry(id.to_owned())
                    .or_default()
                    .push(name.to_owned());
            }
        }
        let selection = key.with(&self.index.canonical_branch);
        let old = ui.data_mut(|d| d.get_temp::<String>(selection));
        let mut selected = old
            .as_deref()
            .and_then(|want| rows.iter().position(|row| row["id"].as_str() == Some(want)))
            .or_else(|| {
                let by_id = all_rows
                    .iter()
                    .filter_map(|row| Some((row["id"].as_str()?, row)))
                    .collect();
                let nearest = tagged_ancestor(&by_id, head?)?;
                rows.iter()
                    .position(|row| row["id"].as_str() == Some(nearest))
            });
        let published = graph["published"].as_str();
        let available = ui.available_height();
        if graph["truncated"] == true {
            ui.weak("仅显示最近 5000 条提交。");
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt(("commit-rows", index_id))
                .max_height((available * 0.56).max(58.0))
                .show_rows(ui, 58.0, rows.len(), |ui, range| {
                    for n in range {
                        let row = &rows[n];
                        let id = row["id"].as_str().unwrap_or_default();
                        if commit_row(
                            ui,
                            row,
                            selected == Some(n),
                            published == Some(id),
                            heads.get(id),
                        ) {
                            selected = Some(n);
                        }
                    }
                });
        });
        let Some(selected) = selected else {
            ui.add_space(10.0);
            empty_note(
                ui,
                if head.is_none() {
                    "当前分支尚无提交。点击上方任意提交可查看其详情。"
                } else {
                    "当前分支暂无可见的标签版本。点击上方任意版本可查看详情。"
                },
            );
            return;
        };
        let row = &rows[selected];
        let id = s(row, "id");
        if old.as_ref() != Some(&id) {
            ui.data_mut(|d| d.insert_temp(selection, id.clone()));
        }
        let detail_key = key.with(&id);
        let summary_key = detail_key.with("summary");
        // Successes stand until refresh; a failure is cached
        // only briefly (the graph cache's 3 s failure TTL) so
        // it neither sticks forever nor re-reads every frame.
        type SummaryCache = (std::time::Instant, Option<String>);
        let cached = ui.data_mut(|d| d.get_temp::<SummaryCache>(summary_key));
        let mut summary = match &cached {
            Some((_, value)) if value.is_some() => value.clone(),
            _ => None,
        };
        let failure_fresh = matches!(
            &cached,
            Some((when, None)) if when.elapsed().as_secs() < 3
        );
        if refresh || (summary.is_none() && !failure_fresh) {
            summary = if let Some(parent) = row["parent_commit_id"].as_str() {
                self.call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/compare?from={parent}&to={id}"),
                    None,
                )
                .ok()
                .filter(|v| v["diff"].is_object())
                .map(|v| diff_summary(&v["diff"]))
            } else {
                Some(delta_label(row))
            };
            ui.data_mut(|d| {
                d.insert_temp(summary_key, (std::time::Instant::now(), summary.clone()))
            });
        }
        ui.add_space(10.0);
        egui::ScrollArea::vertical()
            .id_salt(("commit-detail", &id))
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(palette_color(PANEL_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                release_tag(row).unwrap_or_default(),
                                s(row, "message")
                            ))
                            .strong()
                            .size(14.0),
                        );
                        ui.label(format!(
                            "变更：{}",
                            summary.as_deref().unwrap_or("读取失败，请刷新重试")
                        ));
                        let tag = release_tag(row).unwrap_or_default();
                        let count = row["entry_count"]
                            .as_i64()
                            .map(|n| format!("{n} 个条目"))
                            .unwrap_or_else(|| "查看快照".into());
                        ui.label(format!(
                            "条目快照：{count} · 分支：{} · {}",
                            s(row, "branch"),
                            format!("Tag {tag}")
                        ));
                        ui.add_space(6.0);
                        let supported = graph["commit_actions"] == true;
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(supported, egui::Button::new("从此提交拉分支"))
                                .clicked()
                            {
                                actions.push(CanonicalAction::ForkCommit {
                                    commit: id.clone(),
                                    existing: branches,
                                });
                            }
                            if btn_default(ui, "快照").clicked() {
                                actions.push(CanonicalAction::OpenHistory(id.clone()));
                            }
                            for (field, label) in [
                                ("parent_commit_id", "查看差异"),
                                ("merge_parent_id", "对比合并来源"),
                            ] {
                                if let Some(parent) = row[field].as_str() {
                                    if btn_default(ui, label).clicked() {
                                        actions.push(CanonicalAction::OpenHistoryList);
                                        actions.push(CanonicalAction::ToggleComparePick(
                                            parent.into(),
                                        ));
                                        actions
                                            .push(CanonicalAction::ToggleComparePick(id.clone()));
                                        actions.push(CanonicalAction::OpenCompare);
                                    }
                                }
                            }
                        });
                        if !supported {
                            ui.weak("请更新服务器以启用指定提交拉分支和标签发布。");
                        }
                    });
            });
    }
}

impl App {
    fn commit_tag_picker(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        rows: &[Value],
        key: egui::Id,
        refresh_key: egui::Id,
    ) {
        let draft_key = key.with(("new-tag", &self.index.canonical_branch));
        let mut draft = ui.data_mut(|d| d.get_temp::<(String, String)>(draft_key));
        ui.menu_button("打 Tag", |ui| {
            let mut any = false;
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for row in rows.iter().filter(|row| {
                        release_tag_for(row, &self.index.canonical_branch).is_none()
                    }) {
                        let Some(id) = row["id"].as_str() else {
                            continue;
                        };
                        any = true;
                        let label = format!(
                            "{} · {} · {}",
                            s(row, "branch"),
                            short_id(id),
                            s(row, "message")
                        );
                        if ui.button(label).clicked() {
                            draft = Some((id.into(), String::new()));
                            ui.close();
                        }
                    }
                });
            if !any {
                ui.weak("所有提交都已有 Tag。");
            }
        });
        let Some((id, mut text)) = draft else { return };
        let Some(row) = rows
            .iter()
            .find(|r| r["id"] == id
                && release_tag_for(r, &self.index.canonical_branch).is_none())
        else {
            ui.data_mut(|d| d.remove::<(String, String)>(draft_key));
            return;
        };
        ui.label(format!(
            "{} · {} · {}",
            s(row, "branch"),
            short_id(&id),
            s(row, "message")
        ));
        ui.weak("为此提交创建历史版本，保留当前钉板和演示。");
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut text)
                    .hint_text("版本标签，例如 V1.2.0")
                    .char_limit(32),
            );
            if ui
                .add_enabled(!text.trim().is_empty(), egui::Button::new("创建历史版本"))
                .clicked()
            {
                let body = json!({"commit_id":id,"tag":text.trim()});
                match self.call_work(
                    "POST",
                    &format!("/v1/module-indexes/{index_id}/tags"),
                    Some(body),
                ) {
                    Ok(v) if v["commit_id"] == id && v["tag"] == text.trim() => {
                        close = true;
                        self.msg = format!("已创建历史版本 {}", text.trim());
                        ui.data_mut(|d| d.insert_temp(refresh_key, true));
                        ui.ctx().request_repaint();
                    }
                    Ok(_) => self.msg = "创建结果未确认，请刷新核对".into(),
                    Err(e) => self.msg = format!("创建失败：{e}"),
                }
            }
            if btn_default(ui, "取消").clicked() {
                close = true;
            }
        });
        ui.data_mut(|d| {
            if close {
                d.remove::<(String, String)>(draft_key);
            } else {
                d.insert_temp(draft_key, (id, text));
            }
        });
    }
}

#[cfg(test)]
mod tag_tests {
    use super::*;

    #[test]
    fn only_nonblank_tags_become_versions_and_hidden_parents_connect() {
        let rows = [
            json!({"id":"head", "parent_commit_id":"space"}),
            json!({"id":"space", "tag":"  ", "parent_commit_id":"empty"}),
            json!({"id":"empty", "tag":"", "parent_commit_id":"pin"}),
            json!({"id":"pin", "tag":null, "parent_commit_id":"release"}),
            json!({"id":"release", "tag":" V1.0.0 "}),
            json!({"id":"cycle", "parent_commit_id":"cycle"}),
        ];
        let visible = tagged_rows(&rows);
        assert_eq!(visible.len(), 1);
        assert_eq!(release_tag(visible[0]), Some("V1.0.0"));
        let by_id = rows
            .iter()
            .map(|r| (r["id"].as_str().unwrap(), r))
            .collect();
        assert_eq!(tagged_ancestor(&by_id, "head"), Some("release"));
        assert_eq!(tagged_ancestor(&by_id, "missing"), None);
        assert_eq!(tagged_ancestor(&by_id, "cycle"), None);
    }

    #[test]
    fn per_branch_tag_resolves_for_the_standing_branch() {
        // Created on main, tagged from dev only.
        let row = json!({"id":"c1", "branch":"main", "tag":"v1.0.0",
            "tags":[{"branch":"dev","tag":"v1.0.0"}]});
        assert_eq!(release_tag_for(&row, "dev"), Some("v1.0.0"));
        assert_eq!(release_tag_for(&row, "main"), None);
        let both = json!({"id":"c1", "branch":"main", "tag":"v1.0.0",
            "tags":[{"branch":"dev","tag":"v2.0.0"},{"branch":"main","tag":"v1.0.0"}]});
        assert_eq!(release_tag_for(&both, "dev"), Some("v2.0.0"));
        assert_eq!(release_tag_for(&both, "main"), Some("v1.0.0"));
        // Older server shape: plain tag belongs to its branch.
        let legacy = json!({"id":"c1", "branch":"main", "tag":"v1.0.0"});
        assert_eq!(release_tag_for(&legacy, "main"), Some("v1.0.0"));
        assert_eq!(release_tag_for(&legacy, "dev"), None);
    }
}
