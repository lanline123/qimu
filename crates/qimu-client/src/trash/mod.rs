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
//! PurgeVersion arms ride). The old store bin's move-in
//! producers in `ops` stay for the faces that still call
//! them, and the old routes themselves are untouched in
//! core / server.
//!
//! Since then the bin grew its other sections — whole
//! modules (line XT-6), deleted decks/products (the
//! /v1/trash overlay rows) and, with the ruling
//! 2026-12-21, deleted indexes — and the sidebar became
//! real folders again （模块 / 索引 / 演示 / 产品 under an
//! 全部 root, the folder-tree convention): what was
//! deleted from a face shows in that face's folder, and
//! the right side filters to the selected folder.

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
/// — one row for a card's own button, the effective
/// selection for the right-click menu's batch form.
/// The standard confirm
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

/// A bin card's right-click menu labels (ruling
/// 2026-12-21 11:09: the menu is the batch seat, no
/// batch bar): plain 恢复 / 彻底删除 for a card acting
/// alone — outside the selection, or the selection's
/// only member — and 「恢复所选 N 项」/「彻底删除所选 N
/// 项」 when the card stands in a multi-selection, so
/// the batch scope is visible before the click. The
/// confirmation behind either form names the same set.
fn trash_menu_labels(selected: &[String], id: &str) -> (String, String) {
    if selected.len() > 1 && selected.iter().any(|x| x == id) {
        (
            format!("{} {} {}", tr("恢复所选"), selected.len(), tr("项")),
            format!("{} {} {}", tr("彻底删除所选"), selected.len(), tr("项")),
        )
    } else {
        (tr("恢复").to_string(), tr("彻底删除").to_string())
    }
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

/// One index sitting in the index bin (ruling
/// 2026-12-21: deleting an index moves it to the bin
/// like everything else): the trashed-indexes list
/// read's shape (GET /v1/module-indexes/trashed). The
/// card names the index and its deletion time; no cover
/// version rides the row, so the card keeps the
/// placeholder cover, like a deleted product's.
#[derive(Clone)]
pub(super) struct CanonTrashIndexRow {
    pub(super) index_id: String,
    pub(super) name: String,
    pub(super) trashed_ms: i64,
}

/// The index bin's standing confirmation: the module
/// bin's shape — restore or purge over one row (a card's
/// own button) or the batch selection.
pub(super) struct CanonTrashIndexConfirm {
    pub(super) purge: bool,
    pub(super) rows: Vec<CanonTrashIndexRow>,
}

/// The bin's sidebar folders (ruling 2026-12-21:
/// 「恢复成文件夹吧，改为模块、索引、演示、产品之类的，
/// 从哪里删过来的，就显示在哪里」). 全部 is the root
/// row every folder tree in the client carries
/// (folders.rs folder_tree: selected == None) and the
/// default landing — the bin used to show every section
/// stacked, and arriving on 全部 keeps that whole-bin
/// view (and the 清空回收站 seat's context) instead of
/// hiding three folders' contents behind a first click.
/// The four folders filter the right side: 模块 holds
/// the deleted-version and deleted-module sections,
/// 索引 the deleted-index section, 演示 / 产品 split the
/// deck/product overlay rows by their kind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TrashFolder {
    All,
    Module,
    Index,
    Showroom,
    Product,
}

impl TrashFolder {
    /// The folder rows in sidebar order.
    pub(super) const ALL: [TrashFolder; 5] = [
        TrashFolder::All,
        TrashFolder::Module,
        TrashFolder::Index,
        TrashFolder::Showroom,
        TrashFolder::Product,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            TrashFolder::All => tr("全部"),
            TrashFolder::Module => tr("模块"),
            TrashFolder::Index => tr("索引"),
            TrashFolder::Showroom => tr("演示"),
            TrashFolder::Product => tr("产品"),
        }
    }

    /// Which right-side sections the folder shows. The
    /// deck/product overlay rows split by kind, so the
    /// two item sections gate separately.
    pub(super) fn shows_versions(self) -> bool {
        matches!(self, TrashFolder::All | TrashFolder::Module)
    }
    pub(super) fn shows_modules(self) -> bool {
        matches!(self, TrashFolder::All | TrashFolder::Module)
    }
    pub(super) fn shows_indexes(self) -> bool {
        matches!(self, TrashFolder::All | TrashFolder::Index)
    }
    pub(super) fn shows_showroom_items(self) -> bool {
        matches!(self, TrashFolder::All | TrashFolder::Showroom)
    }
    pub(super) fn shows_product_items(self) -> bool {
        matches!(self, TrashFolder::All | TrashFolder::Product)
    }

    /// The empty-folder line for the right side.
    pub(super) fn empty_text(self) -> &'static str {
        match self {
            TrashFolder::All => tr("回收站里没有已删内容。"),
            TrashFolder::Module => tr("模块文件夹里没有已删内容。"),
            TrashFolder::Index => tr("索引文件夹里没有已删内容。"),
            TrashFolder::Showroom => tr("演示文件夹里没有已删内容。"),
            TrashFolder::Product => tr("产品文件夹里没有已删内容。"),
        }
    }
}

