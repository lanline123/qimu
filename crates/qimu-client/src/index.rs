//! 索引域（#7/#7c）：索引状态、总览/详情、条目编排、选页与插入排序。

use super::*;


pub(super) struct IndexState {
    /// 概览按文件夹筛选（页级：概览帧与导航树共用）。
    pub(super) overview_folder: Option<String>,
    pub(super) overview_controls: IndexOverviewControls,
    pub(super) stack: NavStack<IndexFrame>,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            overview_folder: None,
            overview_controls: IndexOverviewControls::default(),
            stack: NavStack::new(IndexFrame::Overview(OverviewState::default())),
        }
    }
}

/// One frame of the index page's drill stack (design §3).
pub(super) enum IndexFrame {
    Overview(OverviewState),
    Detail(IndexDetailState),
}

pub(super) enum IndexDetailAction {
    Reload,
    ChangeBranch(String),
    FocusCommit {
        branch: String,
        id: String,
    },
    OpenGraphTarget {
        index: String,
        branch: String,
        commit: Option<String>,
    },
    OpenUnit(String, usize),
    Export(&'static str),
    Commit(Vec<Value>, &'static str),
    Insert(usize),
    /// 粘贴到此位 (paste plan §2.3): the insert strip's
    /// two-way choice resolved to the clipboard — paste the
    /// clipboard's pages as entries at this position.
    PasteAt(usize),
    /// 插入 PPT 文件到此位 (B line, user ruling 2026-12-02):
    /// the insert strip's choice resolved to a whole .pptx
    /// file — pick one and insert its pages as entries at
    /// this position, through the whole-PPT insertion the
    /// CF_HDROP paste route also lands through.
    InsertPptxAt(usize),
    /// Arm (Some) or cancel (None) the insert strip's two-way
    /// choice at a position (paste plan §2.3).
    ArmInsertChoice(Option<usize>),
    /// Activate an insertion seam without entering page-pick
    /// mode: clicking the strip body pins the paste landing;
    /// the circular + remains the explicit page-library picker.
    ActivateSeam(usize),
    /// 重选页面 (prototype #idxRePickBtn, restored as a real
    /// feature by user ruling 2026-11-27): re-pick the pages of
    /// the one selected entry through the insert pick channel
    /// with replace semantics.
    RePick(usize),
    SwitchVersion(usize, String, String, bool),
    /// Open the historical snapshot wall for one commit
    /// (snapshot design §2.1): the payload is fetched when
    /// the action dispatches.
    OpenSnapshot {
        commit_id: String,
        label: String,
    },
    CloseSnapshot,
    /// Export the open snapshot's deck as of its commit.
    ExportSnapshot,
    /// Export a specific commit snapshot (from #20.1.3 version cards).
    ExportCommitSnapshot {
        commit_id: String,
        label: String,
    },
    /// Open the two-commit compare face (snapshot design
    /// §2.2); both payloads are fetched at dispatch.
    OpenCompare {
        a: String,
        b: String,
    },
    CloseCompare,
}

/// The input key of the overview partition cache: the two
/// table generations (every landing that replaces the
/// folders / indexes tables bumps its generation — see
/// App::folders_gen), the overview controls, the history
/// toggles, the sidebar folder filter and the reader's own
/// name (the private sink is maintainer-shaped). While a
/// cached partition's key equals the freshly built one, the
/// partition is reused verbatim: the display order's inputs
/// are exactly these, so a key hit is a proof nothing the
/// partition reads has moved.
#[derive(Clone, PartialEq)]
pub(super) struct OverviewPartitionKey {
    indexes_gen: u64,
    folders_gen: u64,
    controls: IndexOverviewControls,
    hist_open: std::collections::HashSet<String>,
    filter: Option<String>,
    my_name: String,
}

/// The overview's display partition, computed once per key:
/// the folder sections and the unpublished sink (the
/// partition's own output), the display order the Shift
/// ranges and the deck bar read, and the folders table's
/// main-index pairs for the card tag row. Before this cache
/// existed, index_overview recomputed all of it on every
/// frame — a full clone of the index table, a repartition,
/// a per-item folder-path resolution and a per-group sort —
/// and a drag in progress paid that on every dragged frame
/// even though its inputs cannot change mid-gesture.
pub(super) struct OverviewPartitionCache {
    key: OverviewPartitionKey,
    sections: Vec<index_controls::IndexFolderSection>,
    unpub: Vec<Value>,
    order: Vec<String>,
    main_pairs: std::collections::HashSet<(String, String)>,
}

/// 概览帧状态：卡片墙的选择（与页面墙同一套共用选择模型，
/// 用户 2026-11-30 裁定全站卡片墙统一）与每组展开的历史开关。
#[derive(Default)]
pub(super) struct OverviewState {
    /// The range anchor / single selection, as before.
    pub(super) selected: Option<String>,
    /// Ctrl/⌘-click multi-selection, in click order. The
    /// effective set is `multi` when non-empty, else the
    /// anchor as a one-index set (see `targets`).
    pub(super) multi: Vec<String>,
    /// Full card rects and section header rows of the
    /// current frame's grid render, rebuilt by every
    /// index_overview render: the blank-click hit test
    /// reads them — a press on any of these is content,
    /// never background (the content wall's wall_blank_hit
    /// shape).
    pub(super) card_rects: Vec<egui::Rect>,
    /// Card geometry for the drag machine, in display order:
    /// (index id, home folder — None for the folder-less
    /// root group, rect). Rebuilt alongside card_rects by
    /// every index_overview render; the overview drag's seam
    /// resolution reads it after the scroll area, the content
    /// wall's shape. card_rects itself keeps its blank-click
    /// role — it also holds section header rows, which are
    /// content for the hit test but are not cards and must
    /// never enter the seam geometry.
    pub(super) drag_rects: Vec<(String, Option<String>, egui::Rect)>,
    /// Folder-section regions of the current frame: (home
    /// folder, region from the section header's top to its
    /// grid's end) — the shared seam target's block fallback
    /// reads them, as on the content wall. The unpublished
    /// sink contributes no block: it is not a folder group.
    pub(super) block_rects: Vec<(Option<String>, egui::Rect)>,
    /// The overview card drag's in-progress long press (the
    /// content wall's CardPress pattern, on the shared
    /// LongPressGate) — ONE press for both drags this wall
    /// owns (user ruling 2026-12-02): created after the
    /// render from the frame's drag_rects, armed by the gate
    /// housekeeping at index_overview's top, and resolved by
    /// target — the wall's own reseat resolve after the
    /// render, or the sidebar's index tree for the
    /// move-to-folder filing.
    pub(super) press: Option<IndexPress>,
    pub(super) graphs: Option<Result<IndexGraphs, String>>,
    pub(super) hist_open: std::collections::HashSet<String>,
    /// The display partition under its input key (see
    /// OverviewPartitionCache): filled by index_overview,
    /// read opportunistically by index_overview_display_order
    /// (the overview's fill is the single writer).
    pub(super) partition_cache: Option<OverviewPartitionCache>,
    /// Measured card-row heights for the overview's row
    /// virtualization, keyed by the card height's bit
    /// pattern (the outer and the sink grids calibrate
    /// separately through their own heights): a row of
    /// unmeasured height builds for real — the content
    /// wall's measured-first discipline — and a measured
    /// row outside the visible band is replaced by an
    /// equal-height spacer, so positions, the total height
    /// and the scrollbar are unchanged.
    pub(super) row_h_cal: std::collections::HashMap<u32, f32>,
    /// The pixels-per-point `row_h_cal` was measured at; a
    /// zoom change rescales every font metric and invalidates
    /// the measurements (the content wall's flow_metrics_ppp
    /// discipline, verbatim).
    pub(super) row_h_ppp: f32,
}

impl OverviewState {
    /// The effective selection the deck bar acts on: the
    /// multi set when non-empty, else the anchor as a
    /// one-element set.
    pub(super) fn targets(&self) -> Vec<String> {
        if !self.multi.is_empty() {
            self.multi.clone()
        } else if let Some(id) = &self.selected {
            vec![id.clone()]
        } else {
            Vec::new()
        }
    }

    /// One card click under the shared selection model.
    pub(super) fn select_click(&mut self, order: &[String], id: &str, mods: egui::Modifiers) {
        apply_wall_select(&mut self.selected, &mut self.multi, order, id, mods);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IndexDetailView {
    Wall,
    Commits,
    Versions,
    Exports,
    Lineage,
}

/// Which backbar field the in-place editor is open on
/// (name / note double-click editing, user ruling
/// 2026-11-27 — the folder flow's treatment, applied to the
/// index header).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IdxEditKind {
    Name,
    Note,
}

/// 索引详情帧状态：一个打开的索引的全部工作状态，随帧销毁。
pub(super) struct IndexDetailState {
    pub(super) index_id: String,
    pub(super) detail: Value,
    pub(super) branch: String,
    pub(super) commits: Option<Value>,
    pub(super) exports: Option<Value>,
    pub(super) lineage: Option<Result<IndexGraph, String>>,
    /// Every index's graph, loaded lazily by the lineage
    /// face (20.1.5) for its ancestor chain and its
    /// derived-index （派生出） section; the face's own
    /// graph stays in `lineage` above.
    pub(super) lineage_all: Option<Result<IndexGraphs, String>>,
    /// The historical snapshot face (snapshot design §2.1):
    /// while open it replaces the tabbed faces wholesale.
    pub(super) snapshot: Option<SnapshotView>,
    /// The two-commit compare face (snapshot design §2.2);
    /// takes precedence over the snapshot face while open.
    pub(super) compare: Option<CompareView>,
    /// The commit armed as the compare start in the commit
    /// graph / lineage faces; a compare pick on a different
    /// commit opens the compare face with the pair.
    pub(super) compare_pick: Option<String>,
    pub(super) more_action: Option<IndexMoreAction>,
    pub(super) view: IndexDetailView,
    pub(super) selected_commit: Option<String>,
    /// Selected tag card in #20.1.3 历史版本 (keyed by tag id or commit:name).
    pub(super) selected_tag: Option<String>,
    /// When true and multiple branches carry tags, #20.1.3 filters to `branch`.
    pub(super) versions_branch_only: bool,
    /// Lazily fetched snapshot payloads per `commit_id` for #20.1.3 cards & reuse.
    pub(super) tag_snapshots: std::collections::HashMap<String, Result<Value, String>>,
    /// Commit-graph face (#20.1.2): the all-branch merged
    /// commit list, lazily loaded by the face itself as
    /// `{ "commits": [...], "heads": { branch: commit_id } }`
    /// (the per-branch `commits` field above stays the
    /// current branch's own walk). None until the face first
    /// renders; reset with the other related loads.
    pub(super) commit_graph: Option<Result<Value, String>>,
    /// Entry-wall remove confirmation (prototype .del-pop
    /// inrow, drill re-audit N2): the entry position whose
    /// inline 删除 confirmation is armed. The card's × only
    /// arms it; the removal commits from the pop's 确认删除.
    pub(super) confirm_remove_entry: Option<usize>,
    /// Insert-strip choice (paste plan §2.3): the strip
    /// position whose click found in-app clipboard pages
    /// waiting — the strip renders its two-way choice
    /// （从页面库选 / 粘贴剪贴板页到此位） in place until the
    /// user picks one or cancels. Any entry commit clears it
    /// (positions may have shifted under it).
    pub(super) insert_choice: Option<usize>,
    /// Pinned insertion seam (B line, user ruling 2026-12-02 —
    /// the #30 wall's pinned seam carried to the entry wall):
    /// an entry position (0..=entry_count) whose insert strip
    /// stays lit and which position-less insertions (paste,
    /// whole-PPT file insertion) land at. A strip click pins
    /// its own position as it arms/opens (the dispatch arms
    /// set it); Esc retires it (the app-level back key stands
    /// down for it — esc_interaction_active), a blank click
    /// retires it with the selection, an arming entry drag
    /// stands it down, and any entry commit retires it
    /// (positions may have shifted under it — the
    /// insert_choice rule, same place).
    pub(super) pinned_seam: Option<usize>,
    /// Entry-wall selection (user ruling 2026-11-27): the SAME
    /// model as the content wall — `entry_anchor` is the range
    /// anchor every plain/Ctrl click moves, `entry_sel` is the
    /// Ctrl-click multi set in click order, a plain click
    /// clears the set, a Shift+click replaces it with the
    /// anchor-to-target range, and a blank click clears both.
    /// The deck bar's count / delete / cut / copy act on the
    /// effective set (the multi set when non-empty, else the
    /// anchor as a one-entry set), and 重选页面 enables on an
    /// effective set of exactly one.
    pub(super) entry_anchor: Option<usize>,
    pub(super) entry_sel: Vec<usize>,
    /// Long-press drag state for entry reorder (client-wide
    /// card drag convention: 400 ms hold arms, insertion seam,
    /// Esc cancels). `entry_press` is the un-armed candidate;
    /// `entry_drag` the armed moving set (sorted positions);
    /// `entry_drop` the insertion index in original indexing;
    /// `entry_suppress_click` keeps the release that ends a
    /// drag from also landing as a click selection.
    pub(super) entry_press: Option<EntryPress>,
    pub(super) entry_drag: Option<Vec<usize>>,
    pub(super) entry_drop: usize,
    pub(super) entry_suppress_click: bool,
    /// Backbar in-place edit (name / note), mirroring the
    /// folder flow's flow_edit: double-click opens, Enter /
    /// focus loss commits, Esc cancels.
    pub(super) idx_edit: Option<(IdxEditKind, String)>,
    pub(super) idx_edit_focus: bool,
    /// rendition_id -> versions, semver desc（打开时预取）。
    pub(super) unit_versions: std::collections::HashMap<String, Vec<Value>>,
    /// rendition_id -> the rendition's birth language, taken
    /// from the same prefetch payload: the fallback the
    /// #20.1.1 candidate narrowing (user ruling 2026-12-03)
    /// compares by while a version's own language stamp is
    /// empty.
    pub(super) unit_rendition_lang: std::collections::HashMap<String, String>,
    pub(super) merge_dialog: Option<index_merge::MergeDialogState>,
    pub(super) include_notes: bool,
    /// Set by in-frame close actions; the dispatcher pops.
    pub(super) closed: bool,
}

impl IndexDetailState {
    pub(super) fn new(index_id: &str, branch: String) -> Self {
        Self {
            index_id: index_id.to_string(),
            detail: json!({}),
            branch,
            commits: None,
            exports: None,
            lineage: None,
            lineage_all: None,
            snapshot: None,
            compare: None,
            compare_pick: None,
            more_action: None,
            view: IndexDetailView::Wall,
            selected_commit: None,
            selected_tag: None,
            versions_branch_only: false,
            tag_snapshots: Default::default(),
            commit_graph: None,
            confirm_remove_entry: None,
            insert_choice: None,
            pinned_seam: None,
            entry_anchor: None,
            entry_sel: Vec::new(),
            entry_press: None,
            entry_drag: None,
            entry_drop: 0,
            entry_suppress_click: false,
            idx_edit: None,
            idx_edit_focus: false,
            unit_versions: Default::default(),
            unit_rendition_lang: Default::default(),
            merge_dialog: None,
            include_notes: true,
            closed: false,
        }
    }

    /// Number of entries the loaded detail currently resolves.
    pub(super) fn entry_count(&self) -> usize {
        self.detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    }

    /// The effective entry selection the deck bar acts on, in
    /// wall (ascending) order: the Ctrl-click multi set when
    /// non-empty, else the anchor as a one-entry set — the
    /// content wall's exact target rule. Stale positions (past
    /// a reload that shrank the wall) are dropped.
    pub(super) fn entry_targets(&self) -> Vec<usize> {
        let n = self.entry_count();
        let mut out: Vec<usize> = if !self.entry_sel.is_empty() {
            self.entry_sel.clone()
        } else if let Some(a) = self.entry_anchor {
            vec![a]
        } else {
            Vec::new()
        };
        out.retain(|p| *p < n);
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether the card at `pos` renders in the selected state:
    /// the effective-set rule — the multi set decides when it
    /// holds anything, else the anchor alone (a Ctrl-toggled-off
    /// anchor must not keep its ring while out of the set).
    pub(super) fn entry_is_selected(&self, pos: usize) -> bool {
        if self.entry_sel.is_empty() {
            self.entry_anchor == Some(pos)
        } else {
            self.entry_sel.contains(&pos)
        }
    }
}

/// Temporary index-initiated modes hosted on the content page (§3.10):
/// picking an entry's pages, or inserting a new entry, both start from
/// the index detail and return there — confirm writes one index commit,
/// cancel writes nothing. The Bind variant is the #105-initiated
/// sibling (user口径 2026-12-01 19:06): a language module's 绑定
/// button jumps here to pick the counterpart pages on the page wall;
/// confirm binds them and returns to the stashed light, cancel
/// returns without binding. The CreateIndex variant is the
/// #20-initiated sibling (user ruling 2026-12-02): the 新建索引
/// button jumps here to pick whole blocks on the page wall; confirm
/// opens the one-step name dialog and creates the index directly —
/// the #20.2 create page is abolished, there is no form page.
#[derive(Clone)]
pub(super) enum PickState {
    Pages {
        index_name: String,
        entry_pos: usize,
        unit_id: String,
        unit_name: String,
        version_id: String,
        sel: Vec<bool>,
    },
    Insert {
        index_name: String,
        at: usize,
        selected: Vec<InsertPick>,
        /// 重选页面 replace mode (user ruling 2026-11-27):
        /// Some(pos) = the confirm REPLACES the entry at pos
        /// instead of inserting beside it; None = plain insert.
        replace: Option<usize>,
        /// Per-block version choices from the version-dive
        /// (double-click a wall card into its #31 and confirm
        /// a version there — user ruling 2026-12-02), shared
        /// with the CreateIndex variant: a choice overrides
        /// the block's default latest resolution when the
        /// entries are written, and lives and dies with the
        /// block's selection (the feeds prune it).
        versions: Vec<PickVersion>,
    },
    Bind {
        /// The #105 light the button was clicked in, stashed
        /// whole: settle restores it verbatim (bindings
        /// refreshed), so the return lands on the same page of
        /// the same light whatever host rendered it.
        light: LightState,
        /// The page the light was opened over — the return
        /// address (the pick itself lives on Page::Content).
        home_page: Page,
        /// The clicked module's language: code + display name.
        /// Entry context only (the #31 entry lands the frame
        /// on this language's line): the unified session
        /// (user ruling 2026-12-03) selects pages of EVERY
        /// language and routes each at confirm — same
        /// language as the anchor page groups with it,
        /// a different language binds into its own module.
        lang: String,
        lang_name: String,
        /// The shared wall selection model (select.rs), keyed
        /// by page entity id — the drawer's keying, reused.
        /// Feeds the #31 thumbnails face's page picks.
        anchor: Option<String>,
        selected: Vec<String>,
        /// Whole blocks taken on the #30 wall (user ruling
        /// 2026-12-03: the wall pick is block-grained — a
        /// single-version block's card click takes the whole
        /// block; its pages expand and route per language at
        /// confirm). Unit ids, click order.
        blocks: Vec<String>,
        /// The subject unit's binding rows at pick start: the
        /// 已绑 / 已被其他页占用 tests read them.
        bindings: Vec<Value>,
        /// Page stock of every block whose detail the session
        /// has opened (the anchor block at the #31 entry,
        /// each block dived into from the wall): the confirm
        /// resolves the page picks against it, and the
        /// thumbnails face reads its states from it.
        stock: Vec<DrawerPageRef>,
        /// Settle bookkeeping (user ruling 2026-12-03): the
        /// content stack is truncated back to this many
        /// frames when the session settles — the frames the
        /// session pushed (its #31 entry frame, wall dives)
        /// go away, the frames it found stand.
        restore_len: usize,
        /// Whether the #31 entry pushed its own detail frame
        /// (false when it reused the frame the light was
        /// floating over, and for the wall entry, which owns
        /// no frame): a detail-frame Esc cancels the session
        /// on the entry frame and steps back one level on a
        /// frame dived deeper — the threshold is restore_len
        /// plus this frame when it stands.
        entry_pushed: bool,
        /// A host unit frame the wall entry popped to reach
        /// the wall (the light was floating over that
        /// block's #31): settle reopens it (through the
        /// content state's deferred restore) so the restored
        /// light has its unit host again. Only set when the
        /// light's home is the content page itself.
        restore_unit: Option<String>,
    },
    CreateIndex {
        /// Home folder captured when 新建索引 was clicked on
        /// #20: Some(id) when a real folder was selected in
        /// the index sidebar (the context the user was
        /// standing in — it IS the choice, there is no folder
        /// field any more); None = the default home, 未分类
        /// (the create call sends folder_id None and the
        /// index lands folder-less).
        folder: Option<String>,
        /// The shared wall selection model (select.rs), keyed
        /// by unit id — the Bind variant's keying, reused.
        anchor: Option<String>,
        selected: Vec<String>,
        /// Per-block version choices from the version-dive
        /// (double-click a wall card into its #31 and confirm
        /// a version there — user ruling 2026-12-02), shared
        /// with the Insert variant: a choice overrides the
        /// block's default latest resolution when the entries
        /// are written, and lives and dies with the block's
        /// selection (the feeds prune it).
        versions: Vec<PickVersion>,
    },
}

/// The create flow's confirm-step dialog state (user ruling
/// 2026-12-02): by the time it opens, the picks are resolved
/// (unit + rendition, the Insert pick's resolution) and the
/// folder is fixed by the #20 entry context — the dialog
/// collects only what a form must still ask: the name, plus
/// the group and scope the abolished #20.2 form carried
/// (same defaults: first group, `company`).
#[derive(Clone)]
pub(super) struct CreateIndexDialog {
    pub(super) name: String,
    pub(super) group: String,
    /// Index visibility scope API value (`company` | `parent_org` |
    /// `dept_sub` | `dept` | `private`), aligned with prototype/spec §5.6.
    pub(super) scope: String,
    pub(super) folder: Option<String>,
    pub(super) picks: Vec<InsertPick>,
    /// The picked blocks' version choices (the dive's
    /// records, filtered to the picks): the submit writes
    /// their entries locked / on their line.
    pub(super) versions: Vec<PickVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InsertPick {
    pub(super) unit_id: String,
    pub(super) rendition_id: String,
    pub(super) version_id: String,
    /// The resolved version's semver (the rendition's
    /// latest at derivation time) — the `locked_semver`
    /// a pinned entry built from this pick carries.
    pub(super) semver: String,
}

/// One block's version choice from the version-dive shared
/// by the Insert and CreateIndex picks (user ruling
/// 2026-12-02): the rendition line and the version the user
/// confirmed in the block's #31. `locked` mirrors
/// switch_entry_version's entry semantics — a historical
/// version locks the entry to it; the line's latest keeps
/// the entry on follow-latest for that line (the line
/// itself is still the choice: it replaces the default
/// resolution's line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PickVersion {
    pub(super) unit_id: String,
    pub(super) rendition_id: String,
    pub(super) version_id: String,
    pub(super) semver: String,
    pub(super) locked: bool,
}

/// Language-code normalization for the #20.1.1 narrowing:
/// the core `lang_code_of` table, mirrored — stored version
/// stamps are codes, but stock rendition languages may
/// still be display names.
fn lang_code_client(raw: &str) -> String {
    match raw.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        other => other.to_string(),
    }
}

/// A version payload's effective language under the core
/// caliber (`binding_lang_of`): its own stamp, the
/// rendition's birth language while the stamp is empty,
/// Chinese when nothing is set anywhere. A non-object
/// payload (an entry that resolves to nothing) reads as
/// the birth language itself.
fn version_line_lang(v: &Value, rendition_birth_lang: &str) -> String {
    let stamp = s(v, "lang");
    let raw = if stamp.is_empty() {
        rendition_birth_lang
    } else {
        &stamp
    };
    let code = lang_code_client(raw);
    if code.is_empty() {
        "zh".to_string()
    } else {
        code
    }
}

/// #20.1.1 history candidates narrowed to the entry's own
/// language line (user ruling 2026-12-03): the quick strip
/// and the all-versions window offer only versions speaking
/// the entry's line language. The anchor is the entry's own
/// language stamp when it carries one (entries are stamped
/// at creation with the language of the version they were
/// created against); an unstamped entry — everything
/// written before the stamp existed — anchors on the
/// language of the version it currently resolves to, and
/// an entry that resolves to nothing falls back to its
/// rendition's birth line. This is the core follow-latest
/// resolution's anchor caliber, so the strip's first
/// candidate is the version follow-latest lands on.
pub(super) fn narrow_versions_to_line(
    versions: &[Value],
    resolved: &Value,
    rendition_birth_lang: &str,
    entry_lang: &str,
) -> Vec<Value> {
    let stamped = lang_code_client(entry_lang);
    let anchor = if stamped.is_empty() {
        version_line_lang(resolved, rendition_birth_lang)
    } else {
        stamped
    };
    versions
        .iter()
        .filter(|v| version_line_lang(v, rendition_birth_lang) == anchor)
        .cloned()
        .collect()
}

/// The entry JSON for one picked block, written by both
/// confirms (create-index submit, insert confirm): the
/// block's version choice when one exists — its rendition
/// line, locked to the version when historical, on
/// follow-latest for that line when the choice is the
/// line's latest — else the plain default resolution. The
/// shapes are switch_entry_version's, verbatim.
pub(super) fn pick_entry_json(pick: &InsertPick, ver: Option<&PickVersion>) -> Value {
    match ver {
        Some(v) if v.locked => json!({
            "unit_id": pick.unit_id,
            "rendition_id": v.rendition_id,
            "policy": { "locked": { "version_id": v.version_id } },
            "locked_semver": v.semver,
            "excerpt_slots": Value::Null,
        }),
        Some(v) => json!({
            "unit_id": pick.unit_id,
            "rendition_id": v.rendition_id,
            "policy": "follow_latest",
            "locked_semver": Value::Null,
            "excerpt_slots": Value::Null,
        }),
        None => json!({
            "unit_id": pick.unit_id,
            "rendition_id": pick.rendition_id,
            "policy": "follow_latest",
            "locked_semver": Value::Null,
            "excerpt_slots": Value::Null,
        }),
    }
}

#[derive(Clone)]
pub(super) struct InsertOrderCard {
    pub(super) id: u64,
    pub(super) pick: InsertPick,
}

#[derive(Clone)]
pub(super) struct InsertOrderPress {
    pub(super) id: u64,
    pub(super) pos: usize,
    pub(super) title: String,
    pub(super) gate: LongPressGate,
    pub(super) grab: egui::Vec2,
    pub(super) size: egui::Vec2,
}

#[derive(Clone)]
pub(super) struct InsertOrderState {
    pub(super) cards: Vec<InsertOrderCard>,
    pub(super) press: Option<InsertOrderPress>,
    pub(super) drag: Option<u64>,
    pub(super) drop: usize,
}

impl InsertOrderState {
    pub(super) fn new(picks: Vec<InsertPick>) -> Self {
        let cards: Vec<InsertOrderCard> = picks
            .into_iter()
            .enumerate()
            .map(|(id, pick)| InsertOrderCard {
                id: id as u64,
                pick,
            })
            .collect();
        Self {
            cards,
            press: None,
            drag: None,
            drop: 0,
        }
    }

    pub(super) fn move_card(&mut self, dragged: u64, before: usize) {
        let Some(from) = self.cards.iter().position(|card| card.id == dragged) else {
            return;
        };
        let card = self.cards.remove(from);
        let to = if from < before { before - 1 } else { before };
        self.cards.insert(to.min(self.cards.len()), card);
    }

    pub(super) fn picks(&self) -> Vec<InsertPick> {
        self.cards.iter().map(|card| card.pick.clone()).collect()
    }
}

pub(super) fn toggle_insert_pick(selected: &mut Vec<InsertPick>, pick: InsertPick) {
    if selected.iter().any(|item| item.unit_id == pick.unit_id) {
        selected.retain(|item| item.unit_id != pick.unit_id);
    } else {
        selected.push(pick);
    }
}
impl App {
    pub(super) fn open_index_detail(&mut self, index_id: &str) {
        // The branch carries over from the previously open index,
        // as it did when branch was a page-level field.
        let branch = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.branch.clone(),
            _ => String::new(),
        };
        self.open_index_detail_as(index_id, branch);
    }

    /// Open from the overview wall goes through here with branch
    /// "main": the old overview double-click reset the branch
    /// selector before opening.
    pub(super) fn open_index_detail_as(&mut self, index_id: &str, branch: String) {
        // Load first; only drill in on success (the old behavior on
        // a failed load was to stay on the overview).
        let mut st = IndexDetailState::new(index_id, branch);
        let b = if st.branch.is_empty() {
            "main".to_string()
        } else {
            st.branch.clone()
        };
        match self.call_work(
            "GET",
            &format!("/v1/indexes/{index_id}?branch={}", query_component(&b)),
            None,
        ) {
            Ok(v) => st.detail = v,
            Err(e) => {
                self.msg = format!("打开索引失败：{e}");
                return;
            }
        }
        let idx = st.detail.get("index").cloned().unwrap_or(json!({}));
        self.remember_index_tags(index_id, &st.detail);
        self.index.stack.pop_to(0);
        self.index.stack.push(IndexFrame::Detail(st));
        self.load_index_related(index_id);
        self.note_recent("index", index_id, &s(&idx, "name"), "");
    }

    pub(super) fn remember_index_tags(&mut self, id: &str, detail: &Value) {
        let tags = detail["tags"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        self.index_search_tags
            .insert(id.into(), tags.iter().map(|tag| s(tag, "name")).collect());
        let latest = tags
            .iter()
            .filter(|tag| tag["branch"] == "main")
            .filter_map(|tag| tag["name"].as_str())
            .max_by_key(|name| semver_key(name));
        if let Some(name) = latest {
            self.index_tags.insert(id.into(), name.into());
        } else {
            self.index_tags.remove(id);
        }
    }

    pub(super) fn load_index_detail(&mut self) {
        let (id, branch) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (
                d.index_id.clone(),
                if d.branch.is_empty() {
                    "main".to_string()
                } else {
                    d.branch.clone()
                },
            ),
            _ => return,
        };
        match self.call_work(
            "GET",
            &format!("/v1/indexes/{id}?branch={}", query_component(&branch)),
            None,
        ) {
            Ok(v) => {
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.remember_index_tags(&id, &v);
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    d.detail = v;
                }
            }
            Err(e) => self.msg = format!("打开索引失败：{e}"),
        }
        self.load_index_related(&id);
    }

    pub(super) fn change_index_branch(&mut self, branch: String) {
        let IndexFrame::Detail(st) = self.index.stack.top() else {
            return;
        };
        let id = st.index_id.clone();
        match self.call_work(
            "GET",
            &format!("/v1/indexes/{id}?branch={}", query_component(&branch)),
            None,
        ) {
            Ok(detail) => {
                if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                    st.branch = branch;
                    st.detail = detail;
                    st.selected_commit = None;
                    st.selected_tag = None;
                    st.tag_snapshots.clear();
                    st.snapshot = None;
                    st.compare = None;
                    st.compare_pick = None;
                    st.merge_dialog = None;
                }
                self.load_index_related(&id);
            }
            Err(e) => self.msg = format!("切换分支失败：{e}"),
        }
    }

