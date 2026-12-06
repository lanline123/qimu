//! 索引域（#7/#7c）：新基座索引面与页面导航壳。
//!
//! 子模块分工：
//! - `overview`：页面入口——新建索引动作与主体分发（恒 canonical 面）；
//! - `pick`：选页条——只余 #105 绑定选页（PickState::Bind）的条面；
//! - `canonical`：新基座索引面（线 E）——canonical resolved 读与
//!   commit、钉板与发布/历史面（同一条解析链）；
//! 本文件只留共享状态类型与页面导航壳（ix_nav_body）。
//! 旧索引面（总览墙/详情/条目粘贴/插入排序/谱系/合并/快照/历史墙）
//! 已于六阶段批次 2 整批删除（线 I-2）。
//! 新功能落点规矩：新职责域开新的子文件，不往 mod.rs 与既有子文件里堆；
//! 只有跨域共用的状态类型与 helpers 才进 mod.rs。

use super::*;

mod canonical;
mod overview;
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
    // Line E canonical surface state (#20.1.1 on the new
    // foundation). The surface reads and commits through the
    // canonical module-index routes on every frame, so these
    // fields are its whole state — nothing else is cached.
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

/// A temporary pick session hosted on the content page.
/// Only the Bind variant survives phase 6: the #105-initiated
/// session (user口径 2026-12-01 19:06) — a language module's
/// 绑定 button jumps here to pick the counterpart pages on
/// the page wall; confirm binds them and returns to the
/// stashed light, cancel returns without binding. The
/// index-initiated variants (Pages / Insert / SwapModule /
/// CreateIndex) died with the legacy index face in batch 2.
#[derive(Clone)]
pub(super) enum PickState {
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
}

impl App {
    pub(super) fn ix_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row, same pattern as the other folder-tree
        // sidebars (user ruling 2026-11-24).
        self.sr_folder_header(ui, "index");
        // Line DF3: the tree's seat on this page belongs
        // to the canonical face — the open canonical
        // index's home folder when one is open (a
        // folder-less index keeps the Some("") 未分类
        // sentinel), else the face's folder seat.
        let mut selected = match self
            .index
            .canonical_selected_id
            .as_ref()
            .and_then(|id| self.index.canonical_index_folders.get(id))
        {
            Some(folder) => Some(folder.clone()),
            None => self.index.canonical_folder.clone(),
        };
        let anchor = self.index.canonical_filter.clone();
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