pub(super) struct TrashState {
    /// The sidebar's selected folder (ruling 2026-12-21);
    /// 全部 on arrival, like every folder tree's root row.
    pub(super) folder: TrashFolder,
    pub(super) rows: Vec<CanonTrashRow>,
    /// The version cards' selection: the shared wall
    /// model's (anchor, multi) pair (select.rs) — plain
    /// click single, Ctrl toggle, Shift range, like every
    /// card wall (S2 convergence; the bin's old
    /// toggle-only HashSet is retired). The right-click
    /// menu and the delete resolver read the effective set;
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
    /// Deleted indexes (ruling 2026-12-21, GET
    /// /v1/module-indexes/trashed): their own (anchor,
    /// multi) pair, kind "trash_index" in the delete
    /// resolver, beside — never mixed into — the other
    /// sections' selections.
    pub(super) index_rows: Vec<CanonTrashIndexRow>,
    pub(super) index_anchor: Option<String>,
    pub(super) index_multi: Vec<String>,
    pub(super) index_confirm: Option<CanonTrashIndexConfirm>,
    pub(super) index_card_rects: std::collections::HashMap<String, egui::Rect>,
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
            folder: TrashFolder::All,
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
            index_rows: Vec::new(),
            index_anchor: None,
            index_multi: Vec::new(),
            index_confirm: None,
            index_card_rects: std::collections::HashMap::new(),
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
    pub(super) fn clear_index_selection(&mut self) {
        self.index_anchor = None;
        self.index_multi.clear();
    }
    pub(super) fn clear_selection(&mut self) {
        self.clear_version_selection();
        self.clear_module_selection();
        self.clear_index_selection();
        self.item_anchor = None;
        self.item_multi.clear();
    }
    pub(super) fn item_selected_ids(&self) -> Vec<String> {
        effective_selection(&self.item_anchor, &self.item_multi)
    }
    /// The index cards' effective selection.
    pub(super) fn index_selected_ids(&self) -> Vec<String> {
        effective_selection(&self.index_anchor, &self.index_multi)
    }

    /// The overlay rows of one folder kind, in bin order
    /// — the 演示 / 产品 sections and counts read through
    /// here so the sidebar count and the right side can
    /// never disagree. 产品 is kind "product"; everything
    /// else is the 演示 folder's — the old mixed section's
    /// own caliber (its chip read 产品 for kind "product"
    /// and 演示 for anything else), so a legacy row of
    /// another kind still shows somewhere instead of
    /// vanishing between the folders.
    pub(super) fn item_rows_of_kind(&self, kind: &str) -> Vec<Value> {
        self.item_rows
            .iter()
            .filter(|r| {
                if kind == "product" {
                    s(r, "kind") == "product"
                } else {
                    s(r, "kind") != "product"
                }
            })
            .cloned()
            .collect()
    }

    /// One folder's count: exactly the cards its right
    /// side shows （模块 = deleted versions + deleted
    /// modules; 全部 = every folder's sum).
    pub(super) fn folder_count(&self, folder: TrashFolder) -> usize {
        match folder {
            TrashFolder::All => {
                self.rows.len()
                    + self.module_rows.len()
                    + self.index_rows.len()
                    + self.item_rows.len()
            }
            TrashFolder::Module => self.rows.len() + self.module_rows.len(),
            TrashFolder::Index => self.index_rows.len(),
            TrashFolder::Showroom => self.item_rows_of_kind("showroom").len(),
            TrashFolder::Product => self.item_rows_of_kind("product").len(),
        }
    }