    /// Attachments, per-rendition version prefetch, commits and
    /// exports for the open index (split out of load_index_detail
    /// so open_index_detail can load the detail before drilling in).
    pub(super) fn load_index_related(&mut self, id: &str) {
        let branch = match self.index.stack.top() {
            IndexFrame::Detail(d) if d.branch.is_empty() => "main".to_string(),
            IndexFrame::Detail(d) => d.branch.clone(),
            _ => "main".to_string(),
        };
        self.load_attachments(id);
        // prefetch version history per rendition for the quick-switch strips
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.detail.clone(),
            _ => Value::Null,
        };
        let mut seen_units: Vec<String> = Vec::new();
        if let Some(arr) = detail.get("resolved_entries").and_then(|r| r.as_array()) {
            for re in arr {
                if let Some(e) = re.get("entry") {
                    let uid = s(e, "unit_id");
                    if !uid.is_empty() && !seen_units.contains(&uid) {
                        seen_units.push(uid);
                    }
                }
            }
        }
        let mut unit_versions: std::collections::HashMap<String, Vec<Value>> = Default::default();
        let mut unit_rendition_lang: std::collections::HashMap<String, String> =
            Default::default();
        for uid in seen_units {
            if let Ok(u) = self.call_work("GET", &format!("/v1/units/{uid}"), None) {
                if let Some(rends) = u.get("renditions").and_then(|r| r.as_array()) {
                    for r in rends {
                        let rid = r.get("rendition").map(|x| s(x, "id")).unwrap_or_default();
                        let birth_lang =
                            r.get("rendition").map(|x| s(x, "lang")).unwrap_or_default();
                        unit_rendition_lang.insert(rid.clone(), birth_lang);
                        let mut vs: Vec<Value> = r
                            .get("versions")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|v| {
                                let st = s(v, "status");
                                st.is_empty() || st == "normal"
                            })
                            .collect();
                        vs.sort_by(|a, b| {
                            semver_key(&s(b, "semver")).cmp(&semver_key(&s(a, "semver")))
                        });
                        unit_versions.insert(rid, vs);
                    }
                }
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.unit_versions = unit_versions;
            d.unit_rendition_lang = unit_rendition_lang;
        }
        let commits = self
            .call_work(
                "GET",
                &format!(
                    "/v1/indexes/{id}/commits?branch={}",
                    query_component(&branch)
                ),
                None,
            )
            .ok();
        let exports = self
            .call_work("GET", &format!("/v1/exports?index_id={id}"), None)
            .ok();
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.commits = commits;
            d.exports = exports;
            d.lineage = None;
            d.lineage_all = None;
            d.commit_graph = None;
            d.tag_snapshots.clear();
        }
    }

    pub(super) fn commit_entries(&mut self, entries: Vec<Value>, message: &str) {
        let (id, branch) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (
                d.index_id.clone(),
                if d.branch.is_empty() {
                    "main".to_string()
                } else {
                    d.branch.clone()
                },
            ),
            _ => return,
        };
        let r = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/commits"),
            Some(json!({ "branch": branch, "message": message, "entries": entries })),
        );
        match r {
            Ok(_) => {
                self.msg = "已提交".into();
                // An armed insert-strip choice refers to
                // pre-commit positions; any entry commit
                // retires it (paste plan §2.3). The pinned
                // seam is a pre-commit position in the same
                // way; the same commit retires it (B line).
                if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                    st.insert_choice = None;
                    st.pinned_seam = None;
                }
                self.load_index_detail();
            }
            Err(e) => self.msg = format!("提交失败：{e}"),
        }
    }

    pub(super) fn current_entries(&self) -> Vec<Value> {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return Vec::new(),
        };
        detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|re| re.get("entry").cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn current_index_name(&self) -> String {
        let id = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.index_id.clone(),
            _ => String::new(),
        };
        self.indexes
            .iter()
            .find(|x| s(x, "id") == id)
            .map(|x| s(x, "name"))
            .unwrap_or_default()
    }

    /// 选页 on an index entry: jump to the content page in pick mode,
    /// with the entry's block opened (§3.10 scenario 44). The
    /// entry's version policy travels into the opened detail
    /// (audit R1): the #101 header's policy segment describes
    /// THIS entry's hold on the block, so entering through a
    /// different entry of the same block re-reads that entry's
    /// policy — the states never bleed into each other.
    pub(super) fn start_pick_pages(&mut self, pos: usize, re: &Value, sel: Vec<bool>) {
        let entry = re.get("entry").cloned().unwrap_or(json!({}));
        let resolved = re.get("resolved").cloned().unwrap_or(Value::Null);
        let policy = entry_policy_view(&entry, &resolved);
        let unit_id = s(&entry, "unit_id");
        self.pick = Some(PickState::Pages {
            index_name: self.current_index_name(),
            entry_pos: pos,
            unit_id: unit_id.clone(),
            unit_name: re
                .get("unit_name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            version_id: s(&resolved, "id"),
            sel,
        });
        if let Some(item) = self
            .units
            .iter()
            .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == unit_id)
        {
            let unit = item.get("unit").cloned().unwrap_or(json!({}));
            let fid = s(&unit, "folder_id");
            self.content.folder_filter = if fid.is_empty() { None } else { Some(fid) };
        }
        self.page = Page::Content;
        self.open_unit_detail(&unit_id);
        // Stamp the entry policy onto the freshly opened frame
        // (open_unit_detail may have refused — a lazy wrapper or
        // a mid-import page — in which case there is no frame to
        // stamp and nothing to show).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                st.entry_policy = Some(policy);
            }
        }
    }

    /// The context bar shown on the content page while a pick mode
    /// (pages / insert) is active.
    pub(super) fn pick_bar(&mut self, ui: &mut egui::Ui) {
        let Some(pick) = self.pick.clone() else {
            return;
        };
        // The version-dive's bar (user ruling 2026-12-02):
        // while a block's #31 is open for the Insert /
        // CreateIndex pick, the bar is the dive's own — 确定
        // records the version the detail points at and
        // returns to the wall pick, 取消 / Esc returns
        // recording nothing (an earlier confirmed choice for
        // the block stands). A target whose frame has
        // already closed (the back button pops the detail
        // without asking the bar) is stale: drop it and
        // render the pick's own bar below.
        if self.pick_version_for.is_some() && self.pick_version_target().is_none() {
            self.pick_version_for = None;
        }
        if self.pick_version_target().is_some() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.cancel_pick_version();
                return;
            }
            let name = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    s(&st.detail.get("unit").cloned().unwrap_or(json!({})), "name")
                }
                _ => String::new(),
            };
            let mut confirm_ver = false;
            let mut cancel_ver = false;
            egui::Frame::NONE
                .fill(palette_color(CHIP_BLUE_BG))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("为「{name}」选择版本"),
                                &[("name", name.as_str())],
                            ))
                            .strong()
                            .size(13.0),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button("取消").clicked() {
                                    cancel_ver = true;
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(tr("确定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    confirm_ver = true;
                                }
                            },
                        );
                    });
                });
            ui.add_space(10.0);
            if confirm_ver {
                self.confirm_pick_version();
            } else if cancel_ver {
                self.cancel_pick_version();
            }
            return;
        }
        // The create pick's Esc (user ruling 2026-12-02):
        // cancel the whole flow back to #20, nothing created.
        // The face consumes the key here, in its own render
        // pass (the Bind pick's discipline — the app-level
        // back key stands down via esc_interaction_active).
        // While the name dialog is open the key is the
        // dialog's own (its Modal settles it), so the bar
        // consumes only when no dialog is up.
        if matches!(pick, PickState::CreateIndex { .. })
            && self.create_index_dialog.is_none()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.cancel_pick();
            return;
        }
        let is_bind = matches!(pick, PickState::Bind { .. });
        let mut confirm = false;
        let mut insert = false;
        let mut order = false;
        let mut cancel = false;
        let mut bind_confirm = false;
        let mut create_open = false;
        egui::Frame::NONE
            .fill(palette_color(CHIP_BLUE_BG))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    match &pick {
                        PickState::Pages { index_name, unit_name, .. } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "为索引「{index_name}」选页 · {unit_name}"
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::Insert {
                            index_name,
                            at,
                            selected,
                            replace,
                            ..
                        } => {
                            ui.label(
                                egui::RichText::new(match replace {
                                    Some(pos) => format!(
                                        "为索引「{index_name}」重选页面 · 已选 {} 项 · 将替换第 {} 条",
                                        selected.len(),
                                        pos + 1
                                    ),
                                    None => format!(
                                        "为索引「{index_name}」插入条目 · 已选 {} 项 · 插入到第 {at} 条之后",
                                        selected.len()
                                    ),
                                })
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::CreateIndex {
                            anchor, selected, ..
                        } => {
                            // The effective-set rule, counted the
                            // way the wall renders it (the Bind
                            // arm's counting): the multi set when
                            // it holds anything, else the anchor.
                            let n = if selected.is_empty() {
                                usize::from(anchor.is_some())
                            } else {
                                selected.len()
                            };
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("新建索引 · 选内容块 · 已选 {n} 个"),
                                    &[("n", n.to_string().as_str())],
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::Bind {
                            light,
                            anchor,
                            selected,
                            blocks,
                            ..
                        } => {
                            // The unified bind session's bar
                            // (user ruling 2026-12-03): the
                            // anchor page it binds for, and the
                            // take so far — the page picks'
                            // effective set (the multi set when
                            // it holds anything, else the anchor
                            // alone) plus the whole blocks taken
                            // on the wall, one count.
                            let n = (if selected.is_empty() {
                                usize::from(anchor.is_some())
                            } else {
                                selected.len()
                            }) + blocks.len();
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("为第 {page} 页绑定 · 已选 {n} 项"),
                                    &[
                                        ("page", (light.slot + 1).to_string().as_str()),
                                        ("n", n.to_string().as_str()),
                                    ],
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                        match &pick {
                            PickState::Pages { sel, .. } => {
                                if ui
                                    .add_enabled(
                                        sel.iter().any(|b| *b),
                                        egui::Button::new(
                                            egui::RichText::new("确认选页")
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    confirm = true;
                                }
                            }
                            PickState::Insert {
                                selected, replace, ..
                            } => {
                                let enabled = !selected.is_empty();
                                if ui
                                    .add_enabled(
                                        enabled,
                                        egui::Button::new(
                                            egui::RichText::new(if replace.is_some() {
                                                "确认替换"
                                            } else {
                                                "插入"
                                            })
                                            .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    insert = true;
                                }
                                if ui.add_enabled(enabled, egui::Button::new("调整顺序")).clicked() {
                                    order = true;
                                }
                            }
                            PickState::Bind {
                                anchor,
                                selected,
                                blocks,
                                ..
                            } => {
                                // The session's take, counted the
                                // way the faces render it: the
                                // page picks' effective set plus
                                // the whole blocks taken on the
                                // wall.
                                let n = (if selected.is_empty() {
                                    usize::from(anchor.is_some())
                                } else {
                                    selected.len()
                                }) + blocks.len();
                                if ui
                                    .add_enabled(
                                        n > 0,
                                        egui::Button::new(
                                            egui::RichText::new(tr("确认绑定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    bind_confirm = true;
                                }
                            }
                            PickState::CreateIndex {
                                anchor, selected, ..
                            } => {
                                let n = if selected.is_empty() {
                                    usize::from(anchor.is_some())
                                } else {
                                    selected.len()
                                };
                                if ui
                                    .add_enabled(
                                        n > 0,
                                        egui::Button::new(
                                            egui::RichText::new(tr("创建索引"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    create_open = true;
                                }
                            }
                        }
                    });
                });
            });
        ui.add_space(10.0);
        if is_bind {
            // The Bind pick settles through its own pair: both
            // exits return to the stashed #105 light, confirm
            // after writing the bindings (content_drawer.rs).
            if cancel {
                self.cancel_bind_pick();
            } else if bind_confirm {
                self.confirm_bind_pick();
            }
        } else if create_open {
            self.open_create_index_dialog();
        } else if cancel {
            self.cancel_pick();
        } else if insert {
            self.confirm_insert_pick();
        } else if order {
            self.open_insert_order();
        } else if confirm {
            self.confirm_pick_pages();
        }
    }

    /// Page entity ids of a version, in reference order, from the
    /// data the client already holds: the open unit detail's
    /// version lists first, then the index detail's. Empty when
    /// the version is not loaded anywhere.
    pub(super) fn version_page_ids(&self, version_id: &str) -> Vec<String> {
        fn ids_of(versions: &[Value], version_id: &str) -> Option<Vec<String>> {
            let v = versions.iter().find(|v| s(v, "id") == version_id)?;
            let pages = v.get("pages")?.as_array()?;
            Some(
                pages
                    .iter()
                    .map(|p| p.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string())
                    .collect(),
            )
        }
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if let Some(rends) = st.detail.get("renditions").and_then(|r| r.as_array()) {
                for r in rends {
                    if let Some(vs) = r.get("versions").and_then(|v| v.as_array()) {
                        if let Some(ids) = ids_of(vs, version_id) {
                            return ids;
                        }
                    }
                }
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top() {
            for vs in d.unit_versions.values() {
                if let Some(ids) = ids_of(vs, version_id) {
                    return ids;
                }
            }
        }
        Vec::new()
    }

    pub(super) fn cancel_pick(&mut self) {
        self.pick = None;
        self.pick_version_for = None;
        self.pick_click_snap = None;
        self.close_unit_detail();
        self.page = Page::Index;
    }

    pub(super) fn confirm_pick_pages(&mut self) {
        let Some(PickState::Pages {
            entry_pos,
            sel,
            version_id,
            ..
        }) = self.pick.clone()
        else {
            return;
        };
        let chosen: Vec<usize> = sel
            .iter()
            .enumerate()
            .filter(|(_, b)| **b)
            .map(|(n, _)| n)
            .collect();
        if chosen.is_empty() {
            self.msg = "至少选一页".into();
            return;
        }
        let mut es = self.current_entries();
        if entry_pos >= es.len() {
            self.msg = "条目已变化，请重新选页".into();
            self.pick = None;
            return;
        }
        if chosen.len() == sel.len() {
            es[entry_pos]["excerpt_slots"] = Value::Null;
        } else {
            // Excerpts address pages by entity id (the version's
            // reference sequence), so a later insert/delete in the
            // block can no longer shift what the excerpt means.
            let page_ids = self.version_page_ids(&version_id);
            if page_ids.len() == sel.len() && page_ids.iter().all(|id| !id.is_empty()) {
                es[entry_pos]["excerpt_slots"] = json!(chosen
                    .iter()
                    .map(|n| page_ids[*n].clone())
                    .collect::<Vec<_>>());
            } else {
                es[entry_pos]["excerpt_slots"] =
                    json!(chosen.iter().map(|n| n.to_string()).collect::<Vec<_>>());
            }
        }
        self.pick = None;
        self.close_unit_detail();
        self.page = Page::Index;
        self.commit_entries(es, "摘录选页");
    }

    pub(super) fn insert_pick_for_item(&self, item: &Value) -> Option<InsertPick> {
        let unit = item.get("unit").cloned().unwrap_or(json!({}));
        let unit_id = s(&unit, "id");
        if unit_id.is_empty() || self.lazy_unit_page.contains_key(&unit_id) {
            return None;
        }
        let rendition = item
            .get("renditions")
            .and_then(|r| r.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|r| r.get("latest").map(|l| l.is_object()).unwrap_or(false))
            })?;
        let rendition_id = s(&rendition.get("rendition").cloned().unwrap_or(json!({})), "id");
        let latest = rendition.get("latest").cloned().unwrap_or(json!({}));
        let version_id = s(&latest, "id");
        let semver = s(&latest, "semver");
        (!unit_id.is_empty() && !rendition_id.is_empty() && !version_id.is_empty())
            .then_some(InsertPick {
                unit_id,
                rendition_id,
                version_id,
                semver,
            })
    }

    /// The active pick's version choice for one block (the
    /// Insert and CreateIndex picks share the version-dive;
    /// the other variants never carry choices).
    pub(super) fn pick_version(&self, unit_id: &str) -> Option<PickVersion> {
        let versions = match &self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return None,
        };
        versions.iter().find(|v| v.unit_id == unit_id).cloned()
    }

    fn set_pick_version(&mut self, ver: PickVersion) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        if let Some(slot) = versions.iter_mut().find(|v| v.unit_id == ver.unit_id) {
            *slot = ver;
        } else {
            versions.push(ver);
        }
    }

    fn clear_pick_version(&mut self, unit_id: &str) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        versions.retain(|v| v.unit_id != unit_id);
    }

    /// Drop the version choices of blocks no longer in the
    /// pick's selection — a choice lives and dies with its
    /// block's selection (user ruling 2026-12-02). Both
    /// selection feeds call this after every change.
    fn prune_pick_versions(&mut self, keep: &[String]) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        versions.retain(|v| keep.iter().any(|id| id == &v.unit_id));
    }

    /// The version-dive's target when it is live: the block
    /// whose #31 stands open on top of the wall for the
    /// Insert / CreateIndex pick (the pick bar renders the
    /// dive's confirm bar there). A target whose frame has
    /// closed — the ordinary back button pops the detail
    /// without consulting the bar — reads inactive, which
    /// IS the dive's cancel semantics: nothing is recorded
    /// on any exit but 确定.
    pub(super) fn pick_version_target(&self) -> Option<String> {
        let uid = self.pick_version_for.as_ref()?;
        if !matches!(
            self.pick,
            Some(PickState::Insert { .. }) | Some(PickState::CreateIndex { .. })
        ) {
            return None;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) if st.unit_id == *uid => Some(uid.clone()),
            _ => None,
        }
    }

    /// Double-click on a wall card in the Insert /
    /// CreateIndex pick: dive into the block's #31 to
    /// choose the version its entry will take (user ruling
    /// 2026-12-02). The click that opened the dive already
    /// fed the selection once — a plain feed converges the
    /// set — so the pre-click snapshot (taken by the card's
    /// dispatch just before the feed) is restored first:
    /// the dive never costs the user their other picks. The
    /// block itself is then ensured selected,
    /// non-destructively, and the detail is landed on the
    /// line the entry will take (the recorded choice when
    /// one exists, its version preselected; else the
    /// default resolution's line).
    pub(super) fn pick_version_dive(&mut self, item: &Value, now: f64) {
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该内容块暂无可用版本".into();
            return;
        }
        if let Some((snap_uid, at, snap)) = self.pick_click_snap.take() {
            if snap_uid == uid && now - at <= 0.5 {
                self.pick = Some(snap);
            }
        }
        let mut insert_add = false;
        match &mut self.pick {
            Some(PickState::CreateIndex {
                anchor, selected, ..
            }) => {
                let in_set = if selected.is_empty() {
                    anchor.as_deref() == Some(uid.as_str())
                } else {
                    selected.iter().any(|x| x == &uid)
                };
                if !in_set {
                    // The Ctrl-click materialization, minus
                    // the toggle: seed the set with the
                    // anchor's implicit membership, then add.
                    if selected.is_empty() {
                        if let Some(a) = anchor.clone() {
                            selected.push(a);
                        }
                    }
                    selected.push(uid.clone());
                    *anchor = Some(uid.clone());
                }
            }
            Some(PickState::Insert { .. }) => {
                insert_add = !self.insert_pick_selected(&uid);
            }
            _ => return,
        }
        if insert_add {
            self.toggle_insert_pick_item(item);
        }
        let prior = self.pick_version(&uid);
        let default_rend = self.insert_pick_for_item(item).map(|p| p.rendition_id);
        self.open_unit_detail(&uid);
        let opened = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == uid
        );
        if !opened {
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if let Some(v) = &prior {
                st.selected_rendition = Some(v.rendition_id.clone());
                st.selected_version = Some(v.version_id.clone());
                st.selected_working_card = false;
            } else if let Some(rend) = &default_rend {
                st.selected_rendition = Some(rend.clone());
            }
        }
        self.pick_version_for = Some(uid);
    }

    /// The version the open #31 currently points at, in the
    /// dive's terms: the shown rendition line (the segctl's
    /// line, else the first row), and within it the
    /// selected version card — the working card and no
    /// selection both resolve to the line's latest published
    /// version (the switch_entry_version rule: the latest
    /// is a follow, not a lock). None when the line has no
    /// published version at all.
    fn detail_pick_version(&self, uid: &str) -> Option<PickVersion> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        if st.unit_id != uid {
            return None;
        }
        let rows = rendition_rows(&st.detail);
        let row = rows
            .iter()
            .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
            .or_else(|| rows.first())?;
        let latest = row.latest.clone()?;
        let chosen = if st.selected_working_card {
            latest.clone()
        } else if let Some(vid) = &st.selected_version {
            row.versions
                .iter()
                .find(|v| s(v, "id") == *vid)
                .cloned()
                .unwrap_or_else(|| latest.clone())
        } else {
            latest.clone()
        };
        Some(PickVersion {
            unit_id: uid.to_string(),
            rendition_id: row.rendition_id.clone(),
            version_id: s(&chosen, "id"),
            semver: s(&chosen, "semver"),
            locked: s(&chosen, "id") != s(&latest, "id"),
        })
    }

    /// The dive's 确定 (the pick bar in #31): record the
    /// pointed-at version as the block's choice and return
    /// to the wall pick. A choice identical to the default
    /// resolution — the default line, at its latest — is
    /// NOT recorded: the block simply follows the default
    /// again and any earlier choice for it clears (the
    /// switch_entry_version rule, extended to the line).
    /// When the shown line has no published version the
    /// dive stays open and says why.
    pub(super) fn confirm_pick_version(&mut self) {
        let Some(uid) = self.pick_version_for.clone() else {
            return;
        };
        let Some(pv) = self.detail_pick_version(&uid) else {
            self.msg = tr("该版本线暂无已发布版本，无法指定").to_owned();
            return;
        };
        let default = self
            .units
            .iter()
            .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == uid)
            .and_then(|u| self.insert_pick_for_item(u));
        let is_default = !pv.locked
            && default
                .as_ref()
                .is_some_and(|d| d.rendition_id == pv.rendition_id);
        if is_default {
            self.clear_pick_version(&uid);
        } else {
            self.set_pick_version(pv);
        }
        self.pick_version_for = None;
        self.close_unit_detail();
    }

    /// The dive's 取消 (the pick bar's button, and Esc):
    /// leave #31 recording nothing — an earlier confirmed
    /// choice for the block stands.
    pub(super) fn cancel_pick_version(&mut self) {
        self.pick_version_for = None;
        self.close_unit_detail();
    }

    pub(super) fn insert_pick_selected(&self, unit_id: &str) -> bool {
        matches!(
            &self.pick,
            Some(PickState::Insert { selected, .. })
                if selected.iter().any(|pick| pick.unit_id == unit_id)
        )
    }

    pub(super) fn toggle_insert_pick_item(&mut self, item: &Value) {
        if !matches!(self.pick, Some(PickState::Insert { .. })) {
            return;
        }
        let Some(pick) = self.insert_pick_for_item(item) else {
            self.msg = "该内容块暂无可用版本".into();
            return;
        };
        if let Some(PickState::Insert { selected, .. }) = &mut self.pick {
            toggle_insert_pick(selected, pick);
        }
        // A block toggled out of the selection takes its
        // version choice with it (the choice lives and dies
        // with the selection).
        if let Some(PickState::Insert { selected, .. }) = &self.pick {
            let keep: Vec<String> = selected.iter().map(|p| p.unit_id.clone()).collect();
            self.prune_pick_versions(&keep);
        }
    }

    /// Whether the create pick's effective set holds this
    /// unit: the multi set when it holds anything, else the
    /// anchor alone (the wall model's rule, the Bind pick's
    /// counting).
    pub(super) fn create_index_pick_selected(&self, unit_id: &str) -> bool {
        match &self.pick {
            Some(PickState::CreateIndex { anchor, selected, .. }) => {
                if selected.is_empty() {
                    anchor.as_deref() == Some(unit_id)
                } else {
                    selected.iter().any(|id| id == unit_id)
                }
            }
            _ => false,
        }
    }

    /// One wall-card click in the create pick: feed the
    /// shared wall selection model (select.rs) over the
    /// pick's own anchor / multi set, keyed by unit id — the
    /// Bind pick's keying. A block that cannot form an entry
    /// (no rendition with a latest version) refuses with the
    /// Insert pick's message; unsplit lazy wrappers never
    /// reach this fn (their click boosts the split, in the
    /// card's own dispatch). The Shift order is the wall's
    /// display order with un-pickable blocks removed, so a
    /// range can never sweep one into the selection.
    pub(super) fn feed_create_index_pick(&mut self, item: &Value, mods: egui::Modifiers) {
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该内容块暂无可用版本".into();
            return;
        }
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        let order: Vec<String> = self
            .wall_display_order()
            .into_iter()
            .filter(|id| {
                self.units.iter().any(|u| {
                    s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == *id
                        && self.insert_pick_for_item(u).is_some()
                })
            })
            .collect();
        if let Some(PickState::CreateIndex {
            anchor, selected, ..
        }) = &mut self.pick
        {
            apply_wall_select(anchor, selected, &order, &uid, mods);
        }
        // Blocks that left the effective set take their
        // version choices with them (a choice lives and dies
        // with the selection).
        if let Some(PickState::CreateIndex {
            anchor, selected, ..
        }) = &self.pick
        {
            let keep: Vec<String> = if selected.is_empty() {
                anchor.iter().cloned().collect()
            } else {
                selected.clone()
            };
            self.prune_pick_versions(&keep);
        }
    }

    /// The create pick's confirm: resolve the effective set
    /// to entries (the Insert pick's per-block resolution —
    /// the rendition carrying a latest version) and open the
    /// one-step dialog that collects the name. Entries follow
    /// the wall's display order, not click order, so the new
    /// index reads the way the wall showed it.
    pub(super) fn open_create_index_dialog(&mut self) {
        let Some(PickState::CreateIndex {
            folder,
            anchor,
            selected,
            versions,
        }) = self.pick.clone()
        else {
            return;
        };
        let ids: Vec<String> = if selected.is_empty() {
            anchor.into_iter().collect()
        } else {
            selected
        };
        if ids.is_empty() {
            return;
        }
        let mut ordered: Vec<String> = self
            .wall_display_order()
            .into_iter()
            .filter(|id| ids.contains(id))
            .collect();
        for id in &ids {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        let mut picks: Vec<InsertPick> = Vec::new();
        for id in &ordered {
            if let Some(item) = self
                .units
                .iter()
                .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == *id)
            {
                // A block with a version choice resolves to
                // the choice (its line + version); the rest
                // take the default latest resolution.
                if let Some(v) = versions.iter().find(|v| &v.unit_id == id) {
                    picks.push(InsertPick {
                        unit_id: id.clone(),
                        rendition_id: v.rendition_id.clone(),
                        version_id: v.version_id.clone(),
                        semver: v.semver.clone(),
                    });
                } else if let Some(p) = self.insert_pick_for_item(item) {
                    picks.push(p);
                }
            }
        }
        if picks.is_empty() {
            self.msg = "该内容块暂无可用版本".into();
            return;
        }
        // The create form's group defaults to the first group
        // (the abolished page form's defaulting, kept).
        let new_group = self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        self.create_index_dialog = Some(CreateIndexDialog {
            name: String::new(),
            group: new_group,
            scope: "company".into(),
            folder,
            picks,
            versions: versions
                .into_iter()
                .filter(|v| ids.contains(&v.unit_id))
                .collect(),
        });
    }

    /// The create flow's one-step dialog (modal_kit form):
    /// name + group + scope, the folder shown read-only in
    /// the subtitle — it was fixed by the #20 context the
    /// flow started from. Submitting runs the same create
    /// call the abolished #20.2 form ran and lands on the
    /// new index's detail, exactly where the form landed;
    /// a failed create keeps the dialog open, as the form
    /// kept its page. Cancelling the dialog returns to the
    /// pick with the selection intact.
    pub(super) fn create_index_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.create_index_dialog.take() else {
            return;
        };
        let folder_label = dlg
            .folder
            .as_deref()
            .map(|fid| {
                let p = index_controls::resolve_folder_path(&self.folders, fid);
                if p.is_empty() {
                    tr("未分类").to_string()
                } else {
                    p
                }
            })
            .unwrap_or_else(|| tr("未分类").to_string());
        let subtitle = craft_i18n::fmt(
            tr("已选 {n} 个内容块 · 归属目录：{folder}"),
            &[
                ("n", dlg.picks.len().to_string().as_str()),
                ("folder", folder_label.as_str()),
            ],
        );
        let mut submit = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("create-index"),
                tr("新建索引"),
                ChromeIcon::NewIndex,
            )
            .subtitle(&subtitle)
            .width(460.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("名称"));
                ui.add_space(6.0);
                let name_resp = ui.add_sized(
                    [ui.available_width(), 28.0],
                    egui::TextEdit::singleline(&mut dlg.name).hint_text(tr("输入索引名称")),
                );
                if name_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !dlg.name.trim().is_empty()
                {
                    submit = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        super::modal_kit::section_label(ui, tr("内容组"));
                        ui.add_space(6.0);
                        egui::ComboBox::from_id_salt("create_index_group")
                            .selected_text(self.group_name(&dlg.group.clone()))
                            .show_ui(ui, |ui| {
                                for g in self.groups.clone() {
                                    ui.selectable_value(&mut dlg.group, s(&g, "id"), s(&g, "name"));
                                }
                            });
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        super::modal_kit::section_label(ui, tr("公开范围"));
                        ui.add_space(6.0);
                        let current_scope = index_controls::IndexScope::from_api(&dlg.scope);
                        egui::ComboBox::from_id_salt("create_index_scope")
                            .selected_text(current_scope.label())
                            .show_ui(ui, |ui| {
                                for sc in index_controls::IndexScope::ALL {
                                    let api = sc.api_str().to_string();
                                    ui.selectable_value(&mut dlg.scope, api, sc.label());
                                }
                            });
                    });
                });
                if super::modal_kit::footer(ui, tr("创建索引"), !dlg.name.trim().is_empty()) {
                    submit = true;
                }
            },
        );
        if submit {
            let entries: Vec<Value> = dlg
                .picks
                .iter()
                .map(|p| {
                    let ver = dlg.versions.iter().find(|v| v.unit_id == p.unit_id);
                    pick_entry_json(p, ver)
                })
                .collect();
            let r = self.call_work(
                "POST",
                "/v1/indexes",
                Some(json!({
                    "name": dlg.name.trim(),
                    "group_id": dlg.group,
                    "folder_id": dlg.folder,
                    "scope": dlg.scope,
                    "entries": entries,
                })),
            );
            match r {
                Ok(v) => {
                    let id = s(&v, "id");
                    self.pick = None;
                    self.refresh_all();
                    self.page = Page::Index;
                    self.open_index_detail_as(&id, "main".into());
                }
                Err(e) => {
                    self.msg = format!("创建失败：{e}");
                    self.create_index_dialog = Some(dlg);
                }
            }
        } else if !dialog.should_close() {
            self.create_index_dialog = Some(dlg);
        }
    }

    pub(super) fn open_insert_order(&mut self) {
        let Some(PickState::Insert { selected, .. }) = &self.pick else {
            return;
        };
        if selected.is_empty() {
            self.msg = "请先选择要插入的内容块".into();
            return;
        }
        self.overlays
            .push(Overlay::InsertOrder(InsertOrderState::new(selected.clone())));
    }

    pub(super) fn confirm_insert_pick(&mut self) {
        let Some(PickState::Insert {
            at,
            selected,
            replace,
            versions,
            index_name: _,
        }) = self.pick.clone()
        else {
            return;
        };
        if selected.is_empty() {
            self.msg = "请先选择要插入的内容块".into();
            return;
        }
        let mut es = self.current_entries();
        // 重选页面 (replace mode): the picked entries take the
        // place of the entry at `replace` — removed first, then
        // inserted at the same position in pick order. The
        // cancel path never reaches here, so a cancelled re-pick
        // leaves the entry untouched.
        let (mut at, message) = match replace {
            Some(pos) => {
                if pos >= es.len() {
                    self.pick = None;
                    self.page = Page::Index;
                    self.msg = "原条目已不存在，无法重选页面".into();
                    return;
                }
                es.remove(pos);
                (pos, "重选页面")
            }
            None => (at.min(es.len()), "插入条目"),
        };
        for pick in selected {
            // A block with a version choice enters on its
            // choice (locked to the version, or on its
            // chosen line); the rest follow the latest.
            let ver = versions.iter().find(|v| v.unit_id == pick.unit_id);
            es.insert(at, pick_entry_json(&pick, ver));
            at += 1;
        }
        self.pick = None;
        self.page = Page::Index;
        self.commit_entries(es, message);
    }

    /// The open index detail's effective entry selection, for
    /// the deck bar (count / delete / cut / copy light on it).
    pub(super) fn idx_entry_targets(&self) -> Vec<usize> {
        match self.index.stack.top() {
            IndexFrame::Detail(d) => d.entry_targets(),
            _ => Vec::new(),
        }
    }

    /// Deck-bar / Delete-key removal of the index detail's
    /// selected entries: the entries leave the index through a
    /// commit; the content blocks themselves are untouched —
    /// entry removal is not a trash operation (the prototype's
    /// delete-entry semantics, and the five-kind ruling's
    /// index-entry face).
    pub(super) fn idx_remove_selected_entries(&mut self) {
        let positions = self.idx_entry_targets();
        if positions.is_empty() {
            return;
        }
        let mut es = self.current_entries();
        let mut sorted = positions;
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        for p in sorted {
            if p < es.len() {
                es.remove(p);
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.entry_anchor = None;
            d.entry_sel.clear();
            d.confirm_remove_entry = None;
        }
        self.commit_entries(es, "删除条目");
    }

    /// Copy / cut index entries through the PPT clipboard
    /// channel (user ruling 2026-11-27 — the existing channel,
    /// not a new one): the fragment is assembled from each
    /// selected entry's RESOLVED version, restricted to its
    /// excerpt pages when the entry carries excerpt_slots,
    /// through the same split + assemble machinery
    /// clip_bytes_from_units uses. A cut additionally removes
    /// the entries from the source index once the clipboard
    /// holds their pages; the content blocks stay in the
    /// library. Returns full success, like clip_copy_units.
    pub(super) fn clip_copy_entries(&mut self, positions: &[usize], cut: bool) -> bool {
        let what = if cut { "剪切条目" } else { "复制条目" };
        if !self.need_identity_local(what) {
            return false;
        }
        if positions.is_empty() {
            self.say("先选中条目");
            return false;
        }
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.detail.clone(),
            _ => return false,
        };
        let resolved = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for &pos in positions {
            let Some(row) = resolved.get(pos) else {
                self.say("选中的条目已不存在");
                return false;
            };
            let entry = row.get("entry").cloned().unwrap_or(json!({}));
            let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
            let name = row
                .get("unit_name")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !ver.is_object() {
                self.say(format!("条目「{name}」没有可用版本，无法{what}"));
                return false;
            }
            let vid = s(&ver, "id");
            let frag = match self.version_fragment_bytes(&vid) {
                Ok(b) => b,
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            };
            let effective = match entry.get("excerpt_slots").and_then(|x| x.as_array()) {
                Some(slots) if !slots.is_empty() => {
                    let pages = excerpt_positions_json(&ver, slots);
                    match self.clip_pick_pages(&frag, &pages) {
                        Ok(b) => b,
                        Err(e) => {
                            self.say(format!("{what}失败：{e}"));
                            return false;
                        }
                    }
                }
                _ => frag,
            };
            let pkg = match qimu_core::pptx::Package::load(&effective) {
                Ok(p) => p,
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            };
            match qimu_core::pptx::split(&pkg) {
                Ok(parts) => singles.extend(parts),
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            }
        }
        if singles.is_empty() {
            self.say("没有可复制的页面");
            return false;
        }
        let bytes = match qimu_core::assemble::assemble(&singles)
            .and_then(|p| p.to_bytes().map_err(|e| e.to_string()))
        {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("{what}失败：{e}"));
                return false;
            }
        };
        let label = if positions.len() == 1 {
            resolved
                .get(positions[0])
                .and_then(|r| r.get("unit_name"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string()
        } else {
            format!("{} 个条目", positions.len())
        };
        if !self.clip_store(&bytes, &label, false, "in_app") {
            return false;
        }
        if !cut {
            return true;
        }
        let mut es = self.current_entries();
        let mut sorted = positions.to_vec();
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        for p in sorted {
            if p < es.len() {
                es.remove(p);
            }
        }
        self.commit_entries(es, "剪切条目");
        true
    }

    /// The open index detail's flattened page-entity id
    /// sequence (every entry's resolved pages, in entry
    /// order) — the duplicate guard's view of the index.
    /// A page whose version payload carries no entity id
    /// contributes "" and can never be part of a verified
    /// duplicate run.
    fn index_detail_page_ids(&self) -> Vec<String> {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return Vec::new(),
        };
        let values: std::collections::HashMap<String, Vec<String>> =
            version_value_map(detail)
                .iter()
                .map(|(vid, v)| (vid.clone(), version_page_ids(v)))
                .collect();
        let count = detail["resolved_entries"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        let positions: Vec<usize> = (0..count).collect();
        detail_entry_pages(detail, &positions)
            .iter()
            .map(|p| {
                values
                    .get(&p.version_id)
                    .and_then(|ids| ids.get(p.slot))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Paste into the open index detail: publish the clipboard
    /// fragment as content block(s) (clip_paste's own split /
    /// group shapes and page naming), then append entries for
    /// the new blocks to the current index through
    /// commit_entries — the landing confirm_insert_pick uses.
    /// Like the insert confirm, this records no undo entry:
    /// entry commits carry their own history in the index's
    /// commit graph.
    /// Paste into the open index at the plan's landing
    /// (paste plan §2.4 — the #7c caliber change): just after
    /// the effective selection, else the end. The append this
    /// used to be survives only as the no-selection default.
    /// A pinned insertion seam (B line, user ruling
    /// 2026-12-02) outranks the selection rule: while a pin
    /// stands, the paste lands at the seam.
    pub(super) fn clip_paste_into_index(&mut self, split_into_blocks: bool) {
        // Internal channel (dual-channel separation
        // 2026-12-02): the take inside serves the in-app
        // fragment only and never starts a bridge capture,
        // so no resume is armed here any more. (The
        // external dispatch reaches this same landing after
        // its capture has been stored into the in-app
        // clipboard, so the replay-free read below picks
        // the captured pages up from the store.)
        let at = self.idx_seam_landing();
        self.clip_paste_into_index_inner(split_into_blocks, at);
    }

    /// The open index detail's pinned insertion seam, if one
    /// stands (B line): the position a strip click pinned,
    /// read from the detail frame.
    pub(super) fn idx_pinned_seam(&self) -> Option<usize> {
        match self.index.stack.top() {
            IndexFrame::Detail(d) => d.pinned_seam,
            _ => None,
        }
    }

    /// The landing every position-less insertion into the
    /// open index detail resolves through (B line): the
    /// pinned seam when one stands, else the paste plan
    /// §2.4 rule (just after the effective selection), else
    /// None — the end.
    pub(super) fn idx_seam_landing(&self) -> Option<usize> {
        self.idx_pinned_seam()
            .or_else(|| self.idx_entry_targets().into_iter().max().map(|m| m + 1))
    }

    /// Paste into the open index at an explicit entry
    /// position — the insert strip's 粘贴到此位 (paste plan
    /// §2.3).
    pub(super) fn clip_paste_into_index_at(
        &mut self,
        at: usize,
        split_into_blocks: bool,
    ) {
        // Internal channel (dual-channel separation
        // 2026-12-02): no capture, no resume arming — see
        // clip_paste_into_index.
        self.clip_paste_into_index_inner(split_into_blocks, Some(at));
    }

    /// Whole-PPT file insertion into the open index detail
    /// (B line, user ruling 2026-12-02): one .pptx file's
    /// pages go through the import channel — the A line's
    /// shared backend (import_deck_pinned_entries: pages
    /// land in the page library deduped, uncategorized) —
    /// and the pinned entries it returns are spliced into
    /// THIS index at the seam landing (idx_seam_landing),
    /// in file page order. The index only ever holds the
    /// entries; the content lives in the library. A backend
    /// Err is atomic (nothing imported, nothing committed)
    /// and is said as it stands.
    pub(super) fn clip_insert_pptx_bytes_into_index(&mut self, filename: &str, bytes: &[u8]) {
        let deck = match self.import_deck_pinned_entries(filename, bytes) {
            Ok(d) => d,
            Err(e) => {
                self.say(format!("导入 PPT 失败：{e}"));
                return;
            }
        };
        if deck.entries.is_empty() {
            return;
        }
        let mut es = self.current_entries();
        let mut seat = self
            .idx_seam_landing()
            .map(|a| a.min(es.len()))
            .unwrap_or(es.len());
        for e in deck.entries {
            es.insert(seat, e);
            seat += 1;
        }
        self.commit_entries(es, "插入 PPT");
    }

    /// The file-shaped callers of the insertion above: the
    /// CF_HDROP paste route (clipboard.rs) and the insert
    /// strip's file choice. Files validate one by one
    /// (paste_import_files' rule: a moved/deleted or
    /// non-.pptx path is named and skipped, never a batch
    /// rollback); each good file inserts through its own
    /// commit, in the order given.
    pub(super) fn clip_insert_pptx_files_into_index(&mut self, files: Vec<std::path::PathBuf>) {
        let mut bad: Vec<String> = Vec::new();
        for f in files {
            let ok = f
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
                && f.is_file();
            if !ok {
                bad.push(
                    f.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                );
                continue;
            }
            match std::fs::read(&f) {
                Ok(bytes) => {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.clip_insert_pptx_bytes_into_index(&name, &bytes);
                }
                Err(e) => {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.say(craft_i18n::fmt(
                        tr("读取「{name}」失败：{e}"),
                        &[("name", name.as_str()), ("e", e.to_string().as_str())],
                    ));
                }
            }
        }
        if !bad.is_empty() {
            self.say(format!("{} 不是可导入的 PPT 文件，已跳过", bad.join("、")));
        }
    }

    fn clip_paste_into_index_inner(
        &mut self,
        split_into_blocks: bool,
        at: Option<usize>,
    ) {
        let Some(bytes) = self.clip_source_bytes() else {
            return;
        };
        self.clip_paste_bytes_into_index(&bytes, split_into_blocks, at);
    }

    /// The entry-insertion body the index detail's FRAGMENT
    /// routes land through (clipboard paste, strip paste):
    /// the duplicate guard, the entry derivation and the
    /// commit at `at`.
    ///
    /// ALIGNMENT CLOSED (user layered-paste caliber
    /// 2026-12-02, deviation 1): the per-page form runs
    /// through the SAME shared backend as whole-PPT file
    /// insertion — import_deck_pinned_entries with the
    /// fragment bytes as the 「剪贴板.pptx」 deck. Pages land
    /// in the page library through the import channel
    /// (deduped; a page the library already holds resolves
    /// to the version that holds it, history included) and
    /// every entry PINS that resolved version. The fragment
    /// route no longer publishes fresh blocks per page, so
    /// the same gesture — file or fragment — lands the same
    /// way. The backend's failure caliber is atomic and is
    /// said as 粘贴失败：… here, this body's standing voice.
    /// The whole form keeps its ruled shape (the fragment
    /// publishes as ONE multi-page block — the 整组 caliber
    /// the #30 wall's whole-form button also runs), but its
    /// entry now pins the version the publish created
    /// instead of following latest: every entry this body
    /// writes is a pinned reference. The seam / selection
    /// landing (the callers' `at`) and the same-order
    /// duplicate guard below stay at this layer.
    fn clip_paste_bytes_into_index(
        &mut self,
        bytes: &[u8],
        split_into_blocks: bool,
        at: Option<usize>,
    ) {
        // Duplicate guard (paste phase 2 item 3): the
        // whole segment already sits in this index's
        // flattened page sequence, in order — pasting it
        // again would double it in silence. Checked before
        // anything is published, so a refused paste leaves
        // no orphan blocks.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = self.index_detail_page_ids();
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该索引中（同序），未重复粘贴",
                        frag.len()
                    );
                    return;
                }
            }
        }
        let mut es = self.current_entries();
        let mut seat = at.map(|a| a.min(es.len())).unwrap_or(es.len());
        if split_into_blocks {
            // Per-page form — the shared backend (see the
            // doc above). Its entries are consumed verbatim,
            // in deck order, spliced at the seat; the
            // backend's whole-deck `duplicate` report is the
            // overview creation's concern, not this
            // landing's (the file route ignores it too).
            let deck = match self.import_deck_pinned_entries("剪贴板.pptx", bytes) {
                Ok(d) => d,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            if deck.entries.is_empty() {
                self.msg = "粘贴失败：新建内容块暂无可用版本".into();
                return;
            }
            for e in deck.entries {
                es.insert(seat, e);
                seat += 1;
            }
        } else {
            // Whole form — one multi-page block, one entry
            // pinned to the version the publish created.
            let source = self
                .ppt_clip
                .as_ref()
                .map(|m| s(m, "source"))
                .unwrap_or_default();
            let name = if source.is_empty() {
                "剪贴板内容块".to_string()
            } else {
                source
            };
            let Some(nid) = self.publish_bytes_as_unit(bytes, &name, "剪贴板整组成块") else {
                return;
            };
            // Resolve the new block's list item into its
            // entry (the same derivation the insert pick
            // uses), pinned to the version the publish
            // created: the pick's version id, with the
            // semver read off the same rendition latest.
            let list = match self.call_work("GET", "/v1/units", None) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            let items = list
                .get("units")
                .and_then(|u| u.as_array())
                .cloned()
                .unwrap_or_default();
            let item = items.iter().find(|it| {
                it.get("unit")
                    .map(|u| s(u, "id") == nid)
                    .unwrap_or(false)
            });
            let entry = item.and_then(|it| {
                let pick = self.insert_pick_for_item(it)?;
                let latest = it
                    .get("renditions")
                    .and_then(|r| r.as_array())
                    .and_then(|arr| {
                        arr.iter()
                            .find(|r| {
                                r.get("latest").map(|l| l.is_object()).unwrap_or(false)
                            })
                            .and_then(|r| r.get("latest"))
                            .cloned()
                    })
                    .unwrap_or(json!({}));
                Some(json!({
                    "unit_id": pick.unit_id,
                    "rendition_id": pick.rendition_id,
                    "policy": { "locked": { "version_id": pick.version_id } },
                    "locked_semver": s(&latest, "semver"),
                    "excerpt_slots": Value::Null,
                }))
            });
            let Some(entry) = entry else {
                self.msg = "粘贴失败：新建内容块暂无可用版本".into();
                return;
            };
            es.insert(seat, entry);
        }
        self.commit_entries(es, "粘贴条目");
    }

    /// #20 detail landing of a deferred cut (stage 3):
    /// the open index's insertion seam is a COPY seat by
    /// the stage-3 ruling — the cut pages publish into the
    /// index as new blocks through the ordinary body, the
    /// source pages stay, and the record is NOT consumed
    /// (it can still be moved into a block afterwards, and
    /// creating an index must never consume it). The
    /// fragment the record pairs with is the cut pages
    /// (stage 2); the bytes come straight from that
    /// recorded fragment (clip_cut_fragment_bytes,
    /// internalclip fix 2026-12-02) — the landing consumes
    /// the record's OWN pages, never a fresh take.
    pub(super) fn copy_cut_into_index_detail(&mut self, cut: &PendingCut, split_into_blocks: bool) {
        paste_log(
            "clip_paste",
            &format!(
                "deferred cut degrades to copy at index detail: {} pages",
                cut.page_ids.len()
            ),
        );
        let Some(bytes) = self.clip_cut_fragment_bytes() else {
            return;
        };
        let at = self.idx_seam_landing();
        let msg_before = self.msg.clone();
        self.clip_paste_bytes_into_index(&bytes, split_into_blocks, at);
        self.note_cut_degraded_copy(&msg_before);
    }

    /// #20 overview landing of a deferred cut (stage 3):
    /// pasting here creates a NEW index, which by the
    /// stage-3 ruling must never consume the record — the
    /// same degrade as the detail seam: the pages land as
    /// a copy through the ordinary creation, the source
    /// pages stay, the record stands.
    pub(super) fn copy_cut_into_index_overview(
        &mut self,
        cut: &PendingCut,
        split_into_blocks: bool,
    ) {
        paste_log(
            "clip_paste",
            &format!(
                "deferred cut degrades to copy at index overview: {} pages",
                cut.page_ids.len()
            ),
        );
        let Some(bytes) = self.clip_cut_fragment_bytes() else {
            return;
        };
        let msg_before = self.msg.clone();
        self.paste_into_index_overview(&bytes, split_into_blocks);
        self.note_cut_degraded_copy(&msg_before);
    }

    /// The degrade note for a cut pasted into an index
    /// (stage 3): the landing bodies speak their failures
    /// into msg （粘贴失败… / …未重复… / the no-library
    /// refusal) and their successes through the commit
    /// summary, which moves msg. When msg moved and names
    /// no failure, the paste landed — append the part the
    /// summary cannot know: this was a cut, handled as a
    /// copy, and the record still stands.
    fn note_cut_degraded_copy(&mut self, msg_before: &str) {
        if self.msg != msg_before
            && !self.msg.starts_with("粘贴失败")
            && !self.msg.contains("未重复")
            && !self.msg.contains("无法保存到索引")
        {
            self.say("剪切到索引按复制处理：源页保留，待剪切未消费");
        }
    }

    /// Paste landing on the index overview (#20, paste plan
    /// §3 #7; extended by the user caliber of 2026-12-02 —
    /// 「复制一整个 PPT 文件，或者 PPT 内的某几页，粘贴进来，
    /// 成为一个新的索引」): the overview has no page sequence
    /// of its own, so a paste is always a creation — the
    /// pages land in the page library and become a NEW index
    /// in page order, scoped company like the combine path's
    /// creation. Both paste entries land here: Ctrl+V (always
    /// the per-page form, resolved through the shared import
    /// backend — pages import folder-less into 未分类 and
    /// each entry pins the version the import resolved) and
    /// the deck-bar buttons (their own split flag — the
    /// 整组 form publishes the fragment as ONE multi-page
    /// block homed in 未分类 and the index holds its single
    /// entry). The index's folder home is the sidebar folder context,
    /// captured the way act_new_index captures it: a real
    /// folder is an explicit choice and becomes the home;
    /// 全部 / 未分类 (None / Some("")) fall through to
    /// folder_id None （未分类）. The name takes the
    /// clipboard's source label when it names one (a bridge
    /// capture reads 「PowerPoint 剪贴板」). On success the
    /// paste lands on the new index's detail — the landing
    /// the create-index confirm takes.
    pub(super) fn paste_into_index_overview(
        &mut self,
        bytes: &[u8],
        split_into_blocks: bool,
    ) {
        // Architecture guard (user ruling 2026-12-02): with
        // no local library open, a paste here would create
        // the index — and, on the whole-form branch below,
        // publish its block — on the server. Index content
        // must never touch the server, so the landing refuses
        // as a whole, before any branch can write. The
        // per-page branch is covered by the shared backend's
        // own refusal as well; this gate is what stops the
        // whole-form publish path (which never calls the
        // backend) and the local duplicate lookup that
        // precedes it, and it keeps the refusal to one
        // message for every form.
        if self.local.is_none() {
            self.msg = tr("本地库未打开，无法保存到索引（请重启启幕或检查本地库状态）").to_string();
            return;
        }
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        // Resolve the fragment into the new index's entries;
        // the two forms resolve differently (see each branch)
        // and share only the creation tail below.
        let entries: Vec<Value> = if split_into_blocks {
            // Per-page form — the shared index-PPT backend
            // (indexseam A-line, importing.rs): the fragment
            // runs through the PPT import channel, whose stage
            // 1 registers every page as a content-addressed
            // entity in the page library (folder-less —
            // 未分类; a page the library already holds is
            // reused, never stored twice; a page held by an
            // older version resolves to THAT version), and
            // every page comes back as an entry PINNED to the
            // version the import resolved it to. Consumed
            // verbatim — this landing never re-derives
            // entries, and the backend's failure caliber is
            // atomic (no per-page partial success).
            let resolved =
                match self.import_deck_pinned_entries("剪贴板.pptx", bytes) {
                    Ok(r) => r,
                    Err(e) => {
                        self.msg = if e.starts_with("导入失败") {
                            e
                        } else {
                            format!("粘贴失败：{e}")
                        };
                        return;
                    }
                };
            // Whole-deck duplicate, reported by the backend's
            // staged open on RESOLVED page sequences: the same
            // sequence already lives in an index, so minting
            // this one would twin it in silence — refused,
            // with the existing index named (the caliber the
            // fingerprint seq guard set for this landing; the
            // pasted pages themselves stay imported — the
            // import channel's landing is the library's,
            // independent of this index).
            if let Some(dup) = &resolved.duplicate {
                self.msg = format!(
                    "同样的页序已存在索引「{}」，未重复新建",
                    s(dup, "index_name")
                );
                return;
            }
            resolved.entries
        } else {
            // Whole form: the fragment publishes as ONE
            // multi-page block homed in 未分类
            // (clip_paste_into_index's whole-form naming and
            // note) and the index holds its single entry,
            // derived the way the insert pick derives it. The
            // fingerprint sequence guard stays on this form:
            // a fragment whose page sequence exactly matches
            // an existing index's must not silently become a
            // second index of the same deck (paste phase 2
            // item 3, plan §4.4).
            if let Some(name) = self.seq_fp_duplicate_name(bytes) {
                self.msg = format!("同样的页序已存在索引「{name}」，未重复新建");
                return;
            }
            let block_name = if source.is_empty() {
                "剪贴板内容块".to_string()
            } else {
                source.clone()
            };
            let Some(uid) = self.publish_bytes_as_unit_to(
                bytes,
                &block_name,
                "剪贴板整组成块",
                None,
            ) else {
                // The publish left the failure in self.msg.
                return;
            };
            let list = match self.call_work("GET", "/v1/units", None) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            let items = list
                .get("units")
                .and_then(|u| u.as_array())
                .cloned()
                .unwrap_or_default();
            let entry = items
                .iter()
                .find(|it| {
                    it.get("unit")
                        .map(|u| s(u, "id") == uid)
                        .unwrap_or(false)
                })
                .and_then(|item| self.insert_pick_for_item(item))
                .map(|pick| {
                    json!({
                        "unit_id": pick.unit_id,
                        "rendition_id": pick.rendition_id,
                        "policy": { "locked": { "version_id": pick.version_id } },
                        "locked_semver": pick.semver,
                        "excerpt_slots": Value::Null,
                    })
                });
            match entry {
                Some(e) => vec![e],
                None => {
                    self.msg = "粘贴失败：新建内容块暂无可用版本".into();
                    return;
                }
            }
        };
        let name = if source.is_empty() || source.contains("剪贴板") {
            "剪贴板索引".to_string()
        } else {
            format!("{source} 剪贴板")
        };
        let group_id =
            self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        // Folder home: the sidebar context at paste time,
        // captured with act_new_index's rule (see the doc
        // comment above).
        let folder_id = self
            .index
            .overview_folder
            .clone()
            .filter(|f| !f.is_empty());
        match self.call_work(
            "POST",
            "/v1/indexes",
            Some(json!({
                "name": name,
                "group_id": group_id,
                "folder_id": folder_id,
                "scope": "company",
                "entries": entries,
            })),
        ) {
            Ok(v) => {
                let new_id = s(&v, "id");
                if !new_id.is_empty() {
                    self.push_undo(
                        format!("粘贴新建索引「{name}」"),
                        UndoAction::CreatedIndex { id: new_id.clone() },
                    );
                }
                self.mark(Change::Units);
                self.mark(Change::Indexes);
                if new_id.is_empty() {
                    self.mark(Change::IndexMeta);
                } else {
                    self.mark_index_meta(&new_id);
                }
                self.flush_dirty_now();
                self.say(format!(
                    "已新建索引「{name}」（{} 个条目）",
                    entries.len()
                ));
                // Land on the new index's detail (the
                // create-index confirm's landing). A failed
                // load leaves its own line in self.msg and
                // the user stays on the overview.
                if !new_id.is_empty() {
                    self.open_index_detail_as(&new_id, "main".into());
                }
            }
            Err(e) => {
                self.msg = format!("新建索引失败：{e}");
            }
        }
    }

    pub(super) fn ix_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row, same pattern as the other folder-tree
        // sidebars (user ruling 2026-11-24).
        self.sr_folder_header(ui, "index");
        let (in_detail, mut selected) = match self.index.stack.top() {
            IndexFrame::Detail(detail) => {
                let folder = self.index_folder_of(&detail.index_id);
                // A folder-less index's home is 未分类: keep the
                // Some("") sentinel so the tree highlights the
                // 未分类 node rather than 全部.
                (true, Some(folder))
            }
            _ => (false, self.index.overview_folder.clone()),
        };
        let previous = selected.clone();
        self.folder_tree(ui, &mut selected, true, "index");
        if in_detail && selected != previous {
            self.index.stack.pop_to(0);
        }
        if !in_detail || selected != previous {
            self.index.overview_folder = selected;
        }
    }

}


