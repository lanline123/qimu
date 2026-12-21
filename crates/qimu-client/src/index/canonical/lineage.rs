//! Index lineage. Mainline positions follow first parents, never merge parents.
use super::*;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use std::collections::{BTreeMap, HashMap, HashSet};

const COLORS: [Color32; 7] = [
    ACCENT,
    Color32::from_rgb(63, 174, 116),
    Color32::from_rgb(139, 92, 246),
    Color32::from_rgb(224, 145, 58),
    Color32::from_rgb(242, 85, 90),
    Color32::from_rgb(14, 165, 233),
    Color32::from_rgb(217, 70, 239),
];

struct Lane<'a> {
    name: &'a str,
    head: &'a str,
    fork: Option<usize>,
    parent: Option<&'a str>,
    count: usize,
    color: Color32,
}

struct Network<'a> {
    main: Vec<&'a str>,
    commits: HashMap<&'a str, &'a Value>,
    lanes: Vec<Lane<'a>>,
}

fn network(graph: &Value) -> Network<'_> {
    let heads: BTreeMap<_, _> = graph["branches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| Some((pair[0].as_str()?, pair[1].as_str().unwrap_or_default())))
        .collect();
    let commits: HashMap<_, _> = graph["commits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c["id"].as_str()?, c)))
        .collect();
    let mut id = heads.get("main").copied().unwrap_or_default();
    let mut main = Vec::new();
    let mut seen = HashSet::new();
    while let Some(row) = commits.get(id) {
        if !seen.insert(id) {
            break;
        }
        main.push(id);
        id = row["parent_commit_id"].as_str().unwrap_or_default();
    }
    main.reverse();
    let positions: HashMap<_, _> = main.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let mut lanes = Vec::new();
    for (&name, &head) in &heads {
        if name == "main" {
            continue;
        }
        let mut id = head;
        let mut count = 0;
        let mut parent = None;
        seen.clear();
        while !positions.contains_key(id) && seen.insert(id) {
            let Some(row) = commits.get(id) else { break };
            let owner = row["branch"].as_str().unwrap_or_default();
            if owner == name {
                count += 1;
            } else if !owner.is_empty() && parent.is_none() {
                parent = Some(owner);
            }
            id = row["parent_commit_id"].as_str().unwrap_or_default();
        }
        lanes.push(Lane {
            name,
            head,
            fork: positions.get(id).copied(),
            parent,
            count,
            color: COLORS[(lanes.len() + 1) % COLORS.len()],
        });
    }
    Network {
        main,
        commits,
        lanes,
    }
}

fn version_label(net: &Network<'_>, id: &str) -> String {
    let tag = net.commits[id]["tag"].as_str().unwrap_or_default();
    if tag.is_empty() {
        short(id)
    } else {
        tag.to_owned()
    }
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

fn pill(
    ui: &mut egui::Ui,
    rect: Rect,
    identity: (&str, &str),
    label: &str,
    color: Color32,
    selected: bool,
) -> egui::Response {
    let r = ui
        .interact(rect, ui.id().with(identity), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if r.hovered() {
        color.lerp_to_gamma(Color32::WHITE, 0.15)
    } else {
        color
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    if selected || r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            9.0,
            Stroke::new(1.5, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        Color32::WHITE,
    );
    r
}

fn timeline(
    ui: &mut egui::Ui,
    net: &Network<'_>,
    current: &str,
    focus: Option<usize>,
    actions: &mut Vec<CanonicalAction>,
) -> Option<usize> {
    let mut picked = None;
    let mut right = 27.0;
    // Label widths are laid out once per mainline shape and
    // cached; re-laying-out up to 5000 labels every frame is
    // the timeline's standing cost. The fingerprint covers
    // every commit id and its label, so a new commit or a new
    // tag re-lays-out exactly once.
    let label_texts: Vec<String> = net.main.iter().map(|id| version_label(net, id)).collect();
    let fingerprint = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (id, label) in net.main.iter().zip(&label_texts) {
            id.hash(&mut hasher);
            label.hash(&mut hasher);
        }
        hasher.finish()
    };
    type LabelCache = (u64, std::sync::Arc<Vec<f32>>);
    let cache_key = ui.id().with("timeline-label-widths");
    let widths = match ui.data_mut(|d| d.get_temp::<LabelCache>(cache_key)) {
        Some((seen, widths)) if seen == fingerprint && widths.len() == label_texts.len() => widths,
        _ => {
            let widths: Vec<f32> = label_texts
                .iter()
                .map(|label| {
                    ui.painter()
                        .layout_no_wrap(label.clone(), FontId::proportional(11.0), Color32::WHITE)
                        .size()
                        .x
                        .max(58.0)
                        + 16.0
                })
                .collect();
            let widths = std::sync::Arc::new(widths);
            ui.data_mut(|d| d.insert_temp(cache_key, (fingerprint, widths.clone())));
            widths
        }
    };
    let labels: Vec<_> = label_texts
        .into_iter()
        .zip(widths.iter())
        .map(|(label, &w)| {
            let center = right + w / 2.0;
            right += w + 38.0;
            (label, center, w)
        })
        .collect();
    let x = |n: usize| labels.get(n).map_or(64.0, |l| l.1);
    let end = x(net.main.len().saturating_sub(1));
    let mut width = right + 20.0;
    let mut rows = Vec::new();
    for lane in &net.lanes {
        let start = lane
            .fork
            .map(|n| x(n) + labels[n].2 / 2.0 + 26.0)
            .unwrap_or(40.0);
        let last = start + 14.0 + 22.0 * lane.count.clamp(1, 8).saturating_sub(1) as f32;
        let w = ui
            .painter()
            .layout_no_wrap(
                lane.name.to_owned(),
                FontId::proportional(11.0),
                Color32::WHITE,
            )
            .size()
            .x
            + 18.0;
        width = width.max(last + 29.0 + w);
        rows.push((lane, start, last, w));
    }
    egui::ScrollArea::horizontal()
        .id_salt("timeline")
        .show(ui, |ui| {
            let base = ui
                .allocate_space(vec2(width, 66.0 + 34.0 * rows.len() as f32))
                .1
                .min;
            let pt = |a, b| base + vec2(a, b);
            ui.painter().text(
                pt(54.0, 14.0),
                Align2::RIGHT_CENTER,
                "main",
                FontId::proportional(11.0),
                palette_color(TEXT_WEAK),
            );
            if net.main.len() > 1 {
                ui.painter().line_segment(
                    [pt(x(0), 26.0), pt(end, 26.0)],
                    Stroke::new(2.0, ACCENT.gamma_multiply(0.45)),
                );
            }
            for (i, id) in net.main.iter().enumerate() {
                let rect = Rect::from_center_size(pt(x(i), 26.0), vec2(labels[i].2, 18.0));
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let active = focus == Some(i);
                let color = if focus.is_some_and(|f| i > f) {
                    ACCENT.gamma_multiply(0.35)
                } else {
                    ACCENT
                };
                if pill(ui, rect, ("commit", id), &labels[i].0, color, active)
                    .on_hover_text(format!(
                        "{} · {}",
                        s(net.commits[id], "message"),
                        if net.lanes.is_empty() {
                            "查看这个版本"
                        } else {
                            "点击定位到该时点"
                        }
                    ))
                    .clicked()
                {
                    picked = Some(i);
                }
            }
            for (i, (lane, start, last, w)) in rows.into_iter().enumerate() {
                let y = 26.0 + 34.0 * (i + 1) as f32;
                let rect = Rect::from_min_size(pt(last + 9.0, y - 9.5), vec2(w, 19.0));
                let r = pill(
                    ui,
                    rect,
                    ("branch", lane.name),
                    lane.name,
                    lane.color,
                    lane.name == current,
                );
                let hot = ui
                    .ctx()
                    .animate_bool_with_time(r.id.with("hot"), r.hovered(), 0.18);
                if r.on_hover_text("点击定位并切换分支").clicked() {
                    actions.push(CanonicalAction::SwitchBranch(lane.name.to_owned()));
                }
                let stroke = Stroke::new(2.0 + 2.0 * hot, lane.color);
                if lane.fork.is_some() {
                    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                        [
                            pt(start - 22.0, 26.0),
                            pt(start - 8.0, 26.0),
                            pt(start - 14.0, y),
                            pt(start, y),
                        ],
                        false,
                        Color32::TRANSPARENT,
                        stroke,
                    );
                    ui.painter().add(curve);
                }
                ui.painter().line_segment(
                    [pt(start, y), pt(last, y)],
                    Stroke::new(stroke.width, lane.color.gamma_multiply(0.5 + 0.5 * hot)),
                );
                for j in 0..lane.count.min(8) {
                    ui.painter().circle_filled(
                        pt(start + 14.0 + 22.0 * j as f32, y),
                        4.0,
                        lane.color,
                    );
                }
            }
        });
    picked
}

fn badge(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(CHIP_ORANGE_FG)
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .strong()
                    .size(10.5)
                    .color(Color32::WHITE),
            );
        });
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let rect = ui.allocate_space(vec2(9.0, 9.0)).1;
    ui.painter().circle_filled(rect.center(), 4.5, color);
}

