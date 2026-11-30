//! Repository timelines shared by the overview and the index editor.
use super::*;

pub(super) type IndexGraphs = BTreeMap<String, IndexGraph>;

struct GraphTarget {
    branch: String,
    commit: Option<String>,
}

impl App {
    fn load_index_graphs(&self, index_id: Option<&str>) -> Result<IndexGraphs, String> {
        let path = index_id.map_or_else(
            || "/v1/index-graphs".to_string(),
            |id| format!("/v1/index-graphs?index_id={}", query_component(id)),
        );
        let mut response = self.call_work("GET", &path, None)?;
        serde_json::from_value(response["graphs"].take()).map_err(|error| error.to_string())
    }

    pub(super) fn index_overview_relationships(
        &self,
        ui: &mut egui::Ui,
        overview: &mut OverviewState,
        items: &[Value],
        action: &mut Option<IndexDetailAction>,
    ) {
        if ui.button(tr("刷新关系")).clicked() {
            overview.graphs = None;
        }
        let graphs = match overview
            .graphs
            .get_or_insert_with(|| self.load_index_graphs(None))
        {
            Ok(graphs) => graphs,
            Err(error) => {
                ui.label(error.as_str());
                return;
            }
        };
        egui::ScrollArea::vertical()
            .id_salt("index-overview-relationships")
            .show(ui, |ui| {
                for item in items {
                    let id = s(item, "id");
                    let Some(graph) = graphs.get(&id) else {
                        continue;
                    };
                    egui::Frame::NONE
                        .fill(palette_color(CARD_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(SEPARATOR)))
                        .corner_radius(6)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.heading(format!("{} · {}", tr("仓库"), s(item, "name")));
                                if item["lifecycle"] == "history" {
                                    badge(ui, tr("历史"), BadgeTone::Warn);
                                }
                                if ui.button(tr("打开索引")).clicked() {
                                    *action = Some(IndexDetailAction::OpenGraphTarget {
                                        index: id.clone(),
                                        branch: "main".into(),
                                        commit: None,
                                    });
                                }
                            });
                            self.graph_origin(ui, &id, graph, action);
                            if let Some(target) = timeline(ui, &id, graph, None) {
                                *action = Some(IndexDetailAction::OpenGraphTarget {
                                    index: id.clone(),
                                    branch: target.branch,
                                    commit: target.commit,
                                });
                            }
                        });
                    ui.add_space(12.0);
                }
            });
    }

    pub(super) fn index_detail_lineage(
        &self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        // Prototype #7g section header: an h2 「派生」 (18px /
        // 700, margin-bottom 4) and nothing else — the tab
        // strip above already names the view 派生关系. The
        // refresh affordance is client behaviour with no
        // prototype counterpart; it stays, demoted to a small
        // .btn at the row's right end.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(tr("派生"))
                    .size(18.0)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new(tr("刷新关系")).size(12.5))
                            .fill(palette_color(BTN_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0, 28.0)),
                    )
                    .clicked()
                {
                    st.lineage = None;
                }
            });
        });
        ui.add_space(4.0);
        let result = st.lineage.get_or_insert_with(|| {
            self.load_index_graphs(Some(&st.index_id))?
                .remove(&st.index_id)
                .ok_or_else(|| tr("没有可显示的分支").to_string())
        });
        let graph = match result {
            Ok(graph) => graph,
            Err(error) => {
                ui.label(error.as_str());
                return;
            }
        };
        self.graph_origin(ui, &st.index_id, graph, action);
        if let Some(target) = lineage_detail_graph(ui, &st.index_id, graph, Some(&st.branch)) {
            if let Some(id) = target.commit {
                *action = Some(IndexDetailAction::FocusCommit {
                    branch: target.branch,
                    id,
                });
            } else if target.branch != st.branch {
                *action = Some(IndexDetailAction::ChangeBranch(target.branch));
            }
        }
    }

    fn graph_origin(
        &self,
        ui: &mut egui::Ui,
        index_id: &str,
        graph: &IndexGraph,
        action: &mut Option<IndexDetailAction>,
    ) {
        let Some(main) = graph.branches.iter().find(|branch| branch.name == "main") else {
            return;
        };
        let Some(source) = main
            .source_index_id
            .as_deref()
            .filter(|source| *source != index_id)
        else {
            return;
        };
        let branch = main.source_branch.as_deref().unwrap_or_default();
        let commit = main.fork_commit_id.as_deref().unwrap_or_default();
        let repo = self.indexes.iter().find(|item| item["id"] == source);
        // Prototype .rg-clone: an amber pill — 「复制自 {repo} ·
        // 独立仓库，与源仓库互不干扰」 (12px / 700 amber ink on
        // amber-soft, full-round, 4/12 padding, copy glyph).
        // The client's graph carries the source repo, its
        // branch and the fork commit rather than a version
        // name, so the pill names the branch and the fork
        // commit moves to the hover text. The click target is
        // the link's: open the source index at the fork point.
        let name = repo.map_or_else(|| source.to_string(), |repo| s(repo, "name"));
        let text = if branch.is_empty() {
            format!("{} {name} · {}", tr("复制自"), tr("独立仓库，与源仓库互不干扰"))
        } else {
            format!(
                "{} {name} · {branch} · {}",
                tr("复制自"),
                tr("独立仓库，与源仓库互不干扰")
            )
        };
        let hint = format!("{} {commit}", tr("分叉提交"));
        if rg_clone_pill(ui, source, &text, &hint) && repo.is_some() {
            *action = Some(IndexDetailAction::OpenGraphTarget {
                index: source.into(),
                branch: branch.into(),
                commit: main.fork_commit_id.clone(),
            });
        }
        ui.add_space(2.0);
    }
}

