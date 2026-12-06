//! 索引域（#7/#7c）：索引状态、总览/详情、条目编排、选页与插入排序。
//!
//! 子模块分工（2026-12-03 长文件拆分，纯搬移自原 index.rs）：
//! - `overview`：总览墙——帧主体、卡片渲染、文件夹筛选分区与拖拽排序；
//! - `detail`：详情——打开/加载/条目提交、版本切换与导出、详情主体；
//! - `pick`：选页流——选页条、版本选页、新建索引选页与插入序入口；
//! - `paste`：条目剪贴板——条目复制/剪切、粘贴落点与 PPT 插入；
//! - `insert_order`：插入排序——条目插入序的确认面；
//! - `canonical`：新基座索引面（线 E）——canonical resolved 读与
//!   commit、钉板与发布/历史面（同一条解析链）；
//! 本文件只留共享状态类型、语言线 helpers 与页面导航壳（ix_nav_body）。
//! 新功能落点规矩：新职责域开新的子文件，不往 mod.rs 与既有子文件里堆；
//! 只有跨域共用的状态类型与 helpers 才进 mod.rs。

use super::*;

mod canonical;
mod detail;
mod insert_order;
mod overview;
mod paste;
mod pick;


/// One pick in the canonical insert panel (ruling
/// 2026-12-06 03:26: the panel is version-level and
/// two-stage — module first, then the version strategy).
/// A pick names the module and the strategy the new entry
/// is born with: `version_id: None` is the module's
/// follow-latest slot (the default, keeping the panel's
/// established habit); `Some(id)` pins that formal version
/// into a fixed entry. Drafts never appear as a `Some`
/// choice (fixed-purity, ruling 2026-12-06 00:12).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalPick {
    pub(super) module_id: String,
    pub(super) version_id: Option<String>,
}

/// Which index-level management dialog stands open on the
/// canonical surface (line DF4, gap G4).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CanonicalIndexManageKind {
    Rename,
    Note,
    MoveFolder,
    Delete,
}

/// The canonical surface's index-level management dialog
/// state: one dialog at a time, holding a snapshot of the
/// index's stored fields at open time. Rename edits `name`
/// in place and the note dialog edits `note`; a confirm
/// writes the full (name, folder_id, note) triple through
/// the standing PUT, because both route faces treat an
/// absent field as empty — a partial write would blank the
/// fields the user did not mean to touch. MoveFolder needs
/// no draft (picking a folder is the write); Delete needs
/// only the identity and the name it confirms against.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalIndexManage {
    pub(super) index_id: String,
    pub(super) kind: CanonicalIndexManageKind,
    pub(super) name: String,
    pub(super) folder_id: String,
    pub(super) note: String,
}

/// The canonical surface's publish-to-showroom panel state
/// (line SR3-c; user ruling 2026-12-06 11:03): pushing an
/// index to the showroom is a PUBLICATION, and the two
/// choices the legacy push dialog froze into the submission
/// — where it files and how wide the audience is — are made
/// here, at publish time, never at index-creation time (the
/// index itself is a local object with no scope field at
/// all). `commit_id` is the frozen commit the push names
/// (None = the entry's own default, the main-branch head at
/// submit time — the SR1-b payload's standing shape);
/// `folder_id` is a showroom-tree folder ("" = unfiled);
/// `public` is the dialog's 「同时公开到组织」 switch — off
/// publishes at the `private` tier (source group + explicit
/// shares only, the pre-scope behavior); `scope` carries
/// the §7.8 tier (`org_public` | `parent_org` | `dept_sub`
/// | `dept` | `group:<id>`) the switch's choice names;
/// `intro` is the publish note riding as the item's intro.
/// The confirm POSTs exactly these choices, so the review
/// chain that follows (department gate, then the admin
/// publish gate for the org tiers) approves the audience
/// the submitter actually picked — approval cannot silently
/// re-file or re-scope the item.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalPublish {
    pub(super) index_id: String,
    pub(super) title: String,
    pub(super) commit_id: Option<String>,
    pub(super) folder_id: String,
    pub(super) public: bool,
    pub(super) scope: String,
    pub(super) intro: String,
}

