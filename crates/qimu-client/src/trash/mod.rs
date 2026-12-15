//! 回收站域：回收站页与移入/恢复/清仓的执行面。
//!
//! Submodules (long-file split 2026-12-03): `ops` = the
//! move-in / restore / purge execution faces. Types, the
//! trash page shell and the list UI stay here. (The session
//! undo/redo machine that lived here retired with line
//! R5/R5F under ruling D4; undo for page-reference
//! operations lives in page_history.rs.)
//!
//! The page itself was rebuilt on the canonical model
//! (user rulings 2026-12-06 23:18 / 23:20 — new software,
//! not a compatibility rebuild of the old one's data
//! faces): the bin lists trashed module versions only,
//! aggregated across modules from the per-module read
//! GET /v1/modules/{id}/trashed-versions, and restores /
//! purges them through the standing module-version routes
//! (the same routes the #31 face's RestoreVersion /
//! PurgeVersion arms ride). The old store bin
//! (GET /v1/trash) is no longer read or rendered here —
//! its move-in producers in `ops` stay for the faces that
//! still call them, and the old routes themselves are
//! untouched in core / server.

use super::*;

mod ops;

/// One row of the canonical bin: a trashed module version
/// plus the name of the module that owns it (the listing
/// is aggregated across modules, so the owner name rides
/// the row).
#[derive(Clone)]
pub(super) struct CanonTrashRow {
    pub(super) module_name: String,
    pub(super) version_id: String,
    /// "draft" | "formal" (VersionKind's wire form).
    pub(super) kind: String,
    /// Formal versions only; drafts carry none.
    pub(super) number: Option<String>,
    pub(super) trashed_ms: i64,
    /// The version's language codes (line 91-thumb):
    /// the cover names the preference group when the
    /// version holds it, else its first group — a
    /// version whose only group sits outside the
    /// preference + base order otherwise resolves to
    /// no cover through the standing chain.
    pub(super) languages: Vec<String>,
}

impl CanonTrashRow {
    /// The version's label: the number for a formal
    /// version, the standing draft word otherwise (the
    /// CanonicalVersion::label caliber).
    pub(super) fn version_label(&self) -> String {
        match &self.number {
            Some(n) if self.kind == "formal" => format!("v{n}"),
            _ => tr("草稿").to_string(),
        }
    }
}

/// A restore / purge prompt standing over the bin: which
/// of the two actions it asks for, and the rows it names
/// — one row for a card's own button, the batch selection
/// for the batch bar's purge. The standard confirm
/// (modal_kit::confirm) is caller-owned state — this is
/// the open state the page carries between frames, taken
/// out for the draw and put back while the answer is
/// still pending.
pub(super) struct CanonTrashConfirm {
    pub(super) purge: bool,
    pub(super) rows: Vec<CanonTrashRow>,
}

/// One module sitting in the module bin (line XT-6, gap
/// G5): the XT-1 list read's shape — the module record
/// flattened by serde, plus the bin stamp. Its versions
/// ride with it under one batch id and are NOT listed as
/// version rows while the module stands here: the
/// version aggregation reads the live module list, which
/// no longer carries it.
#[derive(Clone)]
pub(super) struct CanonTrashModuleRow {
    pub(super) module_id: String,
    pub(super) name: String,
    pub(super) trashed_ms: i64,
    /// The version the card's cover paints (line
    /// 91-thumb): the cover slot resolves a version id,
    /// never the module id this row used to hand it.
    pub(super) cover_version_id: String,
    pub(super) cover_languages: Vec<String>,
}

/// The cover language for a bin card (line 91-thumb):
/// the preference group when the version holds it,
/// else the version's first group; None only when the
/// version holds no group at all (the standing
/// preference resolution then keeps its placeholder).
fn trash_cover_lang<'a>(
    languages: &'a [String],
    pref: &str,
) -> Option<&'a str> {
    languages
        .iter()
        .find(|l| l.as_str() == pref)
        .or_else(|| languages.first())
        .map(String::as_str)
}