/// The prototype's .rg-clone pill: amber-soft fill, full-round,
/// a hand-drawn copy glyph (two overlapping stroked squares,
/// after the prototype's inline SVG) and 12px strong amber
/// text. The prototype's border is dashed; egui frame strokes
/// have no dash pattern, so it is approximated with a solid
/// 1px amber stroke. Returns the click.
fn rg_clone_pill(
    ui: &mut egui::Ui,
    id: &str,
    text: &str,
    hint: &str,
) -> bool {
    let amber = palette_color(CHIP_ORANGE_FG);
    let frame = egui::Frame::NONE
        .fill(palette_color(CHIP_ORANGE_BG))
        .stroke(egui::Stroke::new(1.0, amber))
        .corner_radius(13)
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (box_rect, _) =
                    ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                let painter = ui.painter();
                let stroke = egui::Stroke::new(1.5, amber);
                let back = egui::Rect::from_min_size(
                    box_rect.min + egui::vec2(0.5, 0.5),
                    egui::vec2(8.5, 8.5),
                );
                let front = egui::Rect::from_min_size(
                    box_rect.min + egui::vec2(5.0, 5.0),
                    egui::vec2(8.5, 8.5),
                );
                painter.rect_stroke(back, 1.5, stroke, egui::StrokeKind::Inside);
                painter.rect_filled(front, 1.5, palette_color(CHIP_ORANGE_BG));
                painter.rect_stroke(front, 1.5, stroke, egui::StrokeKind::Inside);
                ui.label(
                    egui::RichText::new(text)
                        .size(12.0)
                        .strong()
                        .color(amber),
                );
            });
        });
    ui.interact(
        frame.response.rect,
        ui.make_persistent_id(("rg-clone", id)),
        egui::Sense::click(),
    )
    .on_hover_text(hint)
    .clicked()
}

/// A filled full-round canvas pill in the prototype's SVG
/// form: flat lane-colour fill, white 11px text, no stroke.
/// The prototype sets the text at 700; canvas text renders
/// in the proportional font's regular weight — under the
/// system-font policy egui has no bold face to hand the
/// painter (widget text in the tree below does get a real
/// strong weight).
fn rg_canvas_pill(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    color: egui::Color32,
    hint: &str,
) -> bool {
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let response = ui.interact(rect, ui.make_persistent_id(id), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect(
        rect,
        rect.height() / 2.0,
        color,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(11.0),
        egui::Color32::WHITE,
    );
    response
        .on_hover_text(format!("{title} · {hint}"))
        .clicked()
}

/// The prototype's .cur-badge: 10.5px / 800 white text on a
/// solid amber (#e0913a) full-round pill, 1/7 padding.
fn rg_cur_badge(ui: &mut egui::Ui, text: &str) {
    egui::Frame::NONE
        .fill(egui::Color32::from_rgb(0xE0, 0x91, 0x3A))
        .corner_radius(9)
        .inner_margin(egui::Margin {
            left: 7,
            right: 7,
            top: 1,
            bottom: 1,
        })
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(10.5)
                    .strong()
                    .color(egui::Color32::WHITE),
            );
        });
}

/// The prototype's .rg-forktag chip inside a branch row's
/// meta line: panel3 fill, 4px radius, 11.5px / 800 ink text,
/// 0/4 padding.
fn rg_forktag(ui: &mut egui::Ui, text: &str) {
    egui::Frame::NONE
        .fill(palette_color(PRESSED_BG))
        .corner_radius(4)
        .inner_margin(egui::Margin {
            left: 4,
            right: 4,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(11.5)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
        });
}

