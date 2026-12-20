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
    pub(super) rows: Vec<CanonTrashModuleRow>,
}

pub(super) struct TrashState {
    pub(super) rows: Vec<CanonTrashRow>,
    /// The version cards' selection: the shared wall
    /// model's (anchor, multi) pair (select.rs) — plain
    /// click single, Ctrl toggle, Shift range, like every
    /// card wall (S2 convergence; the bin's old
    /// toggle-only HashSet is retired). The batch bar
    /// and the delete resolver read the effective set;
    /// the pair is pruned against the rows on every load.
    pub(super) selected_anchor: Option<String>,
    pub(super) selected_multi: Vec<String>,
    /// The module cards' own (anchor, multi) pair: whole
    /// trashed modules select and delete as units (kind
    /// "trash_module" in the delete resolver), beside —
    /// never mixed into — the version selection.
    pub(super) module_anchor: Option<String>,
    pub(super) module_multi: Vec<String>,
    /// Deleted decks / products (the trash overlay rows,
    /// GET /v1/trash): a local/cached copy deleted from
    /// 我的库 lands here and restores from here. Their
    /// own (anchor, multi) pair, kind "trash_item".
    pub(super) item_rows: Vec<Value>,
    pub(super) item_anchor: Option<String>,
    pub(super) item_multi: Vec<String>,
    pub(super) item_confirm: Option<(bool, Vec<Value>)>,
    pub(super) item_card_rects: std::collections::HashMap<String, egui::Rect>,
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
    // The confirmation applies only to the rows shown when it opened.
    empty_snapshot: Vec<(String, i64)>,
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
            selected_anchor: None,
            selected_multi: Vec::new(),
            module_anchor: None,
            module_multi: Vec::new(),
            item_rows: Vec::new(),
            item_anchor: None,
            item_multi: Vec::new(),
            item_confirm: None,
            item_card_rects: std::collections::HashMap::new(),
            loaded: false,
            load_error: String::new(),
            load_note: String::new(),
            confirm: None,
            empty_confirm: false,
            empty_snapshot: Vec::new(),
            module_rows: vec![],
            module_confirm: None,
            module_card_rects: std::collections::HashMap::new(),
            card_rects: std::collections::HashMap::new(),
        }
    }
}