    /// Land on a sidebar folder. Selections in sections
    /// the folder does not show are dropped: the bottom
    /// bar / Delete key resolve every section's selection
    /// at once, and a hidden-but-armed selection would
    /// purge cards the user cannot see. What is selected
    /// is always what is on screen.
    pub(super) fn set_folder(&mut self, folder: TrashFolder) {
        self.folder = folder;
        if !folder.shows_versions() {
            self.clear_version_selection();
        }
        if !folder.shows_modules() {
            self.clear_module_selection();
        }
        if !folder.shows_indexes() {
            self.clear_index_selection();
        }
        // The overlay selection splits by kind: entering
        // 演示 keeps only its deck rows, 产品 only its
        // product rows, a folder showing neither drops it.
        let keep: Option<Vec<String>> = match folder {
            TrashFolder::All => None,
            TrashFolder::Showroom => Some(
                self.item_rows_of_kind("showroom")
                    .iter()
                    .map(|r| s(r, "id"))
                    .collect(),
            ),
            TrashFolder::Product => Some(
                self.item_rows_of_kind("product")
                    .iter()
                    .map(|r| s(r, "id"))
                    .collect(),
            ),
            TrashFolder::Module | TrashFolder::Index => Some(Vec::new()),
        };
        if let Some(keep) = keep {
            self.item_multi.retain(|id| keep.contains(id));
            if self
                .item_anchor
                .as_ref()
                .is_some_and(|id| !keep.contains(id))
            {
                self.item_anchor = None;
            }
        }
    }
}

