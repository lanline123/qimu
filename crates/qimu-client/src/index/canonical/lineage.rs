//! Index lineage. Mainline positions follow first parents, never merge parents.
use super::commit_graph::release_tag;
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

impl Network<'_> {
    // Keep the full history for ancestry. A fork on an untagged commit
    // belongs in the untagged group, never on an earlier release.
    fn retain_tags(&mut self) {
        let mut positions = vec![None; self.main.len()];
        let mut next = 0;
        for (i, id) in self.main.iter().enumerate() {
            if release_tag(self.commits[id]).is_some() {
                positions[i] = Some(next);
                next += 1;
            }
        }
        for lane in &mut self.lanes {
            lane.fork = lane.fork.and_then(|i| positions[i]);
        }
        self.main
            .retain(|id| release_tag(self.commits[id]).is_some());
    }
}

fn version_label(net: &Network<'_>, id: &str) -> String {
    release_tag(net.commits[id]).unwrap_or_default().to_owned()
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
    opacity: f32,
) -> egui::Response {
    let r = ui
        .interact(rect, ui.scope_id().with(identity), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    // Bright lane colours work on strokes but need a darker backing for white text.
    let shade = ((color.intensity() - 0.42) * 1.5).clamp(0.0, 0.32);
    let fill = color.lerp_to_gamma(Color32::BLACK, shade + if r.hovered() { 0.08 } else { 0.0 });
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, fill);
    if selected || r.has_focus() {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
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
    const FIRST_X: f32 = 64.0;
    const STEP: f32 = 112.0;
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
    let cache_key = ui.scope_id().with("timeline-label-widths");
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
                        .max(label.chars().count() as f32 * 7.2)
                        + 16.0
                })
                .collect();
            let widths = std::sync::Arc::new(widths);
            ui.data_mut(|d| d.insert_temp(cache_key, (fingerprint, widths.clone())));
            widths
        }
    };
    // Preserve the prototype's pitch for short tags. Widen only the gap
    // beside a long label so adjoining fork curves still have room.
    let mut center = FIRST_X;
    let mut previous = None;
    let labels: Vec<_> = label_texts
        .into_iter()
        .zip(widths.iter())
        .map(|(label, &w)| {
            if let Some(prev) = previous {
                center += STEP.max((prev + w) / 2.0 + 38.0);
            } else {
                center = center.max(8.0 + w / 2.0);
            }
            previous = Some(w);
            (label, center, w)
        })
        .collect();
    let x = |n: usize| labels.get(n).map_or(64.0, |l| l.1);
    let end = x(net.main.len().saturating_sub(1));
    let mut width = end + labels.last().map_or(70.0, |l| (l.2 / 2.0).max(70.0)) + 20.0;
    let mut rows = Vec::new();
    // Route the rightmost forks first. Earlier forks then descend to
    // the left of all the labels and commit dots already drawn.
    let mut lanes = net.lanes.iter().collect::<Vec<_>>();
    lanes.sort_by_key(|lane| std::cmp::Reverse(lane.fork));
    for lane in lanes {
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
            .max(
                lane.name
                    .chars()
                    .map(|c| if c.is_ascii() { 6.5 } else { 13.0 })
                    .sum(),
            )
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
                pt(54.0, 9.0),
                Align2::RIGHT_CENTER,
                "main",
                FontId::proportional(11.0),
                palette_color(TEXT_FAINT),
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
                let opacity = if focus.is_some_and(|f| i > f) {
                    0.35
                } else {
                    1.0
                };
                if pill(
                    ui,
                    rect,
                    ("commit", id),
                    &labels[i].0,
                    ACCENT,
                    active,
                    opacity,
                )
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
            let mut previous_fork = None;
            for (i, &(lane, start, last, w)) in rows.iter().enumerate() {
                let y = 26.0 + 34.0 * (i + 1) as f32;
                let rect = Rect::from_min_size(pt(last + 9.0, y - 9.5), vec2(w, 19.0));
                let dim = focus.zip(lane.fork).is_some_and(|(f, fork)| fork > f);
                let r = pill(
                    ui,
                    rect,
                    ("branch", lane.name),
                    lane.name,
                    lane.color,
                    lane.name == current,
                    if dim { 0.45 } else { 1.0 },
                );
                let hot = ui
                    .ctx()
                    .animate_bool_with_time(r.id.with("hot"), r.hovered(), 0.18);
                let origin = lane
                    .parent
                    .or_else(|| lane.fork.map(|n| labels[n].0.as_str()))
                    .unwrap_or("未知起点");
                if r.on_hover_text(format!(
                    "{} · 基于 {} · {} 条提交",
                    lane.name, origin, lane.count
                ))
                .clicked()
                    && lane.name != current
                {
                    actions.push(CanonicalAction::SwitchBranch(lane.name.to_owned()));
                }
                let color = if dim {
                    lane.color.gamma_multiply(0.45)
                } else {
                    lane.color
                };
                let stroke = Stroke::new(2.0 + 2.0 * hot, color);
                if let Some(fork) = lane.fork {
                    // Sibling branches share one vertical stem. Each lane
                    // peels off on its own row instead of overdrawing a curve.
                    let stem = start - 11.0;
                    let shared = previous_fork == Some(fork)
                        || rows
                            .get(i + 1)
                            .is_some_and(|next| next.0.fork == Some(fork));
                    let stem_stroke = if shared {
                        Stroke::new(
                            2.0,
                            palette_color(TEXT_FAINT).gamma_multiply(if dim { 0.32 } else { 0.68 }),
                        )
                    } else {
                        stroke
                    };
                    let curve = |points, stroke| {
                        ui.painter()
                            .add(egui::epaint::CubicBezierShape::from_points_stroke(
                                points,
                                false,
                                Color32::TRANSPARENT,
                                stroke,
                            ));
                    };
                    let top = if previous_fork == Some(fork) {
                        y - 34.0 - 11.0
                    } else {
                        curve(
                            [
                                pt(start - 22.0, 26.0),
                                pt(stem - 4.0, 26.0),
                                pt(stem, 30.0),
                                pt(stem, 37.0),
                            ],
                            stem_stroke,
                        );
                        37.0
                    };
                    ui.painter()
                        .line_segment([pt(stem, top), pt(stem, y - 11.0)], stem_stroke);
                    curve(
                        [
                            pt(stem, y - 11.0),
                            pt(stem, y - 4.0),
                            pt(start - 7.0, y),
                            pt(start, y),
                        ],
                        stroke,
                    );
                    previous_fork = Some(fork);
                }
                ui.painter().line_segment(
                    [pt(start, y), pt(last, y)],
                    Stroke::new(stroke.width, color.gamma_multiply(0.5 + 0.5 * hot)),
                );
                if lane.count == 0 {
                    ui.painter()
                        .circle_stroke(pt(last, y), 3.5, Stroke::new(1.5, color));
                }
                for j in 0..lane.count.min(8) {
                    ui.painter()
                        .circle_filled(pt(start + 14.0 + 22.0 * j as f32, y), 4.0, color);
                }
            }
        });
    picked
}