enum Hit {
    Locate,
    Open,
}

fn tree_row(
    ui: &mut egui::Ui,
    title: &str,
    note: &str,
    color: Color32,
    marker: &str,
    selected: bool,
    action: &str,
) -> (egui::Response, Option<Hit>) {
    let mut hit = None;
    let mut area = Rect::NOTHING;
    let row = egui::Frame::new()
        .fill(palette_color(if selected { SEL_BG } else { HOVER_BG }))
        .stroke(if selected {
            Stroke::new(2.0, ACCENT)
        } else {
            Stroke::new(1.0, palette_color(LINE_34))
        })
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let narrow = ui.available_width() < 390.0;
            ui.horizontal(|ui| {
                dot(ui, color);
                let w = if narrow {
                    ui.available_width()
                } else {
                    ui.available_width() - 205.0
                };
                area = ui
                    .allocate_ui_with_layout(
                        vec2(w, 34.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(
                                egui::Label::new(egui::RichText::new(title).strong().size(13.0))
                                    .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(note)
                                        .size(11.5)
                                        .color(palette_color(TEXT_FAINT)),
                                )
                                .truncate(),
                            )
                            .on_hover_text(note);
                        },
                    )
                    .response
                    .rect;
                if !narrow {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn_default(ui, action).clicked() {
                            hit = Some(Hit::Open);
                        }
                        if !marker.is_empty() {
                            badge(ui, marker);
                        }
                    });
                }
            });
            if narrow {
                ui.horizontal_wrapped(|ui| {
                    if !marker.is_empty() {
                        badge(ui, marker);
                    }
                    if btn_default(ui, action).clicked() {
                        hit = Some(Hit::Open);
                    }
                });
            }
        })
        .response;
    let r = ui
        .interact(area, row.id.with("locate"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if hit.is_none() && r.clicked() {
        hit = Some(Hit::Locate);
    }
    (r, hit)
}

fn branches(
    ui: &mut egui::Ui,
    lanes: &[&Lane<'_>],
    current: &str,
    base: &str,
    scroll: bool,
    actions: &mut Vec<CanonicalAction>,
) {
    if lanes.is_empty() {
        return;
    }
    ui.spacing_mut().indent = 30.0;
    let rail = ui
        .indent(("fork", base), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for lane in lanes {
                let active = lane.name == current;
                let parent = lane.parent.unwrap_or(base);
                let note = format!("基于 {parent} 分叉 · 分叉后 {} 条提交", lane.count);
                let (row, hit) = tree_row(
                    ui,
                    lane.name,
                    &note,
                    lane.color,
                    if active { "当前" } else { "" },
                    active,
                    "切到这个分支 →",
                );
                if active && scroll {
                    row.scroll_to_me(None);
                }
                if hit.is_some() && !active {
                    actions.push(CanonicalAction::SwitchBranch(lane.name.to_owned()));
                }
                if !lane.head.is_empty() {
                    row.on_hover_text(format!("分支最新提交 {}", short(lane.head)));
                }
            }
        })
        .response
        .rect;
    let x = rail.left() + 16.0;
    ui.painter().extend(egui::Shape::dashed_line(
        &[pos2(x, rail.top()), pos2(x, rail.bottom())],
        Stroke::new(2.0, palette_color(LINE_34)),
        4.0,
        4.0,
    ));
}

fn tree(ui: &mut egui::Ui, graph: &Value, current: &str, actions: &mut Vec<CanonicalAction>) {
    let net = network(graph);
    let key = ui.id().with("position");
    let branch_key = ui.id().with("view-branch");
    let scroll = ui.data_mut(|d| d.get_temp::<String>(branch_key)).as_deref() != Some(current);
    if scroll {
        ui.data_mut(|d| {
            d.insert_temp(branch_key, current.to_owned());
            d.remove::<String>(key);
        });
    }
    let mut focus = ui
        .data_mut(|d| d.get_temp::<String>(key))
        .and_then(|id| net.main.iter().position(|&item| item == id));
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new("时间 →")
                    .size(11.0)
                    .color(palette_color(TEXT_FAINT)),
            );
        })
    });
    let picked = timeline(ui, &net, current, focus, actions);
    if let Some(n) = picked {
        focus = if focus == Some(n) { None } else { Some(n) };
    }
    if graph["truncated"] == true {
        ui.weak("仅展示最近 5000 条提交，可见范围外的分叉点归入其他。");
    }
    if net.lanes.is_empty() {
        ui.weak("暂无分支 · 独立主线");
        if let Some(n) = picked {
            actions.push(CanonicalAction::OpenHistory(net.main[n].to_owned()));
        }
        ui.data_mut(|d| d.remove::<String>(key));
        return;
    }
    ui.visuals_mut().indent_has_left_vline = false;
    let mut groups = vec![Vec::new(); net.main.len() + 1];
    for lane in &net.lanes {
        groups[lane.fork.unwrap_or(net.main.len())].push(lane);
    }
    ui.horizontal(|ui| {
        dot(ui, ACCENT);
        if ui
            .link(egui::RichText::new("main").strong().size(13.5))
            .on_hover_text("点击切回 main 主线")
            .clicked()
        {
            focus = None;
            actions.push(CanonicalAction::SwitchBranch("main".into()));
        }
        if current == "main" {
            badge(ui, "当前");
        }
    });
    let published = graph["published"].as_str();
    ui.spacing_mut().indent = 36.0;
    let rail = ui
        .indent("main-tree", |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            for (n, &id) in net.main.iter().enumerate() {
                // Visible-region rendering: a mainline node's
                // height is measured on first render and cached
                // (keyed by its branch count and the narrow
                // layout), so off-screen nodes in a long
                // mainline cost one space allocation instead of
                // a full widget tree. Nodes that must scroll
                // into view always render.
                let kids = &groups[n];
                let narrow = ui.available_width() < 450.0;
                let height_key = ui.id().with(("main-node-height", id, kids.len(), narrow));
                let must_render = picked == Some(n)
                    || (scroll && kids.iter().any(|lane| lane.name == current));
                if !must_render {
                    if let Some(height) = ui.data_mut(|d| d.get_temp::<f32>(height_key)) {
                        let clip = ui.clip_rect();
                        let y = ui.cursor().min.y;
                        if y + height < clip.top() - 240.0 || y > clip.bottom() + 240.0 {
                            ui.allocate_space(vec2(ui.available_width(), height));
                            continue;
                        }
                    }
                }
                let rendered = ui.push_id(id, |ui| {
                    if focus.is_some_and(|f| n > f) {
                        ui.multiply_opacity(0.45);
                    }
                    let mut note = if published == Some(id) {
                        "主线发布版本".to_owned()
                    } else {
                        "主线提交".to_owned()
                    };
                    if !kids.is_empty() {
                        note.push_str(" · 由此分叉：");
                        note.push_str(&kids.iter().map(|b| b.name).collect::<Vec<_>>().join("、"));
                    }
                    let active = focus == Some(n);
                    let marker = match (active, published == Some(id)) {
                        (true, true) => "定位 · 当前发布版",
                        (true, false) => "定位",
                        (false, true) => "当前发布版",
                        _ => "",
                    };
                    let (row, hit) = tree_row(
                        ui,
                        &version_label(&net, id),
                        &note,
                        ACCENT,
                        marker,
                        active,
                        "查看这个版本 →",
                    );
                    if picked == Some(n) && active {
                        row.scroll_to_me(None);
                    }
                    match hit {
                        Some(Hit::Locate) => {
                            focus = if active { None } else { Some(n) };
                        }
                        Some(Hit::Open) => {
                            actions.push(CanonicalAction::SwitchBranch("main".into()));
                            actions.push(CanonicalAction::OpenHistory(id.to_owned()));
                        }
                        None => {}
                    }
                    branches(ui, kids, current, &version_label(&net, id), scroll, actions);
                });
                ui.data_mut(|d| {
                    d.insert_temp(height_key, rendered.response.rect.height())
                });
            }
            let rest = &groups[net.main.len()];
            if !rest.is_empty() {
                ui.weak("其他");
                branches(ui, rest, current, "未知起点", scroll, actions);
            }
        })
        .response
        .rect;
    let x = rail.left() + 20.0;
    ui.painter().line_segment(
        [pos2(x, rail.top()), pos2(x, rail.bottom())],
        Stroke::new(2.0, palette_color(LINE_34)),
    );
    ui.data_mut(|d| {
        if let Some(n) = focus {
            d.insert_temp(key, net.main[n].to_owned());
        } else {
            d.remove::<String>(key);
        }
    });
}

