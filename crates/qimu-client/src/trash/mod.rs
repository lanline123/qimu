//! 回收站域：回收/还原/清仓与回收站页。
//!
//! Submodules (long-file split 2026-12-03): `ops` = the
//! move-in / restore / purge execution faces. Types, the
//! trash page shell and the list/preview UI stay here.
//! Landing rule: new trash-domain duties go to the matching
//! submodule, not into this file. (The session undo/redo
//! machine that lived here retired with line R5/R5F under
//! ruling D4; undo for page-reference operations lives in
//! page_history.rs.)

use super::*;

mod ops;


/// Trash frames (prototype #trashView). The list frame owns the
/// filter and the multi-selection — both die with the frame, which
/// is the point: leaving the trash resets the batch selection.
/// The item data itself is a page-level cache on TrashState (it
/// survives frame pops; only view state is per-frame).
pub(super) enum TrashFrame {
    List(TrashListState),
    Preview(TrashPreviewState),
}

#[derive(Default)]
pub(super) struct TrashListState {
    pub(super) filter: usize,                               // 0 all | 1 index | 2 unit | 3 showroom
    pub(super) selected: std::collections::HashSet<String>, // trash row ids
}

pub(super) struct TrashPreviewState {
    pub(super) trash_id: String,
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) version_id: String, // cover version whose pages are previewed
    pub(super) page_count: usize,
    pub(super) page: usize,
}

pub(super) struct TrashState {
    pub(super) stack: NavStack<TrashFrame>,
    pub(super) items: Vec<Value>,
    pub(super) loaded: bool,
    pub(super) load_error: String,
}

/// One bottom-bar delete target (user ruling 2026-11-25): the
/// trash kind ("showroom" | "index" | "unit" | "version"), the
/// object id, and the human label failure reports name. The
/// shell computes the current selection's targets
/// (deckbar_delete_targets); App::trash_add_many executes them.
#[derive(Clone)]
pub(super) struct DelTarget {
    pub(super) kind: &'static str,
    pub(super) id: String,
    pub(super) label: String,
}

/// Whether a trash row belongs to a positional trash filter
/// (0 all | 1 index | 2 页面 | 3 showroom). History versions
/// file under 页面 with the units — their owning blocks' home
/// category (user ruling 2026-11-25).
pub(super) fn trash_kind_in_filter(kind: &str, filter: usize) -> bool {
    match filter {
        0 => true,
        1 => kind == "index",
        2 => kind == "unit" || kind == "version",
        3 => kind == "showroom",
        _ => true,
    }
}

impl TrashState {
    pub(super) fn new() -> Self {
        Self {
            stack: NavStack::new(TrashFrame::List(TrashListState::default())),
            items: vec![],
            loaded: false,
            load_error: String::new(),
        }
    }
}