impl TrashState {
    /// The version cards' effective selection.
    pub(super) fn selected_ids(&self) -> Vec<String> {
        effective_selection(&self.selected_anchor, &self.selected_multi)
    }
    /// The module cards' effective selection.
    pub(super) fn module_selected_ids(&self) -> Vec<String> {
        effective_selection(&self.module_anchor, &self.module_multi)
    }
    pub(super) fn clear_version_selection(&mut self) {
        self.selected_anchor = None;
        self.selected_multi.clear();
    }
    pub(super) fn clear_module_selection(&mut self) {
        self.module_anchor = None;
        self.module_multi.clear();
    }
    pub(super) fn clear_selection(&mut self) {
        self.clear_version_selection();
        self.clear_module_selection();
        self.item_anchor = None;
        self.item_multi.clear();
    }
    pub(super) fn item_selected_ids(&self) -> Vec<String> {
        effective_selection(&self.item_anchor, &self.item_multi)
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
        let itext = format!("{} {}", tr("已删演示/产品"), self.trash.item_rows.len());
        let _ = tree_row(ui, true, 0.0, Some(ChromeIcon::Folder), &itext, 12.5);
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
            self.trash_item_confirm_ui(ui);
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
                    .selected_multi
                    .retain(|id| rows.iter().any(|r| &r.version_id == id));
                if self
                    .trash
                    .selected_anchor
                    .as_ref()
                    .is_some_and(|id| !rows.iter().any(|r| &r.version_id == id))
                {
                    self.trash.selected_anchor = None;
                }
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
                        self.trash
                            .module_multi
                            .retain(|id| mrows.iter().any(|r| &r.module_id == id));
                        if self.trash.module_anchor.as_ref().is_some_and(|id| {
                            !mrows.iter().any(|r| &r.module_id == id)
                        }) {
                            self.trash.module_anchor = None;
                        }
                        self.trash.module_rows = mrows;
                    }
                    Err(_) => module_failed = true,
                }
                // Deleted decks/products overlay rows. A
                // failure folds into the note like the module
                // section, so the empty-the-bin guard sees the
                // incomplete load instead of stale rows.
                let mut item_failed = false;
                match self.call_work("GET", "/v1/trash", None) {
                    Ok(r) => {
                    let items = r
                        .get("items")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.trash.item_multi.retain(|id| {
                        items.iter().any(|r| &s(r, "id") == id)
                    });
                    if self.trash.item_anchor.as_ref().is_some_and(|id| {
                        !items.iter().any(|r| &s(r, "id") == id)
                    }) {
                        self.trash.item_anchor = None;
                    }
                    self.trash
                        .item_card_rects
                        .retain(|id, _| items.iter().any(|r| &s(r, "id") == id));
                    self.trash.item_rows = items;
                    }
                    Err(_) => item_failed = true,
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
                if item_failed {
                    notes.push(tr("已删演示/产品读取失败").to_string());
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
        let selected = self.trash.selected_ids();
        let module_selected = self.trash.module_selected_ids();
        let item_rows = self.trash.item_rows.clone();
        let item_selected = self.trash.item_selected_ids();
        let mut ask: Option<CanonTrashConfirm> = None;
        let mut mask: Option<CanonTrashModuleConfirm> = None;
        // Card clicks under the shared selection model:
        // (id, modifiers) per section, applied after the
        // render against the section's display order.
        let mut click: Option<(String, egui::Modifiers)> = None;
        let mut module_click: Option<(String, egui::Modifiers)> = None;
        let mut item_click: Option<(String, egui::Modifiers)> = None;
        // A context-menu restore/purge: (is_module, purge,
        // card id) — resolved after the render against the
        // effective selection, the same set the bottom bar
        // and the Delete key resolve (menu/bar/key, one
        // source): a card outside the selection is first
        // selected alone, a card inside acts on the set.
        let mut menu_act: Option<(u8, bool, String)> = None;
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
                    if !rows.is_empty() || !module_rows.is_empty() || !item_rows.is_empty() {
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
            if !module_selected.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} {}",
                            tr("已选"),
                            module_selected.len(),
                            tr("个已删模块")
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    if btn_default(ui, tr("批量恢复")).clicked() {
                        batch = Some("mrestore");
                    }
                    if btn_danger(ui, tr("批量彻底删除")).clicked() {
                        batch = Some("mpurge");
                    }
                    if btn_default(ui, tr("取消选择")).clicked() {
                        batch = Some("mclear");
                    }
                });
                ui.add_space(10.0);
            }
            if !item_selected.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} {}",
                            tr("已选"),
                            item_selected.len(),
                            tr("项已删演示/产品")
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    if btn_default(ui, tr("批量恢复")).clicked() {
                        batch = Some("irestore");
                    }
                    if btn_danger(ui, tr("批量彻底删除")).clicked() {
                        batch = Some("ipurge");
                    }
                    if btn_default(ui, tr("取消选择")).clicked() {
                        batch = Some("iclear");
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
                && item_rows.is_empty()
                && self.trash.load_error.is_empty()
            {
                card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("回收站里没有已删内容。"))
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
                            if signals.open && !signals.enter {
                                // Consumed, no landing (the
                                // wall note above). Enter
                                // (Q7) falls to the select
                                // below: no drill here, so
                                // the key selects.
                            } else if signals.select || signals.enter {
                                click = Some((
                                    row.version_id.clone(),
                                    ui.input(|i| i.modifiers),
                                ));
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
                                    menu_act = Some((
                                        0,
                                        false,
                                        row.version_id.clone(),
                                    ));
                                }
                                Some(1) => {
                                    menu_act = Some((
                                        0,
                                        true,
                                        row.version_id.clone(),
                                    ));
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
            // Module rows select on their own (anchor,
            // multi) pair under the shared model and batch
            // as units (S2/S7: the bin补选择+删除） — never
            // mixed into the version selection.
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
                                    selected: module_selected.contains(&row.module_id),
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
                                                        rows: vec![row_c.clone()],
                                                    },
                                                );
                                            }
                                            if btn_danger(ui, tr("彻底删除")).clicked() {
                                                mask = Some(
                                                    CanonTrashModuleConfirm {
                                                        purge: true,
                                                        rows: vec![row_c.clone()],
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
                                if signals.open && !signals.enter {
                                    // Consumed, no landing.
                                } else if signals.select || signals.enter {
                                    module_click = Some((
                                        row.module_id.clone(),
                                        ui.input(|i| i.modifiers),
                                    ));
                                }
                                match card_context_menu(
                                    &signals.response,
                                    160.0,
                                    &[
                                        CardMenuNode::item(0, tr("恢复")),
                                        CardMenuNode::item(1, tr("彻底删除")),
                                    ],
                                ) {
                                    Some(0) => {
                                        menu_act = Some((
                                            1,
                                            false,
                                            row.module_id.clone(),
                                        ));
                                    }
                                    Some(1) => {
                                        menu_act = Some((
                                            1,
                                            true,
                                            row.module_id.clone(),
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    });
                }
            }
            if !item_rows.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(section_title_text(tr("已删演示/产品")));
                    ui.label(title_note_text(format!(
                        "{} {} {}",
                        tr("共"),
                        item_rows.len(),
                        tr("项")
                    )));
                });
                ui.add_space(10.0);
                for chunk in item_rows.chunks(columns) {
                    ui.horizontal_top(|ui| {
                        for row in chunk {
                            let row_c = row.clone();
                            let rid = s(row, "id");
                            let signals = self
                                .trash
                                .item_card_rects
                                .get(&rid)
                                .map(|rect| {
                                    std_card_signals(
                                        ui,
                                        *rect,
                                        ui.id().with((
                                            "trash_item_card",
                                            rid.as_str(),
                                        )),
                                        egui::Sense::click(),
                                    )
                                });
                            let cover = if s(row, "kind") == "showroom" {
                                s(row, "object_id")
                            } else {
                                String::new()
                            };
                            let resp = self.std_card(
                                ui,
                                StdCard {
                                    width: card_w,
                                    min_height: card_w * 9.0 / 16.0
                                        + CARD_BODY_H
                                        + 56.0,
                                    title: &s(row, "title"),
                                    cover: &cover,
                                    cover_page: 0,
                                    cover_lang: None,
                                    cover_presentation: None,
                                    selected: item_selected.contains(&rid),
                                    scope: None,
                                    variant: CardVariant::Normal,
                                },
                                |_app, ui| {
                                    card_tag_row(
                                        ui,
                                        &CardTags::default(),
                                        |ui| {
                                            chip(
                                                ui,
                                                if s(&row_c, "kind")
                                                    == "product"
                                                {
                                                    tr("产品")
                                                } else {
                                                    tr("演示")
                                                },
                                                palette_color(TEXT_WEAK),
                                                palette_color(CHIP_GRAY_BG),
                                            );
                                        },
                                    );
                                    std_list_card_meta(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} {}",
                                                tr("删除"),
                                                fmt_time(i(
                                                    &row_c,
                                                    "deleted_ms"
                                                ))
                                            ))
                                            .size(10.5)
                                            .color(palette_color(
                                                TEXT_FAINT,
                                            )),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if q_primary_button(
                                                ui,
                                                tr("恢复"),
                                            )
                                            .clicked()
                                            {
                                                menu_act = Some((
                                                    2,
                                                    false,
                                                    s(&row_c, "id"),
                                                ));
                                            }
                                            if btn_danger(
                                                ui,
                                                tr("彻底删除"),
                                            )
                                            .clicked()
                                            {
                                                menu_act = Some((
                                                    2,
                                                    true,
                                                    s(&row_c, "id"),
                                                ));
                                            }
                                        });
                                    });
                                },
                            );
                            self.trash
                                .item_card_rects
                                .insert(rid.clone(), resp.response.rect);
                            if let Some(signals) = &signals {
                                if signals.open && !signals.enter {
                                } else if signals.select || signals.enter {
                                    item_click = Some((
                                        rid.clone(),
                                        ui.input(|i| i.modifiers),
                                    ));
                                }
                                match card_context_menu(
                                    &signals.response,
                                    160.0,
                                    &[
                                        CardMenuNode::item(0, tr("恢复")),
                                        CardMenuNode::item(1, tr("彻底删除")),
                                    ],
                                ) {
                                    Some(0) => {
                                        menu_act =
                                            Some((2, false, rid.clone()));
                                    }
                                    Some(1) => {
                                        menu_act =
                                            Some((2, true, rid.clone()));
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
            if !self.trash.load_error.is_empty() || !self.trash.load_note.is_empty() {
                self.msg = "回收站加载不完整，请刷新后再清空".into();
            } else {
                self.trash.empty_snapshot = self.trash_snapshot();
                self.trash.empty_confirm = true;
            }
        }
        if let Some(c) = ask {
            self.trash.confirm = Some(c);
        }
        if let Some(c) = mask {
            self.trash.module_confirm = Some(c);
        }
        if let Some((vid, mods)) = click {
            let order: Vec<String> =
                rows.iter().map(|r| r.version_id.clone()).collect();
            apply_wall_select(
                &mut self.trash.selected_anchor,
                &mut self.trash.selected_multi,
                &order,
                &vid,
                mods,
            );
        }
        if let Some((mid, mods)) = module_click {
            let order: Vec<String> =
                module_rows.iter().map(|r| r.module_id.clone()).collect();
            apply_wall_select(
                &mut self.trash.module_anchor,
                &mut self.trash.module_multi,
                &order,
                &mid,
                mods,
            );
        }
        if let Some((iid, mods)) = item_click {
            let order: Vec<String> =
                item_rows.iter().map(|r| s(r, "id")).collect();
            apply_wall_select(
                &mut self.trash.item_anchor,
                &mut self.trash.item_multi,
                &order,
                &iid,
                mods,
            );
        }
        if let Some((section, purge, id)) = menu_act {
            // Menu = bar = Delete key: resolve the
            // effective selection (selecting the card alone
            // first when it stands outside it) and arm the
            // same confirmation the resolver's execution
            // arms.
            if section == 2 {
                if !selection_contains(
                    &self.trash.item_anchor,
                    &self.trash.item_multi,
                    &id,
                ) {
                    self.trash.item_anchor = Some(id);
                    self.trash.item_multi.clear();
                }
                let ids = self.trash.item_selected_ids();
                let targets: Vec<Value> = item_rows
                    .iter()
                    .filter(|r| ids.contains(&s(r, "id")))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.item_confirm = Some((purge, targets));
                }
            } else if section == 1 {
                if !selection_contains(
                    &self.trash.module_anchor,
                    &self.trash.module_multi,
                    &id,
                ) {
                    self.trash.module_anchor = Some(id);
                    self.trash.module_multi.clear();
                }
                let ids = self.trash.module_selected_ids();
                let targets: Vec<CanonTrashModuleRow> = module_rows
                    .iter()
                    .filter(|r| ids.contains(&r.module_id))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.module_confirm =
                        Some(CanonTrashModuleConfirm { purge, rows: targets });
                }
            } else {
                if !selection_contains(
                    &self.trash.selected_anchor,
                    &self.trash.selected_multi,
                    &id,
                ) {
                    self.trash.selected_anchor = Some(id);
                    self.trash.selected_multi.clear();
                }
                let ids = self.trash.selected_ids();
                let targets: Vec<CanonTrashRow> = rows
                    .iter()
                    .filter(|r| ids.contains(&r.version_id))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.confirm =
                        Some(CanonTrashConfirm { purge, rows: targets });
                }
            }
        }
        match batch {
            Some("clear") => {
                self.trash.clear_version_selection();
            }
            Some("mclear") => {
                self.trash.clear_module_selection();
            }
            Some("iclear") => {
                self.trash.item_anchor = None;
                self.trash.item_multi.clear();
            }
            Some("irestore") | Some("ipurge") => {
                let targets: Vec<Value> = item_rows
                    .iter()
                    .filter(|r| item_selected.contains(&s(r, "id")))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.item_confirm =
                        Some((batch == Some("ipurge"), targets));
                }
            }
            Some("mrestore") | Some("mpurge") => {
                let targets: Vec<CanonTrashModuleRow> = module_rows
                    .iter()
                    .filter(|r| module_selected.contains(&r.module_id))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.module_confirm = Some(CanonTrashModuleConfirm {
                        purge: batch == Some("mpurge"),
                        rows: targets,
                    });
                }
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
                self.trash.clear_version_selection();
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
                    let mut failed = Vec::new();
                    for row in &confirm.rows {
                        if !self.trash_canon_purge(row) { failed.push(self.msg.clone()); }
                    }
                    if failed.is_empty() {
                        self.trash.clear_version_selection();
                        self.msg = format!("已彻底删除 {} 项", confirm.rows.len());
                    } else {
                        self.msg = format!("已彻底删除 {} 项，失败 {} 项：{}", confirm.rows.len()-failed.len(), failed.len(), failed.join("；"));
                    }
                } else {
                    // One row (a card's own button) or the
                    // menu's effective set, row by row.
                    let n = confirm.rows.len();
                    let mut failed = Vec::new();
                    for row in &confirm.rows {
                        if !self.trash_canon_restore(row) {
                            failed.push(self.msg.clone());
                        }
                    }
                    if !failed.is_empty() {
                        self.msg = format!(
                            "已恢复 {} 项，失败 {} 项：{}",
                            n - failed.len(),
                            failed.len(),
                            failed.join("；")
                        );
                    } else if n > 1 {
                        self.msg =
                            format!("{} {} {}", tr("已恢复"), n, tr("项"));
                        self.trash.clear_version_selection();
                    }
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
        let row = confirm.rows[0].clone();
        let many = confirm.rows.len() > 1;
        let outcome = if confirm.purge {
            let title = tr("彻底删除模块").to_string();
            let body = if many {
                format!(
                    "{} {} {}",
                    tr("选中的"),
                    confirm.rows.len(),
                    tr("个已删模块及其回收站中的全部版本将被永久删除，不可恢复。")
                )
            } else {
                format!(
                    "{}「{}」{}",
                    tr("模块"),
                    row.name,
                    tr("及其回收站中的全部版本将被永久删除，不可恢复。")
                )
            };
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_module_confirm"),
                crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("彻底删除")),
            )
        } else {
            let title = tr("恢复模块").to_string();
            let body = if many {
                format!(
                    "{} {} {}",
                    tr("恢复选中的"),
                    confirm.rows.len(),
                    tr("个已删模块？随模块一同移入回收站的版本将一并恢复；先前单独删除的版本仍留在回收站。")
                )
            } else {
                format!(
                    "{}「{}」？{}",
                    tr("恢复模块"),
                    row.name,
                    tr("随模块一同移入回收站的版本将一并恢复；先前单独删除的版本仍留在回收站。")
                )
            };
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
                let n = confirm.rows.len();
                let mut failed = Vec::new();
                for row in &confirm.rows {
                    if confirm.purge {
                        if !self.trash_canon_module_purge(row) { failed.push(self.msg.clone()); }
                    } else if !self.trash_canon_module_restore(row) {
                        failed.push(self.msg.clone());
                    }
                }
                if !failed.is_empty() {
                    self.msg = format!(
                        "{} {} 个模块，失败 {} 个：{}",
                        if confirm.purge { "已删除" } else { "已恢复" },
                        n - failed.len(),
                        failed.len(),
                        failed.join("；")
                    );
                } else if n > 1 {
                    self.msg = format!(
                        "{} {} {}",
                        if confirm.purge {
                            tr("已彻底删除")
                        } else {
                            tr("已恢复")
                        },
                        n,
                        tr("个模块")
                    );
                    self.trash.clear_module_selection();
                }
            }
            _ => {}
        }
    }

    /// Deleted deck/product restore/purge confirmation:
    /// the standard modal over the overlay rows; the
    /// confirmed answer runs the local trash routes.
    pub(super) fn trash_item_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some((purge, rows)) = self.trash.item_confirm.take() else {
            return;
        };
        let many = rows.len() > 1;
        let (title, body) = if purge {
            (
                tr("彻底删除").to_string(),
                if many {
                    format!(
                        "{} {} {}",
                        tr("选中的"),
                        rows.len(),
                        tr("项将被永久删除，不可恢复。")
                    )
                } else {
                    format!(
                        "「{}」{}",
                        s(&rows[0], "title"),
                        tr("将被永久删除，不可恢复。")
                    )
                },
            )
        } else {
            (
                tr("恢复").to_string(),
                if many {
                    format!(
                        "{} {} {}？",
                        tr("恢复选中的"),
                        rows.len(),
                        tr("项")
                    )
                } else {
                    format!("{}「{}」？", tr("恢复"), s(&rows[0], "title"))
                },
            )
        };
        let outcome = if purge {
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("trash_item_confirm"),
                crate::modal_kit::ConfirmSpec::danger(
                    &title,
                    &body,
                    tr("彻底删除"),
                ),
            )
        } else {
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("trash_item_confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, tr("恢复")),
            )
        };
        match outcome {
            crate::modal_kit::ConfirmOutcome::Pending => {
                self.trash.item_confirm = Some((purge, rows));
            }
            crate::modal_kit::ConfirmOutcome::Confirmed => {
                let n = rows.len();
                let mut failures: Vec<String> = Vec::new();
                for row in &rows {
                    let route = if purge { "purge" } else { "restore" };
                    if let Err(e) = self.call_work(
                        "POST",
                        &format!("/v1/trash/{}/{route}", s(row, "id")),
                        Some(json!({})),
                    ) {
                        failures.push(e);
                    }
                }
                self.trash.loaded = false;
                self.trash.item_anchor = None;
                self.trash.item_multi.clear();
                self.changed(Change::Trash);
                if failures.is_empty() {
                    self.msg = if purge {
                        format!("{} {} {}", tr("已彻底删除"), n, tr("项"))
                    } else {
                        format!("{} {} {}", tr("已恢复"), n, tr("项"))
                    };
                } else {
                    self.msg = format!("操作失败：{}", failures.join("；"));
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
    fn trash_snapshot(&self) -> Vec<(String, i64)> {
        let mut keys: Vec<_> = self.trash.rows.iter()
            .map(|r| (format!("version:{}", r.version_id), r.trashed_ms))
            .chain(self.trash.module_rows.iter().map(|r| (format!("module:{}", r.module_id), r.trashed_ms)))
            .chain(self.trash.item_rows.iter().map(|r| {
                let deleted = i(r, "deleted_ms");
                (format!("item:{}", s(r, "id")), if deleted != 0 { deleted } else { i(r, "trashed_ms") })
            }))
            .collect();
        keys.sort_unstable();
        keys
    }

    pub(super) fn trash_empty_confirm_ui(&mut self, ui: &mut egui::Ui) {
        if !self.trash.empty_confirm {
            return;
        }
        if !self.trash.load_error.is_empty() || !self.trash.load_note.is_empty() {
            self.trash.empty_confirm = false;
            self.msg = "回收站加载不完整，已取消清空，请刷新后重新确认".into();
            return;
        }
        if !self.trash.loaded || self.trash.empty_snapshot != self.trash_snapshot() {
            self.trash.empty_confirm = false;
            self.msg = "回收站内容已变化，请刷新并重新确认".into();
            return;
        }
        let nv = self.trash.rows.len();
        let nm = self.trash.module_rows.len();
        let ni = self.trash.item_rows.len();
        let mut parts: Vec<String> = Vec::new();
        if nv > 0 {
            parts.push(format!("{} {} {}", tr("已删版本"), nv, tr("项")));
        }
        if nm > 0 {
            parts.push(format!("{} {} {}", tr("已删模块"), nm, tr("项")));
        }
        if ni > 0 {
            parts.push(format!("{} {} {}", tr("已删演示/产品"), ni, tr("项")));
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
                let item_rows = self.trash.item_rows.clone();
                let total = rows.len() + module_rows.len() + item_rows.len();
                let mut failures = Vec::new();
                for row in &rows {
                    if !self.trash_canon_purge(row) { failures.push(self.msg.clone()); }
                }
                for row in &module_rows {
                    if !self.trash_canon_module_purge(row) { failures.push(self.msg.clone()); }
                }
                for row in &item_rows {
                    if let Err(e) = self.call_work("POST", &format!("/v1/trash/{}/purge", s(row, "id")), Some(json!({}))) {
                        failures.push(e);
                    }
                }
                self.trash.loaded = false;
                if failures.is_empty() {
                    self.trash.clear_selection();
                    self.msg = format!("已彻底删除 {} 项", total);
                } else {
                    self.msg = format!("已彻底删除 {} 项，失败 {} 项：{}", total-failures.len(), failures.len(), failures.join("；"));
                }
            }
            _ => {
                self.trash.empty_confirm = false;
            }
        }
    }
}