pub(super) struct IndexState {
    /// 概览文件夹选择（页级：概览帧与导航树共用）——双态口径
    /// （用户裁定 2026-12-04）下这是定位/落点选择：详情态的
    /// 归属夹回显、新建索引的落点读它；它本身不再筛选墙面。
    pub(super) overview_folder: Option<String>,
    /// 文件夹筛选锚点（双击进入）：概览分区与显示序按它算
    /// 子树集（index_selection_folder_set）。None = 不筛选。
    pub(super) overview_filter: Option<String>,
    /// 概览的一次性滚动意图（单击文件夹登记，概览渲染时
    /// 消费）：Some(None) = 回到顶部，Some(Some(id)) = 滚到
    /// 该夹的节（"" = 根目录节）。与 #30 scroll_intent 同
    /// 纪律：滚动由手势驱动，永不由选择差派生。
    pub(super) overview_scroll: Option<Option<String>>,
    pub(super) overview_controls: IndexOverviewControls,
    pub(super) stack: NavStack<IndexFrame>,
    // Line E canonical surface state (#20.1.1 on the new
    // foundation). The surface reads and commits through the
    // canonical module-index routes on every frame, so these
    // fields are its whole state — nothing else is cached.
    /// Whether the canonical surface stands in for the legacy
    /// index stack (the content wall's module-workspace pattern).
    /// Line DF1: the canonical surface is the index page's
    /// default — and only reachable — face: this starts true
    /// and nothing on a default path turns it off (the face's
    /// old "back to the legacy wall" exit is removed). The
    /// legacy stack under it is phase-6 deletion stock.
    pub(super) canonical_workspace: bool,
    /// The index open in the canonical surface.
    pub(super) canonical_selected_id: Option<String>,
    /// Branch the canonical surface works on.
    pub(super) canonical_branch: String,
    // No face-private presentation language (line L2 / language
    // spec 2026-12-06 SS2.2): the canonical surface presents in
    // the global content-language preference (App::pref_lang)
    // like every other canonical face; the toolbar is its only
    // switch.
    /// Name draft for creating a canonical index.
    pub(super) canonical_new_name: String,
    /// The historical commit open in the canonical history face
    /// (the #20.1.3 analog): a read-only resolved read of that
    /// commit through the same chain as the working face.
    pub(super) canonical_history: Option<String>,
    /// Whether the canonical surface shows the pin board (the
    /// published face) instead of the working face.
    pub(super) canonical_pins_open: bool,
    // The face's activation target and the app clipboard are
    // NOT held here: both live on the App as the single
    // page_ref_state::PageRefState (spec SS11; state layer by
    // line S4, App-level mount by line L4). The target is the
    // shared Target Manager — one mutex target (SS3.2),
    // logical seam anchors (SS3.3), the SS3.5 lifecycle in its
    // methods — and the clipboard is the app-level Clipboard
    // Manager in the same module.
    /// Whether the seam-initiated module picker is open. Opening
    /// it (the circular + on a seam, spec SS3.1) never clears the
    /// target; cancelling keeps it; a successful insert clears it.
    pub(super) canonical_pick_open: bool,
    /// Picks chosen in the insert panel, in the user's pick
    /// order (spec SS7.1): confirmation inserts them at the
    /// seam in exactly this order. One module may contribute
    /// several picks — one per version slot (ruling
    /// 2026-12-06 03:26).
    pub(super) canonical_pick_selection: Vec<CanonicalPick>,
    /// Entry ID whose module-replacement picker is open.
    pub(super) canonical_replace_for: Option<String>,
    /// Entry ID whose version-change picker is open.
    pub(super) canonical_version_for: Option<String>,
    // The canonical face's folder seats (line DF3): the
    // sidebar tree's landings on this face, mirroring the
    // overview_folder / overview_filter / overview_scroll
    // trio's roles for the legacy wall — the tree outlet
    // writes these (never the legacy trio) while the
    // canonical face stands.
    /// 文件夹落座（定位/落点选择，双态口径同
    /// overview_folder）：单击落座、创建与拖入导入的目录
    /// 落点读它；Some("") 是未分类哨兵。
    pub(super) canonical_folder: Option<String>,
    /// 文件夹筛选锚点（双击进入）：列表按它算子树集分节
    /// 显示。None = 不筛选。
    pub(super) canonical_filter: Option<String>,
    /// 一次性滚动意图（单击文件夹登记，列表渲染时消费）：
    /// Some(None) = 回到顶部，Some(Some(id)) = 滚到该夹的
    /// 节（"" = 无夹节）。与 overview_scroll 同纪律：由手势
    /// 驱动，永不由选择差派生。
    pub(super) canonical_scroll: Option<Option<String>>,
    /// The canonical indexes' home folders as last read by
    /// the workspace render (index id → folder_id): the
    /// nav tree's selection derivation reads the open
    /// canonical index's home from here — the canonical
    /// analog of the legacy Detail frame's folder read.
    pub(super) canonical_index_folders: std::collections::HashMap<String, String>,
    /// One-shot focus request for the create-name field,
    /// armed by the empty-folder placeholder's 新建索引
    /// button and spent by the field's next render (the
    /// folder editor's focus-flag idiom).
    pub(super) canonical_name_focus: bool,
    /// The index-level management dialog (rename / note /
    /// move folder / delete) open on the canonical surface,
    /// if any (line DF4, gap G4).
    pub(super) canonical_index_manage: Option<CanonicalIndexManage>,
    /// The publish-to-showroom panel open on the canonical
    /// surface, if any (line SR3-c): the folder + audience
    /// choices ride with the push, frozen at publish time
    /// (user ruling 2026-12-06 11:03).
    pub(super) canonical_publish: Option<CanonicalPublish>,
    /// The one-step create dialog (line G3): open while the
    /// face's 新建索引 dialog stands. Its picks are the same
    /// `canonical_pick_selection` the insert panel edits,
    /// with the pick target switched to a NEW index — the
    /// selection means "the entries the new index is born
    /// with", and one confirm creates the index and lands
    /// its first commit in a single act. A create is a LOCAL
    /// act (ruling 2026-12-06 11:00): indexes are born in
    /// the local library only — never in the organization,
    /// never on a server — so the dialog carries no scope
    /// or visibility control of any kind; sharing is the
    /// later, explicit showroom push, where the scope is
    /// chosen at publish time (ruling 2026-12-06 11:03).
    pub(super) canonical_create_open: bool,
    /// The create dialog's folder landing: the folder the
    /// new index will be filed into ("" = 未分类). Seeded
    /// when the dialog opens — from the face's folder seat,
    /// or from the empty-folder placeholder's own folder
    /// (line DF3's seat becomes the dialog's default
    /// landing, line G3).
    pub(super) canonical_create_folder: String,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            overview_folder: None,
            overview_filter: None,
            overview_scroll: None,
            overview_controls: IndexOverviewControls::default(),
            stack: NavStack::new(IndexFrame::Overview(OverviewState::default())),
            canonical_workspace: true,
            canonical_selected_id: None,
            canonical_branch: "main".to_string(),
            canonical_new_name: String::new(),
            canonical_history: None,
            canonical_pins_open: false,
            canonical_pick_open: false,
            canonical_pick_selection: Vec::new(),
            canonical_replace_for: None,
            canonical_version_for: None,
            canonical_folder: None,
            canonical_filter: None,
            canonical_scroll: None,
            canonical_index_folders: std::collections::HashMap::new(),
            canonical_name_focus: false,
            canonical_index_manage: None,
            canonical_publish: None,
            canonical_create_open: false,
            canonical_create_folder: String::new(),
        }
    }
}

