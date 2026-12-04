//! Repository timelines shared by the overview and the index editor.
use super::*;

pub(super) type IndexGraphs = BTreeMap<String, IndexGraph>;

struct GraphTarget {
    branch: String,
    commit: Option<String>,
    /// Open the historical snapshot wall for this commit
    /// instead of focusing it (the vernode's 查看这个版本，
    /// whose prototype semantics are showOldPage — snapshot
    /// design §2.1).
    snapshot: bool,
    /// A completed two-pick compare armed inside the graph
    /// (snapshot design §2.2): (first pick, second pick).
    compare: Option<(String, String)>,
}

/// What a click in the detail graph resolves to: a
/// navigation target (focus a commit / switch branch), or
/// a 「从此派生」 request — a new branch forked at the
/// clicked row's point (`from_commit` set for a version
/// node, None for a branch row, which forks at its head).
/// Derive is an addition the user ordered; the prototype's
/// detail face has no such button (its branch creation
/// sits on the commit detail side).
pub(super) enum LineageHit {
    Target(GraphTarget),
    Derive {
        from: String,
        from_commit: Option<String>,
        at: String,
    },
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
            // Right reserve, the overview wall's form (user
            // rulings 2026-11-30 / 2026-12-02): the overview
            // mount narrows the frame's right margin to 12,
            // so this 10pt right content margin keeps the
            // cards' right edge on the page's 22px line and
            // parks the floating scroll bar in the gap at
            // the content box's right edge.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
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
        // strip above already names the view 派生关系, and
        // the rendered prototype puts no control on this
        // row (the client's former 刷新关系 button had no
        // counterpart there; the 2026-12-04 style pass
        // removed it, S1).
        ui.label(
            egui::RichText::new(tr("派生"))
                .size(18.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        );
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
        match lineage_detail_graph(
            ui,
            &st.index_id,
            graph,
            Some(&st.branch),
            &mut st.lineage_pos,
            &mut st.lineage_cmp_pick,
        ) {
            Some(LineageHit::Target(target)) => {
                if let Some((a, b)) = target.compare {
                    *action = Some(IndexDetailAction::OpenCompare { a, b });
                } else if target.snapshot {
                    if let Some(id) = target.commit {
                        let commits = st.commits.clone().unwrap_or(Value::Null);
                        *action = Some(IndexDetailAction::OpenSnapshot {
                            label: super::index_snapshot::commit_label(
                                &st.detail,
                                &commits,
                                &id,
                            ),
                            commit_id: id,
                        });
                    }
                } else if let Some(id) = target.commit {
                    *action = Some(IndexDetailAction::FocusCommit {
                        branch: target.branch,
                        id,
                    });
                } else if target.branch != st.branch {
                    *action = Some(IndexDetailAction::ChangeBranch(target.branch));
                }
            }
            Some(LineageHit::Derive {
                from,
                from_commit,
                at,
            }) => {
                // The standing naming/confirm dialog (the
                // same one the toolbar's more-actions open)
                // carries the request from here; its submit
                // posts to the branch pathway and reloads.
                st.more_action = Some(IndexMoreAction::Branch {
                    name: format!("{at} 派生"),
                    from,
                    from_commit,
                    at,
                });
            }
            None => {}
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
        // The pill carries the prototype's own margin
        // (.rg-clone: margin 8px 0 2px) wherever it renders.
        // The click always goes by id (F3 of the 2026-12-04
        // pass): the open pathway itself reports a source
        // that cannot be loaded, where the former
        // `repo.is_some()` gate swallowed the click in
        // silence whenever the source was absent from this
        // machine's index list.
        ui.add_space(8.0);
        if rg_clone_pill(ui, source, &text, &hint) {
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
/// have no dash pattern, so the four dashed edges are drawn by
/// hand after the frame (folded in from PR #7). Returns the click.
fn rg_clone_pill(
    ui: &mut egui::Ui,
    id: &str,
    text: &str,
    hint: &str,
) -> bool {
    let amber = palette_color(CHIP_ORANGE_FG);
    let frame = egui::Frame::NONE
        .fill(palette_color(CHIP_ORANGE_BG))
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
    // The prototype uses a dashed amber outline for .rg-clone.
    // egui Frame only supports solid strokes, so draw the four
    // dashed edges explicitly instead of changing it to solid.
    let border = frame.response.rect.shrink(0.5);
    let dash = egui::Stroke::new(1.0, amber);
    for (a, b) in [
        (border.left_top(), border.right_top()),
        (border.right_top(), border.right_bottom()),
        (border.right_bottom(), border.left_bottom()),
        (border.left_bottom(), border.left_top()),
    ] {
        for shape in egui::Shape::dashed_line(&[a, b], dash, 4.0, 3.0) {
            ui.painter().add(shape);
        }
    }
    ui.interact(
        frame.response.rect,
        ui.make_persistent_id(("rg-clone", id)),
        egui::Sense::click(),
    )
    .on_hover_text(hint)
    .clicked()
}

/// A filled full-round canvas pill in the prototype's SVG
/// form: flat lane-colour fill, white 11px / 700 text (the
/// prototype's pill labels are font-weight 700; the text is
/// laid out through a strong layout job — the same path the
/// shell's canvas titles use — since `painter.text` carries
/// no weight), and optional active ring. Brightens slightly
/// on hover like `.rg-pill:hover` / `.rg-tagdot:hover`.
/// Returns `(clicked, hovered)`.
fn rg_canvas_pill_ex(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    color: egui::Color32,
    active_ring: bool,
    hint: &str,
) -> (bool, bool) {
    if !ui.is_rect_visible(rect) {
        return (false, false);
    }
    let response = ui
        .interact(rect, ui.make_persistent_id(id), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let hovered = response.hovered();
    let fill = if hovered {
        color.lerp_to_gamma(egui::Color32::WHITE, 0.14)
    } else {
        color
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect(
        rect,
        rect.height() / 2.0,
        fill,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    if active_ring {
        painter.rect_stroke(
            rect,
            rect.height() / 2.0,
            egui::Stroke::new(1.5, egui::Color32::WHITE),
            egui::StrokeKind::Inside,
        );
    }
    let mut job = std::sync::Arc::unwrap_or_clone(
        egui::WidgetText::from(
            egui::RichText::new(title)
                .size(11.0)
                .strong()
                .color(egui::Color32::WHITE),
        )
        .into_layout_job(ui.style(), egui::FontSelection::Default, ui.text_valign()),
    );
    job.wrap.max_width = f32::INFINITY;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    painter.galley(
        rect.center() - galley.size() / 2.0,
        galley,
        egui::Color32::WHITE,
    );
    let clicked = response
        .on_hover_text(format!("{title} · {hint}"))
        .clicked();
    (clicked, hovered)
}

/// The prototype's .cur-badge: 10.5px / 800 white text on a
/// solid amber (#e0913a) full-round pill, 1/7 padding. A
/// badge inside a positioned-out (dimmed) tree node fades
/// with the node — the prototype's .rg-dim is a whole-node
/// opacity — carried here as a lerp toward the canvas
/// background, the `rg_fade` treatment.
fn rg_cur_badge(ui: &mut egui::Ui, text: &str, dim: bool) {
    egui::Frame::NONE
        .fill(rg_fade(egui::Color32::from_rgb(0xE0, 0x91, 0x3A), dim))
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
                    .color(rg_fade(egui::Color32::WHITE, dim)),
            );
        });
}

/// Queue a one-line feedback toast for the lineage face.
/// The face renders under `&self` (and its graph under a
/// free function), so it cannot reach `App::say`; the line
/// is left in per-index temp data and `index_history_view`
/// drains it into `say` right after the face renders —
/// the prototype answers every positioning click on this
/// face with a toast, where the client used to stay
/// silent (F2 of the 2026-12-04 pass).
fn lin_toast(ui: &mut egui::Ui, index_id: &str, text: String) {
    ui.data_mut(|data| {
        data.insert_temp(egui::Id::new(("lin-toast", index_id)), text);
    });
}

/// The positioned-out fade (the prototype's .rg-dim
/// opacity .45 on a whole tree node, .rg-dimsvg .35 on a
/// canvas tag pill): egui has no per-subtree opacity pass,
/// so the fade is a lerp of each painted colour toward the
/// canvas background by the transparent share — the same
/// result as the prototype's alpha over the page, in both
/// themes (a gamma multiply would darken toward black,
/// which only matches on the dark canvas).
fn rg_fade(color: egui::Color32, dim: bool) -> egui::Color32 {
    if dim {
        color.lerp_to_gamma(palette_color(APP_BG), 0.55)
    } else {
        color
    }
}

/// The prototype's .rg-forktag chip inside a branch row's
/// meta line: panel3 fill, 4px radius, 11.5px / 800 ink text,
/// 0/4 padding.
fn rg_forktag(ui: &mut egui::Ui, text: &str, dim: bool) {
    egui::Frame::NONE
        .fill(rg_fade(palette_color(PRESSED_BG), dim))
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
                    .color(rg_fade(palette_color(TEXT_MAIN), dim)),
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

/// The 「{人} · {时间} 派生」 suffix on a branch row's
/// meta, composed only from what the branch record
/// actually carries: rows written before the derivation
/// fields existed have neither part and get no suffix —
/// an unrecorded derivation stays visibly unrecorded,
/// never backfilled with a guess.
fn derived_suffix(created_ms: i64, created_by: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !created_by.is_empty() {
        parts.push(created_by.to_string());
    }
    if created_ms > 0 {
        parts.push(fmt_time(created_ms));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" · {} {}", parts.join(" · "), tr("派生"))
    }
}

/// What a relationship-tree row reports back: the action
/// button's click, the secondary button's click (the
/// 「从此派生」 slot; rows without one pass None), the
/// tertiary button's click (the vernode compare pick;
/// only vernode rows pass that slot), a click on the row
/// body itself (only for rows the caller marked
/// `row_clickable` — the prototype positions the graph
/// from its vernode rows), and the row's rect (the caller
/// scrolls the current branch's row into view with it).
struct LineageRowOutcome {
    button: bool,
    /// The secondary action's click (the 「从此派生」
    /// slot; rows without one never set it).
    button2: bool,
    /// The tertiary action's click (the vernode's
    /// compare pick; only vernode rows carry the slot).
    button3: bool,
    row: bool,
    rect: egui::Rect,
}

/// The 「从此派生」 .btn on its own, for the branchless
/// note row (the one main-line row that is not a
/// lineage_row frame): same fill, stroke, radius and
/// height as the rows' second slot, and the S4 text form
/// (12px / 600). A main line without a
/// single commit has nothing to fork from, so there the
/// button greys instead of vanishing (the client's
/// disabled style) and its hover says why. Reports the
/// click and the button's rect.
fn rg_derive_btn(ui: &mut egui::Ui, enabled: bool) -> (bool, egui::Rect) {
    let response = ui
        .add_enabled(
            enabled,
            egui::Button::new(
                egui::RichText::new(tr("从此派生"))
                    .size(12.0)
                    .strong(),
            )
            .fill(palette_color(BTN_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                .corner_radius(6)
                .min_size(egui::vec2(0.0, 28.0)),
        )
        .on_disabled_hover_text(tr("暂无提交"));
    (response.clicked(), response.rect)
}

/// One .rg-branch row of the relationship tree: panel2 fill,
/// separator border (accent + accent-soft fill when `cur`),
/// 8/12 padding, a 9px lane dot, a title/meta column, any
/// amber badges and an optional .btn action at the right,
/// with a second .btn slot beside it (「从此派生」) and a
/// third, on vernode rows only, for the compare pick.
/// Border width follows the client's standing card rule
/// (a constant 1.5, colour-only state change) and the
/// radius the standing 0/2/4/6 scale, where the prototype
/// has 1px / 8px. `pos` is the
/// prototype's .rg-pos form (the positioned vernode): the
/// border steps to the accent and the fill stays panel2 —
/// the accent-soft wash belongs to .cur alone. Both state
/// rules carry the same inset ring (box-shadow 0 0 0 1px
/// accent inset, on .rg-pos and .rg-branch.cur alike);
/// it IS drawn, as a 1px accent band just inside the
/// border (inspection fixes after the S3 pass — the
/// no-ring retention is fully retired). `dim`
/// renders the prototype's positioned-out node form (its
/// .rg-dim fades the whole node): egui rows here have no
/// opacity pass, so every painted colour of the row —
/// frame, dot, ink, chips, badges, buttons — goes through
/// the `rg_fade` lerp toward the canvas background. A
/// row-body click never fires through the action button
/// (its rect is excluded), matching the prototype, where
/// the button and the row are separate targets.
///
/// Registration order (F1, 2026-12-04): the row-body
/// click is registered BEFORE the row's content is laid
/// out, on the previous frame's row rect (temp data under
/// the row's persistent id). The fork's hit test hands a
/// tied click to the LAST registered widget, so the old
/// order — buttons inside the frame first, the whole-row
/// interact after — let the row steal every in-row button
/// click and its hover, and the row's own button-rect
/// exclusion then dropped the click entirely: the rows'
/// buttons were dead. Registered first, the row keeps
/// body clicks and the buttons win their own rects; a
/// row's first frame has no stored rect yet, so its body
/// is clickable only from the second frame on — the
/// buttons already work on the first.
///
/// The meta line is single-line (S5): the prototype's
/// .rg-bmeta is nowrap with an ellipsis, where the
/// client's wrapping label grew long rows to two lines
/// and made the tree's row heights uneven. The
/// title/meta column is width-bounded by what the
/// right-hand cluster (buttons + badges) measures, and
/// the meta labels truncate inside it. The buttons carry
/// the prototype's .rg-goto text (S4): 12px / 600, where
/// the client had 12.5px regular.
fn lineage_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    dot_color: egui::Color32,
    title: &str,
    meta: &LineageMeta,
    badges: &[&str],
    button: Option<&str>,
    button2: Option<&str>,
    button3: Option<&str>,
    cur: bool,
    pos: bool,
    dim: bool,
    row_clickable: bool,
) -> LineageRowOutcome {
    let mut clicked = false;
    let mut clicked2 = false;
    let mut clicked3 = false;
    let mut button_rect = egui::Rect::NOTHING;
    let mut button2_rect = egui::Rect::NOTHING;
    let mut button3_rect = egui::Rect::NOTHING;
    let dot_color = rg_fade(dot_color, dim);
    let row_id = ui.make_persistent_id(("lin-row", id_salt));
    let row_response = if row_clickable {
        ui.data_mut(|data| data.get_temp::<egui::Rect>(row_id))
            .map(|prev| {
                ui.interact(prev, row_id, egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
            })
    } else {
        None
    };
    // The right cluster's measured width, for the meta
    // column's bound above: button text at the S4 form
    // (12px / 600) plus the button's own padding and
    // stroke, badges at their 10.5px / 600 plus the
    // badge's 7+7 padding, and the layout's own gaps
    // (9pt between button slots and before the badges,
    // 6pt between badges).
    let pad_x = ui.style().spacing.button_padding.x;
    let text_w = |ui: &mut egui::Ui, text: &str, size: f32| -> f32 {
        let mut job = std::sync::Arc::unwrap_or_clone(
            egui::WidgetText::from(egui::RichText::new(text).size(size).strong())
                .into_layout_job(
                    ui.style(),
                    egui::FontSelection::Default,
                    ui.text_valign(),
                ),
        );
        job.wrap.max_width = f32::INFINITY;
        ui.fonts_mut(|fonts| fonts.layout_job(job)).size().x
    };
    let button_labels: Vec<&str> = [button, button2, button3].into_iter().flatten().collect();
    let mut cluster_w = 0.0f32;
    for label in &button_labels {
        cluster_w += text_w(ui, label, 12.0) + pad_x * 2.0 + 2.0;
    }
    if button_labels.len() > 1 {
        cluster_w += 9.0 * (button_labels.len() - 1) as f32;
    }
    if !button_labels.is_empty() && !badges.is_empty() {
        cluster_w += 9.0;
    }
    for (i, badge) in badges.iter().enumerate() {
        if i > 0 {
            cluster_w += 6.0;
        }
        cluster_w += text_w(ui, badge, 10.5) + 14.0;
    }
    let frame = egui::Frame::NONE
        .fill(rg_fade(
            palette_color(if cur { ACCENT_SOFT } else { CARD_BG }),
            dim,
        ))
        .stroke(egui::Stroke::new(
            1.5,
            rg_fade(
                if cur || pos {
                    ACCENT
                } else {
                    palette_color(SEPARATOR)
                },
                dim,
            ),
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
            // This row must go through `ui.horizontal`, NOT a
            // raw `with_layout(left_to_right(Center))`: the raw
            // form hands the row this frame's whole max height
            // (the vernodes frame's available height, i.e. the
            // face's scroll viewport), and egui's centre
            // cross-align rule then stretches every widget in
            // the row — and with it this frame's painted box —
            // to that full height (the first vernode on the
            // face filled the whole screen; rows laid out after
            // it saw no height left, which is why only it
            // stretched). `ui.horizontal` allocates its row
            // height up front, so the row — and the box —
            // stay content-sized, like the treehead row above.
            ui.horizontal(|ui| {
                let (dot, _) =
                    ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, dot_color);
                ui.add_space(9.0);
                let col_w = (ui.available_width() - cluster_w - 6.0).max(80.0);
                ui.vertical(|ui| {
                    ui.set_max_width(col_w);
                    ui.label(
                        egui::RichText::new(title)
                            .size(13.0)
                            .strong()
                            .color(rg_fade(palette_color(TEXT_MAIN), dim)),
                    );
                    match meta {
                        LineageMeta::Text(text) => {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(text)
                                        .size(11.5)
                                        .color(rg_fade(palette_color(TEXT_WEAK), dim)),
                                )
                                .truncate(),
                            );
                        }
                        LineageMeta::Fork { tag, after } => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(tr("基于"))
                                        .size(11.5)
                                        .color(rg_fade(palette_color(TEXT_WEAK), dim)),
                                );
                                ui.add_space(3.0);
                                rg_forktag(ui, tag, dim);
                                ui.add_space(3.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(after)
                                            .size(11.5)
                                            .color(rg_fade(
                                                palette_color(TEXT_WEAK),
                                                dim,
                                            )),
                                    )
                                    .truncate(),
                                );
                            });
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(label) = button {
                        let response = ui.add(
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .size(12.0)
                                    .strong()
                                    .color(rg_fade(palette_color(TEXT_MAIN), dim)),
                            )
                            .fill(rg_fade(palette_color(BTN_BG), dim))
                            .stroke(egui::Stroke::new(
                                1.0,
                                rg_fade(palette_color(FIELD_BORDER), dim),
                            ))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                        );
                        button_rect = response.rect;
                        if response.clicked() {
                            clicked = true;
                        }
                    }
                    if let Some(label) = button2 {
                        if button.is_some() {
                            ui.add_space(9.0);
                        }
                        let response = ui.add(
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .size(12.0)
                                    .strong()
                                    .color(rg_fade(palette_color(TEXT_MAIN), dim)),
                            )
                            .fill(rg_fade(palette_color(BTN_BG), dim))
                            .stroke(egui::Stroke::new(
                                1.0,
                                rg_fade(palette_color(FIELD_BORDER), dim),
                            ))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                        );
                        button2_rect = response.rect;
                        if response.clicked() {
                            clicked2 = true;
                        }
                    }
                    if let Some(label) = button3 {
                        if button.is_some() || button2.is_some() {
                            ui.add_space(9.0);
                        }
                        let response = ui.add(
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .size(12.0)
                                    .strong()
                                    .color(rg_fade(palette_color(TEXT_MAIN), dim)),
                            )
                            .fill(rg_fade(palette_color(BTN_BG), dim))
                            .stroke(egui::Stroke::new(
                                1.0,
                                rg_fade(palette_color(FIELD_BORDER), dim),
                            ))
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 28.0)),
                        );
                        button3_rect = response.rect;
                        if response.clicked() {
                            clicked3 = true;
                        }
                    }
                    if !badges.is_empty() {
                        if button.is_some() || button2.is_some() || button3.is_some() {
                            ui.add_space(9.0);
                        }
                        for (i, badge) in badges.iter().rev().enumerate() {
                            if i > 0 {
                                ui.add_space(6.0);
                            }
                            rg_cur_badge(ui, badge, dim);
                        }
                    }
                });
            });
        });
    let rect = frame.response.rect;
    if row_clickable {
        ui.data_mut(|data| data.insert_temp(row_id, rect));
    }
    if pos || cur {
        // The inset ring both state rules carry
        // (prototype CSS: box-shadow 0 0 0 1px
        // var(--accent) inset, identically on
        // .rg-vernode.rg-pos > .rg-verrow and on
        // .rg-branch.cur): a 1px accent band
        // immediately inside the row's border,
        // concentric with its radius (6 - 1.5 border =
        // 4.5), in the border's own colour pipeline so a
        // faded row fades its ring with it (the S4
        // whole-node rule). `pos` and `cur` never
        // coincide at a call site, so the band still
        // paints exactly once per row.
        ui.painter().rect_stroke(
            rect.shrink(1.5),
            4.5,
            egui::Stroke::new(1.0, rg_fade(ACCENT, dim)),
            egui::StrokeKind::Inside,
        );
    }
    let mut row = false;
    if let Some(response) = &row_response {
        let click_pos =
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        row = response.clicked()
            && click_pos.map_or(true, |pos| {
                !button_rect.contains(pos)
                    && !button2_rect.contains(pos)
                    && !button3_rect.contains(pos)
            });
    }
    LineageRowOutcome {
        button: clicked,
        button2: clicked2,
        button3: clicked3,
        row,
        rect,
    }
}