impl App {
    /// Switch one index entry to a specific version: picking the latest
    /// restores follow-latest; a historical pick locks the entry.
    pub(super) fn switch_entry_version(
        &mut self,
        pos: usize,
        version_id: &str,
        semver: &str,
        is_latest: bool,
    ) {
        let mut es = self.current_entries();
        if pos >= es.len() {
            return;
        }
        if is_latest {
            es[pos]["policy"] = json!("follow_latest");
            es[pos]["locked_semver"] = Value::Null;
        } else {
            es[pos]["policy"] = json!({ "locked": { "version_id": version_id } });
            es[pos]["locked_semver"] = json!(semver);
        }
        self.commit_entries(es, "切换版本");
    }

    /// Export the open index to a user-chosen file. kind: personal|company
    /// (§3.14 — the server resolves or blocks on personal placeholders).
    pub(super) fn export_index_file(&mut self, index: &Value, kind: &str) {
        let (id, branch, include_notes) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (d.index_id.clone(), d.branch.clone(), d.include_notes),
            _ => return,
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.pptx", s(index, "name")))
            .save_file()
        else {
            return;
        };
        let r = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/export"),
            Some(json!({
                "branch": branch,
                "kind": kind,
                "include_notes": include_notes,
            })),
        );
        match r {
            Ok(v) => {
                if let Some(data) = v.get("data_base64").and_then(|x| x.as_str()) {
                    if let Ok(bytes) = b64d(data) {
                        // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                        self.msg = match std::fs::write(&path, bytes) {
                            Ok(()) => format!(
                                "已导出 {} 页（{}）",
                                v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
                                if kind == "company" {
                                    "公用版"
                                } else {
                                    "个人版"
                                }
                            ),
                            Err(e) => format!("导出失败：{e}"),
                        };
                        self.load_index_detail();
                    }
                }
            }
            Err(e) => self.msg = format!("导出失败：{e}"),
        }
    }

    pub(super) fn insert_order_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut state: InsertOrderState,
    ) -> Option<Overlay> {
        let mut open = true;
        let mut confirmed = false;
        let mut close = false;
        let width = (screen.width() - 64.0).clamp(560.0, 1120.0);
        egui::Window::new("调整顺序")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width - 112.0);
                        ui.label(
                            egui::RichText::new("调整顺序")
                                .strong()
                                .size(19.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{} 项", state.cards.len()))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                        );
                        if dlg_close_x(ui) {
                            close = true;
                        }
                    });
                });
                ui.add_space(12.0);

                let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
                egui::ScrollArea::vertical()
                    .id_salt("insert-order-cards")
                    .max_height((screen.height() - 190.0).max(220.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if state.cards.is_empty() {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    egui::RichText::new("还没有卡片，可返回选择内容块。")
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            });
                            return;
                        }

                        let gap = 14.0;
                        let min_card_w = 210.0;
                        let cols = ((ui.available_width() + gap) / (min_card_w + gap))
                            .floor()
                            .clamp(1.0, 5.0) as usize;
                        let card_w = ((ui.available_width() - gap * (cols - 1) as f32)
                            / cols as f32)
                            .max(120.0);
                        let mut pos = 0;
                        for row in state.cards.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                for (col, card) in row.iter().enumerate() {
                                    let card_pos = pos;
                                    pos += 1;
                                    let item = self.units.iter().find(|item| {
                                        s(
                                            &item.get("unit").cloned().unwrap_or(json!({})),
                                            "id",
                                        ) == card.pick.unit_id
                                    });
                                    let unit = item
                                        .map(|item| item.get("unit").cloned().unwrap_or(json!({})))
                                        .unwrap_or(json!({}));
                                    let title = s(&unit, "name");
                                    let title = if title.is_empty() {
                                        card.pick.unit_id.clone()
                                    } else {
                                        title
                                    };
                                    let maintainer = s(&unit, "maintainer");
                                    let latest = item
                                        .and_then(|item| item.get("renditions"))
                                        .and_then(|r| r.as_array())
                                        .and_then(|arr| {
                                            arr.iter().find(|r| {
                                                s(
                                                    &r.get("rendition")
                                                        .cloned()
                                                        .unwrap_or(json!({})),
                                                    "id",
                                                ) == card.pick.rendition_id
                                            })
                                        })
                                        .and_then(|r| r.get("latest"))
                                        .cloned()
                                        .unwrap_or(json!({}));
                                    let variant = self.card_mine(&maintainer);
                                    let outer = self.std_card(
                                        ui,
                                        StdCard {
                                            width: card_w,
                                            min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                            title: &title,
                                            cover: &card.pick.version_id,
                                            cover_page: 0,
                                            selected: true,
                                            scope: None,
                                            variant,
                                        },
                                        |_, ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                if latest.is_object() {
                                                    chip(
                                                        ui,
                                                        &format!("v{}", s(&latest, "semver")),
                                                        palette_color(ACCENT_DEEP),
                                                        CHIP_BLUE_BG,
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(craft_i18n::fmt(
                                                            tr("{n} 页"),
                                                            &[(
                                                                "n",
                                                                i(&latest, "page_count")
                                                                    .to_string()
                                                                    .as_str(),
                                                            )],
                                                        ))
                                                        .small()
                                                        .color(palette_color(TEXT_WEAK)),
                                                    );
                                                } else {
                                                    ui.label(
                                                        egui::RichText::new(tr("暂无版本"))
                                                            .small()
                                                            .color(palette_color(TEXT_WEAK)),
                                                    );
                                                }
                                            });
                                            ui.horizontal(|ui| {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        chip(
                                                            ui,
                                                            &craft_i18n::fmt(
                                                                tr("第 {n} 项"),
                                                                &[(
                                                                    "n",
                                                                    (card_pos + 1)
                                                                        .to_string()
                                                                        .as_str(),
                                                                )],
                                                            ),
                                                            palette_color(CHIP_GREEN_FG),
                                                            CHIP_GREEN_BG,
                                                        );
                                                    },
                                                );
                                            });
                                        },
                                    );
                                    let rect = outer.response.rect;
                                    card_rects.push((card_pos, rect));
                                    if state.drag == Some(card.id) {
                                        ui.painter().rect_filled(
                                            rect,
                                            6.0,
                                            palette_color(APP_BG).gamma_multiply(0.55),
                                        );
                                    }
                                    if col + 1 < row.len() {
                                        ui.add_space(gap);
                                    }
                                }
                            });
                            ui.add_space(gap);
                        }

                        let now = ui.input(|i| i.time);
                        let primary_down = ui.input(|i| i.pointer.primary_down());
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            state.drag = None;
                            state.press = None;
                        }
                        if let Some(dragged) = state.drag {
                            if primary_down {
                                if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                                    state.drop = card_rects
                                        .iter()
                                        .map(|(pos, rect)| {
                                            (
                                                rect.center().distance_sq(pointer),
                                                *pos + usize::from(pointer.x > rect.center().x),
                                            )
                                        })
                                        .min_by(|a, b| a.0.total_cmp(&b.0))
                                        .map(|(_, target)| target)
                                        .unwrap_or(state.cards.len());
                                }
                                let seam = if state.drop < card_rects.len() {
                                    Some((card_rects[state.drop].1.left() - gap * 0.5, card_rects[state.drop].1))
                                } else {
                                    card_rects.last().map(|(_, rect)| (rect.right() + gap * 0.5, *rect))
                                };
                                if let Some((x, rect)) = seam {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(x, rect.top() + 3.0),
                                            egui::pos2(x, rect.bottom() - 3.0),
                                        ],
                                        egui::Stroke::new(2.0, palette_color(ACCENT)),
                                    );
                                }
                                if let Some(press) = &state.press {
                                    if let Some(pointer) = ui.input(|i| {
                                        i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                                    }) {
                                        let clip = ui.clip_rect();
                                        let mut top_left = pointer - press.grab;
                                        top_left.x = top_left.x.clamp(
                                            clip.left(),
                                            (clip.right() - press.size.x).max(clip.left()),
                                        );
                                        top_left.y = top_left.y.clamp(
                                            clip.top(),
                                            (clip.bottom() - press.size.y).max(clip.top()),
                                        );
                                        let ghost =
                                            egui::Rect::from_min_size(top_left, press.size);
                                        paint_drag_ghost(ui, ghost, &press.title, 1);
                                    }
                                }
                            } else {
                                state.move_card(dragged, state.drop);
                                state.drag = None;
                                state.press = None;
                            }
                        } else {
                            let mut cancel = false;
                            let mut arm = None;
                            if let Some(press) = &mut state.press {
                                match press.gate.update(ui.ctx()) {
                                    LongPressStep::Keep => {}
                                    LongPressStep::Cancel => cancel = true,
                                    LongPressStep::Arm => arm = Some((press.id, press.pos)),
                                }
                            }
                            if cancel {
                                state.press = None;
                            }
                            if let Some((id, drop)) = arm {
                                state.drop = drop;
                                state.drag = Some(id);
                            }
                            if state.press.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                                if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                                    if let Some((pos, rect)) = card_rects
                                        .iter()
                                        .find(|(_, rect)| rect.contains(origin))
                                        .copied()
                                    {
                                        let card = &state.cards[pos];
                                        let item = self.units.iter().find(|item| {
                                            s(
                                                &item.get("unit").cloned().unwrap_or(json!({})),
                                                "id",
                                            ) == card.pick.unit_id
                                        });
                                        let unit = item
                                            .map(|item| item.get("unit").cloned().unwrap_or(json!({})))
                                            .unwrap_or(json!({}));
                                        let title = s(&unit, "name");
                                        let title = if title.is_empty() {
                                            card.pick.unit_id.clone()
                                        } else {
                                            title
                                        };
                                        state.press = Some(InsertOrderPress {
                                            id: card.id,
                                            pos,
                                            title,
                                            gate: LongPressGate::start(now, origin),
                                            grab: origin - rect.min,
                                            size: rect.size(),
                                        });
                                    }
                                }
                            }
                        }
                    });
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("确定")
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(6)
                            .min_size(egui::vec2(76.0, 30.0)),
                        )
                        .clicked()
                    {
                        confirmed = true;
                    }
                    if btn_weak(ui, "取消").clicked() {
                        close = true;
                    }
                });
            });
        if confirmed {
            if let Some(PickState::Insert { selected, .. }) = &mut self.pick {
                *selected = state.picks();
            }
            None
        } else if open && !close {
            Some(Overlay::InsertOrder(state))
        } else {
            None
        }
    }

    /// 新建索引 (the index page's pill button, also its toolbar
    /// slot): jump to the content wall and pick the blocks
    /// there (user ruling 2026-12-02 — the #20.2 create page
    /// is abolished; the pick confirms into the one-step name
    /// dialog and creates the index directly).
    pub(super) fn act_new_index(&mut self) {
        if !self.need_identity_local("新建索引") {
            return;
        }
        // Capture the sidebar folder BEFORE leaving #20: the
        // folder the user was standing in becomes the new
        // index's home (a create started from inside a folder
        // keeps that folder — user ruling 2026-11-24); 全部 /
        // 未分类 (None / Some("")) fall through to None — the
        // default home, 未分类. There is no folder field any
        // more: the entry context IS the choice.
        let entry_folder = self.index.overview_folder.clone();
        if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
            return;
        }
        let folder = entry_folder.filter(|f| !f.is_empty());
        self.pick = Some(PickState::CreateIndex {
            folder,
            anchor: None,
            selected: Vec::new(),
            versions: Vec::new(),
        });
        // The pick face is the wall: any unit detail left open
        // on the content stack folds back to it (the Insert
        // pick's entry discipline), and the navigation lands
        // the wall on its 全部 folder selection so every block
        // is in reach.
        self.close_unit_detail();
        self.navigate_to(Page::Content);
    }

    /// Index content for the overview, detail, or create frame.
    pub(super) fn ix_main_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out, same pattern as the content page:
        // a placeholder overview frame sits in the taken frame's
        // place meanwhile and is never rendered.
        let mut frame = self
            .index
            .stack
            .replace_top(IndexFrame::Overview(OverviewState::default()));
        // #406 above the index detail (user ruling 2026-11-30):
        // a Light pushed by an entry card's thumbnail
        // double-click renders INSTEAD of the detail body —
        // the exact pattern ct_main_body uses above the unit
        // frame. The detail frame goes back on the stack
        // while light_ui runs; the overlay hands itself back
        // when it stays open.
        if matches!(frame, IndexFrame::Detail(_)) {
            if let Some(light_pos) = self
                .overlays
                .iter()
                .rposition(|o| matches!(o, Overlay::Light(_)))
            {
                let modal_above = light_pos + 1 < self.overlays.len();
                self.index.stack.replace_top(frame);
                if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                    let next = ui
                        .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                        .inner;
                    if let Some(back) = next {
                        let at = light_pos.min(self.overlays.len());
                        self.overlays.insert(at, back);
                    }
                }
                return;
            }
        }
        let mut outcome: Option<Option<String>> = None;
        let mut action = None;
        // Both faces narrow the shared frame's right margin
        // to 12 — the content wall's mount form (user ruling
        // 2026-11-30), extended to the overview on the user's
        // 2026-12-02 ruling that the scroll bar ride the
        // content box's right edge, and to the detail face
        // later the same day: the other 10 of the page's
        // 22px right line is each scroll area's right reserve
        // (see their content_margin), which parks the
        // floating scroll bar in the gap at the box's right
        // instead of over the last column. Non-scroll detail
        // content that rides the right line hands the reserve
        // back (the backbar's compensation frame in
        // index_detail, the snapshot faces' header frames),
        // so every painted right edge stays on the 22px line.
        body_frame()
            .inner_margin(egui::Margin {
                left: PAGE_PAD_L as i8,
                right: 12,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| match &mut frame {
                IndexFrame::Detail(st) => {
                    // No in-body crumb row on this page (audit
                    // 2026-11-27 against the rendered prototype:
                    // its #7 editor body starts at the backbar;
                    // the only crumb-like text is the shell
                    // chrome's static path label). Return runs
                    // through the deck bar's back button.
                    if !st.closed {
                        self.index_detail(ui, st, &mut action);
                        self.index_more_dialog(ui.ctx(), st, &mut action);
                        self.index_merge_dialog(ui.ctx(), st, &mut action);
                    }
                    if st.closed {
                        outcome = Some(None);
                    }
                }
                IndexFrame::Overview(ov) => {
                    if let Some(id) = self.index_overview(ui, ov, &mut action) {
                        outcome = Some(Some(id));
                    }
                }
            });

        // Put the frame back before dispatching actions that read or reload it.
        self.index.stack.replace_top(frame);
        match outcome {
            Some(open_after) => {
                self.index.stack.pop();
                if let Some(id) = open_after {
                    self.open_index_detail_as(&id, "main".into());
                }
            }
            None => match action {
                Some(IndexDetailAction::Reload) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.snapshot = None;
                        st.compare = None;
                        st.compare_pick = None;
                    }
                    self.load_index_detail();
                }
                Some(IndexDetailAction::ChangeBranch(branch)) => self.change_index_branch(branch),
                Some(IndexDetailAction::FocusCommit { branch, id }) => {
                    let branch_changed = matches!(
                        self.index.stack.top(),
                        IndexFrame::Detail(st) if st.branch != branch
                    );
                    if branch_changed {
                        self.change_index_branch(branch.clone());
                    }
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        if st.branch == branch {
                            st.view = IndexDetailView::Commits;
                            st.selected_commit = Some(id);
                        }
                    }
                }
                Some(IndexDetailAction::OpenGraphTarget {
                    index,
                    branch,
                    commit,
                }) => {
                    self.open_index_detail_as(&index, branch.clone());
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        if st.index_id == index && st.branch == branch {
                            st.view = if commit.is_some() {
                                IndexDetailView::Commits
                            } else {
                                IndexDetailView::Lineage
                            };
                            st.selected_commit = commit;
                        }
                    }
                }
                Some(IndexDetailAction::OpenUnit(unit_id, entry_pos)) => {
                    let (ret, _unit_name, policy) = match self.index.stack.top() {
                        IndexFrame::Detail(st) => {
                            let re = st
                                .detail
                                .get("resolved_entries")
                                .and_then(|rows| rows.as_array())
                                .and_then(|rows| rows.get(entry_pos));
                            (
                                Some(IndexMaintenanceReturn {
                                    index_id: st.index_id.clone(),
                                    branch: st.branch.clone(),
                                    entry_pos,
                                }),
                                re.and_then(|re| re.get("unit_name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                re.map(|re| {
                                    entry_policy_view(&re["entry"], &re["resolved"])
                                }),
                            )
                        }
                        _ => (None, String::new(), None),
                    };
                    self.close_unit_detail();
                    self.index_maintenance_return = ret;
                    self.open_unit_detail(&unit_id);
                    let opened = matches!(
                        self.content.stack.top(),
                        ContentFrame::Unit(st) if st.unit_id == unit_id
                    );
                    if opened {
                        if let (Some(policy), ContentFrame::Unit(st)) =
                            (policy, self.content.stack.top_mut())
                        {
                            st.entry_policy = Some(policy);
                        }
                        self.page = Page::Content;
                    } else {
                        self.index_maintenance_return = None;
                    }
                }
                Some(IndexDetailAction::Export(kind)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top() {
                        let index = st.detail.get("index").cloned().unwrap_or_default();
                        self.export_index_file(&index, kind);
                    }
                }
                Some(IndexDetailAction::Commit(entries, message)) => {
                    self.commit_entries(entries, message);
                }
                Some(IndexDetailAction::Insert(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    self.pick = Some(PickState::Insert {
                        index_name: self.current_index_name(),
                        at,
                        selected: Vec::new(),
                        replace: None,
                        versions: Vec::new(),
                    });
                    self.close_unit_detail();
                    self.page = Page::Content;
                }
                Some(IndexDetailAction::PasteAt(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    self.clip_paste_into_index_at(at, true);
                }
                Some(IndexDetailAction::InsertPptxAt(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PowerPoint", &["pptx"])
                        .pick_file()
                    {
                        self.clip_insert_pptx_files_into_index(vec![path]);
                    }
                }
                Some(IndexDetailAction::ArmInsertChoice(choice)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = choice;
                        // Arming the strip's choice pins its
                        // seam (B line): the strip the user
                        // clicked is the insertion line until
                        // it is spent or retired. Cancelling
                        // the choice leaves the pin standing —
                        // Esc retires it.
                        if let Some(at) = choice {
                            st.pinned_seam = Some(at);
                        }
                    }
                }
                Some(IndexDetailAction::ActivateSeam(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                        st.entry_anchor = None;
                        st.entry_sel.clear();
                    }
                }
                Some(IndexDetailAction::RePick(pos)) => {
                    self.pick = Some(PickState::Insert {
                        index_name: self.current_index_name(),
                        at: pos,
                        selected: Vec::new(),
                        replace: Some(pos),
                        versions: Vec::new(),
                    });
                    self.close_unit_detail();
                    self.page = Page::Content;
                }
                Some(IndexDetailAction::SwitchVersion(pos, id, semver, is_latest)) => {
                    self.switch_entry_version(pos, &id, &semver, is_latest);
                }
                Some(IndexDetailAction::OpenSnapshot { commit_id, label }) => {
                    let (id, cached) = match self.index.stack.top() {
                        IndexFrame::Detail(st) => (
                            st.index_id.clone(),
                            st.tag_snapshots.get(&commit_id).cloned(),
                        ),
                        _ => (String::new(), None),
                    };
                    if !id.is_empty() {
                        let data = match cached {
                            Some(Ok(v)) => Ok(v),
                            _ => self.fetch_snapshot(&id, &commit_id),
                        };
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            if st.index_id == id {
                                st.tag_snapshots.insert(commit_id.clone(), data.clone());
                                st.snapshot = Some(SnapshotView {
                                    commit_id,
                                    label,
                                    data,
                                });
                                st.compare = None;
                            }
                        }
                    }
                }
                Some(IndexDetailAction::CloseSnapshot) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.snapshot = None;
                    }
                }
                Some(IndexDetailAction::ExportSnapshot) => {
                    self.export_snapshot_file();
                }
                Some(IndexDetailAction::ExportCommitSnapshot { commit_id, label }) => {
                    self.export_commit_snapshot_file(&commit_id, &label);
                }
                Some(IndexDetailAction::OpenCompare { a, b }) => {
                    let id = match self.index.stack.top() {
                        IndexFrame::Detail(st) => st.index_id.clone(),
                        _ => String::new(),
                    };
                    if !id.is_empty() {
                        let a_data = self.fetch_snapshot(&id, &a);
                        let b_data = self.fetch_snapshot(&id, &b);
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            if st.index_id == id {
                                st.compare = Some(CompareView {
                                    a,
                                    b,
                                    a_data,
                                    b_data,
                                });
                                st.compare_pick = None;
                            }
                        }
                    }
                }
                Some(IndexDetailAction::CloseCompare) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.compare = None;
                    }
                }
                None => {}
            },
        }
    }

    /// Render a single index overview card and handle selection / double-click open.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_index_overview_card(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        x: &Value,
        card_w: f32,
        card_h: f32,
        order: &[String],
        my_name: &str,
        main_pairs: &std::collections::HashSet<(String, String)>,
    ) -> Option<String> {
        let mut open = None;
        let xid = s(x, "id");
        let selected = if ov.multi.is_empty() {
            ov.selected.as_deref() == Some(xid.as_str())
        } else {
            ov.multi.contains(&xid)
        };
        let scope = IndexScope::of(x);
        let title = s(x, "name");
        let cover = self.index_covers.get(&xid).cloned().unwrap_or_default();
        let is_history = s(x, "lifecycle") == "history";
        let resp = self.std_card(
            ui,
            StdCard {
                width: card_w,
                min_height: card_h,
                title: &title,
                cover: &cover,
                cover_page: 0,
                selected,
                // No scope tint on the frame (user ruling
                // 2026-12-01, superseding the C05 scope-frame
                // design on this wall): an unselected card
                // wears the same neutral CARD_BORDER as every
                // other wall; the scope reads in the tag-row
                // text and the overview filter dots only.
                scope: None,
                variant: if !my_name.is_empty() && s(x, "maintainer") == my_name {
                    CardVariant::Mine
                } else {
                    CardVariant::Normal
                },
            },
            |app, ui| {
                card_tag_row(ui, None, |ui| {
                    if let Some(tag) = app.index_tags.get(&xid) {
                        chip(
                            ui,
                            &format!("V{tag}"),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                    }
                    // The main-index test reads the
                    // partition's prebuilt pair set (the
                    // per-card folders rescan was O(F) with
                    // two String allocations per folder, per
                    // card, per frame).
                    let home = s(x, "folder_id");
                    let is_main = !home.is_empty()
                        && main_pairs.contains(&(home, xid.clone()));
                    if is_main {
                        chip(
                            ui,
                            tr("主索引"),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                    }
                    match s(x, "lifecycle").as_str() {
                        "history" => chip(
                            ui,
                            tr("历史"),
                            palette_color(TEXT_WEAK),
                            palette_color(CHIP_GRAY_BG),
                        ),
                        "void" => chip(
                            ui,
                            tr("已作废"),
                            palette_color(ROSE),
                            ROSE_SOFT_BG,
                        ),
                        _ => {}
                    }
                    let meta = format!(
                        "{} · {}",
                        scope.label(),
                        s(x, "maintainer")
                    );
                    ui.label(
                        egui::RichText::new(meta)
                            .size(10.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
            },
        );
        let rect = resp.response.rect;
        ov.card_rects.push(rect);
        // The drag machine's geometry: the card's id and its
        // home folder group (the partition's own grouping —
        // folder_id verbatim, empty for the root group). The
        // overview's ONE press is built after the render from
        // this geometry (see index_overview's tail): it
        // serves both drags the wall owns — the in-wall
        // reseat and the move-to-folder filing the sidebar
        // consumes (user ruling 2026-12-02: one press, drop
        // resolved by target).
        ov.drag_rects.push((
            xid.clone(),
            {
                let f = s(x, "folder_id");
                if f.is_empty() { None } else { Some(f) }
            },
            rect,
        ));
        if is_history {
            ui.painter().rect_filled(
                rect,
                6.0,
                palette_color(PANEL_BG).gamma_multiply(0.35),
            );
        }
        // While an overview drag is armed, the cards it
        // carries wear the content wall's armed wash.
        let drag_armed = matches!(&ov.press, Some(p) if p.gate.armed);
        if drag_armed
            && ov
                .press
                .as_ref()
                .is_some_and(|p| p.ids.iter().any(|id| id == &xid))
        {
            ui.painter().rect_filled(
                rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        let click = ui.interact(
            rect,
            ui.scope_id().with(("idx_card", &xid)),
            egui::Sense::click(),
        );
        // The hover text formats lazily — only a card the
        // pointer actually rests on pays the three-parameter
        // format and the time format; every other card used
        // to pay it on every frame for a tooltip that never
        // shows.
        let click = if click.hovered() {
            click.on_hover_text(craft_i18n::fmt(
                tr("双击打开编辑 · {maintainer} · {scope} · {time}"),
                &[
                    ("maintainer", s(x, "maintainer").as_str()),
                    ("scope", scope.label()),
                    ("time", fmt_time(i(x, "created_ms")).as_str()),
                ],
            ))
        } else {
            click
        };
        let stroke = if !selected && (click.hovered() || click.has_focus()) {
            Some(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        } else {
            None
        };
        if let Some(stroke) = stroke {
            ui.painter().rect_stroke(
                rect,
                6.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        // An armed drag owns this gesture: no select, no
        // open — the drop resolves by target after the
        // render (the reseat) or in the sidebar (the
        // filing). Read off the press, or off a live
        // payload: on the release frame the sidebar may
        // already have retired the press, and the payload
        // (read as this pass's snapshot) is what keeps the
        // gesture's last frame from also landing as a click
        // (the showroom card's discipline).
        let idx_armed = drag_armed
            || egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx())
                .is_some_and(|p| p.ids.iter().any(|t| t == &xid));
        if idx_armed {
        } else if click.double_clicked() {
            open = Some(xid);
        } else if click.clicked() {
            // The shared selection model (the content
            // wall's semantics): plain = fresh single,
            // Ctrl/⌘ toggles, Shift ranges over the grid's
            // display order.
            let mods = ui.input(|i| i.modifiers);
            ov.select_click(order, &xid, mods);
        }
        open
    }

    /// The folder set the #20 sidebar selection displays
    /// (user ruling 2026-12-02): selecting a folder shows
    /// its whole subtree — the folder itself plus every
    /// descendant folder of the index scope — with each
    /// folder still sectioned separately downstream (the
    /// partition buckets by folder_id as before, and the
    /// batch38 section order keeps the subtree's relative
    /// DFS order). None (the tree's 全部 row) yields None
    /// here and passes every index; the Some("") 未分类
    /// sentinel yields just the empty id, so folder-less
    /// indexes alone pass, exactly as the strict equality
    /// test read before this ruling. The set is a pure
    /// function of the selection and the folder table, so
    /// the partition cache's key (the selection plus
    /// folders_gen) already covers its invalidation — no
    /// key change. A selection whose folder has left the
    /// table degrades to the singleton set: the strict
    /// behavior for that folder alone.
    fn index_selection_folder_set(
        &self,
        filter: &Option<String>,
    ) -> Option<std::collections::HashSet<String>> {
        let root = filter.as_ref()?;
        let mut set = std::collections::HashSet::new();
        set.insert(root.clone());
        if root.is_empty() {
            // 未分类: the sentinel names the folder-less
            // bucket only — top-level folders carry
            // parent_id "" too and are NOT its children.
            return Some(set);
        }
        let mut frontier = vec![root.clone()];
        while let Some(parent) = frontier.pop() {
            for f in self
                .folders
                .iter()
                .filter(|f| s(f, "scope") == "index" && s(f, "parent_id") == parent)
            {
                let id = s(f, "id");
                if set.insert(id.clone()) {
                    frontier.push(id);
                }
            }
        }
        Some(set)
    }

    /// Membership test against index_selection_folder_set
    /// (None = the 全部 selection, everything passes).
    fn index_selection_folder_ok(
        set: &Option<std::collections::HashSet<String>>,
        folder_id: &str,
    ) -> bool {
        match set {
            None => true,
            Some(set) => set.contains(folder_id),
        }
    }

    /// The overview partition's input key over the current
    /// tables and view state (see OverviewPartitionKey).
    fn overview_partition_key(
        &self,
        hist_open: &std::collections::HashSet<String>,
        filter: &Option<String>,
        my_name: &str,
    ) -> OverviewPartitionKey {
        OverviewPartitionKey {
            indexes_gen: self.indexes_gen,
            folders_gen: self.folders_gen,
            controls: self.index.overview_controls.clone(),
            hist_open: hist_open.clone(),
            filter: filter.clone(),
            my_name: my_name.to_string(),
        }
    }

    /// (Re)build the overview state's partition cache when
    /// its key has moved; a key hit leaves the cached
    /// partition untouched, so an unchanged frame — every
    /// frame of a drag in progress — pays no clone, no
    /// partition and no sort for the display order.
    fn fill_overview_partition(
        &self,
        ov: &mut OverviewState,
        filter: &Option<String>,
        my_name: &str,
    ) {
        let key = self.overview_partition_key(&ov.hist_open, filter, my_name);
        if ov
            .partition_cache
            .as_ref()
            .is_some_and(|c| c.key == key)
        {
            return;
        }
        let folder_set = self.index_selection_folder_set(filter);
        let scoped_items: Vec<Value> = self
            .indexes
            .iter()
            .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
            .filter(|x| self.index.overview_controls.matches_scope(x))
            .cloned()
            .collect();
        let (sections, unpub) = index_controls::partition_overview_indexes(
            &scoped_items,
            &self.folders,
            &self.index.overview_controls,
            &ov.hist_open,
            my_name,
        );
        let order: Vec<String> = sections
            .iter()
            .flat_map(|sec| sec.cards.iter().map(|x| s(x, "id")))
            .chain(unpub.iter().map(|x| s(x, "id")))
            .collect();
        let main_pairs = index_controls::main_index_pairs(&self.folders);
        ov.partition_cache = Some(OverviewPartitionCache {
            key,
            sections,
            unpub,
            order,
            main_pairs,
        });
    }

    /// The #20 overview grid's display order (index ids):
    /// the same list index_overview builds for its
    /// Shift+click ranges — the folder sections' cards in
    /// render order, then the unpublished sink's; in the
    /// relationships face (#21) the filtered items in list
    /// order. The deck bar's wall export reads it to run a
    /// multi-selection in the order the user sees (user
    /// ruling 2026-12-02).
    pub(super) fn index_overview_display_order(&self) -> Vec<String> {
        let filter = self.index.overview_folder.clone();
        // One selection semantics for both faces of the
        // index pages (subtree, see
        // index_selection_folder_set): the relationships
        // list below and the overview partition further
        // down read the same sidebar selection, so they
        // must not disagree about what it covers.
        let folder_set = self.index_selection_folder_set(&filter);
        if self.index.overview_controls.relationships {
            return self
                .indexes
                .iter()
                .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
                .filter(|x| self.index.overview_controls.matches(x))
                .map(|x| s(x, "id"))
                .collect();
        }
        let hist_open = match self.index.stack.top() {
            IndexFrame::Overview(ov) => &ov.hist_open,
            _ => return Vec::new(),
        };
        // The overview's partition cache is this order's
        // single source when its key still holds (the fill
        // in index_overview is the only writer; a stale key
        // falls through to the direct computation below,
        // which is also the cold path before the overview's
        // first frame).
        if let IndexFrame::Overview(ov) = self.index.stack.top() {
            let my_name = self
                .user
                .as_ref()
                .map(|u| s(u, "display_name"))
                .unwrap_or_default();
            let key = self.overview_partition_key(hist_open, &filter, &my_name);
            if let Some(cache) = &ov.partition_cache {
                if cache.key == key {
                    return cache.order.clone();
                }
            }
        }
        let scoped_items: Vec<Value> = self
            .indexes
            .iter()
            .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
            .filter(|x| self.index.overview_controls.matches_scope(x))
            .cloned()
            .collect();
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        let (sections, unpub) = index_controls::partition_overview_indexes(
            &scoped_items,
            &self.folders,
            &self.index.overview_controls,
            hist_open,
            &my_name,
        );
        sections
            .iter()
            .flat_map(|sec| sec.cards.iter().map(|x| s(x, "id")))
            .chain(unpub.iter().map(|x| s(x, "id")))
            .collect()
    }

    /// Landing of an overview index drag on a folder row
    /// (move-to-folder, user ruling 2026-12-02), consumed by
    /// the index scope's folder tree: file every dragged
    /// index into the target folder through the existing
    /// move_index_to_folder route — the very call #20.1's
    /// move dialog applies, one POST per index in drag
    /// order. The filing is a move: each index leaves its
    /// previous folder for the target. Indexes already
    /// filed there stay silent partners; when nothing
    /// actually moves the drop says nothing, exactly like a
    /// same-folder deck drop. A target that is no longer a
    /// folder of the index scope fails honestly and files
    /// nothing; a backend failure mid-batch stops the batch
    /// and reports its error after refreshing, so the wall
    /// shows the true post-state of the indexes that did
    /// move. A fully landed drop registers ONE batch undo
    /// entry (IndexFolderFiled: every moved index's previous
    /// folder), so Ctrl+Z files the whole batch back — the
    /// #20.1 move dialog registers the same way (user ruling
    /// 2026-12-02: index filing lines up with the deck /
    /// inbox / unit filings, which all register).
    pub(super) fn index_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == "index")
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = self.index_folder_of(id);
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        let mut moved = 0usize;
        for (id, _) in &entries {
            match self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/folder"),
                Some(json!({ "folder_id": folder_id.clone() })),
            ) {
                Ok(_) => moved += 1,
                Err(e) => {
                    // The landed subset really moved: it
                    // registers for undo before the failure is
                    // reported, so Ctrl+Z can file back what
                    // the batch managed to land (merge-time
                    // fold-in: the filing lines up with the
                    // other surfaces even on a partial drop).
                    if moved > 0 {
                        let landed: Vec<(String, String)> =
                            entries[..moved].to_vec();
                        self.push_undo(
                            if moved == 1 {
                                tr("把索引移入文件夹").to_string()
                            } else {
                                craft_i18n::fmt(
                                    tr("把 {n} 份索引移入文件夹"),
                                    &[("n", &moved.to_string())],
                                )
                            },
                            UndoAction::IndexFolderFiled {
                                entries: landed,
                            },
                        );
                    }
                    self.refresh_all();
                    self.msg =
                        craft_i18n::fmt(tr("移动失败：{e}"), &[("e", &e)]);
                    return;
                }
            }
        }
        self.push_undo(
            if moved == 1 {
                tr("把索引移入文件夹").to_string()
            } else {
                craft_i18n::fmt(
                    tr("把 {n} 份索引移入文件夹"),
                    &[("n", &moved.to_string())],
                )
            },
            UndoAction::IndexFolderFiled { entries },
        );
        self.refresh_all();
        let name = s(&folder, "name");
        self.msg = if moved == 1 {
            craft_i18n::fmt(
                tr("已把索引移入文件夹「{folder}」"),
                &[("folder", &name)],
            )
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份索引移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }

    /// Index overview: folder-grouped standard cards + inline per-folder
    /// history toggle + separated bottom `我的未公开` sink (spec §§5.5-5.6).
    /// No title bar tops this page (user ruling 2026-11-30:
    /// the page_title_bar that carried the overview title,
    /// folder scope and in-scope count was removed; the
    /// standard part itself stays for #7c's backbar).
    pub(super) fn index_overview(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        action: &mut Option<IndexDetailAction>,
    ) -> Option<String> {
        // Card drag housekeeping (the content wall's shape,
        // on the shared LongPressGate): the overview's ONE
        // press serves both drags this wall owns — the
        // in-wall reseat and the move-to-folder filing (user
        // ruling 2026-12-02: one press, the drop resolved by
        // target). The gate runs here; once armed it sets /
        // keeps warm the ONE payload, IndexFolderDrag: the
        // sidebar's index tree consumes it for the filing,
        // and the wall's own machinery reads it for the
        // abort discipline (Escape clears the payload at
        // pass start) and the cards' click suppression — the
        // reseat resolve itself works off the press state,
        // never the payload, so a second payload type for
        // the wall's internal reads was pure duplication
        // (it was set twice per frame and read back by the
        // same wall that set it). The press itself is
        // created after the scroll render, when this frame's
        // card rects exist; each consumer retires the press
        // it consumes (the folder tree during its render,
        // the resolve after the wall's), and the post-render
        // watch retires whatever is left when the gesture
        // ends, so a release nobody consumed is a cancel.
        enum IndexPressStep {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut ov.press {
            None => IndexPressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => IndexPressStep::Keep,
                LongPressStep::Cancel => IndexPressStep::Cancel,
                LongPressStep::Arm => IndexPressStep::Arm,
            },
        };
        match step {
            IndexPressStep::Cancel => ov.press = None,
            IndexPressStep::Arm => {
                if let Some(press) = &ov.press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        IndexFolderDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            IndexPressStep::Keep => {}
        }
        if let Some(press) = &ov.press {
            if press.gate.armed {
                // Keep the payload warm every frame, the
                // way dnd_drag_source does for its own drags.
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    IndexFolderDrag {
                        ids: press.ids.clone(),
                    },
                );
                // No ghost here: the wall resolve paints the
                // drag ghost after the render, over the cards
                // (same grip, same inks, clamped to the wall);
                // a second painting from the housekeeping was
                // covered by the cards or clipped everywhere
                // else — pure duplication.
            }
        }
        // Escape aborts a drag at the plugin level (the
        // payload is cleared at pass start): mirror that
        // in the press state so the ghost disappears too.
        if matches!(&ov.press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            ov.press = None;
        }
        // Per-frame content rects for the blank-click hit
        // test: the card renderer and the section headers
        // push theirs below.
        ov.card_rects.clear();
        ov.drag_rects.clear();
        ov.block_rects.clear();
        let filter = self.index.overview_folder.clone();
        let folder_set = self.index_selection_folder_set(&filter);
        // No leading spacers (top-height unification, user
        // ruling 2026-11-28): the overview's first section head
        // follows the frame top directly — the two add_spaces
        // that stood here ate the ix frame's tightened 12pt
        // top and then some.
        if self.deep_source == Some(Page::Home) {
            ui.horizontal(|ui| {
                if text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0) {
                    self.deep_source = None;
                    self.page = Page::Home;
                }
            });
            ui.add_space(6.0);
        }
        if self.index.overview_controls.relationships {
            let items: Vec<Value> = self
                .indexes
                .iter()
                .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
                .filter(|x| self.index.overview_controls.matches(x))
                .cloned()
                .collect();
            if items.is_empty() {
                ov.selected = None;
                ov.multi.clear();
                ui.label(egui::RichText::new(tr("当前筛选下没有索引")).color(palette_color(TEXT_WEAK)));
                return None;
            }
            self.index_overview_relationships(ui, ov, &items, action);
            return None;
        }
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        // The display partition comes from the overview's
        // cache (see OverviewPartitionCache): while its key
        // holds, this frame reuses the partition verbatim —
        // no clone of the index table, no repartition, no
        // sort. The cache is taken out for the render (the
        // render borrows the state mutably throughout) and
        // restored at the end; a history toggle flipped
        // mid-render changes the key, so the restored entry
        // simply misses on the next frame, exactly when the
        // pre-cache code would have recomputed too.
        self.fill_overview_partition(ov, &filter, &my_name);
        let cache = ov
            .partition_cache
            .take()
            .expect("partition cache filled above");
        if cache.sections.is_empty() && cache.unpub.is_empty() {
            ov.partition_cache = Some(cache);
            ov.selected = None;
            ov.multi.clear();
            ui.label(egui::RichText::new(tr("当前筛选下没有索引")).color(palette_color(TEXT_WEAK)));
            return None;
        }
        let active_only = self.index.overview_controls.is_active_only();
        // Display order for Shift+click ranges: the
        // sections' cards in render order, then the
        // unpublished sink's — the partition's own order.
        let order: &[String] = &cache.order;
        let sections = &cache.sections;
        let unpub = &cache.unpub;
        let main_pairs = &cache.main_pairs;
        // Row virtualization (the content wall's FLOW
        // discipline, on this wall's constant row height):
        // at FLOW_VIRTUALIZE_MIN cards or more, a card row
        // whose rect misses the visible band — the scroll
        // viewport widened by one screenful above and below
        // — is one equal-height spacer instead of built
        // cards. A spacer row registers no card geometry:
        // its cards cannot be pressed and no seam target
        // reads them, exactly as on the content wall.
        // Anything not yet measured builds for real, so the
        // first frames render exactly like the plain wall;
        // below the threshold the wall takes the plain path.
        let total_cards: usize = sections
            .iter()
            .map(|sec| sec.cards.len())
            .sum::<usize>()
            + unpub.len();
        let virt = total_cards >= FLOW_VIRTUALIZE_MIN;
        let mut open = None;
        egui::ScrollArea::vertical()
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to this wall
            // 2026-12-02): the floating scroll bar allocates
            // no layout width and paints over the content's
            // right edge, so this 10pt right content margin
            // parks the bar in the gap the overview mount's
            // narrowed frame margin leaves (12 + 10 = the
            // page's 22px right line). The grid's right edge
            // stays on that line, bar or no bar, and the
            // content width — hence the card math and the
            // virtualization calibration — is exactly what
            // it was at the full 22 margin.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            let avail = ui.available_width();
            // The wall's horizontal extent, for the folder
            // sections' block regions (the drag machine's
            // block fallback spans the wall, as the content
            // wall's folder blocks span its flow).
            let wall_clip = ui.clip_rect();
            // The virtualization band: the visible band of
            // the scroll viewport, widened by one screenful
            // above and below (the content wall's band).
            let band = egui::Rect::from_min_max(
                egui::pos2(wall_clip.min.x, wall_clip.min.y - wall_clip.height()),
                egui::pos2(wall_clip.max.x, wall_clip.max.y + wall_clip.height()),
            );
            if (ov.row_h_ppp - ui.ctx().pixels_per_point()).abs() > 0.001 {
                ov.row_h_cal.clear();
                ov.row_h_ppp = ui.ctx().pixels_per_point();
            }
            // The vertical layout's trailing spacing after
            // each row widget: a built row's cursor advance
            // is its height plus this, which is how the row
            // height is measured for the spacers.
            let row_gap = ui.spacing().item_spacing.y;
            // Column count follows the #211 standard (user
            // ruling 2026-11-30: the #6 and #7 card widths take
            // #211 as the standard): the divisor is
            // showroom_columns' 280 minimum plus the 12 gap, so
            // the count is the #211 count, and with the ring
            // back-out below the PAINTED minimum is 280 -- the
            // width a #211 tile allocates outright.
            let per_row = ((avail + 12.0) / 292.0).floor().max(1.0);
            let per_row_n = (per_row as usize).max(1);
            // A painted wall card is its content width plus
            // the flush frame's 2×1.5 stroke ring (egui
            // Frame::widget_rect), so the content width backs
            // the ring out in full: per_row painted cards plus
            // the 12px gaps between them then total avail, and
            // the grid's right edge lands on the content
            // box's right edge (user ruling 2026-11-30).
            let card_w = ((avail + 12.0) / per_row - 15.0).floor().max(3.0);
            let cover_h = card_w * 9.0 / 16.0;
            let card_h = cover_h + CARD_BODY_H;
            for (idx_sec, sec) in sections.iter().enumerate() {
                if idx_sec > 0 {
                    ui.add_space(6.0);
                }
                let sec_hdr = ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&sec.label)
                            .strong()
                            .size(13.5)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.label(
                        egui::RichText::new(format!("· {} 份", sec.active_count))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    if active_only && sec.history_count > 0 {
                        let expanded = ov.hist_open.contains(&sec.key);
                        let label = if expanded {
                            format!("历史（{}）· 收起", sec.history_count)
                        } else {
                            format!("历史（{}）", sec.history_count)
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(label)
                                        .size(11.5)
                                        .color(palette_color(if expanded {
                                            ACCENT_DEEP
                                        } else {
                                            TEXT_WEAK
                                        })),
                                )
                                .fill(if expanded {
                                    CHIP_BLUE_BG
                                } else {
                                    palette_color(CHIP_GRAY_BG)
                                })
                                .corner_radius(4),
                            )
                            .clicked()
                        {
                            if expanded {
                                ov.hist_open.remove(&sec.key);
                            } else {
                                ov.hist_open.insert(sec.key.clone());
                            }
                        }
                    }
                });
                ov.card_rects.push(sec_hdr.response.rect);
                let drag_mark = ov.drag_rects.len();
                // The section's grid bottom over built AND
                // spacer rows alike (a spacer row's bottom is
                // its top plus the calibrated height), so the
                // block region below spans the whole grid
                // even where virtualization skipped the cards.
                let mut grid_bottom = sec_hdr.response.rect.bottom();
                for row in sec.cards.chunks(per_row_n) {
                    let top = ui.cursor().min.y;
                    let known_h = ov.row_h_cal.get(&card_h.to_bits()).copied();
                    let spacer = virt && known_h.is_some_and(|h| {
                        !band.intersects(egui::Rect::from_min_size(
                            egui::pos2(band.min.x, top),
                            egui::vec2(band.width(), h),
                        ))
                    });
                    if spacer {
                        let h = known_h.expect("spacer implies a measured height");
                        ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), h),
                            egui::Sense::hover(),
                        );
                        grid_bottom = grid_bottom.max(top + h);
                    } else {
                        ui.horizontal_top(|ui| {
                            for x in row {
                                if let Some(hit) = self.render_index_overview_card(
                                    ui,
                                    ov,
                                    x,
                                    card_w,
                                    card_h,
                                    order,
                                    &my_name,
                                    main_pairs,
                                ) {
                                    open = Some(hit);
                                }
                            }
                        });
                        // Calibrate this card height from the
                        // built row's advance (its height plus
                        // the layout's trailing spacing).
                        let measured = ui.cursor().min.y - top - row_gap;
                        if measured > 0.0 {
                            ov.row_h_cal.insert(card_h.to_bits(), measured);
                            grid_bottom = grid_bottom.max(top + measured);
                        }
                    }
                }
                // The section's block region for the drag
                // machine: from the header's top to the
                // section's last card bottom (the header's
                // own bottom when the section shows no
                // cards), spanning the wall.
                let sec_folder: Option<String> = if sec.key == "__root__" {
                    None
                } else {
                    Some(sec.key.clone())
                };
                let mut block_bottom = grid_bottom;
                for (_, _, r) in &ov.drag_rects[drag_mark..] {
                    block_bottom = block_bottom.max(r.bottom());
                }
                ov.block_rects.push((
                    sec_folder,
                    egui::Rect::from_min_max(
                        egui::pos2(wall_clip.left(), sec_hdr.response.rect.top()),
                        egui::pos2(wall_clip.right(), block_bottom),
                    ),
                ));
                ui.add_space(4.0);
            }
            if !unpub.is_empty() {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(palette_color(CHIP_GRAY_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        let unpub_hdr = ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(tr("我的未公开"))
                                    .strong()
                                    .size(13.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("· {n} 份（仅自己可见）"),
                                    &[("n", unpub.len().to_string().as_str())],
                                ))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        });
                        ov.card_rects.push(unpub_hdr.response.rect);
                        ui.add_space(6.0);
                        // This frame's content width is narrower
                        // than the scroll area's by the frame's
                        // own footprint (12+12 margins + 2×1.0
                        // stroke ring — ui.available_width()
                        // here already reflects it): size its
                        // grid from THIS width, with the same
                        // ring back-out as the outer grid, so the
                        // frame's painted right edge lands on
                        // the title bar's line too.
                        let inner_avail = ui.available_width();
                        let inner_card_w =
                            ((inner_avail + 12.0) / per_row - 15.0)
                                .floor()
                                .max(3.0);
                        let inner_card_h = inner_card_w * 9.0 / 16.0 + CARD_BODY_H;
                        for row in unpub.chunks(per_row_n) {
                            // The sink's rows virtualize on
                            // the same band and discipline as
                            // the sections', calibrated on the
                            // sink's own card height.
                            let top = ui.cursor().min.y;
                            let known_h =
                                ov.row_h_cal.get(&inner_card_h.to_bits()).copied();
                            let spacer = virt && known_h.is_some_and(|h| {
                                !band.intersects(egui::Rect::from_min_size(
                                    egui::pos2(band.min.x, top),
                                    egui::vec2(band.width(), h),
                                ))
                            });
                            if spacer {
                                let h = known_h
                                    .expect("spacer implies a measured height");
                                ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), h),
                                    egui::Sense::hover(),
                                );
                            } else {
                                ui.horizontal_top(|ui| {
                                    for x in row {
                                        if let Some(hit) = self.render_index_overview_card(
                                            ui,
                                            ov,
                                            x,
                                            inner_card_w,
                                            inner_card_h,
                                            order,
                                            &my_name,
                                            main_pairs,
                                        ) {
                                            open = Some(hit);
                                        }
                                    }
                                });
                                let measured =
                                    ui.cursor().min.y - top - row_gap;
                                if measured > 0.0 {
                                    ov.row_h_cal
                                        .insert(inner_card_h.to_bits(), measured);
                                }
                            }
                        }
                    });
            }
            // Blank click clears the selection (the
            // shared wall model).
            if blank_click_clear(ui, &ov.card_rects) {
                ov.selected = None;
                ov.multi.clear();
            }
        });
        // A fresh primary press on a card starts the
        // overview drag's long-press watch (the gate
        // housekeeping at this function's top arms it).
        // Created here, after the render, because this wall
        // collects its card geometry centrally into
        // drag_rects — the press must name a real-built card,
        // the same reason the content wall creates its press
        // against real-built cards only. A press while
        // another is live, or while a pick is running, never
        // starts.
        if ov.press.is_none()
            && self.pick.is_none()
            && ui.input(|i| i.pointer.primary_pressed())
        {
            let pos = ui.input(|i| i.pointer.interact_pos());
            if let Some(pos) = pos {
                if let Some((pid, pfolder, prect)) = ov
                    .drag_rects
                    .iter()
                    .find(|(_, _, r)| r.contains(pos))
                    .map(|(id, f, r)| (id.clone(), f.clone(), *r))
                {
                    // The dragged set: the wall's effective
                    // selection when the pressed card belongs
                    // to it, else the pressed card alone — in
                    // display order, and restricted to the
                    // pressed card's home folder group: seats
                    // exist only inside a folder partition, so
                    // members homed elsewhere do not travel
                    // (their move is a rehome, another
                    // gesture's business).
                    let targets = ov.targets();
                    let ids: Vec<String> = if targets.iter().any(|t| t == &pid) {
                        order
                            .iter()
                            .filter(|id| {
                                targets.contains(id)
                                    && self.index_home_folder(id) == pfolder
                            })
                            .cloned()
                            .collect()
                    } else {
                        vec![pid.clone()]
                    };
                    if !ids.is_empty() {
                        let title = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == pid)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        let now = ui.input(|i| i.time);
                        ov.press = Some(IndexPress {
                            ids,
                            title,
                            folder: pfolder,
                            gate: LongPressGate::start(now, pos),
                            grab: pos - prect.min,
                            size: prect.size(),
                        });
                    }
                }
            }
        }
        self.index_overview_drag_resolve(ui, ov, order);
        // The press watch ends with the gesture.
        if !ui.input(|i| i.pointer.primary_down()) {
            ov.press = None;
        }
        // The partition cache goes back for the next frame
        // (and for the deck bar's display-order read below
        // this render in the same frame).
        ov.partition_cache = Some(cache);
        open
    }

    /// An index's home folder group for the overview drag:
    /// its folder_id verbatim — None for the folder-less root
    /// group (the partition's own grouping: a dangling
    /// folder_id is its own group there, and it is here too).
    pub(super) fn index_home_folder(&self, id: &str) -> Option<String> {
        let f = self
            .indexes
            .iter()
            .find(|x| s(x, "id") == id)
            .map(|x| s(x, "folder_id"))
            .unwrap_or_default();
        if f.is_empty() {
            None
        } else {
            Some(f)
        }
    }

    /// The overview drag's drop resolution, run after the
    /// overview render with this frame's card geometry — the
    /// content wall's card_drag_resolve shape, on the shared
    /// drag machine: the seam target and its painting are
    /// drag::drag_seam_target / drag::paint_drag_seam (the
    /// very functions #30's resolve calls), the ghost is
    /// drag::paint_drag_ghost over drag::drag_ghost_rect.
    /// The one local difference is the landing: the seat is
    /// restricted to the pressed card's home folder group (a
    /// reseat never rehomes — cross-folder travel is the
    /// folder tree's drag), and the drop calls the indexes'
    /// reseat route instead of the units' move.
    pub(super) fn index_overview_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        order: &[String],
    ) {
        let Some(press) = ov.press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        let Some(pos) = pos else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let target = drag_seam_target(
            &ov.drag_rects,
            &ov.block_rects,
            pos,
            Some(&press.folder),
        );
        // Seam feedback, in the folder drag's language: a
        // 2pt accent line in the gap at the seat.
        if let Some((folder, before)) = &target {
            paint_drag_seam(ui.painter(), &ov.drag_rects, &[], clip, folder, before);
        }
        // The ghost, painted last so it floats over the
        // wall — a multi-card drag says how many cards are
        // travelling.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if ui.input(|i| i.pointer.any_released()) {
            if let Some((_, before)) = target {
                self.index_drag_reorder(press.ids.clone(), press.folder.clone(), before, order);
            }
        }
    }

    /// Perform an overview drag's reseat: the batch seats in
    /// front of `before` inside its home folder group (None
    /// appends to the group) — card_drag_move's shape, on the
    /// indexes' reseat route. The undo snapshot discipline is
    /// MoveUnits': the reseat renumbers the whole group's
    /// seats, so the pre-image is every index's seat, taken
    /// before the call, with the post-image as the undo's
    /// guard.
    pub(super) fn index_drag_reorder(
        &mut self,
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
        order: &[String],
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        // Already exactly there? Simulate the drop on the
        // group's display order and compare (card_drag_move's
        // no-op gate: a drop that changes nothing makes no
        // call and leaves no undo entry).
        {
            let group: Vec<String> = order
                .iter()
                .filter(|id| self.index_home_folder(id) == folder)
                .cloned()
                .collect();
            let mut next: Vec<String> =
                group.iter().filter(|id| !ids.contains(id)).cloned().collect();
            let at = match &before {
                Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
                None => next.len(),
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == group {
                return;
            }
        }
        if !self.need_identity_local("重排索引") {
            return;
        }
        // Undo snapshot (Ctrl+Z): the reseat renumbers the
        // whole group's seats, so the pre-image is every
        // index's seat, taken before the call.
        let undo_positions = self
            .local
            .as_ref()
            .map(|l| l.undo_snapshot_index_positions());
        let moved = ids.len();
        match self.call_work(
            "POST",
            "/v1/indexes/reorder",
            Some(json!({
                "ids": ids,
                "before_id": before,
            })),
        ) {
            Ok(_) => {
                let n = moved.to_string();
                self.msg = if moved == 1 {
                    tr("已重排索引").to_string()
                } else {
                    craft_i18n::fmt(tr("已重排 {n} 个索引"), &[("n", n.as_str())])
                };
                if let Some(positions) = undo_positions {
                    // Post-image (multi-open §4.5): every
                    // index's seat with the reseat in effect —
                    // the undo entry's guard image, so the
                    // restore can refuse when another window
                    // reseats in between.
                    let post = self
                        .local
                        .as_ref()
                        .map(|l| l.undo_snapshot_index_positions())
                        .unwrap_or_default();
                    let label = if moved == 1 {
                        tr("重排索引").to_string()
                    } else {
                        craft_i18n::fmt(tr("重排 {n} 个索引"), &[("n", n.as_str())])
                    };
                    self.push_undo(label, UndoAction::MoveIndexes { positions, post });
                }
                self.changed(Change::Indexes);
            }
            Err(e) => {
                self.msg = craft_i18n::fmt(tr("重排失败：{e}"), &[("e", e.as_str())]);
            }
        }
    }

    pub(super) fn index_detail(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let detail = st.detail.clone();
        let index = detail.get("index").cloned().unwrap_or(json!({}));
        let resolved = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        // (The folder-coordinate / scope / branch-fork precompute
        // that used to sit here served only the coordbar and
        // lineagebar below; both bars were removed in the
        // 2026-11-27 prototype-render audit — their prototype
        // renderers are dead code that never paints.)

        // ── 1. idx-backbar：索引名称 | flex:1 | 5标签切换 ──────────
        // 对应原型 HTML line 1729–1733，backbar 里不放分支/发布控件，这些在全局工具栏
        let mut edit_commit = false;
        let mut edit_cancel = false;
        // The backbar rides the page's right line (its tab
        // cluster and the repick button are laid out
        // right-to-left against the full width): hand the
        // detail mount's 10pt scroll reserve back — the
        // content wall pick bar's compensation form (user
        // ruling 2026-11-30) — so the bar's right edge stays
        // on the 22px line under the narrowed mount.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                page_title_bar(ui, |ui| {
                        ui.horizontal(|ui| {
                            // 索引名称（双击就地编辑，用户口径
                            // 2026-11-27，与页面文件夹流的 flow_edit 同
                            // 一套：双击进入、Enter/失焦提交、Esc 取消、
                            // 文字垂直居中）。标题栏不再带备注（用户
                            // 2026-12-01 裁定：备注从标题栏删掉——只动
                            // 本栏呈现，备注数据与端点一概不动）。
                            if matches!(st.idx_edit, Some((IdxEditKind::Name, _))) {
                                let (c, x) = self.idx_edit_field(ui, st);
                                edit_commit = c;
                                edit_cancel = x;
                            } else {
                                // Hand-painted name: the galley is
                                // laid out through the Label's own job
                                // path — the strong face survives
                                // verbatim — allocated the full 28px row
                                // height, and painted at the slot's
                                // exact vertical centre (chip()'s
                                // construction; user ruling 2026-12-01:
                                // the title sits vertically centred in
                                // the bar at the area's standard title
                                // size 13.5 — the 2026-11-30
                                // TITLE_NAME_INK_DY eyeball shift, an
                                // estimate made at 17px for the old
                                // 14.5 face, is dropped).
                                // Declared difference from the Label: the
                                // text no longer wraps (chip()'s
                                // no-wrap measure); an over-long name
                                // overflows instead of growing the bar.
                                let name = s(&index, "name");
                                let mut job = std::sync::Arc::unwrap_or_clone(
                                    egui::WidgetText::from(
                                        egui::RichText::new(&name)
                                            .strong()
                                            .size(13.5)
                                            .color(palette_color(TEXT_MAIN)),
                                    )
                                    .into_layout_job(
                                        ui.style(),
                                        egui::FontSelection::Default,
                                        ui.text_valign(),
                                    ),
                                );
                                job.wrap.max_width = f32::INFINITY;
                                let galley = ui.fonts_mut(|f| f.layout_job(job));
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(galley.size().x, 28.0),
                                    egui::Sense::click(),
                                );
                                ui.painter().galley(
                                    egui::pos2(
                                        rect.min.x,
                                        rect.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    palette_color(TEXT_MAIN),
                                );
                                if resp.double_clicked() {
                                    st.idx_edit = Some((IdxEditKind::Name, name));
                                    st.idx_edit_focus = true;
                                }
                            }
                            ui.add_space(8.0);
                            // flex:1 — 把右边的标签推到最右
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                // 「重选页面」（原型 #idxRePickBtn，渲染于
                                // 标签行之后 = 本簇最右）：仅在恰好选中
                                // 一个条目时启用（原型 updateBarAvail：
                                // idxSelEntry >= 0），点击经
                                // PickState::Insert 的 replace 通道为该
                                // 条目重选页面（confirm_insert_pick 替换
                                // 语义，取消则原样不变）。禁用态保留
                                // 按钮与名称（悬停口径由固定栏统一处理）。
                                let repick = match st.entry_targets().as_slice() {
                                    [pos] => Some(*pos),
                                    _ => None,
                                };
                                if ui
                                    .add_enabled(
                                        repick.is_some(),
                                        egui::Button::new(
                                            egui::RichText::new("重选页面").size(12.5),
                                        )
                                        .corner_radius(5)
                                        .min_size(egui::vec2(0.0, 26.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(pos) = repick {
                                        *action = Some(IndexDetailAction::RePick(pos));
                                        return;
                                    }
                                }
                                // 5 标签切换（inline，不另起一行）
                                // 注意：这里只渲染标签按钮行，不调用 index_detail_tabs
                                // 以便与 backbar 在同一行内水平排列
                                let tabs = [
                                    (IndexDetailView::Wall,     "条目图墙"),
                                    (IndexDetailView::Commits,  "提交图"),
                                    (IndexDetailView::Versions, "历史版本"),
                                    (IndexDetailView::Exports,  "导出记录"),
                                    (IndexDetailView::Lineage,  "派生关系"),
                                ];
                                // 右→左渲染，所以逆序
                                for (view, label) in tabs.iter().rev() {
                                    let active = st.view == *view;
                                    let btn = egui::Button::new(
                                        egui::RichText::new(*label)
                                            .size(12.5)
                                            .color(if active {
                                                egui::Color32::WHITE
                                            } else {
                                                palette_color(TEXT_WEAK)
                                            }),
                                    )
                                    .fill(if active { ACCENT } else { egui::Color32::TRANSPARENT })
                                    .corner_radius(5)
                                    .min_size(egui::vec2(0.0, 26.0));
                                    if ui.add(btn).clicked() {
                                        st.view = *view;
                                    }
                                }
                            });
                        });
                    });
            });
        if edit_cancel {
            st.idx_edit = None;
        }
        if edit_commit && self.idx_edit_commit(st) {
            *action = Some(IndexDetailAction::Reload);
        }
        // Snapshot / compare faces (snapshot design §2):
        // while either is open it replaces the tabbed faces
        // below wholesale — the prototype's showOldPage hides
        // every other section. The backbar above stays; the
        // face's own 返回当前版 is the way back.
        if st.snapshot.is_some() || st.compare.is_some() {
            ui.add_space(10.0);
            self.index_snapshot_ui(ui, st, action);
            return;
        }
        // (The backbar's trailing spacers are merged into the
        // single add_space(10) below — top-height unification,
        // user ruling 2026-11-28.)

        // (Removed 2026-11-27, prototype-render audit: the
        // coordbar, the lineagebar and the secondary action bar
        // that used to sit between the backbar and the wall have
        // no counterpart in the rendered prototype — the
        // prototype's renderIdxCoord / renderIdxLineage are dead
        // code whose target elements are never created, and its
        // editor body carries no export / branch row. Exports
        // live in the deck bar and the exports tab; branch
        // creation lives in the commit detail. st.include_notes
        // stays — the export path still consumes it.)

        // ── 5. 标签页内容区（标签按钮已内联在 backbar 中，这里只渲染内容）───────────────
        ui.add_space(10.0);
        if st.view != IndexDetailView::Wall {
            self.index_history_view(ui, st, action);
            return;
        }
        // entry tile wall: horizontal cards, one per row
        let entries: Vec<Value> = resolved
            .iter()
            .filter_map(|row| row.get("entry").cloned())
            .collect();
        if let Some(p) = st.confirm_remove_entry {
            if p >= entries.len() {
                st.confirm_remove_entry = None;
            }
        }
        // Insert strip: the circular + is the page-library
        // picker; the surrounding strip is a paste landing
        // activation only. Keeping the hit targets separate is
        // important: clicking a seam must never accidentally
        // launch page selection (or vice versa).
        // Pinned seam (B line, user ruling 2026-12-02): the
        // strip stays lit and position-less paste lands here
        // until a commit or explicit retirement.
        let insert_bar = |ui: &mut egui::Ui,
                          at: usize,
                          action: &mut Option<IndexDetailAction>,
                          choice: Option<usize>,
                          pinned: bool|
         -> egui::Rect {
            let width = ui.available_width();
            if choice == Some(at) {
                let (rect, _) = ui
                    .allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::hover());
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(rect),
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label("插入条目：");
                            if ui.button("从页面库选").clicked() {
                                *action =
                                    Some(IndexDetailAction::Insert(at));
                            }
                            if ui.button("粘贴剪贴板页到此位").clicked() {
                                *action =
                                    Some(IndexDetailAction::PasteAt(at));
                            }
                            if ui.button(tr("插入 PPT 文件…")).clicked() {
                                *action =
                                    Some(IndexDetailAction::InsertPptxAt(at));
                            }
                            if ui.button("取消").clicked() {
                                *action = Some(
                                    IndexDetailAction::ArmInsertChoice(None),
                                );
                            }
                        });
                    },
                );
                return rect;
            }
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
            paint_insert_affordance(ui, rect, resp.hovered() || pinned);
            // The circular + is a distinct hit target. It alone
            // enters #30 page-pick mode; the surrounding strip
            // only activates this seam for paste / other landing
            // operations (user's #20.1.1 interaction ruling).
            let plus_center = egui::pos2(rect.center().x, rect.center().y);
            let plus_rect = egui::Rect::from_center_size(
                plus_center,
                egui::vec2(24.0, 24.0),
            );
            let plus = ui.interact(
                plus_rect,
                ui.id().with(("index-insert-plus", at)),
                egui::Sense::click(),
            );
            if plus.clicked() {
                *action = Some(IndexDetailAction::Insert(at));
            } else if resp.clicked() {
                *action = Some(IndexDetailAction::ActivateSeam(at));
            }
            plus.on_hover_text("从页面库选择并插入");
            resp.on_hover_text("激活插入位置；可粘贴到此处");
            rect
        };
        // Card rects of this frame (display order) and every
        // content rect (cards + insert bars): the drag and
        // blank-click resolution after the loop reads them, the
        // way the content wall reads its card rects.
        let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut insert_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut content_rects: Vec<egui::Rect> = Vec::new();
        // The entry cards' right edge rides on the same line
        // as the title bar's (user ruling 2026-11-30): the bar
        // is laid out against THIS ui's width, so the card
        // width derives from that same width — not from the
        // scroll area's interior — and the formula subtracts
        // the card frame's whole horizontal footprint (24 of
        // inner margins + the 2×1.5 stroke ring egui's Frame
        // paints around the content rect), so the PAINTED
        // card, not just its content, lands exactly on the
        // content box's right edge.
        // body_w is read against the reserve-compensated
        // width: the mount hands 10 of the right line to the
        // scroll area's reserve below and the backbar's
        // compensation frame hands it back, so the width the
        // title bar and these cards are laid out against is
        // the available width minus the reserve — every card
        // number below is unchanged, and the painted card
        // still lands exactly on the content box's right
        // edge (now the interior edge, 12 mount + 10
        // reserve in from the column's right).
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt(&st.index_id)
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to this wall
            // 2026-12-02 with the detail face): parks the
            // floating scroll bar in the gap the detail
            // mount's narrowed frame margin leaves (12 + 10
            // = the page's 22px right line).
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
            let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
            let column_gap = 16.0;
            let cover_width = ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0);
            // 用户 2026-11-30 真机反馈：卡内内容改占满内宽（原先钉死在
            // columns_width 并居中，宽屏时左右各空出上百 px），故不再
            // 计算 columns_width，set_min_width/set_width 直接用
            // card_inner_width。
            let thumb_gap = ui.spacing().item_spacing.x;
            let first_insert =
                insert_bar(ui, 0, action, st.insert_choice, st.pinned_seam == Some(0));
            insert_rects.push((0, first_insert));
            content_rects.push(first_insert);
            for (pos, re) in resolved.iter().enumerate() {
                let entry = re.get("entry").cloned().unwrap_or(json!({}));
                let ver = re.get("resolved").cloned().unwrap_or(Value::Null);
                let locked = entry
                    .get("policy")
                    .map(|p| p.get("locked").is_some())
                    .unwrap_or(false);
                let eff_pages = index_controls::entry_effective_pages(&entry, &ver);
                let rid = s(&entry, "rendition_id");
                // #20.1.1 language narrowing (user ruling
                // 2026-12-03): the quick strip offers only
                // the entry's own language line — the
                // all-versions window narrows the same set
                // the same way (main.rs all_versions_ui).
                let versions = narrow_versions_to_line(
                    st.unit_versions.get(&rid).map(|v| &v[..]).unwrap_or(&[]),
                    &ver,
                    st.unit_rendition_lang
                        .get(&rid)
                        .map(|x| x.as_str())
                        .unwrap_or(""),
                    &s(&entry, "lang"),
                );
                let mut blocked_rects: Vec<egui::Rect> = Vec::new();
                let frame_resp = card_frame_square()
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                    // 用户 2026-11-30：内容占满卡内宽，左缩略图贴左内缘。
                    ui.set_min_width(card_inner_width);
                    ui.set_min_height(220.0);
                    // 用户裁定 2026-12-01：条目标题改左对齐。
                    // vertical_centered 的横轴是 Center，会把卡身
                    // 横轴往中间带；换成普通 vertical（横轴 Min =
                    // 左），纵轴 main_align 两者同为 Center，卡内
                    // 竖向居中不变，封面列排版不受影响。
                    ui.vertical(|ui| {
                    ui.set_width(card_inner_width);
                    ui.horizontal(|ui| {
                        // LEFT — the current version's page
                        // tiles wrap inside the cover column, as in
                        // the prototype, instead of being squeezed
                        // into one unreadable row.
                        ui.vertical(|ui| {
                            ui.set_width(cover_width);
                            if ver.is_object() {
                                let vid = s(&ver, "id");
                                let total = i(&ver, "page_count").max(0) as usize;
                                let n = total.clamp(1, 8);
                                let columns = if n == 1 {
                                    1
                                } else {
                                    ((cover_width + thumb_gap) / 190.0)
                                        .floor()
                                        .max(1.0) as usize
                                };
                                let tile_w = if columns == 1 {
                                    cover_width
                                } else {
                                    (cover_width - thumb_gap * (columns - 1) as f32)
                                        / columns as f32
                                };
                                for row in (0..n).step_by(columns) {
                                    if row > 0 {
                                        ui.add_space(thumb_gap);
                                    }
                                    ui.horizontal(|ui| {
                                        for page in row..(row + columns).min(n) {
                                            // User ruling 2026-11-30: a
                                            // left tile double-click opens
                                            // #406 at that page of the
                                            // resolved version. The tile
                                            // rect joins blocked_rects so
                                            // the card-level click does
                                            // not also fire; a single
                                            // click gains no behavior.
                                            let tile_resp = self.thumb_response(
                                                ui, &vid, page, tile_w, false,
                                            );
                                            blocked_rects.push(tile_resp.rect);
                                            if tile_resp.double_clicked() {
                                                // Bind data rides along
                                                // (language module phase 1,
                                                // PLAN §2.6): read directly
                                                // for the entry's unit.
                                                let (bindings, targets, cur_lang) = self
                                                    .light_bind_data(
                                                        &s(&entry, "unit_id"),
                                                        &s(&ver, "id"),
                                                    );
                                                self.overlays.retain(|o| {
                                                    !matches!(o, Overlay::Light(_))
                                                });
                                                self.overlays.push(Overlay::Light(
                                                    LightState {
                                                        unit_id: s(&entry, "unit_id"),
                                                        version: ver.clone(),
                                                        slot: page,
                                                        pages: light_pages_of(&ver),
                                                        index: page,
                                                        ctx: LightCtx::Plain,
                                                        bindings,
                                                        targets,
                                                        target_index: 0,
                                                        note_edit: None,
                                                        note_edit_focus: false,
                                                        note_mine: false,
                                                        my_note: None,
                                                        my_note_key: None,
                                                        variants: None,
                                                        variants_for: None,
                                                        cur_lang,
                                                        main_lang: None,
                                                        rail_press: None,
                                                        module_sel: None,
                                                        plus_pending: None,
                                                        bind_cut: None,
                                                        lang_menu_open: false,
                                                        lang_input: String::new(),
                                                    },
                                                ));
                                            }
                                        }
                                    });
                                }
                            } else {
                                ui.label("无版本");
                            }
                        });
                        ui.add_space(column_gap);
                        ui.vertical(|ui| {
                            // 用户 2026-11-30：右列吃满剩余宽度，右缘贴卡
                            // 右内缘，与左侧同为 12px，左右对称。
                            ui.set_width((card_inner_width - cover_width - column_gap).max(0.0));
                            // 用户裁定 2026-11-30：保持最新按钮只写
                            // 「保持最新」四字，不再拼接最新版本号
                            // （版本号只出现在左侧版本锁定标签上）。
                            let follow_label = "保持最新".to_string();
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                chip(
                                    ui,
                                    &format!("{}", pos + 1),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                );
                                let title_w = (ui.available_width() - 150.0).clamp(72.0, 220.0);
                                // 标题显式左对齐（用户裁定 2026-12-01）：
                                // 不随外层布局的对齐口径漂移。容器不能用
                                // add_sized：它内部写死 centered_and_justified
                                // 布局，文字比盒窄时被整体居中，Label 的 halign
                                // 管不到这一层（bf2b7108 的外层 vertical 与
                                // halign 两处旧改因此全部落空）；这里用左对齐
                                // 布局的定宽容器承 Label，盒宽预算不变。
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_w, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(
                                                    re.get("unit_name")
                                                        .and_then(|x| x.as_str())
                                                        .unwrap_or(""),
                                                )
                                                .strong()
                                                .size(13.5)
                                                .color(palette_color(TEXT_MAIN)),
                                            )
                                            .truncate()
                                            .halign(egui::Align::LEFT),
                                        );
                                    },
                                );
                                if locked {
                                    // 用户裁定 2026-11-30：版本锁定标签
                                    // 带上锁定的版本号。版本号口径同
                                    // entry_policy_view：条目存的
                                    // locked_semver 优先，解析到的版本
                                    // （锁定条目即锁定版）兜底；两者皆空
                                    // 时只写「版本锁定」，不留空尾巴。
                                    let lock_semver = entry
                                        .get("locked_semver")
                                        .and_then(|x| x.as_str())
                                        .filter(|v| !v.is_empty())
                                        .map(|v| v.to_string())
                                        .unwrap_or_else(|| s(&ver, "semver"));
                                    let lock_label = if lock_semver.is_empty() {
                                        "版本锁定".to_string()
                                    } else {
                                        format!("版本锁定 v{lock_semver}")
                                    };
                                    chip(
                                        ui,
                                        &lock_label,
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                } else {
                                    chip(
                                        ui,
                                        "跟随最新",
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                }
                                if eff_pages > 0 {
                                    chip(
                                        ui,
                                        &format!("{eff_pages} 页"),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let delete_resp = ui
                                            .button(
                                                egui::RichText::new("删除")
                                                    .size(11.5)
                                                    .color(palette_color(ROSE)),
                                            )
                                            .on_hover_text("从这个索引移除这个条目（内容块保留）");
                                        blocked_rects.push(delete_resp.rect);
                                        if delete_resp.clicked() {
                                            st.confirm_remove_entry = Some(pos);
                                        }
                                        let uid = s(&entry, "unit_id");
                                        let maint_resp = ui
                                            .add_enabled(
                                                !uid.is_empty(),
                                                egui::Button::new(
                                                    egui::RichText::new("页面维护").size(11.5),
                                                ),
                                            )
                                            .on_hover_text("跳到内容页编辑这个内容块");
                                        blocked_rects.push(maint_resp.rect);
                                        if maint_resp.clicked() {
                                            *action = Some(IndexDetailAction::OpenUnit(uid, pos));
                                            return;
                                        }
                                        if locked {
                                            let follow_resp = ui.button(
                                                egui::RichText::new(&follow_label).size(11.5),
                                            );
                                            blocked_rects.push(follow_resp.rect);
                                            if follow_resp.clicked() {
                                                let mut es = entries.clone();
                                                es[pos]["policy"] = json!("follow_latest");
                                                es[pos]["locked_semver"] = Value::Null;
                                                *action =
                                                    Some(IndexDetailAction::Commit(es, "保持最新"));
                                                return;
                                            }
                                        } else {
                                            let follow_resp = ui.add(
                                                egui::Button::new(
                                                    egui::RichText::new(&follow_label)
                                                        .size(11.5)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(ACCENT)
                                                .corner_radius(5),
                                            );
                                            blocked_rects.push(follow_resp.rect);
                                        }
                                        let version_resp = ui
                                            .button(
                                                egui::RichText::new(tr("更换版本"))
                                                    .size(11.5)
                                                    .color(palette_color(ACCENT_DEEP)),
                                            )
                                            .on_hover_text(tr("打开版本管理，切换这个条目引用的版本"));
                                        blocked_rects.push(version_resp.rect);
                                        if version_resp.clicked() {
                                            self.overlays.push(Overlay::AllVersions {
                                                entry_pos: pos,
                                                index_id: st.index_id.clone(),
                                            });
                                        }
                                    },
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                // 用户裁定 2026-12-01：「摘录 N 页」标签
                                // 完全移除，不再渲染。excerpt_slots 数据
                                // 照常写入、照常决定条目播放哪些页，
                                // 只是界面上不再打这个标签。
                                if re.get("substituted").and_then(|x| x.as_bool()) == Some(true) {
                                    chip(ui, tr("原版已删 · 已替代"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG);
                                }
                            });
                            if st.confirm_remove_entry == Some(pos) {
                                ui.add_space(4.0);
                                let entry_name = re
                                    .get("unit_name")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("");
                                ui.label(
                                    egui::RichText::new(format!(
                                        "删除条目「{entry_name}」？"
                                    ))
                                    .strong()
                                    .size(12.5),
                                );
                                ui.label(
                                    egui::RichText::new(
                                        "只从这个索引里移除这一个条目，内容库里的内容块不受影响；删除会生成一条提交，可在下方提交图 / 历史版本里找回。",
                                    )
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                                ui.horizontal(|ui| {
                                    let cancel_resp = btn_weak(ui, "取消");
                                    blocked_rects.push(cancel_resp.rect);
                                    if cancel_resp.clicked() {
                                        st.confirm_remove_entry = None;
                                    }
                                    let confirm_resp = btn_danger(ui, "确认删除");
                                    blocked_rects.push(confirm_resp.rect);
                                    if confirm_resp.clicked() {
                                        let mut es = entries.clone();
                                        es.remove(pos);
                                        *action = Some(IndexDetailAction::Commit(
                                            es,
                                            "删除条目",
                                        ));
                                        st.confirm_remove_entry = None;
                                        return;
                                    }
                                });
                            }
                            // Version quick strip (prototype
                            // .entry-quick): one small card per
                            // version of the entry's line, new
                            // to old — thumbnail + version
                            // number; the current one carries
                            // the accent frame; overflow goes
                            // to the 更多 version manager.
                            if !versions.is_empty() {
                                let cur_id = if ver.is_object() {
                                    s(&ver, "id")
                                } else {
                                    String::new()
                                };
                                let latest_id = s(&versions[0], "id");
                                // 用户 2026-11-30：速览缩略图再放大到
                                // 160（此前 118），每格占位 168（160+8 间距）。
                                let max_quick = ((ui.available_width() + 8.0) / 168.0)
                                    .floor()
                                    .clamp(1.0, 6.0) as usize;
                                let shown = max_quick.min(versions.len());
                                ui.horizontal_wrapped(|ui| {
                                    for v in versions.iter().take(shown) {
                                        let vid = s(v, "id");
                                        let is_cur = vid == cur_id;
                                        ui.vertical(|ui| {
                                            let thumb_resp =
                                                // 用户 2026-11-30：速览缩略图 118 -> 160。
                                                self.thumb_response(ui, &vid, 0, 160.0, is_cur);
                                            blocked_rects.push(thumb_resp.rect);
                                            // User ruling 2026-11-30: a
                                            // double-click previews this
                                            // version in #406 and does NOT
                                            // switch (egui reports
                                            // double_clicked and clicked in
                                            // the same frame — the branch
                                            // order is the arbitration); a
                                            // single click keeps switching.
                                            if thumb_resp.double_clicked() {
                                                // Bind data rides along
                                                // (language module phase 1,
                                                // PLAN §2.6): read directly
                                                // for the entry's unit.
                                                let (bindings, targets, cur_lang) = self
                                                    .light_bind_data(
                                                        &s(&entry, "unit_id"),
                                                        &s(v, "id"),
                                                    );
                                                self.overlays.retain(|o| {
                                                    !matches!(o, Overlay::Light(_))
                                                });
                                                self.overlays.push(Overlay::Light(
                                                    LightState {
                                                        unit_id: s(&entry, "unit_id"),
                                                        version: v.clone(),
                                                        slot: 0,
                                                        pages: light_pages_of(&v),
                                                        index: 0,
                                                        ctx: LightCtx::Plain,
                                                        bindings,
                                                        targets,
                                                        target_index: 0,
                                                        note_edit: None,
                                                        note_edit_focus: false,
                                                        note_mine: false,
                                                        my_note: None,
                                                        my_note_key: None,
                                                        variants: None,
                                                        variants_for: None,
                                                        cur_lang,
                                                        main_lang: None,
                                                        rail_press: None,
                                                        module_sel: None,
                                                        plus_pending: None,
                                                        bind_cut: None,
                                                        lang_menu_open: false,
                                                        lang_input: String::new(),
                                                    },
                                                ));
                                            } else if thumb_resp.clicked() {
                                                let is_latest = vid == latest_id;
                                                *action = Some(IndexDetailAction::SwitchVersion(
                                                    pos, vid, s(v, "semver"), is_latest,
                                                ));
                                            }
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "v{}",
                                                    s(v, "semver")
                                                ))
                                                .size(10.5)
                                                .color(palette_color(if is_cur {
                                                    ACCENT_DEEP
                                                } else {
                                                    TEXT_WEAK
                                                })),
                                            );
                                        });
                                    }
                                    if shown < versions.len() {
                                        let more_resp = ui.button(craft_i18n::fmt(
                                            tr("更多 · +{n}"),
                                            &[(
                                                "n",
                                                (versions.len() - shown).to_string().as_str(),
                                            )],
                                        ));
                                        blocked_rects.push(more_resp.rect);
                                        if more_resp.clicked() {
                                            self.overlays.push(Overlay::AllVersions {
                                                entry_pos: pos,
                                                index_id: st.index_id.clone(),
                                            });
                                        }
                                    }
                                });
                            }
                        });
                    });
                    });
                });
                let card_rect = frame_resp.response.rect;
                card_rects.push((pos, card_rect));
                content_rects.push(card_rect);
                if st
                    .entry_drag
                    .as_ref()
                    .is_some_and(|moving| moving.contains(&pos))
                {
                    ui.painter().rect_filled(
                        card_rect,
                        6.0,
                        palette_color(APP_BG).gamma_multiply(0.55),
                    );
                }
                // Selected state: accent frame, 1.5px, color
                // only — no outer ring, no geometry change
                // (border ruling 2026-11-27).
                if st.entry_is_selected(pos) {
                    ui.painter().rect_stroke(
                        card_rect,
                        6.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                // Click selection — the content wall's exact
                // semantics (2026-11-26 ruling): plain click =
                // fresh single selection (multi cleared, anchor
                // moves), Ctrl/⌘ toggles in the multi set,
                // Shift selects the anchor-to-target range
                // (Ctrl+Shift appends it), anchor stays on
                // Shift. A release that ends an armed drag is
                // suppressed — the drag already spoke for it.
                let interact_pos = ui.input(|i| i.pointer.interact_pos());
                let over_child = interact_pos
                    .is_some_and(|p| blocked_rects.iter().any(|rect| rect.contains(p)));
                if !over_child {
                    let resp = ui.interact(
                        card_rect,
                        ui.scope_id().with(("idx_entry", pos)),
                        egui::Sense::click(),
                    );
                    if resp.clicked() && !st.entry_suppress_click {
                        let mods = ui.input(|i| i.modifiers);
                        let multi_key = mods.command || mods.ctrl;
                        if mods.shift {
                            match st.entry_anchor.filter(|a| *a < entries.len()) {
                                Some(anchor) => {
                                    let (lo, hi) = if anchor <= pos {
                                        (anchor, pos)
                                    } else {
                                        (pos, anchor)
                                    };
                                    if multi_key {
                                        for p in lo..=hi {
                                            if !st.entry_sel.contains(&p) {
                                                st.entry_sel.push(p);
                                            }
                                        }
                                    } else {
                                        st.entry_sel = (lo..=hi).collect();
                                    }
                                }
                                None => {
                                    st.entry_sel.clear();
                                    st.entry_anchor = Some(pos);
                                }
                            }
                        } else if multi_key {
                            // Seed the set with the anchor's
                            // implicit membership before
                            // toggling: a plain click leaves
                            // the selection in the anchor alone
                            // (set empty), and toggling against
                            // the bare set dropped that entry
                            // from the effective selection —
                            // a Ctrl+click read as a plain
                            // click (user report 2026-12-01;
                            // same fix as select.rs).
                            if st.entry_sel.is_empty() {
                                if let Some(a) =
                                    st.entry_anchor.filter(|a| *a < entries.len())
                                {
                                    st.entry_sel.push(a);
                                }
                            }
                            if let Some(ix) = st.entry_sel.iter().position(|p| *p == pos) {
                                st.entry_sel.remove(ix);
                            } else {
                                st.entry_sel.push(pos);
                            }
                            // Toggling the last selected entry
                            // off empties the selection — the
                            // anchor goes too, or the
                            // entry_targets fallback would
                            // resurrect it.
                            st.entry_anchor = if st.entry_sel.is_empty() {
                                None
                            } else {
                                Some(pos)
                            };
                        } else {
                            st.entry_sel.clear();
                            st.entry_anchor = Some(pos);
                        }
                    }
                }
                ui.add_space(4.0);
                let next_insert = insert_bar(
                    ui,
                    pos + 1,
                    action,
                    st.insert_choice,
                    st.pinned_seam == Some(pos + 1),
                );
                insert_rects.push((pos + 1, next_insert));
                content_rects.push(next_insert);
                ui.add_space(4.0);
            }
            // ── Drag (long-press) + blank-click resolution ──
            // Same gate numbers as the card drag on the content
            // wall: a press arms after 400 ms held within a
            // 10 pt tolerance; earlier movement past the
            // tolerance reads as a scroll and drops the
            // candidate. Esc cancels an armed drag.
            let now = ui.input(|i| i.time);
            let primary_down = ui.input(|i| i.pointer.primary_down());
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                st.entry_drag = None;
                st.entry_press = None;
                // The pinned seam retires with the same press
                // (B line — the #30 wall's rule for its pin);
                // the app-level back key stands down while a
                // pin stands (esc_interaction_active). A
                // focused field keeps its Esc, as there.
                if ui.ctx().memory(|m| m.focused().is_none()) {
                    st.pinned_seam = None;
                }
            }
            // Blank click (press + release inside the viewport,
            // neither on any card or insert bar, ≤ 6 pt of
            // travel, no drag armed): clear anchor + multi
            // together (2026-11-26 ruling).
            if ui.input(|i| i.pointer.primary_released())
                && st.entry_drag.is_none()
                && !st.entry_suppress_click
            {
                let origin = ui.input(|i| i.pointer.press_origin());
                let release = ui.input(|i| i.pointer.interact_pos());
                if let (Some(o), Some(r)) = (origin, release) {
                    let viewport = ui.clip_rect();
                    let on_content = content_rects.iter().any(|rect| rect.contains(o))
                        || content_rects.iter().any(|rect| rect.contains(r));
                    if viewport.contains(o)
                        && viewport.contains(r)
                        && !on_content
                        && o.distance(r) <= 6.0
                    {
                        st.entry_anchor = None;
                        st.entry_sel.clear();
                        // The pin retires with the selection
                        // (B line — the #30 wall's blank-click
                        // rule for its pinned seam).
                        st.pinned_seam = None;
                    }
                }
            }
            if let Some(moving) = st.entry_drag.clone() {
                if primary_down {
                    if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                        let mut target = entries.len();
                        for (cp, rect) in &card_rects {
                            if p.y < rect.center().y {
                                target = *cp;
                                break;
                            }
                        }
                        st.entry_drop = target;
                    }
                    // The active seam is the insert affordance
                    // itself, so dragging and clicking share one
                    // exact insertion line.
                    if let Some((_, rect)) = insert_rects
                        .iter()
                        .find(|(at, _)| *at == st.entry_drop)
                    {
                        paint_insert_affordance(ui, *rect, true);
                    }
                    if let Some(press) = &st.entry_press {
                        if press.gate.armed {
                            if let Some(pos) = ui.input(|i| {
                                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                            }) {
                                let clip = ui.clip_rect();
                                let mut top_left = pos - press.grab;
                                top_left.x = top_left.x.clamp(
                                    clip.left(),
                                    (clip.right() - press.size.x).max(clip.left()),
                                );
                                top_left.y = top_left.y.clamp(
                                    clip.top(),
                                    (clip.bottom() - press.size.y).max(clip.top()),
                                );
                                let ghost =
                                    egui::Rect::from_min_size(top_left, press.size);
                                paint_drag_ghost(ui, ghost, &press.title, moving.len());
                            }
                        }
                    }
                } else {
                    // Release: commit the reorder (prototype
                    // drop semantics: the moving block lands at
                    // the seam; a commit records it).
                    st.entry_drag = None;
                    st.entry_press = None;
                    let target = st.entry_drop.min(entries.len());
                    let removed: Vec<Value> = moving
                        .iter()
                        .filter_map(|p| entries.get(*p).cloned())
                        .collect();
                    if !removed.is_empty() {
                        let rest: Vec<Value> = entries
                            .iter()
                            .enumerate()
                            .filter(|(ix, _)| !moving.contains(ix))
                            .map(|(_, e)| e.clone())
                            .collect();
                        let below = moving.iter().filter(|p| **p < target).count();
                        let insert_at = target.saturating_sub(below).min(rest.len());
                        let mut es = rest;
                        for (off, e) in removed.iter().enumerate() {
                            es.insert(insert_at + off, e.clone());
                        }
                        if es != entries {
                            if removed.len() == 1 {
                                st.entry_anchor = Some(insert_at);
                                st.entry_sel.clear();
                            } else {
                                st.entry_sel =
                                    (insert_at..insert_at + removed.len()).collect();
                                st.entry_anchor = Some(insert_at);
                            }
                            *action =
                                Some(IndexDetailAction::Commit(es, "排序变更"));
                        }
                    }
                }
            } else {
                let mut cancel = false;
                let mut arm = None;
                if let Some(press) = &mut st.entry_press {
                    match press.gate.update(ui.ctx()) {
                        LongPressStep::Keep => {}
                        LongPressStep::Cancel => cancel = true,
                        LongPressStep::Arm => arm = Some(press.pos),
                    }
                }
                if cancel {
                    st.entry_press = None;
                }
                if let Some(press_pos) = arm {
                    let targets = st.entry_targets();
                    let moving = if targets.len() > 1 && targets.contains(&press_pos) {
                        targets
                    } else {
                        vec![press_pos]
                    };
                    st.entry_drop = press_pos;
                    // The drag's own seam takes over the
                    // gesture: the pin stands down (B line —
                    // the #30 wall's rule).
                    st.pinned_seam = None;
                    st.entry_drag = Some(moving);
                    st.entry_suppress_click = true;
                }
                if st.entry_press.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                    if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                        if let Some((cp, rect)) = card_rects
                            .iter()
                            .find(|(_, r)| r.contains(origin))
                            .copied()
                        {
                            let title = resolved
                                .get(cp)
                                .and_then(|r| r.get("unit_name"))
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            st.entry_press = Some(EntryPress {
                                pos: cp,
                                title,
                                gate: LongPressGate::start(now, origin),
                                grab: origin - rect.min,
                                size: rect.size(),
                            });
                        }
                    }
                }
            }
            if !primary_down && st.entry_drag.is_none() {
                st.entry_suppress_click = false;
            }
        });
    }
}