impl IndexState {
    /// End the canonical face's picker sessions for a
    /// content-language preference rebuild (language spec
    /// 2026-12-06 §五, line L3): the module picker closes
    /// with its pick selection, and the module-replacement
    /// / version-change picker tickets retire — all of
    /// them are temporary interaction state over the old
    /// display set. The index management dialog (line DF4)
    /// retires with them: its drafts are unsaved edits,
    /// which the rebuild discards outright. The publish
    /// panel (line SR3-c) retires on the same ground — its
    /// folder / scope / intro choices are unsaved edits over
    /// the old display set — and the create dialog (line G3)
    /// is a pick session too and retires the same way,
    /// folder landing included. The face's identity state
    /// (the open index, the branch, which of the working /
    /// history / pin faces stands) is NOT interaction state
    /// and stays; the activation target and the clipboard
    /// live on the App's PageRefState, not here.
    pub(super) fn clear_canonical_pick_session(&mut self) {
        self.canonical_pick_open = false;
        self.canonical_pick_selection.clear();
        self.canonical_replace_for = None;
        self.canonical_version_for = None;
        self.canonical_index_manage = None;
        self.canonical_publish = None;
        self.canonical_create_open = false;
        self.canonical_create_folder.clear();
    }
}

#[cfg(test)]
mod canonical_pick_session_tests {
    use super::*;

    #[test]
    fn language_rebuild_ends_canonical_pick_sessions() {
        let mut st = IndexState {
            canonical_selected_id: Some("idx-1".to_string()),
            canonical_pick_open: true,
            canonical_pick_selection: vec![
                CanonicalPick { module_id: "m1".to_string(), version_id: None },
                CanonicalPick { module_id: "m2".to_string(), version_id: Some("v1".to_string()) },
            ],
            canonical_replace_for: Some("e1".to_string()),
            canonical_version_for: Some("e2".to_string()),
            canonical_index_manage: Some(CanonicalIndexManage {
                index_id: "idx-1".to_string(),
                kind: CanonicalIndexManageKind::Rename,
                name: "草稿名".to_string(),
                folder_id: String::new(),
                note: String::new(),
            }),
            canonical_publish: Some(CanonicalPublish {
                index_id: "idx-1".to_string(),
                title: "索引".to_string(),
                commit_id: None,
                folder_id: String::new(),
                public: true,
                scope: "dept".to_string(),
                intro: "发布说明草稿".to_string(),
            }),
            canonical_create_open: true,
            canonical_create_folder: "folder-1".to_string(),
            ..Default::default()
        };
        st.clear_canonical_pick_session();
        assert!(!st.canonical_pick_open);
        assert!(st.canonical_pick_selection.is_empty());
        assert!(st.canonical_replace_for.is_none());
        assert!(st.canonical_version_for.is_none());
        // The management dialog's unsaved drafts die with the
        // rebuild like every other piece of interaction state.
        assert!(st.canonical_index_manage.is_none());
        // The publish panel's unsaved choices die with it too
        // (line SR3-c): folder, scope and intro are drafts over
        // the old display set, not identity state.
        assert!(st.canonical_publish.is_none());
        // The create dialog (line G3) is a pick session over
        // the same display set: it retires too, landing and
        // all.
        assert!(!st.canonical_create_open);
        assert!(st.canonical_create_folder.is_empty());
        // Identity state is not interaction state.
        assert_eq!(st.canonical_selected_id.as_deref(), Some("idx-1"));
    }

    #[test]
    fn canonical_index_face_is_the_default() {
        // Line DF1: a fresh client (a fresh IndexState) stands
        // on the canonical index surface — the legacy index
        // stack is not a default-path face any more.
        assert!(IndexState::default().canonical_workspace);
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
    /// 条目「更换版本」 (user ruling 2026-12-04 23:20): jump
    /// to the entry's module #31 on the maintenance return
    /// ticket, with a VersionSwapSession standing: #31's
    /// top carries the shared pick bar （确认更换 / 取消）,
    /// the entry's current version echoes selected in the
    /// version wall, and the confirm commits through
    /// switch_entry_version's semantics. The retired
    /// all-versions popup's replacement.
    SwapVersion(usize),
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
    /// 重选页面 (prototype #idxRePickBtn; user ruling
    /// 2026-12-04 02:16): the title row's button is always
    /// live — its object is the anchored entry (the entry
    /// the user last clicked; the first entry when nothing
    /// was ever clicked). The dispatch seeds the insert
    /// pick's replace mode with the index's whole current
    /// take — every entry's resolved block, deduped by
    /// module (echo widened on the user's 2026-12-04
    /// report: only the originating entry's block lit) —
    /// so the blocks the index involves enter the pick
    /// already active, the anchored entry staying the
    /// replace target.
    RePick(usize),
    /// 模块更换 (user ruling 2026-12-04 23:24, confirmed
    /// 23:26): the entry card's 页面维护 button, renamed —
    /// the plain jump into the module's #31 is abolished
    /// with the name; the click enters the #30 pick (the
    /// 重选页面 page and machinery) in the single-select
    /// swap mode (PickState::SwapModule): the entry's
    /// current module starts selected and located, one
    /// 确定 re-points THIS entry at the chosen module.
    SwapModule(usize),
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
/// toggles and the sidebar folder filter. While a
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
}

/// The overview's display partition, computed once per key:
/// the folder sections (the partition's own output), the
/// display order the Shift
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
    order: Vec<String>,
    main_pairs: std::collections::HashSet<(String, String)>,
}

/// 概览帧状态：卡片墙的选择（与模块墙同一套共用选择模型，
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
    /// reads them, as on the content wall.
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
    /// pattern: a row of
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

