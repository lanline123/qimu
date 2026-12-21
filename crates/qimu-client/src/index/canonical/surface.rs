//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ---------------------------------------------------------------------------
// The surface
// ---------------------------------------------------------------------------

/// One entry card's precomputed render data: the working face
/// renders from locals and collects actions, so no call happens
/// inside an egui closure.
pub(super) struct CanonicalCardData {
    pub(super) stored: Value,
    pub(super) resolved: Value,
    pub(super) module_id: String,
    pub(super) module_name: String,
    pub(super) version_number: String,
    /// The resolved module version's id — the rich card's
    /// cover and page tiles key on it through the canonical
    /// thumbnail channel (line UA / line UE).
    pub(super) resolved_version_id: String,
    pub(super) page_count: usize,
    pub(super) missing_translation: bool,
    pub(super) is_latest: bool,
    /// The entry module's formal versions as (id, number),
    /// newest first — the version quick strip's feed (line
    /// YD: the original entry card's strip, seated on the
    /// canonical switchable set: formals only, because a
    /// strip pick lands through ChangeVersion and a draft
    /// can never be a landing, fixed-purity ruling
    /// 2026-12-06 00:12).
    pub(super) strip_versions: Vec<(String, String)>,
}

/// The working face's live seats on an entry card — what
/// the read-only snapshot / pin cards do not carry. The
/// one card body paints both faces (convergence batch 4,
/// 2026-12-12; the two bodies were hand-kept twins, chip
/// row included): `None` is the inert card, `Some` adds
/// the missing-translation and draft marks, the action
/// cluster and the version quick strip, and arms the
/// tiles' double-click.
pub(super) struct EntryCardEdit<'a> {
    pub(super) entry_id: String,
    pub(super) module_id: &'a str,
    pub(super) toggle_block: Option<&'a str>,
    pub(super) strip_versions: &'a [(String, String)],
    pub(super) entry_drag_armed: bool,
    pub(super) actions: &'a mut Vec<CanonicalAction>,
}

/// Which sub-face the #20.1.1 workspace shows (user report
/// 2026-12-11: the header tabs looked like one page). The
/// six tabs ARE separate faces — 条目图墙 the editable
/// working wall, 提交图 this index's submission ledger,
/// 历史版本 the branch commit list and its read-only
/// snapshot, 钉板 the frozen pin set, 导出记录 the export
/// ledger, 派生关系 the lineage ledger — but three of
/// them render entry-card walls, so without a face title
/// they read as the same page. The dispatch is this one
/// pure function of the face state (the header's active
/// pill and the body below read the same verdict). The
/// face heads added then to tell the tabs apart were all
/// removed again (user ruling 2026-12-12: 全部都移除） —
/// the active pill alone names the face.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::index) enum CanonicalDetailFace {
    Work,
    Submissions,
    History,
    Compare,
    Pins,
    Exports,
    Lineage,
    Merge,
}

pub(in crate::index) fn canonical_detail_face(
    pins_open: bool,
    compare_open: bool,
    history_open: bool,
    submissions_open: bool,
    exports_open: bool,
    lineage_open: bool,
    merge_open: bool,
) -> CanonicalDetailFace {
    if pins_open {
        CanonicalDetailFace::Pins
    } else if compare_open && history_open {
        CanonicalDetailFace::Compare
    } else if history_open {
        CanonicalDetailFace::History
    } else if submissions_open {
        CanonicalDetailFace::Submissions
    } else if exports_open {
        CanonicalDetailFace::Exports
    } else if lineage_open {
        CanonicalDetailFace::Lineage
    } else if merge_open {
        CanonicalDetailFace::Merge
    } else {
        CanonicalDetailFace::Work
    }
}