/// The module bin's standing confirmation (line XT-6):
/// one module per prompt, restore or purge.
pub(super) struct CanonTrashModuleConfirm {
    pub(super) purge: bool,
    pub(super) row: CanonTrashModuleRow,
}

pub(super) struct TrashState {
    pub(super) rows: Vec<CanonTrashRow>,
    /// The batch selection (version ids): a card click
    /// toggles the row's membership — the bin's standing
    /// selection form, which the canonical rebuild first
    /// shipped without (line VT restored it). The batch
    /// bar above the wall acts on the set, and the set is
    /// pruned against the rows on every load.
    pub(super) selected: std::collections::HashSet<String>,
    pub(super) loaded: bool,
    /// A failed load (the module list itself did not
    /// answer): the page shows the error with a retry and
    /// no rows.
    pub(super) load_error: String,
    /// A partial failure note (some modules' bin reads
    /// failed): the rows that did load still render, with
    /// this line above them.
    pub(super) load_note: String,
    pub(super) confirm: Option<CanonTrashConfirm>,
    /// The empty-the-bin prompt stands open (line ZH):
    /// a bool, not a row set — the prompt names whatever
    /// the bin holds when the answer lands, read off the
    /// rows at that frame.
    pub(super) empty_confirm: bool,
    /// The module bin's rows (line XT-6, gap G5): whole
    /// modules deleted from the #30 wall, restored and
    /// purged as units through the XT-1 routes.
    pub(super) module_rows: Vec<CanonTrashModuleRow>,
    pub(super) module_confirm: Option<CanonTrashModuleConfirm>,
    /// The module cards' previous-frame rects (line XF
    /// technique, keyed by module id): the same whole-card
    /// gesture seat the version cards use.
    pub(super) module_card_rects: std::collections::HashMap<String, egui::Rect>,
    /// Each card's frame rect from the previous render
    /// (line XF): the standard card's gesture signals are
    /// read over the WHOLE card, and that read must be
    /// allocated before the card's own buttons exist —
    /// the fork's hit test hands a click to the last
    /// widget created over the point (hit_test's tie
    /// rule), so a whole-card interact allocated after
    /// the card would sit on top of 恢复 / 彻底删除 and
    /// take their clicks. The previous frame's rect is
    /// the seat — the same previous-pass basis egui's
    /// own hit test reads — refreshed from the card's
    /// frame response after every render and pruned
    /// against the live rows on every load.
    pub(super) card_rects: std::collections::HashMap<String, egui::Rect>,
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

impl TrashState {
    pub(super) fn new() -> Self {
        Self {
            rows: vec![],
            selected: std::collections::HashSet::new(),
            loaded: false,
            load_error: String::new(),
            load_note: String::new(),
            confirm: None,
            empty_confirm: false,
            module_rows: vec![],
            module_confirm: None,
            module_card_rects: std::collections::HashMap::new(),
            card_rects: std::collections::HashMap::new(),
        }
    }
}

impl App {
    pub(super) fn trash_nav_body(&mut self, ui: &mut egui::Ui) {
        // Sidebar: a 目录 header, then the bin's one
        // section — the trashed versions with their count.
        // The page is local-first, so the sidebar renders
        // with or without a server connection. The old
        // store sections （演示 / 索引 / 页面） retired with
        // the old bin's face (rulings 2026-12-06 23:18 /
        // 23:20); the bin has no kind filter any more.
        ui.label(
            egui::RichText::new("目录")
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        let text = format!("{} {}", tr("已删版本"), self.trash.rows.len());
        let _ = tree_row(ui, true, 0.0, Some(ChromeIcon::Folder), &text, 12.5);
        // The module bin's count rides under the versions'
        // (line XT-6, gap G5): whole modules deleted from
        // the #30 wall stand in their own section below.
        let mtext = format!("{} {}", tr("已删模块"), self.trash.module_rows.len());
        let _ = tree_row(ui, true, 0.0, Some(ChromeIcon::Folder), &mtext, 12.5);
    }

    /// Trash (prototype #trashView), rebuilt on the
    /// canonical model: trashed module versions, each row
    /// restorable or purgeable, and — since line XT-6 —
    /// a second section of whole trashed modules, restored
    /// and purged as units through the XT-1 routes. The
    /// version data is the per-module trashed-versions read
    /// aggregated over the module list — there is no
    /// not-connected state (the canonical routes are the
    /// local library's first, like the faces that produce
    /// the rows).
    pub(super) fn page_trash(&mut self, ui: &mut egui::Ui) {
        body_frame().show(ui, |ui| {
            if !self.trash.loaded {
                self.trash_load();
            }
            self.trash_list_ui(ui);
            self.trash_confirm_ui(ui);
            self.trash_module_confirm_ui(ui);
            self.trash_empty_confirm_ui(ui);
        });
    }

    pub(super) fn trash_load(&mut self) {
        match self.call_work("GET", "/v1/modules", None) {
            Ok(v) => {
                let modules = v
                    .get("modules")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut rows: Vec<CanonTrashRow> = Vec::new();
                let mut failed = 0usize;
                for m in &modules {
                    let module_id = s(m, "id");
                    if module_id.is_empty() {
                        continue;
                    }
                    match self.call_work(
                        "GET",
                        &format!("/v1/modules/{module_id}/trashed-versions"),
                        None,
                    ) {
                        Ok(r) => {
                            let versions = r
                                .get("versions")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default();
                            for ver in &versions {
                                rows.push(CanonTrashRow {
                                    module_name: s(m, "name"),
                                    version_id: s(ver, "id"),
                                    kind: s(ver, "kind"),
                                    number: ver
                                        .get("number")
                                        .and_then(Value::as_str)
                                        .filter(|n| !n.is_empty())
                                        .map(str::to_string),
                                    trashed_ms: i(ver, "trashed_ms"),
                                    languages: ver
                                        .get("languages")
                                        .and_then(|x| x.as_array())
                                        .map(|a| {
                                            a.iter()
                                                .filter_map(|x| {
                                                    x.as_str()
                                                        .map(str::to_string)
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                });
                            }
                        }
                        Err(_) => failed += 1,
                    }
                }
                // Newest deletion first (the sort is stable,
                // so rows sharing a timestamp keep module
                // order).
                rows.sort_by(|a, b| b.trashed_ms.cmp(&a.trashed_ms));
                // The batch selection names rows by id; a
                // row that left the bin (restored or purged
                // from another face) leaves the set with it.
                self.trash
                    .selected
                    .retain(|id| rows.iter().any(|r| &r.version_id == id));
                self.trash
                    .card_rects
                    .retain(|id, _| rows.iter().any(|r| &r.version_id == id));
                self.trash.rows = rows;
                // The module bin's rows (line XT-6, gap
                // G5): one read of the XT-1 list route. A
                // failure here is partial — the version rows
                // above still stand — so it folds into the
                // note rather than the page error.
                let mut module_failed = false;
                match self.call_work("GET", "/v1/modules/trashed", None) {
                    Ok(r) => {
                        let mods = r
                            .get("modules")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default();
                        let mut mrows: Vec<CanonTrashModuleRow> = mods
                            .iter()
                            .map(|m| CanonTrashModuleRow {
                                module_id: s(m, "id"),
                                name: s(m, "name"),
                                trashed_ms: i(m, "trashed_ms"),
                                cover_version_id: s(m, "cover_version_id"),
                                cover_languages: m
                                    .get("cover_languages")
                                    .and_then(|x| x.as_array())
                                    .map(|a| {
                                        a.iter()
                                            .filter_map(|x| {
                                                x.as_str().map(str::to_string)
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                            })
                            .filter(|r| !r.module_id.is_empty())
                            .collect();
                        mrows.sort_by(|a, b| b.trashed_ms.cmp(&a.trashed_ms));
                        self.trash.module_card_rects.retain(|id, _| {
                            mrows.iter().any(|r| &r.module_id == id)
                        });
                        self.trash.module_rows = mrows;
                    }
                    Err(_) => module_failed = true,
                }
                self.trash.loaded = true;
                self.trash.load_error.clear();
                let mut notes: Vec<String> = Vec::new();
                if failed > 0 {
                    notes.push(format!(
                        "{} {}",
                        failed,
                        tr("个模块的已删版本读取失败")
                    ));
                }
                if module_failed {
                    notes.push(tr("已删模块读取失败").to_string());
                }
                self.trash.load_note = notes.join("；");
            }
            Err(e) => {
                // Stay loaded (no per-frame retry spin); the
                // list shows the error with an explicit retry.
                self.trash.loaded = true;
                self.trash.load_error = e;
            }
        }
    }
}

impl App {
    pub(super) fn trash_list_ui(&mut self, ui: &mut egui::Ui) {
        // Cover language snapshot (line 91-thumb).
        let pref = self.pref_lang();
        let rows = self.trash.rows.clone();
        let module_rows = self.trash.module_rows.clone();
        let selected = self.trash.selected.clone();
        let mut ask: Option<CanonTrashConfirm> = None;
        let mut mask: Option<CanonTrashModuleConfirm> = None;
        let mut toggle: Option<String> = None;
        let mut batch: Option<&'static str> = None;
        let mut retry = false;
        let mut ask_empty = false;

        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
            ui.horizontal(|ui| {
                ui.label(section_title_text(tr("已删版本")));
                ui.label(title_note_text(format!(
                    "{} {} {}",
                    tr("共"),
                    rows.len(),
                    tr("项")
                )));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Empty the bin (line ZH, ruling
                    // 2026-12-07 14:49): one entry purging
                    // BOTH sections at once, behind the
                    // standard confirmation
                    // (trash_empty_confirm_ui). It stands
                    // only while the bin holds anything —
                    // an empty bin has nothing to empty.
                    if !rows.is_empty() || !module_rows.is_empty() {
                        if btn_danger(ui, tr("清空回收站")).clicked() {
                            ask_empty = true;
                        }
                    }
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
                    if q_primary_button(ui, tr("重试")).clicked() {
                        retry = true;
                    }
                });
                ui.add_space(10.0);
            }
            if !self.trash.load_note.is_empty() {
                ui.label(
                    egui::RichText::new(self.trash.load_note.clone())
                        .size(11.5)
                        .color(palette_color(TEXT_FAINT)),
                );
                ui.add_space(10.0);
            }
            if rows.is_empty()
                && module_rows.is_empty()
                && self.trash.load_error.is_empty()
            {
                card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("回收站里没有已删版本或模块。"))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
            }
            // The wall form (user ruling 2026-12-01): the bin
            // renders the standard card in the shared wall
            // layout — cover on top, title, tag row, the
            // dashed rule, then this face's facts in the meta
            // slot. A canonical row's facts: the version
            // number chip behind the merged tags (a draft
            // rides the tag row's 草稿 tag instead), the
            // deletion time in the meta slot, and the two
            // standing actions under it — restore and purge,
            // each behind the standard confirmation
            // (trash_confirm_ui). The card's right-click
            // menu mirrors the same two actions onto the
            // same confirmations (line WS); the card-face
            // buttons and the batch bar stay as they are.
            // Gestures are the standard card's (line VT):
            // the signals are read in the component
            // (cards.rs std_card_signals) over the whole
            // card (line XF) — allocated before the card
            // off the previous frame's rect, so the read
            // spans the card body without sitting on top
            // of the card's own buttons in the hit test
            // (see TrashState::card_rects). A single click toggles the row
            // in the batch selection (the bin's standing
            // form: the batch bar above the wall restores
            // / purges / clears the set, beside the cards'
            // own buttons); a double click is consumed
            // with no landing — no drill face stands
            // behind a trashed version, and the open-first
            // chain keeps its second press from toggling
            // the check.
            let (columns, card_w) = showroom_columns_for_width(wall_w, 280.0);
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for chunk in rows.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for row in chunk {
                        let row_c = row.clone();
                        // The whole-card gesture read (line
                        // XF), allocated BEFORE the card so
                        // the card's own buttons — created
                        // after it, inside the card — keep
                        // their own rects in the hit test;
                        // the rect is the previous frame's
                        // (TrashState::card_rects). A card
                        // in its first frame has no read yet
                        // and takes its gestures from the
                        // next frame on.
                        let signals = self.trash.card_rects.get(&row.version_id).map(|rect| {
                            std_card_signals(
                                ui,
                                *rect,
                                ui.id().with(("trash_card", row.version_id.as_str())),
                                egui::Sense::click(),
                            )
                        });
                        let resp = self.std_card(
                            ui,
                            StdCard {
                                width: card_w,
                                // Cover + the one body height +
                                // the meta line and the action
                                // row under the dashed rule.
                                min_height: card_w * 9.0 / 16.0 + CARD_BODY_H + 56.0,
                                title: &row.module_name,
                                cover: &row.version_id,
                                cover_page: 0,
                                cover_lang: trash_cover_lang(
                                    &row.languages,
                                    &pref,
                                ),
                                cover_presentation: None,
                                selected: selected.contains(&row.version_id),
                                scope: None,
                                variant: CardVariant::Normal,
                            },
                            |_app, ui| {
                                card_tag_row(
                                    ui,
                                    &CardTags {
                                        draft: row_c.kind == "draft",
                                        ..Default::default()
                                    },
                                    |ui| {
                                        if row_c.kind == "formal" {
                                            chip(
                                                ui,
                                                &row_c.version_label(),
                                                palette_color(TEXT_WEAK),
                                                palette_color(CHIP_GRAY_BG),
                                            );
                                        }
                                    },
                                );
                                std_list_card_meta(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} {}",
                                            tr("删除"),
                                            fmt_time(row_c.trashed_ms)
                                        ))
                                        .size(10.5)
                                        .color(palette_color(TEXT_FAINT)),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if q_primary_button(ui, tr("恢复")).clicked() {
                                            ask = Some(CanonTrashConfirm {
                                                purge: false,
                                                rows: vec![row_c.clone()],
                                            });
                                        }
                                        if btn_danger(ui, tr("彻底删除")).clicked() {
                                            ask = Some(CanonTrashConfirm {
                                                purge: true,
                                                rows: vec![row_c.clone()],
                                            });
                                        }
                                    });
                                });
                            },
                        );
                        self.trash
                            .card_rects
                            .insert(row.version_id.clone(), resp.response.rect);
                        // Consume the whole-card read taken
                        // before the card (line XF): open
                        // first, then the selecting click
                        // toggles the row.
                        if let Some(signals) = &signals {
                            if signals.open {
                                // Consumed, no landing (the
                                // wall note above).
                            } else if signals.select {
                                toggle = Some(row.version_id.clone());
                            }
                            // Right-click mirror (line WS): the
                            // card's two standing actions under
                            // the shared menu construction,
                            // landing on the same confirmations
                            // their card-face buttons raise — a
                            // second door to the same seats; the
                            // buttons and the batch bar stay.
                            match card_context_menu(
                                &signals.response,
                                160.0,
                                &[
                                    CardMenuNode::item(0, tr("恢复")),
                                    CardMenuNode::item(1, tr("彻底删除")),
                                ],
                            ) {
                                Some(0) => {
                                    ask = Some(CanonTrashConfirm {
                                        purge: false,
                                        rows: vec![row.clone()],
                                    });
                                }
                                Some(1) => {
                                    ask = Some(CanonTrashConfirm {
                                        purge: true,
                                        rows: vec![row.clone()],
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                });
            }
            // The module bin's section (line XT-6, gap G5):
            // whole modules deleted from the #30 wall, on
            // the same standard card in the same wall
            // layout — the title names the module, the meta
            // slot carries the deletion time and the two
            // standing actions (restore / purge, each
            // behind the standard confirmation,
            // trash_module_confirm_ui); the right-click
            // menu mirrors them onto the same confirmations.
            // Module rows take no part in the version batch
            // selection: their card clicks are consumed with
            // no landing (a module is restored or purged as
            // a unit, never batched).
            if !module_rows.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(section_title_text(tr("已删模块")));
                    ui.label(title_note_text(format!(
                        "{} {} {}",
                        tr("共"),
                        module_rows.len(),
                        tr("项")
                    )));
                });
                ui.add_space(10.0);
                for chunk in module_rows.chunks(columns) {
                    ui.horizontal_top(|ui| {
                        for row in chunk {
                            let row_c = row.clone();
                            // The whole-card gesture read
                            // (line XF), same seat as the
                            // version cards: allocated
                            // before the card off the
                            // previous frame's rect.
                            let signals = self
                                .trash
                                .module_card_rects
                                .get(&row.module_id)
                                .map(|rect| {
                                    std_card_signals(
                                        ui,
                                        *rect,
                                        ui.id().with((
                                            "trash_module_card",
                                            row.module_id.as_str(),
                                        )),
                                        egui::Sense::click(),
                                    )
                                });
                            let resp = self.std_card(
                                ui,
                                StdCard {
                                    width: card_w,
                                    min_height: card_w * 9.0 / 16.0
                                        + CARD_BODY_H
                                        + 56.0,
                                    title: &row.name,
                                    cover: &row.cover_version_id,
                                    cover_page: 0,
                                    cover_lang: trash_cover_lang(
                                        &row.cover_languages,
                                        &pref,
                                    ),
                                    cover_presentation: None,
                                    selected: false,
                                    scope: None,
                                    variant: CardVariant::Normal,
                                },
                                |_app, ui| {
                                    card_tag_row(
                                        ui,
                                        &CardTags::default(),
                                        |_ui| {},
                                    );
                                    std_list_card_meta(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} {}",
                                                tr("删除"),
                                                fmt_time(row_c.trashed_ms)
                                            ))
                                            .size(10.5)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if q_primary_button(ui, tr("恢复")).clicked() {
                                                mask = Some(
                                                    CanonTrashModuleConfirm {
                                                        purge: false,
                                                        row: row_c.clone(),
                                                    },
                                                );
                                            }
                                            if btn_danger(ui, tr("彻底删除")).clicked() {
                                                mask = Some(
                                                    CanonTrashModuleConfirm {
                                                        purge: true,
                                                        row: row_c.clone(),
                                                    },
                                                );
                                            }
                                        });
                                    });
                                },
                            );
                            self.trash
                                .module_card_rects
                                .insert(row.module_id.clone(), resp.response.rect);
                            if let Some(signals) = &signals {
                                match card_context_menu(
                                    &signals.response,
                                    160.0,
                                    &[
                                        CardMenuNode::item(0, tr("恢复")),
                                        CardMenuNode::item(1, tr("彻底删除")),
                                    ],
                                ) {
                                    Some(0) => {
                                        mask = Some(CanonTrashModuleConfirm {
                                            purge: false,
                                            row: row.clone(),
                                        });
                                    }
                                    Some(1) => {
                                        mask = Some(CanonTrashModuleConfirm {
                                            purge: true,
                                            row: row.clone(),
                                        });
                                    }
                                    _ => {}
                                }
                            }
                        }
                    });
                }
            }
            ui.add_space(14.0);
        });

        // Apply intents.
        if retry {
            self.trash.loaded = false;
        }
        if ask_empty {
            self.trash.empty_confirm = true;
        }
        if let Some(c) = ask {
            self.trash.confirm = Some(c);
        }
        if let Some(c) = mask {
            self.trash.module_confirm = Some(c);
        }
        if let Some(vid) = toggle {
            if !self.trash.selected.remove(&vid) {
                self.trash.selected.insert(vid);
            }
        }
        match batch {
            Some("clear") => {
                self.trash.selected.clear();
            }
            Some("restore") => {
                // The batch restore rides the same
                // standing face as a card's own button,
                // row by row; a multi-row landing reports
                // the count (a single row keeps its own
                // face's message, renumber note included).
                let targets: Vec<CanonTrashRow> = rows
                    .iter()
                    .filter(|r| selected.contains(&r.version_id))
                    .cloned()
                    .collect();
                let n = targets.len();
                for row in &targets {
                    self.trash_canon_restore(row);
                }
                if n > 1 {
                    self.msg = format!("{} {} {}", tr("已恢复"), n, tr("项"));
                }
                self.trash.selected.clear();
            }
            Some("purge") => {
                let targets: Vec<CanonTrashRow> = rows
                    .iter()
                    .filter(|r| selected.contains(&r.version_id))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.confirm = Some(CanonTrashConfirm {
                        purge: true,
                        rows: targets,
                    });
                }
            }
            _ => {}
        }
    }

    /// The restore / purge confirmation: the standard
    /// modal (line US's ConfirmSpec, user ruling
    /// 2026-12-06 21:43), naming the object — which
    /// module's which version — and, for purge, the
    /// consequence. The batch bar's purge names the
    /// selection's count instead (its rows are many
    /// modules' versions). The confirmed answer runs the
    /// standing execution faces in ops (trash_canon_restore
    /// / trash_canon_purge).
    pub(super) fn trash_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(confirm) = self.trash.confirm.take() else {
            return;
        };
        let row = confirm.rows[0].clone();
        let label = row.version_label();
        let many = confirm.rows.len() > 1;
        let outcome = if confirm.purge && many {
            let title = tr("批量彻底删除").to_string();
            let body = format!(
                "{} {} {}",
                tr("选中的"),
                confirm.rows.len(),
                tr("项已删版本将被永久删除，不可恢复。")
            );
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_confirm"),
                crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("彻底删除")),
            )
        } else if confirm.purge {
            let title = tr("彻底删除版本").to_string();
            let body = format!(
                "{}「{}」{} {} {}",
                tr("模块"),
                row.module_name,
                tr("的版本"),
                label,
                tr("将被永久删除，不可恢复。")
            );
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_confirm"),
                crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("彻底删除")),
            )
        } else {
            let title = tr("恢复版本").to_string();
            let body = format!(
                "{}「{}」{} {}？{}",
                tr("恢复模块"),
                row.module_name,
                tr("的版本"),
                label,
                tr("恢复后，该版本重新成为模块的活动版本。")
            );
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, tr("恢复")),
            )
        };
        match outcome {
            crate::modal_kit::ConfirmOutcome::Pending => {
                self.trash.confirm = Some(confirm);
            }
            crate::modal_kit::ConfirmOutcome::Confirmed => {
                if confirm.purge {
                    // Row by row through the standing face;
                    // a multi-row landing reports the
                    // count and leaves the selection
                    // cleared (its rows are gone either
                    // way — the load prune is the backstop).
                    let n = confirm.rows.len();
                    for row in &confirm.rows {
                        self.trash_canon_purge(row);
                    }
                    if n > 1 {
                        self.msg = format!("{} {} {}", tr("已彻底删除"), n, tr("项"));
                        self.trash.selected.clear();
                    }
                } else {
                    // A restore prompt only ever names one
                    // row (a card's own button; the batch
                    // restore asks nothing).
                    self.trash_canon_restore(&row);
                }
            }
            _ => {}
        }
    }

    /// The module restore / purge confirmation (line
    /// XT-6, gap G5): the same standard modal as the
    /// version prompt, naming the module. The restore
    /// body states the batch caliber plainly — the
    /// versions that went into the bin WITH the module
    /// come back with it; versions deleted on their own
    /// earlier stay in the bin. The confirmed answer runs
    /// the XT-1 routes through the ops faces
    /// (trash_canon_module_restore / _purge).
    pub(super) fn trash_module_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(confirm) = self.trash.module_confirm.take() else {
            return;
        };
        let row = confirm.row.clone();
        let outcome = if confirm.purge {
            let title = tr("彻底删除模块").to_string();
            let body = format!(
                "{}「{}」{}",
                tr("模块"),
                row.name,
                tr("及其回收站中的全部版本将被永久删除，不可恢复。")
            );
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_module_confirm"),
                crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("彻底删除")),
            )
        } else {
            let title = tr("恢复模块").to_string();
            let body = format!(
                "{}「{}」？{}",
                tr("恢复模块"),
                row.name,
                tr("随模块一同移入回收站的版本将一并恢复；先前单独删除的版本仍留在回收站。")
            );
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_module_confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, tr("恢复")),
            )
        };
        match outcome {
            crate::modal_kit::ConfirmOutcome::Pending => {
                self.trash.module_confirm = Some(confirm);
            }
            crate::modal_kit::ConfirmOutcome::Confirmed => {
                if confirm.purge {
                    self.trash_canon_module_purge(&row);
                } else {
                    self.trash_canon_module_restore(&row);
                }
            }
            _ => {}
        }
    }

    /// The empty-the-bin confirmation (line ZH, user
    /// ruling 2026-12-07 14:49): the same standard modal
    /// as the row prompts (line US's ConfirmSpec), naming
    /// both sections' counts and the irreversibility
    /// plainly. The confirmed answer runs every row the
    /// bin then holds through the standing per-item
    /// purge faces (trash_canon_purge /
    /// trash_canon_module_purge) — a composition of the
    /// existing capabilities, no new deletion semantics
    /// — and, like every purge, it writes no undo
    /// history (the purge caliber, line YS: a purge is
    /// irreversible by design). Each purge marks the bin
    /// stale, so the page reloads onto the empty state.
    pub(super) fn trash_empty_confirm_ui(&mut self, ui: &mut egui::Ui) {
        if !self.trash.empty_confirm {
            return;
        }
        let nv = self.trash.rows.len();
        let nm = self.trash.module_rows.len();
        let mut parts: Vec<String> = Vec::new();
        if nv > 0 {
            parts.push(format!("{} {} {}", tr("已删版本"), nv, tr("项")));
        }
        if nm > 0 {
            parts.push(format!("{} {} {}", tr("已删模块"), nm, tr("项")));
        }
        let title = tr("清空回收站").to_string();
        let body = format!("{}{}", parts.join("、"), tr("将被永久删除，不可恢复。"));
        let outcome = crate::modal_kit::confirm(
            ui.ctx(),
            egui::Id::new("canon_trash_empty_confirm"),
            crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("清空回收站")),
        );
        match outcome {
            crate::modal_kit::ConfirmOutcome::Pending => {}
            crate::modal_kit::ConfirmOutcome::Confirmed => {
                self.trash.empty_confirm = false;
                // The rows the bin holds at the answer —
                // the same snapshot discipline as the
                // batch purge: row by row through the
                // standing faces, the count reported when
                // the landing was many, and the batch
                // selection cleared (its rows are gone
                // either way; the load prune is the
                // backstop).
                let rows = self.trash.rows.clone();
                let module_rows = self.trash.module_rows.clone();
                let total = rows.len() + module_rows.len();
                for row in &rows {
                    self.trash_canon_purge(row);
                }
                for row in &module_rows {
                    self.trash_canon_module_purge(row);
                }
                self.trash.selected.clear();
                if total > 1 {
                    self.msg = format!("{} {} {}", tr("已彻底删除"), total, tr("项"));
                }
            }
            _ => {
                self.trash.empty_confirm = false;
            }
        }
    }
}