/// One entry row's disposition in a switched language
/// view (langswitch line B): how the counterpart
/// resolution (POST /v1/lang-resolve) disposed of the
/// entry. The wall renders the mark beside the row's own
/// chips; the detail payload is never touched.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LangSwitchMark {
    /// Fully switched: the row shows the counterpart's
    /// home version. `backtracked` = at least one page's
    /// counterpart was borrowed from an earlier bound
    /// state along the version history (user ruling
    /// 2026-12-03: 沿版本回溯用旧对偶）.
    Bound { backtracked: bool },
    /// No usable counterpart: the row stays in its own
    /// language in place. `scattered` = counterparts exist
    /// but do not share one home version; `marked` = at
    /// least one page carries an explicit
    /// missing-translation mark (distinct from never
    /// having been bound, PLAN §二.2 甲）.
    Missing { scattered: bool, marked: bool },
    /// Already standing in the target language: the
    /// original row, no chip.
    Kept,
    /// The entry's source version does not stand in the
    /// local library, so the resolve never got to look
    /// for a counterpart: the original row, carrying its
    /// own chip （不在本地库）. Not a missing translation —
    /// the entry never reached the counterpart question —
    /// so the missing-translation treatments (the 缺译
    /// wording, the orange frame) deliberately exclude
    /// it. Split out of `Kept` per the chipdiag report
    /// (2026-12-03, cause 1): the resolve's `unavailable`
    /// outcome used to land in the kept arm, leaving the
    /// row silently unswitched under a fully
    /// switched-looking face.
    Unavailable,
}

impl LangSwitchMark {
    /// True when the row stayed because the target
    /// language has no counterpart page for it — never
    /// bound, or explicitly marked missing. This is the
    /// same classification the detail chip row renders as
    /// 缺译 / 已标缺译 (its match checks `scattered`
    /// first): a scattered row HAS counterparts, just
    /// spread over versions, and bound/kept rows have
    /// one by definition, so neither counts here. The
    /// entry card's orange missing-counterpart frame
    /// (user ruling 2026-12-03) keys off this predicate
    /// and nothing else.
    pub(super) fn lacks_counterpart(&self) -> bool {
        matches!(
            self,
            LangSwitchMark::Missing {
                scattered: false,
                ..
            }
        )
    }
}

/// One status-row mark an entry card renders behind
/// the substituted chip, fed by the caller that owns
/// the row's data: the entry wall derives them from
/// the row's provisional wait and language-switch
/// disposition; the snapshot wall from the as-of
/// version's recalled state; both walls feed the
/// review mark of the version the card presents. The card renderer
/// (index::detail's `entry_card`) knows the marks'
/// shapes only, never their sources — one card
/// implementation, two feeds (user ruling
/// 2026-12-04 01:42).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryCardMark {
    /// 草稿 — the version this card presents stands as a
    /// draft (wall + snapshot; computed from the presented
    /// version's CURRENT status at presentation time,
    /// never stored — merge model, user ruling
    /// 2026-12-05 01:29).
    Draft,
    /// 对偶散居 — counterparts scattered over versions (wall).
    Scattered,
    /// 旧版对偶 — counterpart borrowed from an earlier
    /// bound state (wall).
    Backtracked,
    /// 不在本地库 — the source version is not in the
    /// local library (wall).
    Unavailable,
    /// 已撤回 — the as-of version stands recalled (snapshot).
    Recalled,
    /// 机翻 — the presented version carries its
    /// machine-born review mark (wall + snapshot; the
    /// display propagation of the version-level mark,
    /// user ruling 2026-12-04 22:37).
    ReviewMachine,
    /// 需复核 — the presented version carries a
    /// human-set review mark (wall + snapshot).
    ReviewManual,
}

/// Everything one entry card shows, resolved by the
/// caller from its own row: the #20.1.1 entry wall
/// feeds its live rows (the resolved version's first
/// pages as the tile span, the stored lock label, the
/// switch marks); the #20.1.6 snapshot wall feeds its
/// as-of rows (the excerpt positions as the tile
/// span, the presented version's lock label, the
/// fallback missing mark). `entry_card` renders
/// exactly this and nothing else, so the two walls'
/// cards cannot drift apart again.
pub(super) struct EntryCardRow {
    pub(super) pos: usize,
    pub(super) entry: Value,
    pub(super) ver: Value,
    pub(super) unit_name: String,
    /// The version pages the cover column tiles, in
    /// order (at most 8).
    pub(super) tile_pages: Vec<usize>,
    /// The page-count chip's number (0 = no chip).
    pub(super) eff_pages: usize,
    pub(super) locked: bool,
    /// The lock chip's version ("" = the bare 版本锁定).
    pub(super) lock_semver: String,
    /// The follow chip's text （跟随最新 on the wall,
    /// 跟随最新（当时） on the snapshot).
    pub(super) follow_label: &'static str,
    /// The missing-translation chip behind the number
    /// chip: Some(true) = 已标缺译, Some(false) = 缺译,
    /// None = no chip.
    pub(super) missing_chip: Option<bool>,
    pub(super) substituted: bool,
    pub(super) marks: Vec<EntryCardMark>,
    /// The cover column's word when the row has no
    /// version to tile （无版本 on the wall, 原模块已删除
    /// on the snapshot).
    pub(super) no_version_label: &'static str,
    /// The as-of meta line (form · lang · the version
    /// the row presents), composed by the snapshot feed
    /// from the row's own form / lang / presented
    /// version — the pre-refactor snapshot card's line,
    /// restored (diagnosis R1). The wall feeds None: it
    /// never carried the line.
    pub(super) meta: Option<String>,
    /// The as-of disclosure under the meta line: the
    /// substitution's long form (both version numbers)
    /// or the deleted entry's placeholder note,
    /// composed by the snapshot feed (diagnosis R2).
    /// The wall feeds None.
    pub(super) note: Option<String>,
    /// The as-of version line for the read-only quick
    /// strip (snapshot only, diagnosis R4): the
    /// presented version's rendition line as it stood
    /// at the snapshot's moment, assembled by the
    /// payload twins (`line` on the row) — never the
    /// current line. The wall's strip rides
    /// `EntryCardLive` instead and this stays empty.
    /// Empty = no strip.
    pub(super) line: Vec<Value>,
}