const ROW_HEIGHT: f32 = 56.0;
const MAIN_INDENT: f32 = 36.0;
const FORK_INDENT: f32 = 30.0;
const STACK_AT: f32 = 410.0;
const FORK_GAP: f32 = 6.0;
const SIBLING_GAP: f32 = 8.0;

fn row_height(width: f32) -> f32 {
    ROW_HEIGHT + if width < STACK_AT { 34.0 } else { 0.0 }
}

fn badge(ui: &mut egui::Ui, text: &str, fill: Color32) {
    let label = ui.painter().layout_no_wrap(
        tr(text).to_owned(),
        FontId::proportional(10.5),
        Color32::WHITE,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(label.size().x + 14.0, 18.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, fill);
    ui.painter()
        .galley(rect.center() - label.size() * 0.5, label, Color32::WHITE);
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let rect = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover()).0;
    ui.painter().circle_filled(rect.center(), 4.5, color);
}

#[derive(Debug, PartialEq, Eq)]
enum Hit {
    Locate,
    Open,
}

enum RowKind {
    Version { published: bool, located: bool },
    Branch { current: bool },
}

fn fork_note(parent: &str, count: usize) -> egui::text::LayoutJob {
    let font = FontId::proportional(11.5);
    let muted = egui::TextFormat::simple(font.clone(), palette_color(TEXT_FAINT));
    let mut job = egui::text::LayoutJob::default();
    job.append("基于 ", 0.0, muted.clone());
    job.append(
        &format!(" {parent} "),
        0.0,
        egui::TextFormat {
            background: palette_color(PRESSED_BG),
            ..egui::TextFormat::simple(font, palette_color(TEXT_MAIN))
        },
    );
    job.append(&format!(" 分叉 · 分叉后 {count} 条提交"), 0.0, muted);
    job
}