/// The meta line of a tree row: plain muted text, or the
/// fork form — 「基于 [forktag] {after}」 with the fork point
/// carried in its chip, as in the prototype's .rg-bmeta.
enum LineageMeta {
    Text(String),
    Fork { tag: String, after: String },
}

/// One .rg-branch row of the relationship tree: panel2 fill,
/// separator border (accent + accent-soft fill when `cur`),
/// 8/12 padding, a 9px lane dot, a title/meta column, an
/// optional amber badge and an optional .btn action at the
/// right. Border width follows the client's standing card
/// rule (a constant 1.5, colour-only state change) and the
/// radius the standing 0/2/4/6 scale, where the prototype
/// has 1px / 8px; the prototype's extra inset ring on .cur
/// is not drawn (no-ring rule). Returns the button click.
fn lineage_row(
    ui: &mut egui::Ui,
    dot_color: egui::Color32,
    title: &str,
    meta: &LineageMeta,
    badge: Option<&str>,
    button: Option<&str>,
    cur: bool,
) -> bool {
    let mut clicked = false;
    egui::Frame::NONE
        .fill(palette_color(if cur { ACCENT_SOFT } else { FIELD_BG }))
        .stroke(egui::Stroke::new(
            1.5,
            if cur { ACCENT } else { palette_color(SEPARATOR) },
        ))
        .corner_radius(6)
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 1.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (dot, _) =
                    ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, dot_color);
                ui.add_space(9.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .size(13.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    match meta {
                        LineageMeta::Text(text) => {
                            ui.label(
                                egui::RichText::new(text)
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        LineageMeta::Fork { tag, after } => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(tr("基于"))
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                ui.add_space(3.0);
                                rg_forktag(ui, tag);
                                ui.add_space(3.0);
                                ui.label(
                                    egui::RichText::new(after)
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            });
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(label) = button {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new(label).size(12.5))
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
                            clicked = true;
                        }
                    }
                    if let Some(text) = badge {
                        if button.is_some() {
                            ui.add_space(9.0);
                        }
                        rg_cur_badge(ui, text);
                    }
                });
            });
        });
    clicked
}

