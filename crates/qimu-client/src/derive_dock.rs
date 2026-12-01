//! 派生速览坞 (prototype `#deriveDock`, user ruling
//! 2026-12-01: build it, look at the effect, remove it if it
//! does not land — so everything lives in this one module and
//! the wiring elsewhere is a handful of marked call sites).
//!
//! On the index overview card wall (#20), an index that takes
//! part in derivation (prototype `hasDerivation`: it is a
//! branch/clone of another index, or other indexes / branches
//! derive from it) carries a small 「派生结构」 button on its
//! card. Dwelling on the card for 300 ms opens a temporary
//! preview dock at the bottom of the overview; clicking the
//! button pins the dock (clicking it again unpins); while a
//! pin exists, dwelling on another card previews that card
//! temporarily over the pin. The dock body is the focus
//! index's repository graph, rendered by the SAME renderer
//! as the #20.1.5 detail face
//! (`index_lineage::lineage_detail_graph`) — no second graph
//! implementation. Graph data comes from the existing
//! `/v1/index-graphs` path (server or the local_dispatch
//! mirror, so local indexes work offline) and is cached in
//! `OverviewState.graphs`, the slot the #21 relationships
//! face already shares.
//!
//! Removal (the whole feature, cleanly): delete this file and
//! the `mod derive_dock;` line in main.rs; in index.rs delete
//! the `dock` field of `OverviewState` and the five marked
//! `derive_dock` call sites (card hook + its two `!swallow`
//! gates, the reserve block, the ScrollArea `max_height`, the
//! panel/tick block at the end of `index_overview`); in
//! index_lineage.rs drop the `pub(super)` widenings on
//! `GraphTarget` and `lineage_detail_graph`. Nothing else
//! references this module.

use super::*;

/// One dock showing: the card that opened it (`origin`, the
/// title/badge anchor) and the node currently in view
/// (`focus_index` + `focus_branch` inside that index's
/// graph). Mirrors the prototype's pinned/temp id + focus id
/// pair, mapped onto the client's per-index graph model.
#[derive(Clone)]
pub(super) struct DockShow {
    pub(super) origin: String,
    pub(super) focus_index: String,
    pub(super) focus_branch: String,
}

impl DockShow {
    fn at(id: &str) -> Self {
        Self {
            origin: id.to_string(),
            focus_index: id.to_string(),
            focus_branch: "main".to_string(),
        }
    }
}

/// All dock state for one overview frame. Kept in
/// `OverviewState` so it dies with the frame; every timer is
/// an `ui.input` time stamp, evaluated per frame (the egui
/// way — no threads, no callbacks).
#[derive(Default)]
pub(super) struct DeriveDockState {
    pinned: Option<DockShow>,
    temp: Option<DockShow>,
    /// The derive card the pointer is dwelling on and when
    /// the dwell started.
    hover_id: Option<String>,
    hover_since: f64,
    /// The derive card under the pointer during the current
    /// frame's wall render (written by the card hook, consumed
    /// by the tick at the end of the overview render).
    hover_card: Option<String>,
    /// When the pointer left both the origin card and the
    /// dock while a temp preview was up: the hide-grace clock
    /// (prototype 280 ms).
    hide_since: Option<f64>,
    /// Last frame's dock rect (the in-dock test for the
    /// grace period).
    dock_rect: Option<egui::Rect>,
}

impl DeriveDockState {
    pub(super) fn active(&self) -> Option<&DockShow> {
        self.temp.as_ref().or(self.pinned.as_ref())
    }

    fn active_mut(&mut self) -> Option<&mut DockShow> {
        if self.temp.is_some() {
            self.temp.as_mut()
        } else {
            self.pinned.as_mut()
        }
    }

    pub(super) fn clear_all(&mut self) {
        self.pinned = None;
        self.temp = None;
        self.hover_id = None;
        self.hide_since = None;
    }

    /// The bottom strip the overview reserves while a preview
    /// or a pin is up: the prototype's 33vh clamped to
    /// [230, 440], additionally capped so the wall keeps a
    /// usable share of a short page.
    pub(super) fn reserved_height(&self, avail: f32) -> f32 {
        if (self.temp.is_none() && self.pinned.is_none()) || avail < 200.0 {
            return 0.0;
        }
        (avail * 0.33).clamp(230.0, 440.0).min(avail * 0.62)
    }
}

