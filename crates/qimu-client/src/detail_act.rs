//! DetailAct 详情页动作词汇的中性安家（六阶段 R0）：本体仍是
//! #31 旧面的动作枚举，但 canonical 适配、review、org_copy 等
//! 多面共用此词汇，故自 content_detail/actions.rs 整文件抽出；
//! 分发仍在 content_detail/dispatch.rs。枚举本体逐字不变。

use super::*;

// DetailAct：详情页动作词汇（分发在 dispatch.rs）。

/// Deferred outcomes of one frame's wall/panel/history drawing.
/// The draw closures borrow the thumbnail cache through `self`,
/// so every store-touching follow-up is collected and executed
/// after the section has been drawn.
pub(crate) enum DetailAct {
    Bind(PageBindingRequest),
    Unbind {
        binding_id: String,
        ok_msg: String,
    },
    MarkMissing {
        from_version_id: String,
        from_slot: i64,
        to_version_id: String,
    },
    /// Version-set bind: the target version joins the shown
    /// (anchor) version's set whole, by number.
    BindVersionSet {
        target_version_id: String,
        anchor_version_id: String,
    },
    /// Version-set unbind: the target version leaves its set
    /// by taking a fresh module-unique number.
    UnbindVersionSet {
        target_version_id: String,
    },
    /// A numbered draft's publish (its card's inline input).
    PublishDraft {
        version_id: String,
        note: String,
        added: usize,
        semver: String,
        bump: String,
    },
    /// The unnumbered working card's publish. `working_id` is
    /// the live working row when one exists; without one the
    /// run side resolves the mirror state (head draft → its
    /// publish path; published head → seed, then publish).
    PublishWorking {
        working_id: Option<String>,
        rendition_id: String,
        head_id: String,
        head_is_draft: bool,
        note: String,
        added: usize,
        bump: String,
    },
    OpenDraftPublish(DraftPublishState),
    /// 定号插入： the working draft dropped onto a version card.
    InsertWorkingAt {
        working_id: Option<String>,
        rendition_id: String,
        base_version_id: String,
        base_semver: String,
    },
    DropVersion(String),
    ReorderPages {
        version_id: String,
        page_ids: Vec<String>,
        /// The page sequence BEFORE the drag (undo, Ctrl+Z):
        /// the reorder's inverse is the same core call with
        /// this sequence, so the act carries it along.
        old_page_ids: Vec<String>,
    },
    /// History drag-add (user supplement 2026-12-01): a
    /// numbered card's page dragged onto the working card's
    /// strip inserts into the working version at the seam
    /// index `at`, through the governed insert channel (the
    /// paste landing's own route — the target here is the
    /// working draft, so the insert files in place).
    InsertDraggedPages {
        target_version_id: String,
        at: usize,
        source_version_id: String,
        source_slot: usize,
    },
    /// Super-admin renumber of a history card's bigver.
    RenumberVersion {
        version_id: String,
        from: String,
        to: String,
    },
    /// Language marking on selected pages (user rulings
    /// 2026-12-01 and 2026-12-03): `page_ids` are the picked
    /// pages of the shown version; when they equal
    /// `all_page_ids` (the shown version's full page set) the
    /// run relabels THAT VERSION — language lives on the
    /// version, and no collision with a same-language sibling
    /// card is possible — otherwise it migrates the subset
    /// into the target language (the receiving version there
    /// carries the language). `cur_lang` is the shown
    /// version's own current language, code form.
    /// `rendition_id` rides along as the version's row
    /// context; the write itself is per-version.
    MarkLangPages {
        version_id: String,
        rendition_id: String,
        page_ids: Vec<String>,
        all_page_ids: Vec<String>,
        cur_lang: String,
        lang: String,
    },
    /// Page-wall context menu （剪切 / 复制 / 删除）: the
    /// bottom-bar buttons' page arms on the card menu —
    /// the run side calls the very machines the bar calls
    /// (deferred-cut registration, page copy, the governed
    /// page delete with its published-version refusal).
    CutPages {
        version_id: String,
        slots: Vec<usize>,
    },
    CopyPages {
        version_id: String,
        slots: Vec<usize>,
    },
    DeletePages {
        version_id: String,
        slots: Vec<usize>,
    },
    /// Page-wall drag dropped on a version card (user
    /// supplement 2026-12-02): the one dragged page moves
    /// into the target version's editable endpoint,
    /// appended at its end. `slot` is the page's wall
    /// slot, for the selection shift the commit leaves.
    PageDropOnVersion {
        version_id: String,
        page_id: String,
        slot: usize,
        target_version_id: String,
    },
    /// Page-wall drag dropped on a version seam band:
    /// the seam births a new version holding only the
    /// dragged page, and the page leaves the source —
    /// the drag form of the seam paste's move completion.
    PageDropOnSeam {
        version_id: String,
        page_id: String,
        slot: usize,
        rendition_id: String,
        seat: usize,
    },
    /// Version card dropped onto another version card
    /// (user ruling 2026-12-03): the source version's
    /// pages run through the standing page-level language
    /// split — same language as the target, they all move
    /// into the target （成组， the source dissolves);
    /// a different language, they bind to the target's
    /// pages in sequence order. A working draft on either
    /// side formalizes in place first （卷入即转正）.
    VersionCardDrop {
        source_version_id: String,
        target_version_id: String,
    },
    /// Version-use marker set / clear (USE_SEL).
    UseSel {
        rendition_id: String,
        version_id: Option<String>,
        semver: String,
    },
    /// One history language chip's cycle (explicit mount).
    LangMount {
        version_id: String,
        lang: String,
        state: &'static str,
        toast: String,
    },
    /// History-card drag: reorder the line and renumber it.
    ReorderLine {
        rendition_id: String,
        version_ids: Vec<String>,
    },
}