impl App {
    pub(super) fn trash_nav_body(&mut self, ui: &mut egui::Ui) {
        // Sidebar (user rulings 2026-11-24): a 目录 header at the
        // top, then the three sections as folder rows — 演示 /
        // 索引 / 页面, each with its count. The trash is
        // local-first, so the sidebar renders with or without a
        // server connection. Clicking a section filters; clicking
        // the active section again clears back to all (the
        // prototype's toggle). Filter values are trash_list_ui's
        // positional filters.
        ui.label(
            egui::RichText::new("目录")
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        let active = match self.trash.stack.top() {
            TrashFrame::List(state) => state.filter,
            TrashFrame::Preview(_) => usize::MAX,
        };
        for (filter, label) in [(3, "演示"), (1, "索引"), (2, "模块")] {
            let count = self
                .trash
                .items
                .iter()
                .filter(|item| trash_kind_in_filter(&s(item, "kind"), filter))
                .count();
            let text = format!("{} {}", tr(label), count);
            let icon = if active == filter {
                ChromeIcon::FolderOpen
            } else {
                ChromeIcon::Folder
            };
            if tree_row(ui, active == filter, 0.0, Some(icon), &text, 12.5).clicked() {
                self.trash.stack.pop_to(0);
                if let TrashFrame::List(state) = self.trash.stack.top_mut() {
                    state.filter = if active == filter { 0 } else { filter };
                }
            }
        }
    }
    pub(super) fn confirm_empty_trash(&mut self) {
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: tr("清空回收站").to_string(),
            body: format!(
                "{} {} {}",
                tr("回收站中的"),
                self.trash.items.len(),
                tr("项将被永久删除，不可恢复。")
            ),
            confirm_label: tr("清空回收站").to_string(),
            danger: true,
            action: ConfirmAction::EmptyTrash,
        }));
    }

    /// Trash (prototype #trashView): a standalone page on a
    /// drill-down frame stack — the list frame (kind filter + batch
    /// selection) and a preview frame for items whose cover version
    /// is known. Data comes from GET /v1/trash (the store's
    /// soft-delete overlay): restore drops the overlay row and is
    /// lossless; purge is the only destructive step and always goes
    /// through the Confirm overlay.
    pub(super) fn page_trash(&mut self, ui: &mut egui::Ui) {
        body_frame().show(ui, |ui| {
        // The trash is the local library's first (user ruling
        // 2026-11-24): locally deleted units and indexes land in
        // the in-process store's trash and are managed here with
        // no server connection at all. This page has no
        // not-connected state.
        if !self.trash.loaded {
            self.trash_load();
        }
        let in_preview = matches!(self.trash.stack.top(), TrashFrame::Preview(_));
        if in_preview {
            self.trash_preview_ui(ui);
        } else {
            self.trash_list_ui(ui);
        }
        });
    }

    pub(super) fn trash_load(&mut self) {
        match self.call_work("GET", "/v1/trash", None) {
            Ok(v) => {
                let items = v
                    .get("items")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                self.trash.items = items;
                self.trash.loaded = true;
                self.trash.load_error.clear();
                // Local rows only (user ruling 2026-12-04): the
                // bin no longer merges the server's trash rows
                // in — what the local face answers is the whole
                // list, whatever the connection state. The
                // server's own trash stays the server's business.
            }
            Err(e) => {
                // Stay loaded (no per-frame retry spin); the list
                // frame shows the error with an explicit retry.
                self.trash.loaded = true;
                self.trash.load_error = e;
            }
        }
    }

}