/// The #7g detail presentation — the prototype's
/// `repoGraphHtml(..., detail: true, bare: true)`: a
/// right-aligned 「时间 →」 bar, the network graph (main lane
/// carrying its version pills on the axis points, branch
/// lanes forking off with name pills at their ends), then
/// the relationship tree: a main treehead, one vernode per
/// main-line version with its forked branches nested under
/// a dashed rail, and an 「其他」 bucket for branches whose
/// fork point is not a main-line version. Same data as
/// `timeline` (which the overview keeps): plain commit
/// dots focus their commit, branch pills and rows select
/// their branch, and main-line version pills and vernode
/// rows position the graph (the prototype's rgPosition):
/// the pinned version keeps its colour, later versions
/// fade, and the pinned row wears a 定位 badge, until it
/// is clicked again or the branch changes.
fn lineage_detail_graph(
    ui: &mut egui::Ui,
    index_id: &str,
    graph: &IndexGraph,
    current: Option<&str>,
    pos_state: &mut Option<String>,
    cmp_state: &mut Option<String>,
) -> Option<LineageHit> {
    if graph.branches.is_empty() {
        ui.label(
            egui::RichText::new(tr("没有可显示的分支"))
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return None;
    }
    // Positioning state, kept in the detail state (the
    // face's own lifetime: the detail body clears it on
    // any frame that does not render this face, so
    // leaving the face drops it, as the prototype's
    // re-render drops its .rg-pos classes — interact
    // audit C1; it used to live in egui temp data, which
    // no face switch ever cleared). A branch switch also
    // releases the pin — the prototype re-renders the
    // whole view on a switch.
    let branch_id = egui::Id::new(("lin-branch", index_id));
    let cur_branch = current.unwrap_or("main");
    let prev_branch: Option<String> = ui.data_mut(|data| data.get_temp(branch_id));
    let branch_changed = prev_branch.as_deref() != Some(cur_branch);
    if branch_changed {
        ui.data_mut(|data| {
            data.insert_temp(branch_id, cur_branch.to_string());
        });
        *pos_state = None;
    }
    let mut pos_commit: Option<String> = if branch_changed {
        None
    } else {
        pos_state.clone()
    };
    // Compare pick state (snapshot design §2.2), kept in
    // the same detail-state home as the positioning pin:
    // a 对比 pick on one vernode arms it, a pick on another
    // vernode completes the pair, and a branch switch or
    // leaving the face releases it.
    if branch_changed {
        *cmp_state = None;
    }
    let cmp_pick: Option<String> = if branch_changed {
        None
    } else {
        cmp_state.clone()
    };
    // Main-line tags in TIME order (positions into
    // graph.tags), the one order every consumer below
    // reads: vernode rows stack oldest at the top, the
    // 当前发布版 badge belongs to the newest tag, and
    // rgPosition fades the versions AFTER the pinned one.
    let commit_pos: std::collections::HashMap<&str, usize> = graph
        .commits
        .iter()
        .enumerate()
        .map(|(pos, commit)| (commit.id.as_str(), pos))
        .collect();
    let mut main_tags: Vec<usize> = graph
        .tags
        .iter()
        .enumerate()
        .filter(|(_, tag)| tag.branch == "main")
        .map(|(pos, _)| pos)
        .collect();
    main_tags.sort_by_key(|&pos| {
        commit_pos
            .get(graph.tags[pos].commit_id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    // Main-line version order, for fading whatever follows
    // the pinned point (graph pills and tree nodes alike).
    let main_order: std::collections::HashMap<&str, usize> = main_tags
        .iter()
        .enumerate()
        .map(|(order, &pos)| (graph.tags[pos].commit_id.as_str(), order))
        .collect();
    let pos_order: Option<usize> = pos_commit
        .as_deref()
        .and_then(|commit| main_order.get(commit).copied());
    const TOP_Y: f32 = 26.0;
    const LANE_HEIGHT: f32 = 34.0;
    const X0: f32 = 64.0;
    const TAG_GAP: f32 = 112.0;
    const COLORS: [u32; 7] = [
        0x2f6bf5, 0x3fae74, 0x8b5cf6, 0xe0913a, 0xf2555a, 0x0ea5e9, 0xd946ef,
    ];
    let lane_color = |lane: usize| {
        let rgb = COLORS[lane % COLORS.len()];
        egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    };
    // Ensure "main" always occupies lane 0 at the top (prototype `topY`),
    // followed by all non-main branches in order.
    let Some(root_pos) = graph.branches.iter().position(|branch| branch.name == "main") else {
        ui.label(
            egui::RichText::new(tr("没有可显示的分支"))
                .size(13.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return None;
    };
    let mut ordered_branches: Vec<usize> = Vec::with_capacity(graph.branches.len());
    ordered_branches.push(root_pos);
    for idx in 0..graph.branches.len() {
        if idx != root_pos {
            ordered_branches.push(idx);
        }
    }
    let lane_of_branch: BTreeMap<&str, usize> = ordered_branches
        .iter()
        .enumerate()
        .map(|(lane, &b_idx)| (graph.branches[b_idx].name.as_str(), lane))
        .collect();
    let mut tags = BTreeMap::<(&str, &str), Vec<&str>>::new();
    for tag in &graph.tags {
        tags.entry((&tag.branch, &tag.commit_id))
            .or_default()
            .push(&tag.name);
    }
    // Pill widths follow the prototype's formula (S9):
    // version pills are char count × 7.2 + 16, branch
    // pills char count × 6.5 + 18 (JS length — a CJK
    // character counts once), where measuring the drawn
    // glyphs made CJK-labelled pills wider than the
    // prototype's.
    let version_pill_w = |text: &str| text.chars().count() as f32 * 7.2 + 16.0;
    let branch_pill_w = |text: &str| text.chars().count() as f32 * 6.5 + 18.0;
    // Prototype #20.1.5 (`repoGraphHtml`): the main lane plots ONLY
    // tagged versions (never untagged raw commits), deduplicated by
    // commit_id in chronological order.
    let mut main_tagged: Vec<(&str, String, f32)> = Vec::new();
    for &tag_pos in &main_tags {
        let cid = graph.tags[tag_pos].commit_id.as_str();
        if main_tagged.iter().any(|(existing, _, _)| *existing == cid) {
            continue;
        }
        let label = tags
            .get(&("main", cid))
            .map(|names| names.join(" · "))
            .unwrap_or_else(|| graph.tags[tag_pos].name.clone());
        let w = version_pill_w(&label);
        main_tagged.push((cid, label, w));
    }
    let mut tag_x: BTreeMap<&str, f32> = BTreeMap::new();
    let mut tag_w: BTreeMap<&str, f32> = BTreeMap::new();
    let mut prev_x = X0;
    let mut prev_w = 0.0_f32;
    for (i, (cid, _, w)) in main_tagged.iter().enumerate() {
        let x = if i == 0 {
            X0
        } else {
            (prev_x + TAG_GAP).max(prev_x + prev_w / 2.0 + *w / 2.0 + 24.0)
        };
        tag_x.insert(*cid, x);
        tag_w.insert(*cid, *w);
        prev_x = x;
        prev_w = *w;
    }
    let main_end_x = main_tagged
        .last()
        .map_or(X0, |(cid, _, w)| tag_x[cid] + *w / 2.0);
    // Track hovered main tag commit from previous frame so curves & lanes
    // can highlight cleanly (prototype `.rg-curve.rg-hot, .rg-lane.rg-hot`).
    let hover_id = egui::Id::new(("lin-hover", index_id));
    let hovered_tag: Option<String> = ui.data_mut(|data| data.get_temp(hover_id));

    // Per-lane geometry for non-main branches (matching prototype `repoGraphHtml`).
    struct BranchGeom<'a> {
        branch_idx: usize,
        lane: usize,
        fork_lane: usize,
        fork_commit: Option<&'a str>,
        fork_x: f32,
        fork_half: f32,
        sx: f32,
        last_x: f32,
        pill_x: f32,
        right: f32,
        commits: Vec<&'a qimu_core::store::IndexGraphCommit>,
    }
    let mut branch_geoms: Vec<BranchGeom> = Vec::new();
    for (lane, &b_idx) in ordered_branches.iter().enumerate().skip(1) {
        let branch = &graph.branches[b_idx];
        let mut fork_lane = 0usize;
        let mut fork_x = X0;
        let mut fork_half = 0.0_f32;
        if branch.source_index_id.as_deref() == Some(index_id) {
            let src_name = branch.source_branch.as_deref().unwrap_or("main");
            if src_name == "main" {
                if let Some(fid) = branch.fork_commit_id.as_deref() {
                    if let (Some(&x), Some(&w)) = (tag_x.get(fid), tag_w.get(fid)) {
                        fork_x = x;
                        fork_half = w / 2.0;
                    } else if let Some(&fpos) = commit_pos.get(fid) {
                        if let Some((cid, _, w)) = main_tagged
                            .iter()
                            .rev()
                            .find(|(cid, _, _)| commit_pos.get(*cid).copied().is_some_and(|p| p <= fpos))
                        {
                            fork_x = tag_x[cid];
                            fork_half = *w / 2.0;
                        }
                    }
                }
            } else if let Some(&parent_lane) = lane_of_branch.get(src_name) {
                if let Some(parent_geom) = branch_geoms.iter().find(|g| g.lane == parent_lane) {
                    fork_lane = parent_lane;
                    fork_x = parent_geom.last_x;
                    if let Some(fid) = branch.fork_commit_id.as_deref() {
                        if let Some(pos_in_parent) =
                            parent_geom.commits.iter().position(|c| c.id == fid)
                        {
                            fork_x = parent_geom.sx + 14.0 + pos_in_parent as f32 * 22.0;
                        }
                    }
                }
            }
        }
        let mut own: Vec<&qimu_core::store::IndexGraphCommit> = graph
            .commits
            .iter()
            .filter(|commit| commit.branch == branch.name)
            .collect();
        if own.len() > 8 {
            own = own.split_off(own.len() - 8);
        }
        let n = own.len().max(1);
        let sx = fork_x + fork_half + 26.0;
        let last_x = sx + 14.0 + (n - 1) as f32 * 22.0;
        let pill_x = last_x + 9.0;
        let pill_w = branch_pill_w(&branch.name);
        branch_geoms.push(BranchGeom {
            branch_idx: b_idx,
            lane,
            fork_lane,
            fork_commit: branch.fork_commit_id.as_deref(),
            fork_x,
            fork_half,
            sx,
            last_x,
            pill_x,
            right: pill_x + pill_w,
            commits: own,
        });
    }
    let total_width = branch_geoms
        .iter()
        .map(|g| g.right)
        .fold(main_end_x + 70.0, f32::max)
        + 20.0;

    let mut selection = None;
    let mut new_hovered_tag: Option<String> = None;
    // .rg-timebar: 11px right-aligned muted hint above the graph.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.label(
            egui::RichText::new(tr("时间 →"))
                .size(11.0)
                .color(palette_color(TEXT_WEAK)),
        );
    });
    ui.add_space(8.0);
    egui::ScrollArea::horizontal()
        .id_salt(("index-graph-detail", index_id))
        .show(ui, |ui| {
            let height = TOP_Y + LANE_HEIGHT * ordered_branches.len() as f32 + 6.0;
            let width = total_width.max(ui.available_width());
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            let point =
                |x: f32, lane: usize| rect.min + egui::vec2(x, TOP_Y + lane as f32 * LANE_HEIGHT);
            // Main horizontal axis (drawn when 2+ tagged versions exist, matching prototype).
            if let (Some((first_cid, _, _)), Some((last_cid, _, _))) =
                (main_tagged.first(), main_tagged.last())
            {
                if main_tagged.len() > 1 {
                    let c0 = lane_color(0);
                    let main_line_color =
                        egui::Color32::from_rgba_unmultiplied(c0.r(), c0.g(), c0.b(), 115);
                    ui.painter().line_segment(
                        [point(tag_x[first_cid], 0), point(tag_x[last_cid], 0)],
                        egui::Stroke::new(2.0, main_line_color),
                    );
                }
            }
            // Branch fork curves and lane segments.
            for geom in &branch_geoms {
                let color = lane_color(geom.lane);
                let is_hot = geom.fork_commit.is_some_and(|fc| {
                    hovered_tag.as_deref() == Some(fc) || pos_commit.as_deref() == Some(fc)
                });
                let curve_stroke = if is_hot { 4.0 } else { 2.0 };
                let lane_alpha = if is_hot { 255 } else { 128 };
                let origin = point(geom.fork_x + geom.fork_half + 4.0, geom.fork_lane);
                let end = point(geom.sx, geom.lane);
                let c1 = point(geom.fork_x + geom.fork_half + 18.0, geom.fork_lane);
                let c2 = point(geom.sx - 14.0, geom.lane);
                ui.painter()
                    .add(egui::epaint::CubicBezierShape::from_points_stroke(
                        [origin, c1, c2, end],
                        false,
                        egui::Color32::TRANSPARENT,
                        egui::Stroke::new(curve_stroke, color),
                    ));
                if geom.commits.len() > 1 {
                    let line_color = egui::Color32::from_rgba_unmultiplied(
                        color.r(),
                        color.g(),
                        color.b(),
                        lane_alpha,
                    );
                    ui.painter().line_segment(
                        [point(geom.sx, geom.lane), point(geom.last_x, geom.lane)],
                        egui::Stroke::new(curve_stroke, line_color),
                    );
                }
            }
            // The main lane's text label, right-anchored above
            // the axis start: the prototype's SVG text is
            // 11px / 700 in the muted ink, baseline at
            // topY - 12 — drawn through a strong layout job
            // (painter.text carries no weight), bottom-right
            // anchored on the same point as before.
            let mut main_job = std::sync::Arc::unwrap_or_clone(
                egui::WidgetText::from(
                    egui::RichText::new("main")
                        .size(11.0)
                        .strong()
                        .color(palette_color(TEXT_WEAK)),
                )
                .into_layout_job(
                    ui.style(),
                    egui::FontSelection::Default,
                    ui.text_valign(),
                ),
            );
            main_job.wrap.max_width = f32::INFINITY;
            let main_galley = ui.fonts_mut(|fonts| fonts.layout_job(main_job));
            let main_anchor = point(X0 - 10.0, 0) - egui::vec2(0.0, 9.0);
            ui.painter().galley(
                main_anchor - main_galley.size(),
                main_galley,
                palette_color(TEXT_WEAK),
            );
            // Main lane: ONLY tagged version pills (no untagged commit dots).
            for (cid, label, w) in &main_tagged {
                let center = point(tag_x[cid], 0);
                let pill = egui::Rect::from_center_size(center, egui::vec2(*w, 18.0));
                let hint = format!("版本 {label} · 点击定位到该时点");
                let order = main_order[*cid];
                let pinned = pos_order == Some(order);
                let pill_color = if pos_order.is_some_and(|p| order > p) {
                    // .rg-dimsvg: opacity .35 over the page —
                    // a lerp toward the canvas background
                    // (see rg_fade), not a darken.
                    lane_color(0).lerp_to_gamma(palette_color(APP_BG), 0.65)
                } else {
                    lane_color(0)
                };
                let (clicked, hovered) = rg_canvas_pill_ex(
                    ui,
                    pill,
                    (index_id, "tag", "main", *cid),
                    label,
                    pill_color,
                    pinned,
                    &hint,
                );
                if hovered {
                    new_hovered_tag = Some((*cid).to_string());
                }
                if clicked {
                    if pinned {
                        *pos_state = None;
                        pos_commit = None;
                        lin_toast(ui, index_id, tr("已回到主线最新位置。").to_string());
                    } else {
                        *pos_state = Some((*cid).to_string());
                        pos_commit = Some((*cid).to_string());
                        // The prototype's rgPosition toast:
                        // the branches forked at or before
                        // the pinned version, by name.
                        let names: Vec<&str> = graph
                            .branches
                            .iter()
                            .filter(|branch| branch.name != "main")
                            .filter(|branch| {
                                branch
                                    .fork_commit_id
                                    .as_deref()
                                    .and_then(|fork| main_order.get(fork).copied())
                                    .is_some_and(|fork_order| fork_order <= order)
                            })
                            .map(|branch| branch.name.as_str())
                            .collect();
                        let names = if names.is_empty() {
                            tr("无").to_string()
                        } else {
                            names.join("、")
                        };
                        lin_toast(
                            ui,
                            index_id,
                            craft_i18n::fmt(
                                tr("已定位到 main @ {ver}（其后版本已淡出）· 该时点分支：{names}"),
                                &[("ver", label), ("names", &names)],
                            ),
                        );
                    }
                }
            }
            // Non-main branch commit dots and end pills.
            for geom in &branch_geoms {
                let branch = &graph.branches[geom.branch_idx];
                let color = lane_color(geom.lane);
                if geom.commits.is_empty() {
                    let center = point(geom.sx + 14.0, geom.lane);
                    ui.painter().circle_filled(center, 4.0, color);
                } else {
                    for (d, commit) in geom.commits.iter().enumerate() {
                        let center = point(geom.sx + 14.0 + d as f32 * 22.0, geom.lane);
                        let dot = egui::Rect::from_center_size(center, egui::Vec2::splat(14.0));
                        if !ui.is_rect_visible(dot) {
                            continue;
                        }
                        ui.painter().circle_filled(center, 4.0, color);
                        let tag_suffix = tags
                            .get(&(branch.name.as_str(), commit.id.as_str()))
                            .map(|names| format!(" [{}]", names.join(" · ")))
                            .unwrap_or_default();
                        let hint = format!("{}{} · {}", commit.id, tag_suffix, commit.message);
                        let clicked = ui
                            .interact(
                                dot,
                                ui.make_persistent_id((index_id, "commit", &commit.id)),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&hint)
                            .clicked();
                        if clicked {
                            selection = Some(GraphTarget {
                                branch: branch.name.clone(),
                                commit: Some(commit.id.clone()),
                                snapshot: false,
                                compare: None,
                            });
                        }
                    }
                }
                let w = branch_pill_w(&branch.name);
                let pill = egui::Rect::from_min_size(
                    point(geom.pill_x, geom.lane) - egui::vec2(0.0, 9.5),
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
                // The prototype's canvas branch pill carries
                // no current marker (the white ring is the
                // positioned tag pill's .rg-cur alone); the
                // current branch is marked in the tree.
                let (clicked, _) = rg_canvas_pill_ex(
                    ui,
                    pill,
                    (index_id, "branch", geom.lane),
                    &branch.name,
                    color,
                    false,
                    &description,
                );
                if clicked {
                    selection = Some(GraphTarget {
                        branch: branch.name.clone(),
                        commit: None,
                        snapshot: false,
                        compare: None,
                    });
                    if branch.name != cur_branch {
                        lin_toast(
                            ui,
                            index_id,
                            craft_i18n::fmt(
                                tr("已切换到分支「{name}」查看：高亮与坐标栏已随之移动（只定位，不改数据）。"),
                                &[("name", &branch.name)],
                            ),
                        );
                    }
                }
            }
        });
    ui.data_mut(|data| {
        if let Some(cid) = new_hovered_tag {
            data.insert_temp(hover_id, cid);
        } else {
            data.remove_temp::<String>(hover_id);
        }
    });

    // Zero-tag hint (our addition, user ruling 2026-12-01
    // 19:21): with commits on the graph but not one tag,
    // the main line carries no version pill and no vernode
    // exists — say why, and where a version comes from.
    // Any tag at all retires the line; a commit-less index
    // keeps its existing empty states untouched.
    if !graph.commits.is_empty() && graph.tags.is_empty() {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(tr(
                "暂无发布版本 · 在工具栏点「打 tag 发布新版本」，或到提交图（20.1.2）打 tag 后，这里会显示版本号",
            ))
            .size(13.0)
            .color(palette_color(TEXT_WEAK)),
        );
    }

    // ── Relationship tree (.rg-tree) ────────────────────────
    // 「从此派生」 clicks collect here, apart from the
    // navigation selection; a frame reports at most one hit
    // and the derive (processed later in the tree) wins.
    let mut derive: Option<LineageHit> = None;
    let root_lane = lane_of_branch["main"];
    let main_head = graph.branches[root_pos].head_commit.clone();
    let others: Vec<usize> = (0..graph.branches.len())
        .filter(|&lane| lane != root_pos)
        .collect();
    if others.is_empty() && main_tags.is_empty() {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(tr("暂无分支 · 独立主线"))
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (clicked, _) = rg_derive_btn(ui, main_head.is_some());
                    if clicked {
                        derive = Some(LineageHit::Derive {
                            from: "main".into(),
                            from_commit: main_head.clone(),
                            at: "main".into(),
                        });
                    }
                });
            });
        });
        return derive.or_else(|| selection.map(LineageHit::Target));
    }
    // Group each non-main branch under the main-line version
    // it forked from; the rest land in the 「其他」 bucket.
    // (main_tags is the time-ordered list built at the top
    // of this function — vernode rows inherit that order.)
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
                        "{} · {} {count} {}{}",
                        tr("分叉"),
                        tr("分叉后"),
                        tr("条提交"),
                        derived_suffix(branch.created_ms, &branch.created_by)
                    ),
                }
            }
            None => LineageMeta::Text(format!(
                "{}{}",
                tr("旧分支 · 来源未记录"),
                derived_suffix(branch.created_ms, &branch.created_by)
            )),
        }
    };

    // The pinned vernode (if the pin names a main-line
    // version at all) and the current branch's row rect,
    // collected for the once-per-change scroll below.
    let pos_idx: Option<usize> = pos_commit.as_deref().and_then(|commit| {
        vernodes
            .iter()
            .position(|(tag_pos, _)| graph.tags[*tag_pos].commit_id.as_str() == commit)
    });
    let mut scroll_rect: Option<egui::Rect> = None;

    ui.add_space(10.0);
    // .rg-treehead: lane dot + main + the current badge; the
    // whole row selects the main line, like the pill before it.
    // The rendered prototype's treehead carries no button
    // (S6 of the 2026-12-04 pass: the main line's own
    // 「从此派生」 that used to sit at the row's right end
    // is gone with the rest of the density alignment —
    // forking from the main head runs through the commit
    // graph's 从此提交拉分支 and the toolbar). The row
    // click is registered BEFORE the row is laid out, on
    // the previous frame's rect — the lineage_row F1
    // discipline, kept here so the treehead's registration
    // order matches the rows' (nothing inside the row may
    // ever be shadowed by it again).
    ui.add_space(4.0);
    // The prototype's treehead hover rule (.rg-treehead:hover
    // b { color: accent }): the label is laid out before the
    // row's interact runs, so the hover state rides temp
    // data from the previous frame — the same one-frame lag
    // as the canvas hover above.
    let head_hover_id = egui::Id::new(("lin-head-hover", index_id));
    let head_hovered: bool =
        ui.data_mut(|data| data.get_temp(head_hover_id).unwrap_or(false));
    let head_id = ui.make_persistent_id(("rg-treehead", index_id));
    let head_response = ui
        .data_mut(|data| data.get_temp::<egui::Rect>(head_id))
        .map(|prev| {
            ui.interact(prev, head_id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tr("切回 main 主线"))
        });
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
                    .color(if head_hovered {
                        ACCENT
                    } else {
                        palette_color(TEXT_MAIN)
                    }),
            );
            if current == Some("main") {
                rg_cur_badge(ui, tr("当前"), false);
            }
        });
    });
    ui.data_mut(|data| data.insert_temp(head_id, head.response.rect));
    if let Some(response) = &head_response {
        ui.data_mut(|data| data.insert_temp(head_hover_id, response.hovered()));
        if response.clicked() {
            *pos_state = None;
            selection = Some(GraphTarget {
                branch: "main".into(),
                commit: None,
                snapshot: false,
                compare: None,
            });
            lin_toast(
                ui,
                index_id,
                if cur_branch == "main" {
                    tr("当前已在 main 主线。").to_string()
                } else {
                    tr("已切回 main 主线。").to_string()
                },
            );
        }
    }
    ui.add_space(4.0);
    // .rg-vernodes: content indented 34 (20 margin + 14
    // padding), a solid 2px rail at the 20 mark, 10px gaps.
    let mut kid_rects: Vec<(egui::Rect, bool)> = Vec::new();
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
                let positioned = pos_idx == Some(vernode_no);
                let dim = pos_idx.is_some_and(|p| vernode_no > p);
                let mut badges: Vec<&str> = Vec::new();
                if vernode_no == vernodes.len() - 1 {
                    badges.push(tr("当前发布版"));
                }
                if positioned {
                    badges.push(tr("定位"));
                }
                let is_cmp_pick = cmp_pick.as_deref() == Some(tag.commit_id.as_str());
                if is_cmp_pick {
                    badges.push(tr("对比起点"));
                }
                let cmp_label = if cmp_pick.is_some() && !is_cmp_pick {
                    tr("与已选对比")
                } else {
                    tr("对比")
                };
                let out = lineage_row(
                    ui,
                    ("vernode", tag.commit_id.as_str()),
                    lane_color(root_lane),
                    &tag.name,
                    &LineageMeta::Text(meta),
                    &badges,
                    Some(tr("查看这个版本 →")),
                    Some(tr("从此派生")),
                    Some(cmp_label),
                    false,
                    positioned,
                    dim,
                    true,
                );
                if out.button {
                    // 查看这个版本 opens the version's
                    // historical snapshot (the prototype's
                    // showOldPage), not the commit graph —
                    // snapshot design §2.1.
                    selection = Some(GraphTarget {
                        branch: tag.branch.clone(),
                        commit: Some(tag.commit_id.clone()),
                        snapshot: true,
                        compare: None,
                    });
                }
                if out.button2 {
                    derive = Some(LineageHit::Derive {
                        from: tag.branch.clone(),
                        from_commit: Some(tag.commit_id.clone()),
                        at: tag.name.clone(),
                    });
                }
                if out.button3 {
                    if vernodes.len() < 2 {
                        // F3: a lone published version can
                        // never complete the two-pick
                        // compare — say so, instead of
                        // silently arming a pick that can
                        // never pair.
                        lin_toast(
                            ui,
                            index_id,
                            tr("只有一个发布版本，无法对比").to_string(),
                        );
                    } else {
                        match cmp_pick.as_deref() {
                            Some(p) if p != tag.commit_id => {
                                *cmp_state = None;
                                selection = Some(GraphTarget {
                                    branch: tag.branch.clone(),
                                    commit: Some(tag.commit_id.clone()),
                                    snapshot: false,
                                    compare: Some((
                                        p.to_string(),
                                        tag.commit_id.clone(),
                                    )),
                                });
                            }
                            Some(_) => {
                                *cmp_state = None;
                            }
                            None => {
                                *cmp_state = Some(tag.commit_id.clone());
                            }
                        }
                    }
                }
                if out.row {
                    if positioned {
                        *pos_state = None;
                        lin_toast(ui, index_id, tr("已回到主线最新位置。").to_string());
                    } else {
                        *pos_state = Some(tag.commit_id.clone());
                        // The prototype's rgPosition toast,
                        // same line as the canvas pill's:
                        // the branches forked from this
                        // version or any earlier one.
                        let names: Vec<&str> = vernodes[..=vernode_no]
                            .iter()
                            .flat_map(|(_, kids)| {
                                kids.iter()
                                    .map(|&lane| graph.branches[lane].name.as_str())
                            })
                            .collect();
                        let names = if names.is_empty() {
                            tr("无").to_string()
                        } else {
                            names.join("、")
                        };
                        lin_toast(
                            ui,
                            index_id,
                            craft_i18n::fmt(
                                tr("已定位到 main @ {ver}（其后版本已淡出）· 该时点分支：{names}"),
                                &[("ver", &tag.name), ("names", &names)],
                            ),
                        );
                    }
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
                                let badges: &[&str] =
                                    if cur { &[tr("当前")] } else { &[] };
                                let out = lineage_row(
                                    ui,
                                    ("branchrow", branch.name.as_str()),
                                    lane_color(lane_of_branch[branch.name.as_str()]),
                                    &branch.name,
                                    &branch_meta(lane),
                                    badges,
                                    Some(tr("切到这个分支 →")),
                                    Some(tr("从此派生")),
                                    None,
                                    cur,
                                    false,
                                    dim,
                                    false,
                                );
                                if out.button {
                                    selection = Some(GraphTarget {
                                        branch: branch.name.clone(),
                                        commit: None,
                                        snapshot: false,
                                        compare: None,
                                    });
                                    if !cur {
                                        lin_toast(
                                            ui,
                                            index_id,
                                            craft_i18n::fmt(
                                                tr("已切换到分支「{name}」查看：高亮与坐标栏已随之移动（只定位，不改数据）。"),
                                                &[("name", &branch.name)],
                                            ),
                                        );
                                    }
                                }
                                if out.button2 {
                                    derive = Some(LineageHit::Derive {
                                        from: branch.name.clone(),
                                        from_commit: None,
                                        at: branch.name.clone(),
                                    });
                                }
                                if cur && branch_changed {
                                    scroll_rect = Some(out.rect);
                                }
                            }
                        });
                    kid_rects.push((kids_frame.response.rect, dim));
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
                            let badges: &[&str] =
                                if cur { &[tr("当前")] } else { &[] };
                            let out = lineage_row(
                                ui,
                                ("branchrow", branch.name.as_str()),
                                lane_color(lane_of_branch[branch.name.as_str()]),
                                &branch.name,
                                &branch_meta(lane),
                                badges,
                                Some(tr("切到这个分支 →")),
                                Some(tr("从此派生")),
                                None,
                                cur,
                                false,
                                pos_idx.is_some(),
                                false,
                            );
                            if out.button {
                                selection = Some(GraphTarget {
                                    branch: branch.name.clone(),
                                    commit: None,
                                    snapshot: false,
                                    compare: None,
                                });
                                if !cur {
                                    lin_toast(
                                        ui,
                                        index_id,
                                        craft_i18n::fmt(
                                            tr("已切换到分支「{name}」查看：高亮与坐标栏已随之移动（只定位，不改数据）。"),
                                            &[("name", &branch.name)],
                                        ),
                                    );
                                }
                            }
                            if out.button2 {
                                derive = Some(LineageHit::Derive {
                                    from: branch.name.clone(),
                                    from_commit: None,
                                    at: branch.name.clone(),
                                });
                            }
                            if cur && branch_changed {
                                scroll_rect = Some(out.rect);
                            }
                        }
                    });
                kid_rects.push((kids_frame.response.rect, pos_idx.is_some()));
            }
        });
    // Rails are painted after layout, over the indent strip:
    // the vernodes rail is solid, the kids rails dashed (the
    // prototype's border-left pair). The solid rail belongs
    // to the vernodes container and never fades; a kids rail
    // sits inside its vernode, so it takes the node's dim
    // fade with it (the prototype's whole-node opacity).
    let nodes_rect = nodes.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(nodes_rect.min.x + 20.0, nodes_rect.top()),
            egui::pos2(nodes_rect.min.x + 20.0, nodes_rect.bottom()),
        ],
        egui::Stroke::new(2.0, palette_color(SEPARATOR)),
    );
    for (rect, dim) in &kid_rects {
        let x = rect.min.x + 16.0;
        for shape in egui::Shape::dashed_line(
            &[
                egui::pos2(x, rect.top()),
                egui::pos2(x, rect.bottom()),
            ],
            egui::Stroke::new(2.0, rg_fade(palette_color(SEPARATOR), *dim)),
            5.0,
            4.0,
        ) {
            ui.painter().add(shape);
        }
    }
    // The prototype scrolls the current branch's row into
    // view when the face renders; `branch_changed` gates
    // it to the frame the face opens or the branch moves,
    // so the scroll never fights the reader afterwards.
    if branch_changed {
        if let Some(rect) = scroll_rect {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    }
    derive.or_else(|| selection.map(LineageHit::Target))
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
                        snapshot: false,
                        compare: None,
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
                        snapshot: false,
                        compare: None,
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
                        snapshot: false,
                        compare: None,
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