/// The #7g detail presentation — the prototype's
/// `repoGraphHtml(..., detail: true, bare: true)`: a
/// right-aligned 「时间 →」 bar, the network graph (main lane
/// carrying its version pills on the axis points, branch
/// lanes forking off with name pills at their ends), then
/// the relationship tree: a main treehead, one vernode per
/// main-line version with its forked branches nested under
/// a dashed rail, and an 「其他」 bucket for branches whose
/// fork point is not a main-line version. Same data and
/// click targets as `timeline` (which the overview keeps):
/// dots and version pills focus their commit, branch pills
/// and rows select their branch.
fn lineage_detail_graph(
    ui: &mut egui::Ui,
    index_id: &str,
    graph: &IndexGraph,
    current: Option<&str>,
) -> Option<GraphTarget> {
    if graph.branches.is_empty() {
        ui.label(
            egui::RichText::new(tr("没有可显示的分支"))
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return None;
    }
    const TOP_Y: f32 = 26.0;
    const LANE_HEIGHT: f32 = 34.0;
    const X0: f32 = 64.0;
    const COLORS: [u32; 7] = [
        0x2f6bf5, 0x3fae74, 0x8b5cf6, 0xe0913a, 0xf2555a, 0x0ea5e9, 0xd946ef,
    ];
    let lane_color = |lane: usize| {
        let rgb = COLORS[lane % COLORS.len()];
        egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    };
    let lanes: BTreeMap<&str, usize> = graph
        .branches
        .iter()
        .enumerate()
        .map(|(lane, branch)| (branch.name.as_str(), lane))
        .collect();
    let mut tags = BTreeMap::<(&str, &str), Vec<&str>>::new();
    for tag in &graph.tags {
        tags.entry((&tag.branch, &tag.commit_id))
            .or_default()
            .push(&tag.name);
    }
    let pill_text_w = |ui: &egui::Ui, text: &str| -> f32 {
        ui.painter()
            .layout_no_wrap(
                text.to_string(),
                egui::FontId::proportional(11.0),
                egui::Color32::WHITE,
            )
            .size()
            .x
    };
    // Widest tag pill hanging on each commit (any lane): the
    // shared time axis makes room for it.
    let mut tag_w = BTreeMap::<&str, f32>::new();
    for ((_, commit), names) in &tags {
        let w = pill_text_w(ui, &names.join(" · ")) + 16.0;
        tag_w
            .entry(*commit)
            .and_modify(|existing| *existing = (*existing).max(w))
            .or_insert(w);
    }
    // Axis points, one per commit in graph order. A tagged
    // point carries its pill centred on the point, so the
    // axis steps by the pill's halves around it; plain points
    // step 26 (the prototype's branch dots step 22 — the
    // shared axis also carries main-line points, so it
    // breathes a little wider).
    let mut positions = BTreeMap::new();
    let mut cursor = X0;
    if let Some(first) = graph.commits.first() {
        if let Some(w) = tag_w.get(first.id.as_str()) {
            cursor -= w / 2.0;
        }
    }
    for commit in &graph.commits {
        if let Some(w) = tag_w.get(commit.id.as_str()) {
            cursor += w / 2.0;
            positions.insert(commit.id.as_str(), cursor);
            cursor += w / 2.0 + 16.0;
        } else {
            positions.insert(commit.id.as_str(), cursor);
            cursor += 26.0;
        }
    }
    // Per-lane geometry.
    struct LaneGeom {
        line_from: f32,
        line_to: f32,
        synthetic_dot: Option<f32>,
        pill_x: f32,
        right: f32,
        fork: Option<(usize, f32)>,
    }
    let geoms: Vec<LaneGeom> = graph
        .branches
        .iter()
        .map(|branch| {
            let fork = branch
                .source_branch
                .as_deref()
                .filter(|_| branch.source_index_id.as_deref() == Some(index_id))
                .and_then(|name| lanes.get(name).copied())
                .zip(
                    branch
                        .fork_commit_id
                        .as_deref()
                        .and_then(|id| positions.get(id).copied()),
                );
            let own: Vec<f32> = graph
                .commits
                .iter()
                .filter(|commit| commit.branch == branch.name)
                .filter_map(|commit| positions.get(commit.id.as_str()).copied())
                .collect();
            let line_from = match fork {
                Some((_, fx)) => fx + 26.0,
                None => own.first().copied().unwrap_or(X0),
            };
            let synthetic_dot = if own.is_empty() && branch.name != "main" {
                Some(fork.map_or(line_from + 14.0, |(_, fx)| fx + 40.0))
            } else {
                None
            };
            let line_to = own
                .last()
                .copied()
                .unwrap_or_else(|| synthetic_dot.unwrap_or(line_from));
            let tag_right = graph
                .commits
                .iter()
                .filter(|commit| commit.branch == branch.name)
                .filter_map(|commit| {
                    tag_w
                        .get(commit.id.as_str())
                        .map(|w| positions[commit.id.as_str()] + w / 2.0)
                })
                .fold(f32::MIN, f32::max);
            let pill_x = line_to.max(tag_right) + 9.0;
            let right = if branch.name == "main" {
                line_to.max(tag_right)
            } else {
                pill_x + pill_text_w(ui, &branch.name) + 18.0
            };
            LaneGeom {
                line_from,
                line_to,
                synthetic_dot,
                pill_x,
                right,
                fork,
            }
        })
        .collect();
    let total_width = geoms.iter().map(|g| g.right).fold(X0, f32::max) + 20.0;

    let mut selection = None;
    // .rg-timebar: the hint sits at the right, above the graph.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.label(
            egui::RichText::new(tr("时间 →"))
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
    });
    ui.add_space(12.0);
    egui::ScrollArea::horizontal()
        .id_salt(("index-graph-detail", index_id))
        .show(ui, |ui| {
            let height = TOP_Y + LANE_HEIGHT * graph.branches.len() as f32 + 6.0;
            let width = total_width.max(ui.available_width());
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            let point =
                |x: f32, lane: usize| rect.min + egui::vec2(x, TOP_Y + lane as f32 * LANE_HEIGHT);
            // Lane lines (main at 45% opacity, branches at
            // 50%, as in the prototype's SVG) and fork curves.
            for (lane, branch) in graph.branches.iter().enumerate() {
                let color = lane_color(lane);
                let geom = &geoms[lane];
                if geom.line_to > geom.line_from {
                    let alpha = if branch.name == "main" { 115 } else { 128 };
                    let line_color = egui::Color32::from_rgba_unmultiplied(
                        color.r(),
                        color.g(),
                        color.b(),
                        alpha,
                    );
                    ui.painter().line_segment(
                        [point(geom.line_from, lane), point(geom.line_to, lane)],
                        egui::Stroke::new(2.0, line_color),
                    );
                }
                if let Some((source_lane, fx)) = geom.fork {
                    let origin = point(fx, source_lane);
                    let end = point(geom.line_from, lane);
                    let control = egui::vec2(14.0, 0.0);
                    ui.painter()
                        .add(egui::epaint::CubicBezierShape::from_points_stroke(
                            [origin, origin + control, end - control, end],
                            false,
                            egui::Color32::TRANSPARENT,
                            egui::Stroke::new(2.0, color),
                        ));
                }
                if let Some(x) = geom.synthetic_dot {
                    ui.painter().circle_filled(point(x, lane), 4.0, color);
                }
            }
            // The main lane's text label, right-anchored above
            // the axis start (the prototype's SVG <text>).
            if let Some(main_lane) = lanes.get("main").copied() {
                ui.painter().text(
                    point(X0 - 10.0, main_lane) - egui::vec2(0.0, 9.0),
                    egui::Align2::RIGHT_BOTTOM,
                    "main",
                    egui::FontId::proportional(11.0),
                    palette_color(TEXT_WEAK),
                );
            }
            // Commit dots; a tagged commit wears its version
            // pill centred on the point instead of a dot.
            for commit in &graph.commits {
                let Some(lane) = lanes.get(commit.branch.as_str()).copied() else {
                    continue;
                };
                let center = point(positions[commit.id.as_str()], lane);
                let color = lane_color(lane);
                if let Some(names) =
                    tags.get(&(commit.branch.as_str(), commit.id.as_str()))
                {
                    let text = names.join(" · ");
                    let w = pill_text_w(ui, &text) + 16.0;
                    let pill = egui::Rect::from_center_size(center, egui::vec2(w, 18.0));
                    let hint = format!("{} · {}", text, commit.id);
                    if rg_canvas_pill(
                        ui,
                        pill,
                        (index_id, "tag", commit.branch.as_str(), &commit.id),
                        &text,
                        color,
                        &hint,
                    ) {
                        selection = Some(GraphTarget {
                            branch: commit.branch.clone(),
                            commit: Some(commit.id.clone()),
                        });
                    }
                } else {
                    let dot = egui::Rect::from_center_size(center, egui::Vec2::splat(14.0));
                    if !ui.is_rect_visible(dot) {
                        continue;
                    }
                    ui.painter().circle_filled(center, 4.0, color);
                    let hint = format!("{} · {}", commit.id, commit.message);
                    let clicked = ui
                        .interact(
                            dot,
                            ui.make_persistent_id((index_id, "commit", &commit.id)),
                            egui::Sense::click(),
                        )
                        .on_hover_text(&hint)
                        .clicked();
                    if clicked {
                        selection = Some(GraphTarget {
                            branch: commit.branch.clone(),
                            commit: Some(commit.id.clone()),
                        });
                    }
                }
            }
            // Branch name pills at the lane ends.
            for (lane, branch) in graph.branches.iter().enumerate() {
                if branch.name == "main" {
                    continue;
                }
                let geom = &geoms[lane];
                let w = pill_text_w(ui, &branch.name) + 18.0;
                let pill = egui::Rect::from_min_size(
                    point(geom.pill_x, lane) - egui::vec2(0.0, 9.5),
                    egui::vec2(w, 19.0),
                );
                let description = if branch.source_branch.is_none() {
                    tr("旧分支 · 来源未记录").to_owned()
                } else if let Some(source) = &branch.source_branch {
                    format!(
                        "{} {source} · {}",
                        tr("分叉自"),
                        branch
                            .fork_commit_id
                            .as_deref()
                            .unwrap_or_else(|| tr("暂无提交"))
                    )
                } else {
                    tr("主线").to_owned()
                };
                if rg_canvas_pill(
                    ui,
                    pill,
                    (index_id, "branch", lane),
                    &branch.name,
                    lane_color(lane),
                    &description,
                ) {
                    selection = Some(GraphTarget {
                        branch: branch.name.clone(),
                        commit: None,
                    });
                }
            }
        });

    // ── Relationship tree (.rg-tree) ────────────────────────
    let Some(root_pos) = graph.branches.iter().position(|branch| branch.name == "main")
    else {
        return selection;
    };
    let root_lane = lanes["main"];
    let others: Vec<usize> = (0..graph.branches.len())
        .filter(|&lane| lane != root_pos)
        .collect();
    if others.is_empty() {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(tr("暂无分支 · 独立主线"))
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return selection;
    }
    // Group each non-main branch under the main-line version
    // it forked from; the rest land in the 「其他」 bucket.
    let main_tags: Vec<usize> = graph
        .tags
        .iter()
        .enumerate()
        .filter(|(_, tag)| tag.branch == "main")
        .map(|(pos, _)| pos)
        .collect();
    let mut used: Vec<usize> = Vec::new();
    let mut vernodes: Vec<(usize, Vec<usize>)> = Vec::new();
    for &tag_pos in &main_tags {
        let tag = &graph.tags[tag_pos];
        let kids: Vec<usize> = others
            .iter()
            .copied()
            .filter(|&lane| {
                let branch = &graph.branches[lane];
                branch.fork_commit_id.as_deref() == Some(tag.commit_id.as_str())
                    && (branch.source_branch.as_deref() == Some("main")
                        || branch.source_branch.is_none())
            })
            .collect();
        used.extend(kids.iter().copied());
        vernodes.push((tag_pos, kids));
    }
    let rest: Vec<usize> = others
        .iter()
        .copied()
        .filter(|lane| !used.contains(lane))
        .collect();
    let branch_meta = |lane: usize| -> LineageMeta {
        let branch = &graph.branches[lane];
        let count = graph
            .commits
            .iter()
            .filter(|commit| commit.branch == branch.name)
            .count();
        match &branch.fork_commit_id {
            Some(fork) => {
                let tag = graph
                    .tags
                    .iter()
                    .filter(|tag| &tag.commit_id == fork)
                    .find(|tag| Some(tag.branch.as_str()) == branch.source_branch.as_deref())
                    .or_else(|| graph.tags.iter().find(|tag| &tag.commit_id == fork));
                LineageMeta::Fork {
                    tag: tag.map_or_else(|| fork.clone(), |tag| tag.name.clone()),
                    after: format!(
                        "{} · {} {count} {}",
                        tr("分叉"),
                        tr("分叉后"),
                        tr("条提交")
                    ),
                }
            }
            None => LineageMeta::Text(tr("旧分支 · 来源未记录").to_string()),
        }
    };

    ui.add_space(10.0);
    // .rg-treehead: lane dot + main + the current badge; the
    // whole row selects the main line, like the pill before it.
    ui.add_space(4.0);
    let head = ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (dot, _) =
                ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 4.5, lane_color(root_lane));
            ui.label(
                egui::RichText::new("main")
                    .size(13.5)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
            );
            if current == Some("main") {
                rg_cur_badge(ui, tr("当前"));
            }
        });
    });
    if ui
        .interact(
            head.response.rect,
            ui.make_persistent_id(("rg-treehead", index_id)),
            egui::Sense::click(),
        )
        .on_hover_text(tr("切回 main 主线"))
        .clicked()
    {
        selection = Some(GraphTarget {
            branch: "main".into(),
            commit: None,
        });
    }
    ui.add_space(4.0);
    // .rg-vernodes: content indented 34 (20 margin + 14
    // padding), a solid 2px rail at the 20 mark, 10px gaps.
    let mut kid_rects: Vec<egui::Rect> = Vec::new();
    let nodes = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 34,
            right: 0,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut first_node = true;
            for (vernode_no, (tag_pos, kids)) in vernodes.iter().enumerate() {
                if !first_node {
                    ui.add_space(10.0);
                }
                first_node = false;
                let tag = &graph.tags[*tag_pos];
                let meta = if kids.is_empty() {
                    tr("主线发布版本").to_string()
                } else {
                    format!(
                        "{} · {}：{}",
                        tr("主线发布版本"),
                        tr("由此分叉"),
                        kids.iter()
                            .map(|&lane| graph.branches[lane].name.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                };
                let badge = (vernode_no == vernodes.len() - 1).then_some(tr("当前发布版"));
                if lineage_row(
                    ui,
                    lane_color(root_lane),
                    &tag.name,
                    &LineageMeta::Text(meta),
                    badge,
                    Some(tr("查看这个版本 →")),
                    false,
                ) {
                    selection = Some(GraphTarget {
                        branch: tag.branch.clone(),
                        commit: Some(tag.commit_id.clone()),
                    });
                }
                if !kids.is_empty() {
                    ui.add_space(6.0);
                    let kids_frame = egui::Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 28,
                            right: 0,
                            top: 0,
                            bottom: 0,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (kid_no, &lane) in kids.iter().enumerate() {
                                if kid_no > 0 {
                                    ui.add_space(8.0);
                                }
                                let branch = &graph.branches[lane];
                                let cur = current == Some(branch.name.as_str());
                                if lineage_row(
                                    ui,
                                    lane_color(lane),
                                    &branch.name,
                                    &branch_meta(lane),
                                    cur.then_some(tr("当前")),
                                    Some(tr("切到这个分支 →")),
                                    cur,
                                ) {
                                    selection = Some(GraphTarget {
                                        branch: branch.name.clone(),
                                        commit: None,
                                    });
                                }
                            }
                        });
                    kid_rects.push(kids_frame.response.rect);
                }
            }
            if !rest.is_empty() {
                if !first_node {
                    ui.add_space(10.0);
                }
                ui.label(
                    egui::RichText::new(tr("其他"))
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(6.0);
                let kids_frame = egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 28,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (kid_no, &lane) in rest.iter().enumerate() {
                            if kid_no > 0 {
                                ui.add_space(8.0);
                            }
                            let branch = &graph.branches[lane];
                            let cur = current == Some(branch.name.as_str());
                            if lineage_row(
                                ui,
                                lane_color(lane),
                                &branch.name,
                                &branch_meta(lane),
                                cur.then_some(tr("当前")),
                                Some(tr("切到这个分支 →")),
                                cur,
                            ) {
                                selection = Some(GraphTarget {
                                    branch: branch.name.clone(),
                                    commit: None,
                                });
                            }
                        }
                    });
                kid_rects.push(kids_frame.response.rect);
            }
        });
    // Rails are painted after layout, over the indent strip:
    // the vernodes rail is solid, the kids rails dashed (the
    // prototype's border-left pair).
    let nodes_rect = nodes.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(nodes_rect.min.x + 20.0, nodes_rect.top()),
            egui::pos2(nodes_rect.min.x + 20.0, nodes_rect.bottom()),
        ],
        egui::Stroke::new(2.0, palette_color(SEPARATOR)),
    );
    for rect in &kid_rects {
        let x = rect.min.x + 16.0;
        for shape in egui::Shape::dashed_line(
            &[
                egui::pos2(x, rect.top()),
                egui::pos2(x, rect.bottom()),
            ],
            egui::Stroke::new(2.0, palette_color(SEPARATOR)),
            5.0,
            4.0,
        ) {
            ui.painter().add(shape);
        }
    }
    selection
}