/// The wall-only wiring an entry card carries when it
/// renders live: the title row's action buttons, the
/// remove confirmation and the version quick strip.
/// Absent on the snapshot wall — a historical record
/// renders no edit seats at all (user ruling
/// 2026-12-04 01:24).
pub(super) struct EntryCardLive<'a> {
    /// Whether the card's write affordances render
    /// disabled. The live wall passes false in BOTH
    /// views (user ruling 2026-12-05 12:43: the entry
    /// writes are live while a switched view stands —
    /// they land on the original entries, see
    /// `commit_entries_entry_op`); the snapshot wall
    /// passes no live wiring at all, which keeps its
    /// strip read-only through the `Option`.
    pub(super) read_only: bool,
    /// The entry line's versions for the quick strip
    /// (narrowed to the entry's own language line).
    pub(super) versions: &'a [Value],
    /// The detail's entry objects, for the commit
    /// actions the buttons build.
    pub(super) entries: &'a [Value],
}

/// What `entry_card` hands back: the painted card's
/// rect and the child rects a caller arbitrating
/// card clicks must not treat as card clicks (the
/// wall's selection / drag layer consumes both; the
/// snapshot wall ignores them).
pub(super) struct EntryCardOutcome {
    pub(super) rect: egui::Rect,
    pub(super) blocked: Vec<egui::Rect>,
    /// A version picked on the snapshot strip: the
    /// caller switches this card's presentation to it
    /// (view only — no record is written). Always None
    /// on the live wall, whose strip speaks in actions.
    pub(super) strip_pick: Option<String>,
}

/// One probed language's coverage counts for the switch
/// menu (langswitch line B; split per the nochip report,
/// user ruling 2026-12-03): how that language's probe
/// resolve disposed of every entry — `bound` switched to
/// a counterpart, `kept` already stood in the language,
/// `missing` has no usable counterpart, and
/// `unavailable` never reached the counterpart question
/// (source version absent from the local library). The
/// missing sub-kinds `scattered` / `marked` are counted
/// with the entry cards' own priority (scattered first,
/// then marked — the chip match's order), so scattered +
/// marked + the unadorned rest partition `missing`. Kept
/// is deliberately NOT folded into a covered number: a
/// kept row whose version stamp disagrees with its pages
/// is exactly the silent case this split makes visible
/// in the menu's counts.
#[derive(Clone, Copy, Default)]
pub(super) struct LangSwitchCounts {
    pub(super) bound: usize,
    pub(super) kept: usize,
    pub(super) missing: usize,
    pub(super) scattered: usize,
    pub(super) marked: usize,
    pub(super) unavailable: usize,
}

/// 索引详情帧状态：一个打开的索引的全部工作状态，随帧销毁。
/// One standing language-probe run (async P1-B): the
/// per-language lang-resolve harvests of
/// `refresh_lang_switch` land independently and assemble
/// when the last one arrives (index/detail.rs).
pub(super) struct LangProbeRun {
    pub(super) results: std::collections::HashMap<String, Result<Value, String>>,
    pub(super) pending: usize,
}

pub(super) struct IndexDetailState {
    pub(super) index_id: String,
    pub(super) detail: Value,
    pub(super) branch: String,
    /// Async P1-B: the open's detail read is still in flight
    /// (the frame was pushed over an empty detail); the
    /// fill-in completes the frame or retires it.
    pub(super) open_in_flight: bool,
    /// Async P1-B: the branch whose detail read is in
    /// flight, while a branch switch is landing.
    pub(super) branch_pending: Option<String>,
    /// Async P1-B: probe generation — bumped by every
    /// `refresh_lang_switch`, so a superseded probe's late
    /// legs recognize themselves as stale.
    pub(super) probe_seq: u64,
    /// Async P1-B: the standing probe run's landed legs.
    pub(super) probe_run: Option<LangProbeRun>,
    /// Async P3: the language-switch APPLICATION in flight
    /// for this detail (the resolve + home-unit GETs
    /// pipeline) as (TM token, target language); the landing
    /// checks the token and `switch_apply_seq` before it may
    /// rebuild the rows (DESIGN §5.2: a superseded
    /// application's late result never lands).
    pub(super) lang_apply_flight: Option<(u64, String)>,
    /// Async P3: bumped by every application submit, every
    /// switch clear and every probe refresh — a landing
    /// whose captured sequence no longer matches is void.
    pub(super) switch_apply_seq: u64,
    /// Switch re-application debt (user ruling
    /// 2026-12-04 01:43, 乙): set by an insert-class entry
    /// commit that landed while a switched view stands.
    /// The detail reload the commit triggers consumes it
    /// at the tail of `load_index_related` and re-runs the
    /// switch application for this target against the
    /// fresh detail — the wall stays in its language on
    /// the new entry set instead of the reload retiring
    /// the switch.
    pub(super) lang_reapply: Option<String>,
    pub(super) commits: Option<Value>,
    pub(super) exports: Option<Value>,
    pub(super) lineage: Option<Result<IndexGraph, String>>,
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
    /// #20.1.5 positioning pin: the commit the lineage
    /// graph is positioned on. Lives in this state, not
    /// egui temp data (interact audit C1): the detail
    /// body clears it on any frame that does not render
    /// the lineage face, so leaving the face really
    /// drops it — as the face's own comment always
    /// claimed.
    pub(super) lineage_pos: Option<String>,
    /// #20.1.5 compare arm: the first 对比 pick on the
    /// lineage face; a pick on another version completes
    /// the pair. Same home and lifetime as `lineage_pos`
    /// — an arm must never survive a round trip to
    /// another face and pair with a later pick.
    pub(super) lineage_cmp_pick: Option<String>,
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
    /// remove-confirmation pop is armed. The card's 删除
    /// button only arms it; the removal commits from the
    /// pop's 确认删除 (modernized floating pop, 2026-12-04).
    pub(super) confirm_remove_entry: Option<usize>,
    /// Screen rect of the armed remove pop, rewritten by
    /// entry_card on every frame it draws the pop and
    /// cleared by the wall at the top of each card pass:
    /// the wall's click / blank-click / long-press
    /// arbitration treats it as blocked, so the floating
    /// pop never falls through to the cards beneath it.
    pub(super) remove_pop_rect: Option<egui::Rect>,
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
    /// anchor as a one-entry set), and 重选页面 acts on the
    /// anchor itself (user ruling 2026-12-04 02:16: the
    /// button is always live; the anchored entry — the last
    /// card clicked — is its object).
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
    /// Whole-index language switch (langswitch line B,
    /// user rulings 2026-12-03): the language the entry
    /// wall currently shows — None = the entries' own
    /// resolution, Some(code) = the switched view in that
    /// language. Pure view state: never written back, the
    /// detail payload untouched, dies with the frame, and
    /// every detail reload clears it (refresh_lang_switch
    /// runs from load_index_related) — the switch is not
    /// remembered, except across an insert-class commit's
    /// reload, which re-applies it (user ruling
    /// 2026-12-04 01:43, 乙; see `lang_reapply`).
    pub(super) view_lang: Option<String>,
    /// The switch probe for this detail load: the
    /// languages the entries can be viewed in (own ∪
    /// bound, discovery order), each with the per-outcome
    /// counts of what that language's view does with the
    /// entries (see LangSwitchCounts; None when the
    /// language was only discovered as another call's far
    /// end and never probed as a target itself), or the
    /// reason the local lang-resolve route could not
    /// answer. None until the first related load probes.
    pub(super) switch_probe:
        Option<Result<Vec<(String, Option<LangSwitchCounts>)>, String>>,
    /// While switched: the synthetic resolved_entries the
    /// wall renders (aligned with the detail's own rows —
    /// bound rows carry the counterpart home version,
    /// missing / kept rows are the originals) and each
    /// row's switch mark. Both clear with view_lang.
    pub(super) switched_rows: Option<Vec<Value>>,
    pub(super) switch_marks: Vec<LangSwitchMark>,
    /// Preference auto-presentation (user ruling
    /// 2026-12-04): the open-time default has been
    /// considered for the current load — the probe
    /// assembly applies the global preference language at
    /// most once per load; refresh_lang_switch resets it
    /// with the rest of the switch state, so every fresh
    /// load presents by the standing preference again.
    pub(super) lang_auto_pref: bool,
    /// Set by in-frame close actions; the dispatcher pops.
    pub(super) closed: bool,
}