#[cfg(test)]
mod line_narrow_tests {
    use super::*;

    fn versions() -> Vec<Value> {
        vec![
            serde_json::json!({"id": "en3", "semver": "3.0.0", "lang": "en"}),
            serde_json::json!({"id": "zh2", "semver": "2.0.0", "lang": "zh"}),
            serde_json::json!({"id": "bare", "semver": "1.5.0", "lang": ""}),
            serde_json::json!({"id": "zh1", "semver": "1.0.0", "lang": "zh"}),
        ]
    }

    fn ids(vs: &[Value]) -> Vec<String> {
        vs.iter()
            .map(|v| {
                v.get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn narrows_to_the_resolved_versions_language() {
        let resolved = serde_json::json!({"id": "zh2", "lang": "zh"});
        let out = narrow_versions_to_line(&versions(), &resolved, "zh", "");
        // The English version is off the entry's line; the
        // empty-stamped one counts as the birth language.
        assert_eq!(ids(&out), vec!["zh2", "bare", "zh1"]);
    }

    #[test]
    fn unresolved_entry_falls_back_to_the_birth_line() {
        let out = narrow_versions_to_line(&versions(), &Value::Null, "zh", "");
        assert_eq!(ids(&out), vec!["zh2", "bare", "zh1"]);
        let out_en = narrow_versions_to_line(&versions(), &Value::Null, "en", "");
        assert_eq!(ids(&out_en), vec!["en3", "bare"]);
    }

    #[test]
    fn display_name_stamps_normalize_to_codes() {
        let resolved = serde_json::json!({"id": "x", "lang": "中文"});
        let out = narrow_versions_to_line(&versions(), &resolved, "zh", "");
        assert_eq!(ids(&out), vec!["zh2", "bare", "zh1"]);
    }

    #[test]
    fn entry_stamp_anchors_over_the_resolved_version() {
        // The entry was stamped English at creation; even
        // though the version it currently resolves to speaks
        // Chinese, its line is the English one — the core
        // follow-latest anchor caliber. (The empty-stamped
        // candidate still counts as the birth language, so
        // it stays off the English line here.)
        let resolved = serde_json::json!({"id": "zh2", "lang": "zh"});
        let out = narrow_versions_to_line(&versions(), &resolved, "zh", "en");
        assert_eq!(ids(&out), vec!["en3"]);
    }
}
