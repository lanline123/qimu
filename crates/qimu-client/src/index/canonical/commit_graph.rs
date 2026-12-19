use super::*;
use std::collections::HashMap;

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
        type Cached = (std::time::Instant, std::sync::Arc<Result<Value, String>>);
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.token.hash(&mut hasher);
        let key = ui.id().with((
            "graph-data", &self.server, hasher.finish(), self.active, index_id,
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
                    "GET", &format!("/v1/module-indexes/{index_id}/commit-graph"), None,
                ));
                ui.data_mut(|d| d.insert_temp(key, (std::time::Instant::now(), result.clone())));
                result
            }
        }
    }

    pub(super) fn canonical_commit_graph(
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
                empty_note(ui, &format!("无法读取提交图，请检查连接或服务器版本。{error}"));
                return;
            }
        };
        let Some(rows) = graph["commits"].as_array() else {
            empty_note(ui, "服务器未返回提交列表");
            return;
        };
        let current = self.index.canonical_branch.clone();
        let mut branches = Vec::new();
        let mut heads: HashMap<String, Vec<String>> = HashMap::new();
        for pair in graph["branches"].as_array().into_iter().flatten() {
            let Some(name) = pair[0].as_str() else { continue };
            branches.push(name.to_string());
            if let Some(head) = pair[1].as_str() {
                heads.entry(head.into()).or_default().push(name.to_string());
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} 次提交 · {} 条分支", rows.len(), branches.len()));
            if ui.button(format!("从 {current} 新建分支")).clicked() {
                actions.push(CanonicalAction::OpenBranchCreate { existing: branches.clone() });
            }
            if branches.len() > 1 && ui.button("合并分支").clicked() {
                actions.push(CanonicalAction::OpenMergeFace);
            }
        });
        if rows.is_empty() {
            empty_note(ui, "编辑条目后，首次提交将显示在这里。");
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
            palette_color(ACCENT), palette_color(CHIP_GREEN_FG),
            egui::Color32::from_rgb(157, 115, 213), egui::Color32::from_rgb(209, 135, 61),
        ];
        let color = |lane: usize| colors[lane % colors.len()];
        let width = (lanes.len() as f32 * 19.0 + 12.0).max(34.0);
        let height = 82.0;
        egui::ScrollArea::both().id_salt(("commits", index_id)).show(ui, |ui| {
            let origin = ui.cursor().min;
            let point = |lane: usize, i: usize| origin + egui::vec2(
                11.0 + lane as f32 * 19.0, i as f32 * height + 23.0);
            let size = egui::vec2(ui.available_width().max(width + 365.0), rows.len() as f32 * height);
            ui.allocate_space(size);
            for (i, row) in rows.iter().enumerate() {
                let lane = lanes[&s(row, "branch")];
                let node = point(lane, i);
                for key in ["parent_commit_id", "merge_parent_id"] {
                    let Some(&(other, j)) = positions.get(&s(row, key)) else { continue };
                    let end = point(other, j);
                    let stroke = egui::Stroke::new(1.8, color(if key == "merge_parent_id" { other } else { lane }));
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
                    egui::vec2(size.x - width, height - 3.0));
                if !ui.is_rect_visible(rect) { continue; }
                ui.painter().circle_filled(node, 5.0, color(lane));
                if id == published || heads.contains_key(&id) {
                    ui.painter().circle_stroke(node, 8.0, egui::Stroke::new(1.5, color(lane)));
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(&id), |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(color(lane), &branch);
                        if id == published { ui.strong("已发布"); }
                        let message = s(row, "message");
                        let short: String = id.chars().take(10).collect();
                        if ui.add(egui::Label::new(format!("{short}  {message}")).truncate().sense(egui::Sense::click()))
                            .on_hover_text(format!("{message}\n{id}")).clicked() {
                            actions.push(CanonicalAction::OpenHistoryList);
                            actions.push(CanonicalAction::OpenHistory(id.clone()));
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("快照").clicked() {
                            actions.push(CanonicalAction::OpenHistoryList);
                            actions.push(CanonicalAction::OpenHistory(id.clone()));
                        }
                        for (key, text) in [("parent_commit_id", "查看差异"), ("merge_parent_id", "对比合并来源")] {
                            if let Some(parent) = row[key].as_str() {
                                if ui.small_button(text).clicked() {
                                    actions.push(CanonicalAction::OpenHistoryList);
                                    actions.push(CanonicalAction::ToggleComparePick(parent.into()));
                                    actions.push(CanonicalAction::ToggleComparePick(id.clone()));
                                    actions.push(CanonicalAction::OpenCompare);
                                }
                            }
                        }
                        ui.label(egui::RichText::new(format!("{} · {}", s(row, "author"), fmt_time(row["created_ms"].as_i64().unwrap_or_default()))).weak());
                    });
                    ui.horizontal(|ui| {
                        for name in heads.get(&id).into_iter().flatten() {
                            if ui.selectable_label(name == &current, format!("分支头 · {name}"))
                                .on_hover_text("切换到此分支").clicked() {
                                actions.push(CanonicalAction::SwitchBranch(name.clone()));
                            }
                        }
                    });
                });
            }
        });
    }
}