impl App {
    pub(super) fn trash_list_ui(&mut self, ui: &mut egui::Ui) {
        // Frame state snapshot (the frame itself is mutated after
        // rendering, from the collected intents).
        let (filter, selected) = match self.trash.stack.top() {
            TrashFrame::List(ls) => (ls.filter, ls.selected.clone()),
            _ => (0, std::collections::HashSet::new()),
        };
        let items = self.trash.items.clone();
        let shown: Vec<Value> = items
            .iter()
            .filter(|t| trash_kind_in_filter(&s(t, "kind"), filter))
            .cloned()
            .collect();

        let mut toggle: Option<String> = None;
        let mut preview: Option<Value> = None;
        let mut batch: Option<&'static str> = None;
        let mut retry = false;

        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.horizontal(|ui| {
                // No page title here (user ruling 2026-11-24): the
                // content area starts with the count hint directly.
                ui.label(
                    egui::RichText::new(format!(
                        "{} {} · {}",
                        tr("共"),
                        items.len(),
                        tr("项 · 原版本与语言绑定原样保留")
                    ))
                    .size(11.5)
                    .color(palette_color(TEXT_FAINT)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default(ui, tr("刷新")).clicked() {
                        retry = true;
                    }
                });
            });
            ui.add_space(10.0);
            if !selected.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} {}",
                            tr("已选"),
                            selected.len(),
                            tr("项")
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    if btn_default(ui, tr("批量恢复")).clicked() {
                        batch = Some("restore");
                    }
                    if btn_danger(ui, tr("批量彻底删除")).clicked() {
                        batch = Some("purge");
                    }
                    if btn_default(ui, tr("取消选择")).clicked() {
                        batch = Some("clear");
                    }
                });
                ui.add_space(10.0);
            }
            if !self.trash.load_error.is_empty() {
                card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}：{}",
                            tr("回收站加载失败"),
                            self.trash.load_error
                        ))
                        .size(12.5)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    if btn_primary(ui, tr("重试")).clicked() {
                        retry = true;
                    }
                });
                ui.add_space(10.0);
            }
            // The wall form (user ruling 2026-12-01): the
            // trash wall renders the standard card (std_card)
            // in the shared wall layout, like the deck / index
            // / content walls — cover on top, title, tag row.
            // The trash's own facts ride the card body, in the
            // standard slots only: the kind chip sits in the
            // tag row behind the page-count chip, and the old
            // list card's meta line （原位置 / 删除人 / 删除
            // 时间） runs verbatim under it — no trash-specific
            // field is added to the card itself. Selection is
            // this page's own batch set, unchanged: a click
            // toggles the row in the set (the list form's
            // checkbox carried onto the whole card, shown by
            // the card's selected stroke), and a double click
            // opens the preview the list form's 预览 button
            // opened. Restore / purge keep their existing
            // entries — the batch bar above for the selection,
            // the preview frame for a single item — the
            // standard card carries no action row.
            let (columns, card_w) = showroom_columns(ui, 280.0);
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for row in shown.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for t in row {
                        let tid = s(t, "id");
                        let kind = s(t, "kind");
                        let checked = selected.contains(&tid);
                        let cover_vid = s(t, "cover_version_id");
                        let kind_label = match kind.as_str() {
                            "index" => tr("索引"),
                            "unit" => tr("模块"),
                            "version" => tr("历史版本"),
                            _ => tr("演示稿"),
                        };
                        let title = s(t, "title");
                        let origin = s(t, "origin");
                        let by = s(t, "deleted_by");
                        let at = fmt_time(i(t, "deleted_ms"));
                        let page_count = i(t, "page_count");
                        let resp = self.std_card(
                            ui,
                            StdCard {
                                width: card_w,
                                // Cover + the one body height +
                                // one line for the meta row under
                                // the tag row.
                                min_height: card_w * 9.0 / 16.0 + CARD_BODY_H + 18.0,
                                title: &title,
                                cover: &cover_vid,
                                cover_page: 0,
                                selected: checked,
                                scope: None,
                                variant: CardVariant::Normal,
                            },
                            |_app, ui| {
                                // The merged tags (user ruling
                                // 2026-12-06 23:08): the trash
                                // card's only one of the four is
                                // 页数; the kind chip stays the
                                // caller's own, after it.
                                card_tag_row(
                                    ui,
                                    &CardTags {
                                        pages: Some(page_count),
                                        ..Default::default()
                                    },
                                    |ui| {
                                        chip(
                                            ui,
                                            kind_label,
                                            palette_color(TEXT_WEAK),
                                            palette_color(CHIP_GRAY_BG),
                                        );
                                    },
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}「{}」 · {} {} · {}",
                                        tr("原位置"),
                                        origin,
                                        by,
                                        tr("删除"),
                                        at
                                    ))
                                    .size(10.5)
                                    .color(palette_color(TEXT_FAINT)),
                                );
                            },
                        );
                        // The standard card's gesture
                        // signals (user ruling 2026-12-06
                        // 21:42, read in the component —
                        // cards.rs std_card_signals): a
                        // single click toggles the row's
                        // check, a double click opens the
                        // preview.
                        let signals = std_card_signals(
                            ui,
                            resp.response.rect,
                            ui.scope_id().with(("trash_card", &tid)),
                            egui::Sense::click(),
                        );
                        if !cover_vid.is_empty() {
                            signals.response.clone().on_hover_text(tr("双击预览"));
                        }
                        if signals.open {
                            if !cover_vid.is_empty() {
                                preview = Some(t.clone());
                            }
                        } else if signals.select {
                            toggle = Some(tid.clone());
                        }
                    }
                });
            }
            ui.add_space(14.0);
        });

        // Apply intents.
        if retry {
            self.trash.loaded = false;
        }
        if let Some(tid) = toggle {
            if let TrashFrame::List(ls) = self.trash.stack.top_mut() {
                if !ls.selected.remove(&tid) {
                    ls.selected.insert(tid);
                }
            }
        }
        if let Some(t) = preview {
            self.trash
                .stack
                .push(TrashFrame::Preview(TrashPreviewState {
                    trash_id: s(&t, "id"),
                    kind: s(&t, "kind"),
                    title: s(&t, "title"),
                    version_id: s(&t, "cover_version_id"),
                    page_count: i(&t, "page_count").max(0) as usize,
                    page: 0,
                }));
        }
        match batch {
            Some("clear") => {
                if let TrashFrame::List(ls) = self.trash.stack.top_mut() {
                    ls.selected.clear();
                }
            }
            Some("restore") => {
                let ids: Vec<String> = selected.iter().cloned().collect();
                let mut ok = 0usize;
                for id in &ids {
                    if self
                        .call_work("POST", &format!("/v1/trash/{id}/restore"), Some(json!({})))
                        .is_ok()
                    {
                        ok += 1;
                    }
                }
                self.msg = format!("{} {} {}", tr("已恢复"), ok, tr("项"));
                if let TrashFrame::List(ls) = self.trash.stack.top_mut() {
                    ls.selected.clear();
                }
                self.trash.loaded = false;
                // Phase-1 (design §3.1 point 21): batch restore,
                // same event set as the single restore; the
                // showroom-rows check is delete-freeze round 2's
                // conditional live-wall cover, in mark form.
                self.changed(Change::Trash);
                self.changed(Change::Units);
                self.changed(Change::Indexes);
                if ids.iter().any(|id| {
                    self.trash
                        .items
                        .iter()
                        .any(|t| s(t, "id") == *id && s(t, "kind") == "showroom")
                }) {
                    self.changed(Change::ShowroomLive);
                }
            }
            Some("purge") => {
                let ids: Vec<String> = selected.iter().cloned().collect();
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: tr("批量彻底删除").to_string(),
                    body: format!(
                        "{} {} {}",
                        tr("选中的"),
                        ids.len(),
                        tr("项将被永久删除，不可恢复。")
                    ),
                    confirm_label: tr("彻底删除").to_string(),
                    danger: true,
                    action: ConfirmAction::PurgeTrashMany(ids),
                }));
            }
            _ => {}
        }
    }

    pub(super) fn trash_preview_ui(&mut self, ui: &mut egui::Ui) {
        let (trash_id, kind, title, version_id, page_count, page) = match self.trash.stack.top() {
            TrashFrame::Preview(p) => (
                p.trash_id.clone(),
                p.kind.clone(),
                p.title.clone(),
                p.version_id.clone(),
                p.page_count,
                p.page,
            ),
            _ => return,
        };
        let row = self
            .trash
            .items
            .iter()
            .find(|t| s(t, "id") == trash_id)
            .cloned();
        let mut new_page: Option<usize> = None;
        let mut do_restore = false;
        let mut do_purge = false;
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.add_space(10.0);
            crumb_bar(ui, &[&title]);
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                self.thumb_ui(ui, &version_id, page, 820.0);
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(page > 0, egui::Button::new(tr("上一页")))
                    .clicked()
                {
                    new_page = Some(page - 1);
                }
                ui.label(
                    egui::RichText::new(format!(
                        "{} {} / {} {}",
                        tr("第"),
                        page + 1,
                        page_count.max(1),
                        tr("页")
                    ))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
                );
                if ui
                    .add_enabled(page + 1 < page_count, egui::Button::new(tr("下一页")))
                    .clicked()
                {
                    new_page = Some(page + 1);
                }
                ui.add_space(24.0);
                if btn_primary(ui, tr("恢复")).clicked() {
                    do_restore = true;
                }
                if btn_danger(ui, tr("彻底删除")).clicked() {
                    do_purge = true;
                }
            });
            if let Some(t) = &row {
                ui.add_space(8.0);
                let kind_label = match kind.as_str() {
                    "index" => tr("索引"),
                    "unit" => tr("模块"),
                    _ => tr("演示稿"),
                };
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {}「{}」 · {} {} · {}",
                        kind_label,
                        tr("原位置"),
                        s(t, "origin"),
                        s(t, "deleted_by"),
                        tr("删除"),
                        fmt_time(i(t, "deleted_ms"))
                    ))
                    .size(11.5)
                    .color(palette_color(TEXT_FAINT)),
                );
            }
            ui.add_space(14.0);
        });
        if let Some(p) = new_page {
            if let TrashFrame::Preview(pv) = self.trash.stack.top_mut() {
                pv.page = p;
            }
        }
        if do_restore {
            self.trash_restore(&trash_id);
            self.trash.stack.pop();
        }
        if do_purge {
            self.overlays.push(Overlay::Confirm(ConfirmState {
                title: tr("彻底删除").to_string(),
                body: format!(
                    "「{}」{}",
                    title,
                    tr("将被永久删除（全部版本与绑定），不可恢复。")
                ),
                confirm_label: tr("彻底删除").to_string(),
                danger: true,
                action: ConfirmAction::PurgeTrash(trash_id.clone()),
            }));
        }
    }
}