/// Prototype `hasDerivation`, in the client's graph model:
/// the index's own graph has a non-main branch or its main
/// line was cloned from another index (it has a parent), or
/// any graph carries a branch sourced from this index (it
/// has children). Cards failing this get no button and no
/// hover preview, exactly like the prototype.
pub(super) fn has_derivation(id: &str, graphs: &IndexGraphs) -> bool {
    if let Some(own) = graphs.get(id) {
        let cloned_from = own
            .branches
            .iter()
            .find(|branch| branch.name == "main")
            .and_then(|main| main.source_index_id.as_deref())
            .is_some_and(|source| source != id);
        if cloned_from || own.branches.iter().any(|branch| branch.name != "main") {
            return true;
        }
    }
    graphs.values().any(|graph| {
        graph
            .branches
            .iter()
            .any(|branch| branch.source_index_id.as_deref() == Some(id))
    })
}

/// The cross-index links of one focus index, for the dock's
/// chip row: its clone source (the prototype's .rg-clone
/// direction) and the indexes derived from it. Names resolve
/// against the loaded index list; unknown ids fall back to
/// the raw id (the graph map can name an index the current
/// filter has not loaded).
fn cross_links(
    focus: &str,
    graphs: &IndexGraphs,
    indexes: &[Value],
) -> (Option<(String, String)>, Vec<(String, String)>) {
    let name_of = |id: &str| {
        indexes
            .iter()
            .find(|item| s(item, "id") == id)
            .map(|item| s(item, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_string())
    };
    let source = graphs
        .get(focus)
        .and_then(|graph| graph.branches.iter().find(|branch| branch.name == "main"))
        .and_then(|main| main.source_index_id.as_deref())
        .filter(|source| *source != focus)
        .map(|source| (source.to_string(), name_of(source)));
    let mut children: Vec<(String, String)> = Vec::new();
    for (id, graph) in graphs {
        if id == focus {
            continue;
        }
        if graph
            .branches
            .iter()
            .any(|branch| branch.source_index_id.as_deref() == Some(focus))
        {
            children.push((id.clone(), name_of(id)));
        }
    }
    (source, children)
}

impl App {
    /// The dock's graph-map load: the same request
    /// `index_lineage::load_index_graphs` makes with no index
    /// filter (server route or local mirror, per session).
    /// The result is cached in `OverviewState.graphs`, shared
    /// with the #21 relationships face, so the two never fetch
    /// twice for one overview frame.
    pub(super) fn derive_dock_load_graphs(&self) -> Result<IndexGraphs, String> {
        let mut response = self.call_work("GET", "/v1/index-graphs", None)?;
        serde_json::from_value(response["graphs"].take()).map_err(|error| error.to_string())
    }

    /// Per-card hook, called from `render_index_overview_card`
    /// once the card's rect and hover state exist. Draws the
    /// 「派生结构」 button over the cover's top-right corner,
    /// runs the 300 ms dwell that opens the temp preview, and
    /// the button click that pins / unpins (the prototype's
    /// `deriveBtnClick` state machine). Returns true when the
    /// click landed on the button and the card's own
    /// click / double-click handling must be swallowed (the
    /// prototype stops propagation on the button).
    pub(super) fn derive_dock_card(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        id: &str,
        rect: egui::Rect,
        hovered: bool,
    ) -> bool {
        let derivable = match &ov.graphs {
            Some(Ok(graphs)) => has_derivation(id, graphs),
            _ => false,
        };
        if !derivable {
            return false;
        }
        let dock = &mut ov.dock;
        // Presence (for the tick's hide grace) tracks the
        // pointer wherever it rests; the dwell ARMING below is
        // what a pressed pointer (scrolling, a long-press drag
        // anywhere) must never do — no dock pops mid-drag.
        let now = ui.input(|i| i.time);
        if hovered {
            dock.hover_card = Some(id.to_string());
        }
        if hovered && !ui.input(|i| i.pointer.any_down()) {
            if dock.hover_id.as_deref() != Some(id) {
                dock.hover_id = Some(id.to_string());
                dock.hover_since = now;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(300));
            } else if now - dock.hover_since >= 0.30 {
                let pinned_same = dock.pinned.as_ref().is_some_and(|pin| pin.origin == id);
                let temp_same = dock.temp.as_ref().is_some_and(|temp| temp.origin == id);
                if !pinned_same && !temp_same {
                    dock.temp = Some(DockShow::at(id));
                    dock.hide_since = None;
                    // The reserve for this frame was computed
                    // before the wall rendered; wake one more
                    // frame so the strip appears immediately.
                    ui.ctx().request_repaint();
                }
            }
        }
        // The button: hand-painted over the cover (the
        // standard card has no action row to host it), in the
        // graph pill's manner. Pinned-here wears the accent
        // fill (prototype `.derive-on`).
        let text = tr("派生结构");
        let text_w = ui
            .painter()
            .layout_no_wrap(
                text.to_string(),
                egui::FontId::proportional(11.5),
                egui::Color32::WHITE,
            )
            .size()
            .x;
        let btn = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - text_w - 18.0 - 8.0, rect.min.y + 8.0),
            egui::vec2(text_w + 18.0, 22.0),
        );
        let resp = ui
            .interact(
                btn,
                ui.make_persistent_id(("derive-btn", id)),
                egui::Sense::click(),
            )
            .on_hover_text(tr("派生结构速览"));
        let pinned_here = dock.pinned.as_ref().is_some_and(|pin| pin.origin == id);
        let (fill, ink) = if pinned_here {
            (ACCENT, egui::Color32::WHITE)
        } else if resp.hovered() {
            (palette_color(ACCENT_SOFT), palette_color(TEXT_MAIN))
        } else {
            (palette_color(PANEL_BG), palette_color(TEXT_MAIN))
        };
        let painter = ui.painter();
        painter.rect(
            btn,
            6.0,
            fill,
            egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            btn.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(11.5),
            ink,
        );
        if !(resp.clicked() || resp.double_clicked()) {
            return false;
        }
        // deriveBtnClick: re-clicking the pinned card's button
        // unpins and closes; if a temp preview of the same card
        // is riding over the pin, the click only drops the
        // temp layer; anything else pins this card.
        let temp_same = dock.temp.as_ref().is_some_and(|temp| temp.origin == id);
        if pinned_here && dock.temp.is_none() {
            dock.clear_all();
        } else if pinned_here && temp_same {
            dock.temp = None;
            dock.hide_since = None;
        } else {
            dock.pinned = Some(DockShow::at(id));
            dock.temp = None;
            dock.hide_since = None;
            self.msg = tr("已钉住派生结构。").to_string();
        }
        true
    }

    /// The dock strip itself, rendered by `index_overview`
    /// in the reserved space below the card wall: head (title,
    /// badges, 打开完整派生关系 / ✕ 关闭), the cross-index
    /// chip row, and the focus graph in a vertical scroll
    /// area. In-dock graph clicks follow the prototype's
    /// `dockSetFocus`: branch targets only move the focus;
    /// commit targets (the tree's 查看这个版本 → and the
    /// canvas pills/dots share one return channel in the
    /// shared renderer) open the detail at that commit, which
    /// clears the dock like the prototype's 打开详情 does.
    pub(super) fn derive_dock_panel(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        action: &mut Option<IndexDetailAction>,
        height: f32,
    ) {
        let Some(show) = ov.dock.active().cloned() else {
            return;
        };
        let origin_name = self
            .indexes
            .iter()
            .find(|item| s(item, "id") == show.origin)
            .map(|item| s(item, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| show.origin.clone());
        let focus_name = self
            .indexes
            .iter()
            .find(|item| s(item, "id") == show.focus_index)
            .map(|item| s(item, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| show.focus_index.clone());
        let (graph, source, children) = match &ov.graphs {
            Some(Ok(graphs)) => {
                let (source, children) = cross_links(&show.focus_index, graphs, &self.indexes);
                (
                    graphs.get(&show.focus_index).cloned(),
                    source,
                    children,
                )
            }
            _ => (None, None, Vec::new()),
        };
        let temp_active = ov.dock.temp.is_some();
        let pinned = ov.dock.pinned.clone();

        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        ov.dock.dock_rect = Some(rect);
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, palette_color(PANEL_BG));
        painter.line_segment(
            [rect.min, egui::pos2(rect.max.x, rect.min.y)],
            egui::Stroke::new(2.0, ACCENT),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 14,
                    top: 8,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // ── Head ────────────────────────────────
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                tr("派生结构速览"),
                                origin_name
                            ))
                            .size(14.5)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                        );
                        ui.add_space(4.0);
                        if temp_active {
                            if let Some(pin) = &pinned {
                                if pin.origin != show.origin {
                                    badge(ui, tr("临时预览"), BadgeTone::Warn);
                                    let pin_name = self
                                        .indexes
                                        .iter()
                                        .find(|item| s(item, "id") == pin.origin)
                                        .map(|item| s(item, "name"))
                                        .filter(|name| !name.is_empty())
                                        .unwrap_or_else(|| pin.origin.clone());
                                    badge(
                                        ui,
                                        &format!("{} · {}", tr("已钉住"), pin_name),
                                        BadgeTone::Ok,
                                    );
                                }
                            } else {
                                badge(
                                    ui,
                                    tr("悬停预览 · 点击卡片上的按钮可钉住"),
                                    BadgeTone::Info,
                                );
                            }
                        } else if pinned.is_some() {
                            badge(ui, tr("已钉住"), BadgeTone::Ok);
                        }
                        if show.focus_index != show.origin {
                            badge(
                                ui,
                                &format!("{} · {}", tr("正在查看"), focus_name),
                                BadgeTone::Neutral,
                            );
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(tr("✕ 关闭")).size(12.5),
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
                                    ov.dock.clear_all();
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(tr("打开完整派生关系"))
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
                                    *action = Some(IndexDetailAction::OpenGraphTarget {
                                        index: show.focus_index.clone(),
                                        branch: show.focus_branch.clone(),
                                        commit: None,
                                    });
                                    ov.dock.clear_all();
                                }
                            },
                        );
                    });
                    ui.separator();
                    // ── Cross-index chips ───────────────────
                    if source.is_some() || !children.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if let Some((sid, sname)) = &source {
                                ui.label(
                                    egui::RichText::new(tr("复制自"))
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(sname).size(12.5),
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
                                    if let Some(active) = ov.dock.active_mut() {
                                        active.focus_index = sid.clone();
                                        active.focus_branch = "main".to_string();
                                    }
                                }
                                ui.add_space(8.0);
                            }
                            if !children.is_empty() {
                                ui.label(
                                    egui::RichText::new(tr("派生出"))
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                for (cid, cname) in &children {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(cname).size(12.5),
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
                                        if let Some(active) = ov.dock.active_mut() {
                                            active.focus_index = cid.clone();
                                            active.focus_branch = "main".to_string();
                                        }
                                    }
                                }
                            }
                        });
                        ui.add_space(2.0);
                    }
                    // ── Body: the focus index's graph ───────
                    egui::ScrollArea::vertical()
                        .id_salt("derive-dock-body")
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            match &graph {
                                Some(graph) => {
                                    // The shared renderer now returns
                                    // LineageHit: only Target carries
                                    // dock semantics (focus / open);
                                    // Derive hits have no carrier on
                                    // this preview surface and drop.
                                    if let Some(index_lineage::LineageHit::Target(target)) =
                                        index_lineage::lineage_detail_graph(
                                            ui,
                                            &show.focus_index,
                                            graph,
                                            Some(&show.focus_branch),
                                        )
                                    {
                                        if let Some(commit) = target.commit {
                                            *action =
                                                Some(IndexDetailAction::OpenGraphTarget {
                                                    index: show.focus_index.clone(),
                                                    branch: target.branch,
                                                    commit: Some(commit),
                                                });
                                            ov.dock.clear_all();
                                        } else if let Some(active) = ov.dock.active_mut() {
                                            active.focus_branch = target.branch;
                                        }
                                    }
                                }
                                None => {
                                    ui.label(
                                        egui::RichText::new(tr("没有可显示的分支"))
                                            .size(13.0)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                }
                            }
                        });
                });
        });
    }

    /// End-of-overview transitions, called once per overview
    /// render after the wall: the temp preview's hide grace
    /// (prototype `deriveBtnLeave` + the dock's mouseleave —
    /// leaving both the origin card and the dock starts a
    /// 280 ms clock, entering the dock cancels it), and
    /// retiring a show whose index no longer takes part in
    /// derivation (deleted / merged away elsewhere).
    pub(super) fn derive_dock_tick(&mut self, ui: &mut egui::Ui, ov: &mut OverviewState) {
        let hover_card = ov.dock.hover_card.take();
        // A dwell only counts while the pointer stays on the
        // same card; leaving to blank wall / a non-derive card
        // disarms it, so coming back starts a fresh 300 ms.
        if hover_card.as_deref() != ov.dock.hover_id.as_deref() {
            ov.dock.hover_id = None;
        }
        if ov.dock.temp.is_some() {
            let now = ui.input(|i| i.time);
            let over_origin = hover_card.as_deref()
                == ov.dock.temp.as_ref().map(|temp| temp.origin.as_str());
            let in_dock = match (ov.dock.dock_rect, ui.input(|i| i.pointer.hover_pos())) {
                (Some(rect), Some(pos)) => rect.contains(pos),
                _ => false,
            };
            if over_origin || in_dock {
                ov.dock.hide_since = None;
            } else {
                let since = *ov.dock.hide_since.get_or_insert(now);
                if now - since >= 0.28 {
                    ov.dock.temp = None;
                    ov.dock.hide_since = None;
                } else {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(30));
                }
            }
        }
        if let Some(Ok(graphs)) = &ov.graphs {
            for show in [&mut ov.dock.temp, &mut ov.dock.pinned] {
                let stale = show
                    .as_ref()
                    .is_some_and(|show| !has_derivation(&show.origin, graphs));
                if stale {
                    *show = None;
                }
            }
        }
    }
}