impl App {
    pub(super) fn canonical_lineage_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let mut refresh = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("派生").size(17.0).strong());
            refresh = ui.small_button("刷新").clicked();
        });
        let graph = self.canonical_commit_graph_cached(ui, index_id, refresh);
        egui::ScrollArea::vertical()
            .id_salt(("lineage", index_id))
            .content_margin(egui::Margin {
                right: 10,
                ..Default::default()
            })
            .show(ui, |ui| {
                match graph.as_ref() {
                    Ok(data) => tree(ui, data, &self.index.canonical_branch, actions),
                    Err(e) => empty_note(ui, &format!("分支图读取失败：{e}")),
                }
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    if let Ok(data) = graph.as_ref() {
                        if btn_default(ui, "新建分支").clicked() {
                            actions.push(CanonicalAction::OpenBranchCreate {
                                existing: data["branches"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|b| b[0].as_str().map(str::to_owned))
                                    .collect(),
                            });
                        }
                    }
                    if btn_default(ui, "以主分支为模板新建索引").clicked() {
                        match self.call_work("GET", &format!("/v1/module-indexes/{index_id}"), None)
                        {
                            Ok(data) if s(&data["index"], "id") == index_id => {
                                self.canonical_open_template_session(&data["index"])
                            }
                            _ => self.msg = "无法读取来源索引，请重新打开后再试。".to_owned(),
                        }
                    }
                    if btn_default(ui, "将当前分支固定到本机演示").clicked() {
                        self.fix_index_local_presentation(index_id);
                    }
                });
                ui.collapsing("来源与派生索引", |ui| {
                    let lineage = match self.call_work(
                        "GET",
                        &format!("/v1/module-indexes/{index_id}/lineage"),
                        None,
                    ) {
                        Ok(mut v) if v["lineage"].is_object() => v["lineage"].take(),
                        Ok(_) => {
                            return index_notice(
                                ui,
                                "派生关系读取失败",
                                "未收到完整的派生数据，请稍后重试。",
                            )
                        }
                        Err(e) => return index_notice(ui, "派生关系读取失败", &e),
                    };
                    let source = lineage.get("source").filter(|s| s.is_object());
                    let children = lineage["derived"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if source.is_none() && children.is_empty() {
                        ui.weak("暂无来源或派生索引");
                    }
                    for item in source.into_iter().chain(children.iter()) {
                        let label = if source == Some(item) {
                            "来源索引"
                        } else if item["kind"] == "frozen" {
                            "固定到演示"
                        } else {
                            "从模板创建"
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "{} · {} · {}",
                                label,
                                s(item, "name"),
                                fmt_time(i(item, "created_ms"))
                            ));
                            if item["exists"] != true {
                                ui.weak("索引已不可用");
                            } else if btn_default(ui, "打开").clicked() {
                                actions.push(CanonicalAction::SelectIndex(s(item, "index_id")));
                            }
                        });
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mainline_uses_first_parent_and_keeps_incomplete_branches() {
        let graph = json!({"branches":[["main","b"],["dev","c"],["copy","a"],["older","missing"]],
            "commits":[{"id":"b","branch":"main","parent_commit_id":"a","merge_parent_id":"c"},
                {"id":"c","branch":"dev","parent_commit_id":"a"},{"id":"a","branch":"main"}]});
        let net = network(&graph);
        assert_eq!(net.main, ["a", "b"]);
        assert_eq!(
            net.lanes
                .iter()
                .map(|b| (b.name, b.fork, b.count))
                .collect::<Vec<_>>(),
            vec![
                ("copy", Some(0), 0),
                ("dev", Some(0), 1),
                ("older", None, 0)
            ]
        );
    }
}