fn timeline(
    ui: &mut egui::Ui,
    index_id: &str,
    graph: &IndexGraph,
    current: Option<&str>,
) -> Option<GraphTarget> {
    if graph.branches.is_empty() {
        ui.label(tr("没有可显示的分支"));
        return None;
    }
    const LABEL_WIDTH: f32 = 118.0;
    const LANE_HEIGHT: f32 = 34.0;
    const COLORS: [u32; 7] = [
        0x2f6bf5, 0x3fae74, 0x8b5cf6, 0xe0913a, 0xf2555a, 0x0ea5e9, 0xd946ef,
    ];
    let lane_color = |lane: usize| {
        let rgb = COLORS[lane % COLORS.len()];
        egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    };
    let lanes: BTreeMap<&str, usize> = graph
        .branches
        .iter()
        .enumerate()
        .map(|(lane, branch)| (branch.name.as_str(), lane))
        .collect();
    let mut tags = BTreeMap::<(&str, &str), Vec<&str>>::new();
    for tag in &graph.tags {
        tags.entry((&tag.branch, &tag.commit_id))
            .or_default()
            .push(&tag.name);
    }
    let mut tag_widths = BTreeMap::<&str, usize>::new();
    for ((_, id), names) in &tags {
        let width =
            names.iter().map(|name| name.chars().count()).sum::<usize>() + 3 * (names.len() - 1);
        tag_widths
            .entry(*id)
            .and_modify(|existing| *existing = (*existing).max(width))
            .or_insert(width);
    }
    let mut positions = BTreeMap::new();
    let mut next_x = LABEL_WIDTH;
    for commit in &graph.commits {
        next_x += 18.0;
        positions.insert(commit.id.as_str(), next_x);
        if let Some(widest_tag) = tag_widths.get(commit.id.as_str()) {
            next_x += 18.0 + 8.0 * *widest_tag as f32;
        }
    }
    let mut selection = None;
    ui.label(egui::RichText::new(tr("时间 →")).size(11.0).weak());
    egui::ScrollArea::horizontal()
        .id_salt(("index-graph-timeline", index_id))
        .show(ui, |ui| {
            let width = (next_x + 42.0).max(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, LANE_HEIGHT * graph.branches.len() as f32),
                egui::Sense::hover(),
            );
            let point =
                |x: f32, lane: usize| rect.min + egui::vec2(x, (lane as f32 + 0.5) * LANE_HEIGHT);
            for (lane, branch) in graph.branches.iter().enumerate() {
                let color = lane_color(lane);
                let source = branch
                    .source_branch
                    .as_deref()
                    .filter(|_| branch.source_index_id.as_deref() == Some(index_id))
                    .and_then(|name| lanes.get(name).copied());
                let fork_x = branch
                    .fork_commit_id
                    .as_deref()
                    .and_then(|id| positions.get(id).copied());
                let start = if source.is_some() {
                    fork_x.unwrap_or(LABEL_WIDTH)
                } else {
                    LABEL_WIDTH
                };
                let head = branch
                    .head_commit
                    .as_deref()
                    .and_then(|id| positions.get(id).copied())
                    .unwrap_or(start);
                let lane_start = start + if source.is_some() { 12.0 } else { 0.0 };
                let from = point(lane_start, lane);
                let to = point(head.max(lane_start) + 9.0, lane);
                ui.painter()
                    .line_segment([from, to], egui::Stroke::new(2.0, color));
                if let Some(parent) = source {
                    let origin = point(start, parent);
                    let control = egui::vec2(12.0, 0.0);
                    ui.painter()
                        .add(egui::epaint::CubicBezierShape::from_points_stroke(
                            [origin, origin + control, from - control, from],
                            false,
                            egui::Color32::TRANSPARENT,
                            egui::Stroke::new(2.0, color),
                        ));
                    ui.painter().circle_filled(origin, 3.5, color);
                }
                let label = egui::Rect::from_min_size(
                    point(2.0, lane) - egui::vec2(0.0, 11.0),
                    egui::vec2(110.0, 22.0),
                );
                let description = if branch.name != "main" && branch.source_branch.is_none() {
                    tr("旧分支 · 来源未记录").to_owned()
                } else if let Some(source) = &branch.source_branch {
                    format!(
                        "{} {source} · {}",
                        tr("分叉自"),
                        branch
                            .fork_commit_id
                            .as_deref()
                            .unwrap_or_else(|| tr("暂无提交"))
                    )
                } else {
                    tr("主线").to_owned()
                };
                if graph_pill(
                    ui,
                    label,
                    (index_id, "branch", lane),
                    &branch.name,
                    color,
                    current == Some(branch.name.as_str()),
                    &description,
                ) {
                    selection = Some(GraphTarget {
                        branch: branch.name.clone(),
                        commit: None,
                    });
                }
            }
            for commit in &graph.commits {
                let Some(lane) = lanes.get(commit.branch.as_str()).copied() else {
                    continue;
                };
                let center = point(positions[commit.id.as_str()], lane);
                let dot = egui::Rect::from_center_size(center, egui::Vec2::splat(14.0));
                if !ui.is_rect_visible(dot) {
                    continue;
                }
                let color = lane_color(lane);
                ui.painter().circle_filled(center, 4.0, color);
                let hint = format!("{} · {}", commit.id, commit.message);
                let clicked = ui
                    .interact(
                        dot,
                        ui.make_persistent_id((index_id, "commit", &commit.id)),
                        egui::Sense::click(),
                    )
                    .on_hover_text(&hint)
                    .clicked();
                if clicked {
                    selection = Some(GraphTarget {
                        branch: commit.branch.clone(),
                        commit: Some(commit.id.clone()),
                    });
                }
            }
            for ((branch, commit), names) in &tags {
                let (Some(lane), Some(x)) =
                    (lanes.get(branch).copied(), positions.get(commit).copied())
                else {
                    continue;
                };
                let text = names.join(" · ");
                let tag = egui::Rect::from_min_size(
                    point(x + 9.0, lane) - egui::vec2(0.0, 9.0),
                    egui::vec2(12.0 + 8.0 * text.chars().count() as f32, 18.0),
                );
                if graph_pill(
                    ui,
                    tag,
                    (index_id, "tag", branch, commit),
                    &text,
                    lane_color(lane),
                    true,
                    commit,
                ) {
                    selection = Some(GraphTarget {
                        branch: (*branch).into(),
                        commit: Some((*commit).into()),
                    });
                }
            }
        });
    if graph
        .branches
        .iter()
        .any(|branch| branch.name != "main" && branch.source_branch.is_none())
    {
        ui.label(
            egui::RichText::new(tr("旧分支 · 来源未记录"))
                .size(11.0)
                .weak(),
        );
    }
    selection
}

fn graph_pill(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    color: egui::Color32,
    filled: bool,
    hint: &str,
) -> bool {
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let response = ui.interact(rect, ui.make_persistent_id(id), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let ink = if filled {
        if color == ACCENT {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_gray(15)
        }
    } else {
        palette_color(TEXT_MAIN)
    };
    let fill = if filled {
        color
    } else {
        palette_color(FIELD_BG)
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect(
        rect,
        8.0,
        fill,
        egui::Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(11.0),
        ink,
    );
    response
        .on_hover_text(format!("{title} · {hint}"))
        .clicked()
}