pub(in crate::index) enum CanonicalAction {
    SelectIndex(String),
    /// A wall card's single click (user ruling
    /// 2026-12-06 21:42): select the index on the wall
    /// without opening it — the drill opens on the
    /// card's double click (SelectIndex) alone. The
    /// modifiers and the wall's display order ride
    /// along so the shared wall model (select.rs) can
    /// run Ctrl-toggle / Shift-range (user report
    /// 2026-12-15: neither worked on #20).
    WallSelectIndex {
        id: String,
        mods: egui::Modifiers,
        order: Vec<String>,
    },
    OpenWorkFace,
    OpenHistoryList,
    OpenPinsFace,
    /// Open the submissions face (line YQ): this index's
    /// records in the new submission system — the restored
    /// 提交图 tab on canonical data.
    OpenSubmissionsFace,
    /// Open the export ledger face (line YQ): the restored
    /// 导出记录 tab, reading the canonical export ledger.
    OpenExportsFace,
    /// Open the lineage face (line YQ): the restored
    /// 派生关系 tab, reading the canonical lineage ledger.
    OpenLineageFace,
    /// Open the branch-merge face (line YU): pick a source
    /// branch, read its three-way merge plan against the
    /// working branch, rule on the conflicts, land the
    /// merge as one commit.
    OpenMergeFace,
    /// Choose the merge face's source branch and load its
    /// plan (line YU).
    MergePickSource(String),
    /// Record one conflict ruling on the merge face
    /// (line YU): "target" / "source" / "drop".
    MergeResolve {
        entry_id: String,
        choice: String,
    },
    /// Land the merge with the recorded rulings (line YU).
    MergeExecute,
    /// The header's 重选页面: open the global re-pick
    /// session on the #30 wall (user rulings 2026-12-04
    /// 23:28 / 2026-12-11) — every entry module seeded
    /// active, plain clicks toggle, a double click
    /// drills into #31 to choose the module's version,
    /// and the bar's confirm makes the entry set exactly
    /// the final picks. Not the seam insert （页面库选择并
    /// 插入， where held modules grey out) and not the
    /// entry card's 模块更换 replacement.
    RePickEntry,
    /// Pick or unpick one commit for the history face's
    /// two-commit comparison (line YV).
    ToggleComparePick(String),
    /// Open the comparison of the two picked commits
    /// (line YV), ordered by commit time.
    OpenCompare,
    /// Close the comparison, back to the commit list
    /// (line YV).
    CloseCompare,
    ActivateSeam {
        before: Option<String>,
        after: Option<String>,
    },
    ActivateCard(String),
    ClearTarget,
    TogglePolicy(usize),
    MoveEntry(usize, bool),
    /// The entry drag's landing (line WJ, batch width
    /// tail line A): the dragged positions (display
    /// order; a lone card is a batch of one) reseat as
    /// one block in front of insertion seam `to`
    /// (pre-move coordinates), through the same
    /// full-order commit + history record the ↑/↓
    /// buttons land through.
    MoveEntriesTo(Vec<usize>, usize),
    /// The wall drag's reseat (line WJ): the dragged
    /// folder group's FULL new order, computed by the
    /// resolve from the display order and the drop seam;
    /// the apply calls the reseat route, which numbers the
    /// group's seats by position in one transaction.
    ReseatIndexes(Vec<String>),
    DeleteEntry(usize),
    SetPageOrder { entry_id: String, version_id: String, order: Vec<usize> },
    OpenReplace(String),
    OpenVersion(String),
    CopyEntry(String),
    CutEntry(String),
    Paste,
    OpenPick,
    /// The seam strip's 插入 PPT 文件 (line ZA): pick a
    /// PPT file, run it through the standing import funnel
    /// (which lands new modules), and insert the landed
    /// modules at this seam when the import's terminal
    /// beat lands — a composition of the two standing
    /// capabilities (the import funnel + ConfirmPick),
    /// with no road of its own.
    ImportPptAtSeam,
    ConfirmPick,
    ChangeVersion {
        entry_id: String,
        version_id: String,
    },
    OpenHistory(String),
    PublishPins(String),
    PublishPinsWithStrategy { commit_id: String, strategy: String },
    ClearPins,
    /// Confirm the open submission dialog: build the
    /// format-2 package from the local library and POST it
    /// to the server's submission door.
    ConfirmSubmission,
    /// Close the submission dialog without submitting.
    CancelSubmission,
    /// Open one index-level management dialog (rename /
    /// note / move folder / delete, line DF4 gap G4) for the
    /// named index, snapshotting its stored fields.
    OpenIndexManage {
        index_id: String,
        kind: CanonicalIndexManageKind,
    },
    /// Confirm the open rename / note dialog: one PUT with
    /// the dialog's full (name, folder_id, note) triple.
    ConfirmIndexManage,
    /// Move the dialog's index into the named folder (the
    /// move dialog's pick IS the write).
    MoveIndexToFolder(String),
    /// Confirm the open delete dialog: the hard DELETE.
    ConfirmDeleteIndex,
    CancelIndexManage,
    /// Switch the workspace's working branch (line YT):
    /// the header branch menu's pick of another branch.
    /// The workspace falls back to the working face on the
    /// branch it enters.
    SwitchBranch(String),
    /// Open the new-branch dialog (line YT), snapshotting
    /// the branch names the header just read (the confirm's
    /// duplicate check reads the snapshot; the open index
    /// and the fork source are read from the standing
    /// state when this applies).
    OpenBranchCreate {
        existing: Vec<String>,
    },
    /// Confirm the new-branch dialog: create the branch
    /// from the snapshot's fork source and switch the
    /// workspace onto it.
    ConfirmBranchCreate,
    /// Dismiss the new-branch dialog without creating.
    CancelBranchCreate,
}