fn tree_row(
    ui: &mut egui::Ui,
    title: &str,
    note: egui::text::LayoutJob,
    color: Color32,
    kind: RowKind,
) -> (egui::Response, Option<Hit>) {
    let (action, selected, fill) = match kind {
        RowKind::Version { located, .. } => ("查看这个版本 →", located, HOVER_BG),
        RowKind::Branch { current } => (
            "切到这个分支 →",
            current,
            if current { SEL_BG } else { HOVER_BG },
        ),
    };
    let width = ui.available_width();
    let stacked = width < STACK_AT;
    let height = row_height(width);
    let (rect, base) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let inner = rect.shrink2(vec2(13.0, 9.0));
    let body = Rect::from_min_size(inner.min, vec2(inner.width(), ROW_HEIGHT - 18.0));
    let button_row = if stacked {
        Rect::from_min_max(pos2(inner.left(), inner.bottom() - 28.0), inner.max)
    } else {
        body
    };
    // Measure the real button and badges from the right edge. The note
    // gets all remaining space and never pushes an action out of view.
    let bg = ui.painter().add(egui::Shape::Noop);
    let mut controls = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(button_row)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    controls.spacing_mut().item_spacing.x = 9.0;
    controls.spacing_mut().button_padding = vec2(10.0, 0.0);
    let current_branch = matches!(kind, RowKind::Branch { current: true });
    let open = (!current_branch).then(|| {
        controls.add(
            egui::Button::new(egui::RichText::new(tr(action)).size(12.5).strong())
                .min_size(vec2(112.0, 28.0))
                .corner_radius(8)
                .stroke(Stroke::new(1.0, palette_color(CARD_BORDER)))
                .fill(palette_color(HOVER_BG)),
        )
    });
    match kind {
        RowKind::Branch { current: true } => badge(&mut controls, "当前分支", ACCENT),
        RowKind::Version { published, located } => {
            if located {
                badge(&mut controls, "定位", Color32::from_rgb(118, 78, 204));
            }
            if published {
                badge(&mut controls, "当前发布版", CHIP_ORANGE_FG);
            }
        }
        _ => {}
    }
    let right = if stacked {
        body.right()
    } else {
        controls.min_rect().left() - 9.0
    };
    let area = Rect::from_min_max(rect.min, pos2(right, body.bottom() + 9.0));
    let row = if current_branch {
        base
    } else {
        ui.interact(area, base.id.with("locate"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    };
    let hover = row.hovered() || open.as_ref().is_some_and(|r| r.hovered());
    if let Some(open) = open.as_ref().filter(|r| r.hovered() || r.has_focus()) {
        ui.painter().rect_stroke(
            open.rect,
            8.0,
            Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    let border = if selected || row.has_focus() {
        Stroke::new(2.0, ACCENT)
    } else {
        Stroke::new(
            1.0,
            palette_color(if hover { CARD_BORDER } else { LINE_34 }),
        )
    };
    ui.painter()
        .set(bg, egui::Shape::rect_filled(rect, 8.0, palette_color(fill)));
    ui.painter()
        .rect_stroke(rect, 8.0, border, egui::StrokeKind::Inside);
    ui.painter()
        .circle_filled(pos2(body.left() + 4.5, body.center().y), 4.5, color);
    let left = body.left() + 18.0;
    let mut line = |y, height, text: egui::WidgetText| {
        let bounds = Rect::from_min_max(pos2(left, y), pos2(right.max(left), y + height));
        ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        )
        .add(egui::Label::new(text).selectable(false).truncate());
    };
    line(
        body.top(),
        20.0,
        egui::RichText::new(title).strong().size(13.5).into(),
    );
    line(body.top() + 21.0, 17.0, note.into());
    let hit = if open.is_some_and(|r| r.clicked()) {
        Some(Hit::Open)
    } else if row.clicked() {
        Some(Hit::Locate)
    } else {
        None
    };
    (row, hit)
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
    ui.spacing_mut().indent = FORK_INDENT;
    let rail = ui
        .indent(("fork", base), |ui| {
            ui.spacing_mut().item_spacing.y = SIBLING_GAP;
            for lane in lanes {
                let active = lane.name == current;
                let parent = lane.parent.unwrap_or(base);
                let note = fork_note(parent, lane.count);
                let (row, hit) = tree_row(
                    ui,
                    lane.name,
                    note,
                    lane.color,
                    RowKind::Branch { current: active },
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
    // indent() returns the child bounds, already inset by FORK_INDENT.
    let x = rail.left() - 13.0;
    ui.painter().extend(egui::Shape::dashed_line(
        &[pos2(x, rail.top()), pos2(x, rail.bottom())],
        Stroke::new(2.0, palette_color(LINE_34)),
        4.0,
        4.0,
    ));
}

fn tree(ui: &mut egui::Ui, graph: &Value, current: &str, actions: &mut Vec<CanonicalAction>) {
    let mut net = network(graph);
    let published = graph["published"].as_str();
    net.retain_tags();
    if net.main.is_empty() && net.lanes.is_empty() {
        ui.weak("主线暂无已打 Tag 的版本。");
        return;
    }
    let key = ui.scope_id().with("position");
    let branch_key = ui.scope_id().with("view-branch");
    let scroll = ui.data_mut(|d| d.get_temp::<String>(branch_key)).as_deref() != Some(current);
    if scroll {
        ui.data_mut(|d| {
            d.insert_temp(branch_key, current.to_owned());
            d.remove::<String>(key);
        });
    }
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(tr("时间 →"))
                    .size(12.0)
                    .color(palette_color(TEXT_FAINT)),
            );
        });
    });
    let mut focus = ui
        .data_mut(|d| d.get_temp::<String>(key))
        .and_then(|id| net.main.iter().position(|&item| item == id));
    let picked = timeline(ui, &net, current, focus, actions);
    if let Some(n) = picked {
        focus = if focus == Some(n) { None } else { Some(n) };
    }
    if graph["truncated"] == true {
        ui.weak("仅展示最近 5000 条提交，可见范围外的分叉点归入其他。");
    }
    if net.lanes.is_empty() {
        ui.weak(tr("暂无分支 · 独立主线"));
        if let Some(n) = picked {
            actions.push(CanonicalAction::OpenHistory(net.main[n].to_owned()));
        }
        ui.data_mut(|d| d.remove::<String>(key));
        return;
    }
    ui.visuals_mut().indent_has_left_vline = false;
    ui.spacing_mut().indent_ends_with_horizontal_line = false;
    let mut groups = vec![Vec::new(); net.main.len() + 1];
    for lane in &net.lanes {
        groups[lane.fork.unwrap_or(net.main.len())].push(lane);
    }
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.spacing_mut().interact_size.y = 28.0;
        ui.add_space(2.0);
        dot(ui, ACCENT);
        if ui
            .add(
                egui::Label::new(egui::RichText::new("main").strong().size(13.5))
                    .sense(Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr("切回 main 主线"))
            .clicked()
        {
            focus = None;
            if current != "main" {
                actions.push(CanonicalAction::SwitchBranch("main".into()));
            }
        }
        if current == "main" {
            badge(ui, "当前", ACCENT);
        }
    });
    ui.spacing_mut().indent = MAIN_INDENT;
    let rail = ui
        .indent("main-tree", |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            for (n, &id) in net.main.iter().enumerate() {
                // Heights are fixed even with long labels. Skip invisible groups
                // on the first frame too, including when expanding all commits.
                let kids = &groups[n];
                let must_render =
                    picked == Some(n) || (scroll && kids.iter().any(|lane| lane.name == current));
                if !must_render {
                    let width = ui.available_width();
                    let child_height = row_height(width - FORK_INDENT);
                    let height = row_height(width)
                        + if kids.is_empty() {
                            0.0
                        } else {
                            FORK_GAP
                                + child_height * kids.len() as f32
                                + SIBLING_GAP * (kids.len() - 1) as f32
                        };
                    let clip = ui.clip_rect();
                    let y = ui.cursor().min.y;
                    if y + height < clip.top() - 240.0 || y > clip.bottom() + 240.0 {
                        ui.allocate_space(vec2(width, height));
                        continue;
                    }
                }
                ui.push_id(id, |ui| {
                    if focus.is_some_and(|f| n > f) {
                        ui.multiply_opacity(0.45);
                    }
                    ui.spacing_mut().item_spacing.y = FORK_GAP;
                    let mut note = tr("主线发布版本").to_owned();
                    if !kids.is_empty() {
                        note.push_str(" · 由此分叉：");
                        note.push_str(&kids.iter().map(|b| b.name).collect::<Vec<_>>().join("、"));
                    }
                    let active = focus == Some(n);
                    let (row, hit) = tree_row(
                        ui,
                        &version_label(&net, id),
                        egui::text::LayoutJob::simple_singleline(
                            note,
                            FontId::proportional(11.5),
                            palette_color(TEXT_FAINT),
                        ),
                        ACCENT,
                        RowKind::Version {
                            published: published == Some(id),
                            located: active,
                        },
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
            }
            let rest = &groups[net.main.len()];
            if !rest.is_empty() {
                ui.weak("分叉点未打 Tag 或不在可见范围");
                branches(ui, rest, current, "未知起点", scroll, actions);
            }
        })
        .response
        .rect;
    let x = rail.left() - 15.0;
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
        let refresh = ui
            .horizontal(|ui| {
                ui.label(egui::RichText::new(tr("派生")).size(18.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    self.small_icon_button(ui, ChromeIcon::Refresh, tr("刷新"))
                })
                .inner
            })
            .inner;
        let graph = self.canonical_commit_graph_cached(ui, index_id, refresh);
        egui::ScrollArea::vertical()
            .id_salt(("lineage", index_id))
            .content_margin(egui::Margin {
                right: 10,
                ..Default::default()
            })
            .show(ui, |ui| {
                match graph.as_ref() {
                    Ok(data) => {
                        ui.scope(|ui| tree(ui, data, &self.index.canonical_branch, actions));
                    }
                    Err(e) => empty_note(ui, &format!("分支图读取失败：{e}")),
                }
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(6.0);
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
    fn long_labels_keep_version_actions_separate_from_row_clicks() {
        for (width, height) in [(760.0, ROW_HEIGHT), (330.0, ROW_HEIGHT + 34.0)] {
            let ctx = egui::Context::default();
            for (pos, expected) in [
                (pos2(45.0, 20.0), Hit::Locate),
                (pos2(width - 60.0, height - 23.0), Hit::Open),
            ] {
                let mut hit = None;
                for pressed in [None, Some(true), Some(false)] {
                    let mut input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 120.0),
                        )),
                        ..Default::default()
                    };
                    input.events.push(egui::Event::PointerMoved(pos));
                    if let Some(pressed) = pressed {
                        input.events.push(egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        });
                    }
                    let mut output = ctx.run_ui(input, |ui| {
                        let (_, result) = tree_row(
                            ui,
                            &"release".repeat(40),
                            fork_note(&"base".repeat(40), 3),
                            ACCENT,
                            RowKind::Version {
                                published: true,
                                located: true,
                            },
                        );
                        assert!(ui.min_rect().width() <= width + 1.0);
                        assert_eq!(ui.min_rect().height(), height);
                        hit = result;
                    });
                    output.textures_delta.clear();
                }
                assert_eq!(hit, Some(expected));
            }
        }
    }

    #[test]
    fn untagged_tip_pin_and_fork_do_not_become_versions() {
        let graph = json!({
            "published": "pin",
            "branches": [["main","tip"],["dev","fork"],["other","absent"]],
            "commits": [
                {"id":"tag","tag":"V1.0.0"},
                {"id":"draft","parent_commit_id":"tag"},
                {"id":"fork","parent_commit_id":"draft"},
                {"id":"pin","parent_commit_id":"fork"},
                {"id":"tip","parent_commit_id":"pin"}
            ]
        });
        let mut net = network(&graph);
        assert_eq!(net.main.len(), 5);
        net.retain_tags();
        assert_eq!(net.main, ["tag"]);
        assert_eq!(net.lanes[0].fork, None);
        assert_eq!(net.lanes[1].fork, None);
        assert_eq!(net.commits.len(), 5);
    }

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