impl App {
    pub(super) fn trash_nav_body(&mut self, ui: &mut egui::Ui) {
        // Sidebar: the 目录 header every folder-tree
        // sidebar carries (sr_folder_header's label; the
        // bin has no create/sync seat to hang beside it),
        // then the bin's folders (ruling 2026-12-21):
        // 全部 — the folder tree's root row, Settings
        // glyph and all (folders.rs folder_tree) — over
        // 模块 / 索引 / 演示 / 产品, each a real folder row
        // (Folder, FolderOpen while selected, the tree's
        // own caliber) with its count in the counted
        // filter rows' form ("{label} · {count}", the
        // showroom source rows). A click lands the folder
        // and the right side filters to it; the page is
        // local-first, so the sidebar renders with or
        // without a server connection.
        ui.label(
            egui::RichText::new("目录")
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        for folder in TrashFolder::ALL {
            let selected = self.trash.folder == folder;
            let icon = match folder {
                TrashFolder::All => ChromeIcon::Settings,
                _ if selected => ChromeIcon::FolderOpen,
                _ => ChromeIcon::Folder,
            };
            let text = format!(
                "{} · {}",
                folder.label(),
                self.trash.folder_count(folder)
            );
            if tree_row(ui, selected, 0.0, Some(icon), &text, 12.5).clicked()
                && !selected
            {
                self.trash.set_folder(folder);
            }
        }
    }

    /// Trash (prototype #trashView), rebuilt on the
    /// canonical model: trashed module versions, each row
    /// restorable or purgeable, and — since line XT-6 —
    /// a second section of whole trashed modules, restored
    /// and purged as units through the XT-1 routes; the
    /// deck/product overlay rows and the deleted indexes
    /// (ruling 2026-12-21) stand in their own sections,
    /// the sidebar folders filtering which sections show.
    /// The version data is the per-module trashed-versions read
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
            self.trash_index_confirm_ui(ui);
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
                // Deleted indexes (ruling 2026-12-21):
                // one read of the trashed-indexes list,
                // partial-failure caliber like the module
                // and item sections above.
                let mut index_failed = false;
                match self.call_work("GET", "/v1/module-indexes/trashed", None) {
                    Ok(r) => {
                        let indexes = r
                            .get("indexes")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default();
                        let mut irows: Vec<CanonTrashIndexRow> = indexes
                            .iter()
                            .map(|ix| CanonTrashIndexRow {
                                index_id: s(ix, "id"),
                                name: s(ix, "name"),
                                trashed_ms: i(ix, "trashed_ms"),
                            })
                            .filter(|r| !r.index_id.is_empty())
                            .collect();
                        irows.sort_by(|a, b| b.trashed_ms.cmp(&a.trashed_ms));
                        self.trash.index_card_rects.retain(|id, _| {
                            irows.iter().any(|r| &r.index_id == id)
                        });
                        self.trash
                            .index_multi
                            .retain(|id| irows.iter().any(|r| &r.index_id == id));
                        if self.trash.index_anchor.as_ref().is_some_and(|id| {
                            !irows.iter().any(|r| &r.index_id == id)
                        }) {
                            self.trash.index_anchor = None;
                        }
                        self.trash.index_rows = irows;
                    }
                    Err(_) => index_failed = true,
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
                if index_failed {
                    notes.push(tr("已删索引读取失败").to_string());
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
        // Esc clears the bin's selections (ruling
        // 2026-12-21 11:09: no batch bar, so no 取消选择
        // button either — Esc, the bottom bar's 清空选择
        // seat and clicking another card are the ways
        // out). A standing confirmation or overlay owns
        // Esc first; the bin is a first-level page, so
        // the back key never competes for the press.
        if self.overlays.is_empty()
            && self.trash.confirm.is_none()
            && self.trash.module_confirm.is_none()
            && self.trash.index_confirm.is_none()
            && self.trash.item_confirm.is_none()
            && !self.trash.empty_confirm
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.trash.clear_selection();
        }
        // Cover language snapshot (line 91-thumb).
        let pref = self.pref_lang();
        // The sidebar folder filters the sections below
        // (ruling 2026-12-21); the counts read the same
        // rows the sections render.
        let folder = self.trash.folder;
        let rows = self.trash.rows.clone();
        let module_rows = self.trash.module_rows.clone();
        let selected = self.trash.selected_ids();
        let module_selected = self.trash.module_selected_ids();
        let item_rows = self.trash.item_rows.clone();
        let showroom_rows = self.trash.item_rows_of_kind("showroom");
        let product_rows = self.trash.item_rows_of_kind("product");
        let item_selected = self.trash.item_selected_ids();
        let index_rows = self.trash.index_rows.clone();
        let index_selected = self.trash.index_selected_ids();
        let mut ask: Option<CanonTrashConfirm> = None;
        let mut mask: Option<CanonTrashModuleConfirm> = None;
        let mut xask: Option<CanonTrashIndexConfirm> = None;
        // Card clicks under the shared selection model:
        // (id, modifiers) per section, applied after the
        // render against the section's display order.
        let mut click: Option<(String, egui::Modifiers)> = None;
        let mut module_click: Option<(String, egui::Modifiers)> = None;
        let mut item_click: Option<(String, egui::Modifiers)> = None;
        let mut index_click: Option<(String, egui::Modifiers)> = None;
        // A context-menu restore/purge: (section, purge,
        // card id) — 0 versions, 1 modules, 2 deck/product
        // overlay rows, 3 indexes — resolved after the
        // render against the effective selection, the same
        // set the bottom bar and the Delete key resolve
        // (menu/bar/key, one source): a card outside the
        // selection is first selected alone, a card inside
        // acts on the set.
        let mut menu_act: Option<(u8, bool, String)> = None;
        let mut retry = false;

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
                // The header names the selected folder and
                // its count — the sidebar row's own numbers,
                // so the two sides always agree; each
                // section below carries its own title and
                // count as well.
                ui.label(section_title_text(folder.label()));
                ui.label(title_note_text(format!(
                    "{} {} {}",
                    tr("共"),
                    self.trash.folder_count(folder),
                    tr("项")
                )));
                // 刷新 and 清空回收站 live in the sidebar's
                // bottom action slot since rulings
                // 2026-12-21 11:11 / 11:12 (sidebar_actions);
                // the header is the folder title and count
                // alone. (The load-error card's 重试 below
                // keeps the retry seat in the body.)
            });
            ui.add_space(10.0);
            // No batch bar (ruling 2026-12-21 11:09): a
            // selection shows no 「已选 N 项 + 批量恢复 /
            // 批量彻底删除 / 取消选择」 row in any section —
            // batch restore/purge is the cards' right-click
            // menu alone, acting on the whole effective
            // selection (menu_act below; its labels name
            // the count when the set is many). Clearing a
            // selection is Esc (trash_list_ui's head), the
            // bottom bar's 清空选择 seat, or clicking
            // another card.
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
            if self.trash.folder_count(folder) == 0
                && self.trash.load_error.is_empty()
            {
                card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(folder.empty_text())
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
            // same confirmations (line WS), over the whole
            // effective selection when the card stands in
            // one — since ruling 2026-12-21 11:09 that menu
            // is the batch seat; there is no batch bar.
            // Gestures are the standard card's (line VT):
            // the signals are read in the component
            // (cards.rs std_card_signals) over the whole
            // card (line XF) — allocated before the card
            // off the previous frame's rect, so the read
            // spans the card body without sitting on top
            // of the card's own buttons in the hit test
            // (see TrashState::card_rects). A click selects
            // under the shared wall model (plain single,
            // Ctrl toggle, Shift range); a double click is
            // consumed with no landing — no drill face
            // stands behind a trashed version, and the
            // open-first chain keeps its second press from
            // toggling the check.
            // Each section renders only in its folder (and
            // in 全部), and only while it holds rows; a
            // hidden section iterates an empty slice.
            if folder.shows_versions() && !rows.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(section_title_text(tr("已删版本")));
                    ui.label(title_note_text(format!(
                        "{} {} {}",
                        tr("共"),
                        rows.len(),
                        tr("项")
                    )));
                });
                ui.add_space(10.0);
            }
            let version_rows: &[CanonTrashRow] = if folder.shows_versions() {
                &rows
            } else {
                &[]
            };
            let (columns, card_w) = showroom_columns_for_width(wall_w, 280.0);
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for chunk in version_rows.chunks(columns) {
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
                                cut: false,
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
                            // card-face buttons stay for the
                            // single row.
                            let (restore_label, purge_label) =
                                trash_menu_labels(&selected, &row.version_id);
                            match card_context_menu(
                                &signals.response,
                                180.0,
                                &[
                                    CardMenuNode::item(0, &restore_label),
                                    CardMenuNode::item(1, &purge_label),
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
            // multi) pair under the shared model and act
            // as units (S2/S7: the bin补选择+删除） — never
            // mixed into the version selection.
            if folder.shows_modules() && !module_rows.is_empty() {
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
                                    cut: false,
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
                                let (restore_label, purge_label) = trash_menu_labels(
                                    &module_selected,
                                    &row.module_id,
                                );
                                match card_context_menu(
                                    &signals.response,
                                    180.0,
                                    &[
                                        CardMenuNode::item(0, &restore_label),
                                        CardMenuNode::item(1, &purge_label),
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
            // The index bin's section (ruling 2026-12-21):
            // indexes deleted from the #20 face, on the
            // same standard card in the same wall layout —
            // the title names the index, an 索引 chip rides
            // the tag row (the overlay cards' kind-chip
            // caliber), the meta slot carries the deletion
            // time and the two standing actions (restore /
            // purge, each behind the standard confirmation,
            // trash_index_confirm_ui); the right-click menu
            // mirrors them over the effective selection.
            // Index rows select on their own (anchor, multi)
            // pair under the shared model — never mixed
            // into the other sections' selections.
            if folder.shows_indexes() && !index_rows.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(section_title_text(tr("已删索引")));
                    ui.label(title_note_text(format!(
                        "{} {} {}",
                        tr("共"),
                        index_rows.len(),
                        tr("项")
                    )));
                });
                ui.add_space(10.0);
                for chunk in index_rows.chunks(columns) {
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
                                .index_card_rects
                                .get(&row.index_id)
                                .map(|rect| {
                                    std_card_signals(
                                        ui,
                                        *rect,
                                        ui.id().with((
                                            "trash_index_card",
                                            row.index_id.as_str(),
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
                                    cover: "",
                                    cover_page: 0,
                                    cover_lang: None,
                                    cover_presentation: None,
                                    selected: index_selected
                                        .contains(&row.index_id),
                                    scope: None,
                                    variant: CardVariant::Normal,
                                    cut: false,
                                },
                                |_app, ui| {
                                    card_tag_row(
                                        ui,
                                        &CardTags::default(),
                                        |ui| {
                                            chip(
                                                ui,
                                                tr("索引"),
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
                                                fmt_time(row_c.trashed_ms)
                                            ))
                                            .size(10.5)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if q_primary_button(ui, tr("恢复")).clicked() {
                                                xask = Some(
                                                    CanonTrashIndexConfirm {
                                                        purge: false,
                                                        rows: vec![row_c.clone()],
                                                    },
                                                );
                                            }
                                            if btn_danger(ui, tr("彻底删除")).clicked() {
                                                xask = Some(
                                                    CanonTrashIndexConfirm {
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
                                .index_card_rects
                                .insert(row.index_id.clone(), resp.response.rect);
                            if let Some(signals) = &signals {
                                if signals.open && !signals.enter {
                                    // Consumed, no landing.
                                } else if signals.select || signals.enter {
                                    index_click = Some((
                                        row.index_id.clone(),
                                        ui.input(|i| i.modifiers),
                                    ));
                                }
                                let (restore_label, purge_label) = trash_menu_labels(
                                    &index_selected,
                                    &row.index_id,
                                );
                                match card_context_menu(
                                    &signals.response,
                                    180.0,
                                    &[
                                        CardMenuNode::item(0, &restore_label),
                                        CardMenuNode::item(1, &purge_label),
                                    ],
                                ) {
                                    Some(0) => {
                                        menu_act = Some((
                                            3,
                                            false,
                                            row.index_id.clone(),
                                        ));
                                    }
                                    Some(1) => {
                                        menu_act = Some((
                                            3,
                                            true,
                                            row.index_id.clone(),
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    });
                }
            }
            // The deck/product overlay rows split by kind
            // into the 演示 and 产品 folders' sections
            // (ruling 2026-12-21) over one wall body; their
            // selection stays one pair across both.
            for (section_rows, section_title, section_shown) in [
                (
                    &showroom_rows,
                    tr("已删演示"),
                    folder.shows_showroom_items(),
                ),
                (
                    &product_rows,
                    tr("已删产品"),
                    folder.shows_product_items(),
                ),
            ] {
                if section_shown && !section_rows.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(section_title_text(section_title));
                        ui.label(title_note_text(format!(
                            "{} {} {}",
                            tr("共"),
                            section_rows.len(),
                            tr("项")
                        )));
                    });
                    ui.add_space(10.0);
                    for chunk in section_rows.chunks(columns) {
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
                                        cut: false,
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
                                    let (restore_label, purge_label) =
                                        trash_menu_labels(&item_selected, &rid);
                                    match card_context_menu(
                                        &signals.response,
                                        180.0,
                                        &[
                                            CardMenuNode::item(0, &restore_label),
                                            CardMenuNode::item(1, &purge_label),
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
            }
            ui.add_space(14.0);
        });

        // Apply intents.
        if retry {
            self.trash.loaded = false;
        }
        if let Some(c) = ask {
            self.trash.confirm = Some(c);
        }
        if let Some(c) = mask {
            self.trash.module_confirm = Some(c);
        }
        if let Some(c) = xask {
            self.trash.index_confirm = Some(c);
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
            // Display order: the 演示 section's rows, then
            // the 产品 section's (Shift ranges read it).
            let order: Vec<String> = showroom_rows
                .iter()
                .chain(product_rows.iter())
                .map(|r| s(r, "id"))
                .collect();
            apply_wall_select(
                &mut self.trash.item_anchor,
                &mut self.trash.item_multi,
                &order,
                &iid,
                mods,
            );
        }
        if let Some((xid, mods)) = index_click {
            let order: Vec<String> =
                index_rows.iter().map(|r| r.index_id.clone()).collect();
            apply_wall_select(
                &mut self.trash.index_anchor,
                &mut self.trash.index_multi,
                &order,
                &xid,
                mods,
            );
        }
        if let Some((section, purge, id)) = menu_act {
            // Menu = bar = Delete key: resolve the
            // effective selection (selecting the card alone
            // first when it stands outside it) and arm the
            // same confirmation the resolver's execution
            // arms.
            if section == 3 {
                if !selection_contains(
                    &self.trash.index_anchor,
                    &self.trash.index_multi,
                    &id,
                ) {
                    self.trash.index_anchor = Some(id);
                    self.trash.index_multi.clear();
                }
                let ids = self.trash.index_selected_ids();
                let targets: Vec<CanonTrashIndexRow> = index_rows
                    .iter()
                    .filter(|r| ids.contains(&r.index_id))
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.trash.index_confirm =
                        Some(CanonTrashIndexConfirm { purge, rows: targets });
                }
            } else if section == 2 {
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
    }

    /// The restore / purge confirmation: the standard
    /// modal (line US's ConfirmSpec, user ruling
    /// 2026-12-06 21:43), naming the object — which
    /// module's which version — and, for purge, the
    /// consequence. A multi-row purge (the right-click
    /// menu over a selection) names the count instead
    /// (its rows are many modules' versions). The
    /// confirmed answer runs the
    /// standing execution faces in ops (trash_canon_restore
    /// / trash_canon_purge).
    pub(super) fn trash_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(confirm) = self.trash.confirm.take() else {
            return;
        };
        let row = confirm.rows[0].clone();
        let label = row.version_label();
        let option_id=egui::Id::new(("restore-locks",&row.version_id));
        let mut restore_locks=ui.data(|d|d.get_temp::<bool>(option_id)).unwrap_or(true);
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
            // Restore: one row names the version; the
            // right-click menu's multi-selection names the
            // count (the purge branch's caliber — the menu
            // is the batch seat since ruling 2026-12-21
            // 11:09, so its confirmation must not read as
            // a single row).
            let (title, body) = if many {
                (
                    tr("批量恢复").to_string(),
                    format!(
                        "{} {} {}",
                        tr("恢复选中的"),
                        confirm.rows.len(),
                        tr("项已删版本？恢复后，这些版本重新成为模块的活动版本。")
                    ),
                )
            } else {
                (
                    tr("恢复版本").to_string(),
                    format!(
                        "{}「{}」{} {}？{}",
                        tr("恢复模块"),
                        row.module_name,
                        tr("的版本"),
                        label,
                        tr("恢复后，该版本重新成为模块的活动版本。")
                    ),
                )
            };
            let available=self.local.as_ref().is_some_and(|local|{
                let store=local.store.lock().unwrap();
                confirm.rows.iter().any(|row|store.version_lock_count(&row.version_id).unwrap_or(0)>0)
            });
            let result=crate::modal_kit::confirm_with_option(
                ui.ctx(),
                egui::Id::new("canon_trash_confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, tr("恢复")),
                available.then_some((&mut restore_locks,tr("同时恢复未手动调整的原有锁定关系"))),
            );
            ui.data_mut(|d|if matches!(result,crate::modal_kit::ConfirmOutcome::Pending){
                d.insert_temp(option_id,restore_locks);
            }else{d.remove::<bool>(option_id);});
            result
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
                        if !self.trash_canon_restore(row,restore_locks) {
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
            let mut body = body;
            match self.reference_snapshot() {
                Ok(refs) => {
                    let mut referenced = false;
                    for (label, map) in [(tr("仍有引用的索引：{names}"), &refs.indexes),
                                         (tr("仍有引用的演示：{names}"), &refs.shows)] {
                        let names = map.values()
                            .filter(|(_, ids)| confirm.rows.iter().any(|r| ids.contains(&r.module_id)))
                            .map(|(name, _)| name.as_str()).collect::<Vec<_>>();
                        if !names.is_empty() {
                            referenced = true;
                            body.push('\n');
                            body.push_str(&craft_i18n::fmt(
                                label, &[("names", &names.join("、"))]));
                        }
                    }
                    if referenced {
                        body.push('\n');
                        body.push_str(tr("引用位置将保留模块名称，之后只能替换或移除。"));
                    }
                }
                Err(e) => {
                    self.say(craft_i18n::fmt(
                        tr("无法读取引用，已取消彻底删除：{e}"), &[("e", &e)]));
                    return;
                }
            }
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

    /// The index restore / purge confirmation (ruling
    /// 2026-12-21): the same standard modal as the module
    /// prompt, naming the index. Purge states the whole
    /// loss plainly — entries, submission history and
    /// pins go with it, irreversibly (the old hard-delete
    /// copy, now true only here in the bin); restore
    /// returns the index to the index list. The confirmed
    /// answer runs the trashed-index routes through the
    /// ops faces (trash_canon_index_restore / _purge).
    pub(super) fn trash_index_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(confirm) = self.trash.index_confirm.take() else {
            return;
        };
        let row = confirm.rows[0].clone();
        let many = confirm.rows.len() > 1;
        let outcome = if confirm.purge {
            let title = tr("彻底删除索引").to_string();
            let body = if many {
                format!(
                    "{} {} {}",
                    tr("选中的"),
                    confirm.rows.len(),
                    tr("个已删索引及其全部条目、提交历史与钉板将被永久删除，不可恢复。")
                )
            } else {
                format!(
                    "{}「{}」{}",
                    tr("索引"),
                    row.name,
                    tr("及其全部条目、提交历史与钉板将被永久删除，不可恢复。")
                )
            };
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_index_confirm"),
                crate::modal_kit::ConfirmSpec::danger(&title, &body, tr("彻底删除")),
            )
        } else {
            let title = tr("恢复索引").to_string();
            let body = if many {
                format!(
                    "{} {} {}",
                    tr("恢复选中的"),
                    confirm.rows.len(),
                    tr("个已删索引？恢复后，这些索引重新出现在索引列表中。")
                )
            } else {
                format!(
                    "{}「{}」？{}",
                    tr("恢复索引"),
                    row.name,
                    tr("恢复后，该索引重新出现在索引列表中。")
                )
            };
            crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canon_trash_index_confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, tr("恢复")),
            )
        };
        match outcome {
            crate::modal_kit::ConfirmOutcome::Pending => {
                self.trash.index_confirm = Some(confirm);
            }
            crate::modal_kit::ConfirmOutcome::Confirmed => {
                let n = confirm.rows.len();
                let mut failed = Vec::new();
                for row in &confirm.rows {
                    if confirm.purge {
                        if !self.trash_canon_index_purge(row) { failed.push(self.msg.clone()); }
                    } else if !self.trash_canon_index_restore(row) {
                        failed.push(self.msg.clone());
                    }
                }
                if !failed.is_empty() {
                    self.msg = format!(
                        "{} {} 个索引，失败 {} 个：{}",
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
                        tr("个索引")
                    );
                    self.trash.clear_index_selection();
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
        let shortcut_count: usize = if purge {
            self.local
                .as_ref()
                .map(|local| {
                    let store = local.store.lock().unwrap();
                    rows.iter()
                        .filter(|row| s(row, "kind") == "showroom")
                        .map(|row| {
                            store
                                .release_shortcut_count(
                                    &s(row, "object_id"),
                                    None,
                                )
                                .unwrap_or(0)
                        })
                        .sum()
                })
                .unwrap_or(0)
        } else {
            0
        };
        let (title, mut body) = if purge {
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
        if shortcut_count > 0 {
            body.push_str(&craft_i18n::fmt(
                tr("其中 {count} 个演示快捷方式将一并删除。"),
                &[("count", &shortcut_count.to_string())],
            ));
        }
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
    /// every section's count and the irreversibility
    /// plainly. The confirmed answer runs every row the
    /// bin then holds through the standing per-item
    /// purge faces (trash_canon_purge /
    /// trash_canon_module_purge / trash_canon_index_purge
    /// and the overlay rows' purge route) — a composition
    /// of the existing capabilities, no new deletion
    /// semantics
    /// — and, like every purge, it writes no undo
    /// history (the purge caliber, line YS: a purge is
    /// irreversible by design). Each purge marks the bin
    /// stale, so the page reloads onto the empty state.
    fn trash_snapshot(&self) -> Vec<(String, i64)> {
        let mut keys: Vec<_> = self.trash.rows.iter()
            .map(|r| (format!("version:{}", r.version_id), r.trashed_ms))
            .chain(self.trash.module_rows.iter().map(|r| (format!("module:{}", r.module_id), r.trashed_ms)))
            .chain(self.trash.index_rows.iter().map(|r| (format!("index:{}", r.index_id), r.trashed_ms)))
            .chain(self.trash.item_rows.iter().map(|r| {
                let deleted = i(r, "deleted_ms");
                (format!("item:{}", s(r, "id")), if deleted != 0 { deleted } else { i(r, "trashed_ms") })
            }))
            .collect();
        keys.sort_unstable();
        keys
    }

    /// Arm the empty-the-bin confirmation (the sidebar
    /// action slot's 清空回收站 button, ruling
    /// 2026-12-21 11:11 — it moved there from the list
    /// header, in the 新建索引 slot's form with the
    /// danger fill): an incomplete load refuses up front
    /// (the confirm re-checks both guards at answer
    /// time), and the snapshot pins exactly the rows the
    /// confirmation will name.
    pub(super) fn trash_ask_empty(&mut self) {
        if !self.trash.load_error.is_empty() || !self.trash.load_note.is_empty() {
            self.msg = "回收站加载不完整，请刷新后再清空".into();
        } else {
            self.trash.empty_snapshot = self.trash_snapshot();
            self.trash.empty_confirm = true;
        }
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
        // Every kind the bin holds, counted as the
        // folders count them (ruling 2026-12-21): the
        // confirmation names all four folders' contents,
        // whatever folder stands selected.
        let nv = self.trash.rows.len();
        let nm = self.trash.module_rows.len();
        let nx = self.trash.index_rows.len();
        let ns = self.trash.folder_count(TrashFolder::Showroom);
        let np = self.trash.folder_count(TrashFolder::Product);
        let mut parts: Vec<String> = Vec::new();
        if nv > 0 {
            parts.push(format!("{} {} {}", tr("已删版本"), nv, tr("项")));
        }
        if nm > 0 {
            parts.push(format!("{} {} {}", tr("已删模块"), nm, tr("项")));
        }
        if nx > 0 {
            parts.push(format!("{} {} {}", tr("已删索引"), nx, tr("项")));
        }
        if ns > 0 {
            parts.push(format!("{} {} {}", tr("已删演示"), ns, tr("项")));
        }
        if np > 0 {
            parts.push(format!("{} {} {}", tr("已删产品"), np, tr("项")));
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
                let index_rows = self.trash.index_rows.clone();
                let item_rows = self.trash.item_rows.clone();
                let total = rows.len()
                    + module_rows.len()
                    + index_rows.len()
                    + item_rows.len();
                let mut failures = Vec::new();
                for row in &rows {
                    if !self.trash_canon_purge(row) { failures.push(self.msg.clone()); }
                }
                for row in &module_rows {
                    if !self.trash_canon_module_purge(row) { failures.push(self.msg.clone()); }
                }
                for row in &index_rows {
                    if !self.trash_canon_index_purge(row) { failures.push(self.msg.clone()); }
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