impl IndexDetailState {
    pub(super) fn new(index_id: &str, branch: String) -> Self {
        Self {
            index_id: index_id.to_string(),
            detail: json!({}),
            branch,
            open_in_flight: false,
            branch_pending: None,
            probe_seq: 0,
            probe_run: None,
            lang_apply_flight: None,
            switch_apply_seq: 0,
            lang_reapply: None,
            commits: None,
            exports: None,
            lineage: None,
            snapshot: None,
            compare: None,
            compare_pick: None,
            lineage_pos: None,
            lineage_cmp_pick: None,
            more_action: None,
            view: IndexDetailView::Wall,
            selected_commit: None,
            selected_tag: None,
            versions_branch_only: false,
            tag_snapshots: Default::default(),
            commit_graph: None,
            confirm_remove_entry: None,
            remove_pop_rect: None,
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
            view_lang: None,
            switch_probe: None,
            switched_rows: None,
            switch_marks: Vec::new(),
            lang_auto_pref: false,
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

    /// The detail payload the five views flatten for this
    /// frame (langviews line, user ruling 2026-12-03):
    /// while the frame stands in a switched language view,
    /// the views follow the switch — the payload is the
    /// frame's own detail with the synthetic switched rows
    /// standing in for `resolved_entries`, so the pages,
    /// scripts and titles a view derives are exactly the
    /// rows the entry wall is showing, counterpart for
    /// counterpart (a bound row's excerpt tokens are the
    /// counterpart page ids, which the flattening resolves
    /// against the home version it carries). The bool
    /// reports the switch, so a builder can lock the
    /// view's page order with it. Any other frame hands
    /// its payload back untouched, flagged unswitched.
    pub(super) fn view_payload(&self) -> (Value, bool) {
        if self.view_lang.is_some() {
            if let Some(rows) = &self.switched_rows {
                let mut detail = self.detail.clone();
                detail["resolved_entries"] = Value::Array(rows.clone());
                return (detail, true);
            }
        }
        (self.detail.clone(), false)
    }

    /// The view rows the five-view projection flattens
    /// (user ruling 2026-12-04: views re-read the host's
    /// current payload per frame): view_payload's row
    /// choice without the payload clone — the switched
    /// rows when the frame stands switched and carries
    /// them, else the detail's own resolved entries. The
    /// bool reports the switch, exactly view_payload's.
    pub(super) fn view_rows(&self) -> (&[Value], bool) {
        if self.view_lang.is_some() {
            if let Some(rows) = &self.switched_rows {
                return (rows.as_slice(), true);
            }
        }
        (
            self.detail["resolved_entries"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            false,
        )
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
        /// 重选页面 replace mode (user ruling 2026-11-27;
        /// caliber completed by user rulings 2026-12-04
        /// 02:16 and 23:28): Some(pos) = the pick is the
        /// index's GLOBAL re-pick, entered from the entry
        /// at pos — the confirm settles the WHOLE entry
        /// set to the session's activated modules (see
        /// `settle_repick` in pick.rs); pos itself is now
        /// only the entry the flow was entered from.
        /// None = plain insert beside a seam. In replace
        /// mode the dispatch seeds `selected` (and, for a
        /// locked entry, `versions`) with EVERY entry's
        /// current take, so the wall echoes the index's
        /// modules active and a click toggles one off
        /// like any other pick.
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
    /// 模块更换 (user ruling 2026-12-04 23:24, confirmed
    /// 23:26): the #30 pick in single-select swap mode,
    /// entered from one entry card's 模块更换 button. The
    /// session re-points exactly one entry at exactly one
    /// module: the selection is a radio (a wall click moves
    /// it, it never empties), the bar carries no 调整顺序,
    /// and a double-click dives into the candidate's #31
    /// (bar and session follow) where 确定 settles module
    /// AND the pointed-at version in one commit, straight
    /// back to #20.1.1.
    SwapModule {
        index_name: String,
        /// The entry the swap re-points.
        entry_pos: usize,
        /// The entry's take at session start — its resolved
        /// module, line and version: the selection's seed,
        /// and the dive's preselect when the home module
        /// itself is dived into. Confirming the home module
        /// untouched on the wall is a no-op exit, so a
        /// locked entry's pin can never silently drop to
        /// follow-latest through a rebuild.
        home: InsertPick,
        /// The single selected candidate module (unit id):
        /// seeded with the home module; a wall click or a
        /// dive moves it to that card's module.
        selected: String,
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

/// The 更换版本 session (user ruling 2026-12-04 23:20):
/// while it stands, the entry's module #31 carries the
/// shared pick bar with 确认更换 / 取消， and the swap
/// reads the version the detail points at ON THE ENTRY'S
/// OWN rendition line (the retired all-versions popup
/// narrowed to that line; the swap keeps the narrowing).
/// The jump itself rides the maintenance return ticket
/// (IndexMaintenanceReturn), so both settles land back on
/// the entry exactly like 页面维护's return; the session
/// only names what the bar acts on. A session whose unit
/// frame has closed (the detail's own back settles the
/// return through the ticket alone) is stale and dropped
/// by the bar's next render.
#[derive(Clone)]
pub(super) struct VersionSwapSession {
    pub(super) index_id: String,
    pub(super) index_name: String,
    pub(super) entry_pos: usize,
    pub(super) unit_id: String,
    pub(super) rendition_id: String,
    /// The entry's resolved version when the session
    /// opened (empty when it resolved to none): the echo
    /// selection in the version wall, and the confirm's
    /// no-pick fallback on the line.
    pub(super) current_version_id: String,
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

/// The 保持最新 commit's entry set (user ruling
/// 2026-12-05 12:43): the entry at `pos` in the
/// ORIGINAL entry set goes follow-latest, its lock
/// cleared — the mutation the wall button has always
/// built, over the base rows in both views. A commit
/// base is never a switched row's entry: a bound row's
/// presentation entry is synthetic (locked to the
/// counterpart version, the counterpart's pages as its
/// excerpt), and committing it would re-point the
/// entry at the presentation.
pub(super) fn entry_follow_latest(entries: &[Value], pos: usize) -> Option<Vec<Value>> {
    if pos >= entries.len() {
        return None;
    }
    let mut es = entries.to_vec();
    es[pos]["policy"] = json!("follow_latest");
    es[pos]["locked_semver"] = Value::Null;
    Some(es)
}

/// The 版本锁定 commit's entry set — the dual of
/// `entry_follow_latest`: the entry at `pos` in the
/// ORIGINAL entry set locks onto the version it is
/// using right now. `version_id` / `semver` name the
/// version the wall presents for the row (its own
/// resolution on the base view; the presented
/// counterpart / that language's line head / the
/// base-language fallback home while switched). The
/// write shape is `switch_entry_version`'s, over the
/// base rows in both views: pinning the row pins its
/// NUMBER (user ruling 2026-12-05 13:51), exactly the
/// quick strip's switched-pick semantics. No version
/// in use (empty id) builds nothing.
pub(super) fn entry_lock_current(
    entries: &[Value],
    pos: usize,
    version_id: &str,
    semver: &str,
) -> Option<Vec<Value>> {
    if pos >= entries.len() || version_id.is_empty() {
        return None;
    }
    let mut es = entries.to_vec();
    es[pos]["policy"] = json!({ "locked": { "version_id": version_id } });
    es[pos]["locked_semver"] = json!(semver);
    Some(es)
}

/// The 删除条目 commit's entry set: the original entry
/// set without the row at `pos` (the same base-row
/// discipline as `entry_follow_latest`).
pub(super) fn entry_removed(entries: &[Value], pos: usize) -> Option<Vec<Value>> {
    if pos >= entries.len() {
        return None;
    }
    let mut es = entries.to_vec();
    es.remove(pos);
    Some(es)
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
    pub(super) fn ix_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row, same pattern as the other folder-tree
        // sidebars (user ruling 2026-11-24).
        self.sr_folder_header(ui, "index");
        let mut selected = if self.index.canonical_workspace {
            // Line DF3: the tree's seat on this page belongs
            // to the canonical face — the open canonical
            // index's home folder when one is open (the
            // Detail derivation's canonical analog; a
            // folder-less index keeps the Some("") 未分类
            // sentinel), else the face's folder seat.
            match self
                .index
                .canonical_selected_id
                .as_ref()
                .and_then(|id| self.index.canonical_index_folders.get(id))
            {
                Some(folder) => Some(folder.clone()),
                None => self.index.canonical_folder.clone(),
            }
        } else {
            match self.index.stack.top() {
                IndexFrame::Detail(detail) => {
                    let folder = self.index_folder_of(&detail.index_id);
                    // A folder-less index's home is 未分类: keep the
                    // Some("") sentinel so the tree highlights the
                    // 未分类 node rather than 全部.
                    Some(folder)
                }
                _ => self.index.overview_folder.clone(),
            }
        };
        let anchor = if self.index.canonical_workspace {
            self.index.canonical_filter.clone()
        } else {
            self.index.overview_filter.clone()
        };
        let gestures = self.folder_tree(ui, &mut selected, true, "index", anchor.as_deref());
        // The landing is the shared outlet's now (user ruling
        // 2026-12-05): from any depth — the detail included,
        // and on the resident folder too — a plain click
        // returns to the overview and scrolls to the folder's
        // section; a double-click anchors the filter there
        // （双态口径，用户裁定 2026-12-04). The detail-state
        // no-scroll discipline of 2026-11-26 is superseded.
        self.tree_click_landing(TreeDomain::Index, &gestures, selected);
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

    fn base_entries() -> Vec<Value> {
        vec![
            serde_json::json!({
                "unit_id": "u_zh", "rendition_id": "r_zh", "lang": "zh",
                "policy": {"locked": {"version_id": "zh1"}},
                "locked_semver": "1.0.0", "excerpt_slots": null,
            }),
            serde_json::json!({
                "unit_id": "u_b", "rendition_id": "r_b", "lang": "zh",
                "policy": "follow_latest",
                "locked_semver": null, "excerpt_slots": null,
            }),
            serde_json::json!({
                "unit_id": "u_c", "rendition_id": "r_c", "lang": "zh",
                "policy": {"locked": {"version_id": "c2"}},
                "locked_semver": "2.0.0", "excerpt_slots": null,
            }),
        ]
    }

    #[test]
    fn follow_latest_commit_lands_on_the_base_row() {
        // Switched-view 保持最新 (user ruling 2026-12-05
        // 12:43): the commit set is built from the
        // ORIGINAL entries — the mutation touches only
        // the base row's policy; its unit / rendition
        // (its identity) never moves to the presented
        // counterpart's, and the sibling rows are
        // verbatim.
        let es = entry_follow_latest(&base_entries(), 0).expect("in range");
        assert_eq!(es[0]["policy"], serde_json::json!("follow_latest"));
        assert_eq!(es[0]["locked_semver"], Value::Null);
        assert_eq!(es[0]["unit_id"], serde_json::json!("u_zh"));
        assert_eq!(es[0]["rendition_id"], serde_json::json!("r_zh"));
        assert_eq!(es[1], base_entries()[1]);
        assert_eq!(es[2], base_entries()[2]);
        assert!(entry_follow_latest(&base_entries(), 3).is_none());
    }

    #[test]
    fn lock_current_commit_lands_on_the_base_row() {
        // Switched-view 版本锁定 (the toggle's other
        // half, 2026-12-05): the commit set is built
        // from the ORIGINAL entries — the follow-latest
        // row at pos locks onto the version in use
        // (here the presented counterpart's row id and
        // number: pinning the row pins its number), its
        // unit / rendition identity never moves, and
        // the sibling rows are verbatim. No version in
        // use builds nothing.
        let es = entry_lock_current(&base_entries(), 1, "en9", "9.9.9").expect("in range");
        assert_eq!(
            es[1]["policy"],
            serde_json::json!({"locked": {"version_id": "en9"}})
        );
        assert_eq!(es[1]["locked_semver"], serde_json::json!("9.9.9"));
        assert_eq!(es[1]["unit_id"], serde_json::json!("u_b"));
        assert_eq!(es[1]["rendition_id"], serde_json::json!("r_b"));
        assert_eq!(es[0], base_entries()[0]);
        assert_eq!(es[2], base_entries()[2]);
        assert!(entry_lock_current(&base_entries(), 3, "en9", "9.9.9").is_none());
        assert!(entry_lock_current(&base_entries(), 1, "", "").is_none());
    }

    #[test]
    fn policy_toggle_round_trips_both_ways() {
        // The toggle's two halves are exact duals over
        // the base rows: follow → lock the current
        // version → follow again restores the row's
        // follow shape (policy and cleared lock label),
        // and lock → follow → lock re-pins the version
        // in use.
        let base = base_entries();
        let locked = entry_lock_current(&base, 1, "zh2", "2.0.0").expect("in range");
        let followed = entry_follow_latest(&locked, 1).expect("in range");
        assert_eq!(followed[1], base[1]);
        let followed0 = entry_follow_latest(&base, 0).expect("in range");
        let relocked = entry_lock_current(&followed0, 0, "zh1", "1.0.0").expect("in range");
        assert_eq!(relocked[0], base[0]);
    }

    #[test]
    fn policy_view_reads_the_base_entry_under_switched_rows() {
        // The card's lock state under a switched row
        // set (2026-12-05): core's switch resolution
        // synthesizes Locked{presented} for the
        // PRESENTED entry, but the wall feeds the
        // shared entry_policy_view from the ORIGINAL
        // entry and its own resolution — a follow-
        // latest base entry reads follow (no false
        // lock), whatever its presentation claims.
        let base = base_entries();
        let own = serde_json::json!({"id": "zh2", "semver": "2.0.0"});
        assert!(matches!(
            entry_policy_view(&base[1], &own),
            EntryPolicyView::FollowLatest
        ));
        // A locked base entry's chip shows its OWN
        // stored number — not the number of the version
        // its own row happens to resolve to today, and
        // never a presented counterpart's.
        assert!(matches!(
            entry_policy_view(&base[0], &own),
            EntryPolicyView::Locked { semver } if semver == "1.0.0"
        ));
        assert!(matches!(
            entry_policy_view(&base[2], &Value::Null),
            EntryPolicyView::Locked { semver } if semver == "2.0.0"
        ));
        // A locked entry with no stored label falls
        // back to its own resolution's number — the
        // base row's version, not a switched row's.
        let bare = serde_json::json!({
            "unit_id": "u_x", "rendition_id": "r_x", "lang": "zh",
            "policy": {"locked": {"version_id": "x1"}},
            "locked_semver": null, "excerpt_slots": null,
        });
        assert!(matches!(
            entry_policy_view(&bare, &own),
            EntryPolicyView::Locked { semver } if semver == "2.0.0"
        ));
        assert!(matches!(
            entry_policy_view(&bare, &Value::Null),
            EntryPolicyView::Locked { semver } if semver.is_empty()
        ));
    }

    #[test]
    fn remove_commit_drops_exactly_the_base_row() {
        // Switched-view 删除 (same ruling): the row that
        // leaves the index is the base row at the
        // position — positions are 1:1 between the
        // original and switched views — and the rest
        // keep their order and shape.
        let es = entry_removed(&base_entries(), 1).expect("in range");
        assert_eq!(es.len(), 2);
        assert_eq!(es[0]["unit_id"], serde_json::json!("u_zh"));
        assert_eq!(es[1]["unit_id"], serde_json::json!("u_c"));
        assert!(entry_removed(&base_entries(), 3).is_none());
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
