//! 回收站域：回收/还原/清仓、撤销/重做与回收站页。

use super::*;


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

/// One undoable operation on the session undo stack (Ctrl+Z,
/// user ruling 2026-11-25). Every variant carries the
/// PRE-operation snapshot its inverse needs — captured from the
/// local library before the operation ran (core undo faces in
/// qimu_core::store) — and the inverse is a snapshot write-back,
/// never a re-run of the forward logic with flipped arguments.
/// Entries exist only for operations that landed in the local
/// library: with no local library open there is nothing to
/// snapshot from, and the stack stays empty (declared scope —
/// the organization faces' server-side objects are excluded,
/// except that a delete batch's locally-held rows still record
/// while its server-held rows do not). The stack is
/// session-only: it starts empty at launch and is cleared on
/// account reset. Redo (Ctrl+Y) lives in `RedoAction` below:
/// executing an undo first captures the current state as a
/// redo entry, and executing a redo captures its counter-entry
/// back — the two stacks are mirror images over the same core
/// snapshot/restore faces.
/// One version's language relabel (language marking, user
/// rulings 2026-12-01 and 2026-12-03): the version wore
/// `from_lang` before the marking and `to_lang` after it —
/// language lives on the version, so the snap names the
/// version, never its rendition. The relabel is its own
/// inverse, so undo and redo carry the same snaps and differ
/// only in which of the two languages they write back. A
/// batch marking (the #30 wall's whole-block relabel) is a
/// list of these under ONE stack entry.
#[derive(Debug, Clone)]
pub(super) struct VersionLangSnap {
    pub(super) unit_id: String,
    pub(super) version_id: String,
    pub(super) from_lang: String,
    pub(super) to_lang: String,
}

/// One page removed from a working version by the #31
/// bottom-bar page delete (user ruling 2026-12-01): its slot
/// in the version's pre-delete sequence, its page entity id,
/// and its own single-page fragment (base64). The fragment's
/// content is unchanged by the removal, so the governed
/// insert channel re-registers the page to this very entity
/// when the undo puts it back.
#[derive(Debug, Clone)]
pub(super) struct RemovedPageSnap {
    pub(super) slot: usize,
    pub(super) page_id: String,
    pub(super) frag_b64: String,
}

/// One destination leg of a deferred-cut move (stage 3):
/// the pages named by `page_ids` left the move's source
/// version and landed in `dst_version_id` at `dst_pos`.
/// `dst_before_ids` / `dst_after_ids` are the leg's guard
/// images (the destination's page list before / after the
/// leg); the wall landing creates its destination blocks
/// for the move (`dst_created_unit`), the #31 landing
/// moves into an existing block's version.
#[derive(Debug, Clone)]
pub(super) struct MovedPageLeg {
    pub(super) dst_version_id: String,
    pub(super) dst_unit_id: String,
    pub(super) dst_before_ids: Vec<String>,
    pub(super) dst_after_ids: Vec<String>,
    pub(super) dst_pos: usize,
    pub(super) page_ids: Vec<String>,
    pub(super) dst_created_unit: bool,
}

pub(super) enum UndoAction {
    /// Card drag (move_units): restore every unit's recorded
    /// home + seat (the move renumbers the whole library).
    /// `post` is the move's post-image — the undo's guard
    /// image (multi-open §4.5, the MergePage pre/post
    /// precedent): the restore refuses when the library's
    /// positions no longer match it, so an undo can never
    /// blindly overwrite a reorder another window made.
    MoveUnits {
        positions: Vec<UnitPosition>,
        post: Vec<UnitPosition>,
    },
    /// Index overview drag (reseat_indexes): restore every
    /// index's recorded seat (the reseat renumbers the whole
    /// folder group). Seat-only, where MoveUnits carries home
    /// + seat: a reseat never rehomes, so there is no home to
    /// restore. `post` is the reseat's post-image — the
    /// undo's guard image (multi-open §4.5, as on MoveUnits).
    MoveIndexes {
        positions: Vec<IndexPosition>,
        post: Vec<IndexPosition>,
    },
    /// Single-page merge into a draft: restore the target draft
    /// row (pre) and resurrect the dissolved source unit. `post`
    /// is the draft the merge produced — the undo's guard image.
    MergePage {
        target_id: String,
        source: UnitSnapshot,
        pre: VersionRowSnap,
        post: VersionRowSnap,
    },
    /// Whole-card merge into NEW numbered drafts (user
    /// ruling 2026-12-02; one draft per source language
    /// line since 2026-12-03): delete the drafts the merge
    /// borned in the target and resurrect the dissolved
    /// source unit. `created` is the undo's whole guard
    /// image — no target pre-image rides along: the merge
    /// touched no target row, so there is nothing on that
    /// side to restore.
    MergeNewDraft {
        target_id: String,
        source: UnitSnapshot,
        created: Vec<VersionRowSnap>,
    },
    /// Dual-route card merge (user ruling 2026-12-03):
    /// colliding (and unpublished) source lines were born
    /// as unnumbered drafts of the target, foreign
    /// published lines were absorbed as formal versions
    /// keeping their numbers. The inverse deletes every
    /// created version, drops the renditions the absorb
    /// route created (`created_renditions`, each only
    /// once it stands empty) and resurrects the
    /// dissolved source unit. `created` is the undo's
    /// guard image, as in MergeNewDraft. `rebinds` is
    /// the absorb route's reference migration (index /
    /// assembly entries and showroom pins re-pointed at
    /// the surviving module): the undo rolls each one
    /// back to the dissolved source, the redo re-points
    /// them, under core's guards.
    MergeDualRoute {
        target_id: String,
        source: UnitSnapshot,
        created: Vec<VersionRowSnap>,
        created_renditions: Vec<RenditionRec>,
        rebinds: MergeRebinds,
    },
    /// Language-line split-out (user ruling 2026-12-03):
    /// one language line of a module moved into a newborn
    /// module. The inverse consumes the split's own record
    /// — the new module dissolves and every moved version,
    /// record and reference returns to the source module —
    /// under the core's snapshot-equality guards; the
    /// record is also exactly what re-applying needs, so
    /// the redo entry is minted from it without a fresh
    /// capture (the MergeDualRoute discipline).
    SplitOutLine { record: SplitOutRecord },
    /// Version-card merge (user ruling 2026-12-03, #31
    /// version card dropped onto a version card, same
    /// language): the source version's pages were appended
    /// into the target's editable endpoint — `dst_pre` /
    /// `dst_post` are that one row before / after — and
    /// the source was dissolved. The inverse restores the
    /// endpoint's pre-merge content and resurrects the
    /// source from its full capture (row + tags +
    /// bindings), under core's guards. A working draft the
    /// gesture formalized first is NOT un-published by the
    /// undo: the capture post-dates the formalization, so
    /// the source returns as the formal version it became
    /// (publishing is never undoable in this app).
    MergedVersion {
        unit_id: String,
        src: VersionRowSnap,
        src_tags: Vec<VerTagRec>,
        src_bindings: Vec<PageBindingRec>,
        dst_pre: VersionRowSnap,
        dst_post: VersionRowSnap,
    },
    /// 缝位新建版本 (user ruling 2026-12-02): the inverse
    /// deletes the seam-born version and restores the whole
    /// line's pre-insert numbers + display positions. `pre` /
    /// `post` are whole-line snapshots (rows + positions);
    /// `post` includes the created row — it is the undo's
    /// guard image.
    InsertedVersionAt {
        unit_id: String,
        rendition_id: String,
        new_version_id: String,
        pre: Vec<VersionLineSnap>,
        post: Vec<VersionLineSnap>,
    },
    /// Page-entity merge (fingerprint dedup phase 2): the
    /// inverse is the core alias rollback — drop the alias
    /// row and move the loser's variant row back into
    /// `pages`. No snapshot rides along: the variant row in
    /// the store IS the loser's full pre-image.
    PageMerged { loser_id: String, winner_id: String },
    /// Soft deletes (bottom-bar batch, Delete key, single-item
    /// trash buttons, cut): drop these trash overlay rows.
    TrashBatch { rows: Vec<TrashRec> },
    /// A delete that locally removed server decks (user
    /// ruling 2026-12-02 15:36, the deletion exception to the
    /// copy rule), alone or mixed into a batch with local
    /// soft deletes: restore the trash rows through the trash
    /// channel and lift the removed decks' shadows
    /// (org_shadowed) — one entry, one Ctrl+Z, however the
    /// batch was mixed. `rows` may be empty (a pure-removal
    /// batch); `org_ids` names the shadowed server items.
    RemovedDecks {
        rows: Vec<TrashRec>,
        org_ids: Vec<String>,
    },
    /// Creations (combine, paste): the inverse of creating is
    /// the app's own soft delete — the created blocks go to the
    /// trash, from where the user can still restore them by
    /// hand (there is no redo, so a hard delete would make an
    /// accidental Ctrl+Z unrecoverable).
    CreatedUnits { ids: Vec<String> },
    /// 组合为索引： same soft-delete inverse for the index.
    CreatedIndex { id: String },
    /// Inbox folder filing (share wall drag, user ruling
    /// 2026-12-02): restore every share's recorded previous
    /// folder assignment ("" = unfiled) through the inbox
    /// assignment map — the only channel the filing used.
    /// `entries` is (item id, previous folder id) in drop
    /// order.
    InboxFolderFiled { entries: Vec<(String, String)> },
    /// 解除组合： trash the split blocks AND restore the
    /// original from the trash, as one step.
    Ungroup {
        created: Vec<String>,
        original: TrashRec,
    },
    /// #101 draft page reorder: re-run the reorder with the
    /// pre-drag page sequence (the core reorder is its own
    /// inverse for a same-set permutation, bindings included).
    ReorderDraft {
        version_id: String,
        unit_id: String,
        old_page_ids: Vec<String>,
    },
    /// Language marking (per-version form): write every
    /// snap's `from_lang` back onto its version. A batch
    /// marking is ONE entry, however many versions it
    /// relabeled.
    VersionLang { entries: Vec<VersionLangSnap> },
    /// Page binding write (bind / move-bind / unbind from #31
    /// or #105, language module D10, user ruling 2026-12-01):
    /// restore the rows the write removed (verbatim originals,
    /// snapshotted before the write landed) and drop the rows
    /// it added (by id). The swap rides call_work, so it lands
    /// in whichever library owns the unit — the same channel
    /// the write itself used.
    PageBindings {
        unit_id: String,
        removed: Vec<Value>,
        added_ids: Vec<String>,
    },
    /// #31 page delete (bottom-bar delete with a page
    /// selection, user ruling 2026-12-01): put the removed
    /// pages back into the version at their recorded slots
    /// through the governed insert channel. `before_ids` is
    /// the version's full pre-delete page-id list — the
    /// guard image: the undo runs only while the version's
    /// current list is still the delete's post-image
    /// (before minus the removed slots), checked wherever
    /// the local library can read it.
    RemoveVersionPages {
        version_id: String,
        unit_id: String,
        before_ids: Vec<String>,
        removed: Vec<RemovedPageSnap>,
    },
    /// Deferred-cut move (stage 3): pages moved out of one
    /// source version into one or more destination versions
    /// through the core's atomic move (the #31 page landing
    /// is a single leg; the #30 wall landing creates one
    /// blank block per leg). The inverse takes every leg's
    /// pages back out of its destination (guarded on each
    /// destination still holding its post-move list, and
    /// the source its own) and re-inserts them into the
    /// source at their recorded slots through the governed
    /// insert channel — the RemoveVersionPages discipline,
    /// fanned out over legs. A created-unit leg inverts by
    /// retiring the whole block into the recycle bin
    /// instead of removing its pages: its destination
    /// holds exactly the leg's pages, and the removal
    /// channel may never empty a version (and refuses a
    /// formal version outright, which is what a created
    /// block's receiving draft becomes at birth). An
    /// in-place leg (destination == source, the whole
    /// list moved) inverts by reordering back to
    /// `src_before_ids` instead, since the removal step
    /// may never empty a version.
    MovedVersionPages {
        src_version_id: String,
        src_unit_id: String,
        src_before_ids: Vec<String>,
        moved: Vec<RemovedPageSnap>,
        legs: Vec<MovedPageLeg>,
    },
    /// Folder creation: delete the folder again — guarded on it
    /// still being empty at undo time.
    FolderCreated { id: String },
    /// Folder rename (sidebar or folder-flow header): rename
    /// back to the recorded name.
    FolderRenamed { id: String, old_name: String },
    /// Folder note edit (folder-flow header): write the
    /// recorded note back.
    FolderNote { id: String, old_note: String },
    /// Sidebar folder drag: restore the scope's recorded tree
    /// positions. `post` is the move's post-image, the undo's
    /// guard image (multi-open §4.5, as on MoveUnits).
    FolderMoved {
        positions: Vec<FolderPosition>,
        post: Vec<FolderPosition>,
    },
    /// Folder delete (either mode): restore from the delete's
    /// pre-image snapshot.
    FolderDeleted { snap: FolderDeleteSnapshot },
    /// Deck folder filing (showroom / library deck drag, user
    /// ruling 2026-12-02): restore every deck's recorded
    /// previous folder assignment ("" = unfiled) through the
    /// channel the filing used — the plaza assignment for
    /// showroom items, the library assignment map for local
    /// decks. `library` names the channel; `entries` is
    /// (deck id, previous folder id) in drop order.
    DeckFolderFiled {
        library: bool,
        entries: Vec<(String, String)>,
    },
    /// Index folder filing (#20 overview drag + #20.1 move
    /// dialog, user ruling 2026-12-02): restore every index's
    /// recorded previous folder ("" = 未分类) through the
    /// filing's own route (POST /v1/indexes/{id}/folder).
    /// `entries` is (index id, previous folder id) in filing
    /// order.
    IndexFolderFiled { entries: Vec<(String, String)> },
    /// The #10 merged wall's seat reorder (user ruling
    /// 2026-12-02): restore the seat list the drop replaced
    /// — the whole list, since a seat order is one
    /// indivisible arrangement (MoveUnits' whole-library
    /// positions, one wall over). An empty list restores
    /// the unseated newest-first order. The restore runs
    /// through set_all_wall_seats, the drop's own setter.
    DeckOrderMoved {
        seats: Vec<String>,
    },
}

/// One undo stack entry: the user-readable label the undo
/// toast names («已撤回：{label}») plus the inverse payload.
pub(super) struct UndoEntry {
    pub(super) label: String,
    pub(super) action: UndoAction,
}

/// One redoable operation on the session redo stack (Ctrl+Y,
/// user ruling 2026-11-25): the mirror image of `UndoAction`.
/// An undo creates one entry here by capturing the CURRENT
/// (post-operation) state before it restores the pre-image;
/// executing the entry restores that post-operation state and
/// captures its own counter-entry back onto the undo stack,
/// so undo/redo can walk the same operation back and forth.
/// Payloads therefore name post-operation state, in whatever
/// shape the matching restore consumes — where a restore is
/// direction-free (positions, trash overlays) the payload is
/// the same shape as the undo's; where the forward effect is
/// its own operation (merge, folder delete) the payload is
/// what that operation needs to re-run under its guards.
/// Recording a NEW undoable operation clears the whole stack
/// (standard semantics: the future it described is gone), and
/// the account reset clears it with the undo stack. Depth is
/// bounded by the same `undo_limit` setting as the undo stack.
pub(super) enum RedoAction {
    /// Card drag: restore every unit's post-move home + seat
    /// (the same whole-library restore as the undo, fed the
    /// positions captured while the move was in effect).
    /// `post` is the image the redo presumes the library is
    /// still in — the state the undo left behind (the undo
    /// entry's `positions`) — and guards the restore the same
    /// way (multi-open §4.5).
    MoveUnits {
        positions: Vec<UnitPosition>,
        post: Vec<UnitPosition>,
    },
    /// Index overview drag: restore every index's post-reseat
    /// seat (the same whole-set restore as the undo, fed the
    /// positions captured while the reseat was in effect).
    /// `post` is the image the redo presumes the library is
    /// still in — the state the undo left behind — and
    /// guards the restore the same way (multi-open §4.5).
    MoveIndexes {
        positions: Vec<IndexPosition>,
        post: Vec<IndexPosition>,
    },
    /// Single-page merge: re-apply the merge — the target
    /// draft returns to the `post` row and the source unit
    /// (resurrected by the undo, verified unchanged against
    /// its snapshot) dissolves again.
    MergePage {
        target_id: String,
        source: UnitSnapshot,
        pre: VersionRowSnap,
        post: VersionRowSnap,
    },
    /// Whole-card merge into new drafts: re-apply — the
    /// created draft rows are re-inserted verbatim and the
    /// source unit (resurrected by the undo, verified
    /// unchanged against its snapshot) dissolves again.
    MergeNewDraft {
        target_id: String,
        source: UnitSnapshot,
        created: Vec<VersionRowSnap>,
    },
    /// Dual-route card merge: re-apply — the absorb
    /// route's renditions are re-created first, the
    /// created version rows (drafts and formal versions)
    /// are re-inserted verbatim, and the source unit
    /// (resurrected by the undo, verified unchanged
    /// against its snapshot) dissolves again.
    MergeDualRoute {
        target_id: String,
        source: UnitSnapshot,
        created: Vec<VersionRowSnap>,
        created_renditions: Vec<RenditionRec>,
        rebinds: MergeRebinds,
    },
    /// Language-line split-out: re-apply — the new module
    /// is reborn from the record and the line moves out
    /// again, under `redo_split_out_language_line`'s own
    /// guards.
    SplitOutLine { record: SplitOutRecord },
    /// Version-card merge: re-apply — the target endpoint
    /// returns to its post-merge row and the source version
    /// (resurrected by the undo, verified unchanged against
    /// its capture) dissolves again.
    MergedVersion {
        unit_id: String,
        src: VersionRowSnap,
        src_tags: Vec<VerTagRec>,
        src_bindings: Vec<PageBindingRec>,
        dst_pre: VersionRowSnap,
        dst_post: VersionRowSnap,
    },
    /// 缝位新建版本： re-apply the insert from the recorded
    /// line snapshots — the shifted rows take their
    /// post-insert numbers back and the created row is
    /// resurrected verbatim.
    InsertedVersionAt {
        unit_id: String,
        rendition_id: String,
        new_version_id: String,
        pre: Vec<VersionLineSnap>,
        post: Vec<VersionLineSnap>,
    },
    /// Page-entity merge: re-apply the merge — the undo
    /// restored the loser as an independent page; merging
    /// again re-creates the alias + variant under the
    /// store's own guards.
    PageMerged { loser_id: String, winner_id: String },
    /// Soft deletes: re-apply the trash overlay rows the undo
    /// dropped (core re-mints the rows and returns them for
    /// the counter-entry).
    TrashBatch { rows: Vec<TrashRec> },
    /// Locally removed server decks: re-apply the removal —
    /// re-trash the rows (core re-mints them for the
    /// counter-entry) and re-shadow the decks.
    RemovedDecks {
        rows: Vec<TrashRec>,
        org_ids: Vec<String>,
    },
    /// Creations the undo soft-deleted: restore exactly the
    /// trash rows that undo created for them.
    CreatedUnits { rows: Vec<TrashRec> },
    /// 组合为索引： same, for the index's trash row.
    CreatedIndex { rows: Vec<TrashRec> },
    /// Inbox folder filing: re-apply the recorded assignments
    /// (item id, folder id) through the inbox assignment map.
    InboxFolderFiled { entries: Vec<(String, String)> },
    /// 解除组合： re-trash the original and restore the split
    /// blocks from the trash rows the undo created for them.
    Ungroup {
        created_rows: Vec<TrashRec>,
        original_id: String,
    },
    /// #101 draft page reorder: re-run the reorder with the
    /// post-drag page sequence the undo captured.
    ReorderDraft {
        version_id: String,
        unit_id: String,
        new_page_ids: Vec<String>,
    },
    /// Language marking (per-version form): re-apply every
    /// snap's `to_lang` to its version.
    VersionLang { entries: Vec<VersionLangSnap> },
    /// Page binding write: re-apply it — drop the rows the
    /// undo restored (named by the ids the undo's swap minted
    /// for them) and re-create the rows the original write
    /// added (verbatim originals, captured by the undo).
    PageBindings {
        unit_id: String,
        added: Vec<Value>,
        removed_ids: Vec<String>,
    },
    /// #31 page delete: re-apply it — the governed
    /// remove-pages call takes the same pages out again. The
    /// payload is the undo's own snapshot (the pair is its
    /// own inverse, like VersionLang): the redo runs only
    /// while the version's current list is still the restored
    /// `before_ids` list, checked wherever the local library
    /// can read it.
    RemoveVersionPages {
        version_id: String,
        unit_id: String,
        before_ids: Vec<String>,
        removed: Vec<RemovedPageSnap>,
    },
    /// Deferred-cut move: re-apply it — every leg runs
    /// through the core's atomic move again, out of the
    /// source the undo restored. The payload is the undo's
    /// own snapshot (the pair is its own inverse, like
    /// RemoveVersionPages): the redo runs only while the
    /// source still holds its pre-move list and every
    /// destination its own pre-move list, checked wherever
    /// the local library can read them. (A created-unit
    /// leg's block stands in the recycle bin after the
    /// undo, its version still holding the moved pages:
    /// the redo restores the block from the bin — guarded
    /// on that post-move list — and takes the pages back
    /// out of the source, instead of moving them again.)
    MovedVersionPages {
        src_version_id: String,
        src_unit_id: String,
        src_before_ids: Vec<String>,
        moved: Vec<RemovedPageSnap>,
        legs: Vec<MovedPageLeg>,
    },
    /// Folder creation: re-insert the folder row the undo
    /// deleted, verbatim (identity and fields preserved).
    FolderCreated { folder: qimu_core::store::FolderRec },
    /// Folder rename: rename to the post-rename name.
    FolderRenamed { id: String, new_name: String },
    /// Folder note edit: write the post-edit note back.
    FolderNote { id: String, new_note: String },
    /// Sidebar folder drag: restore the scope's post-move
    /// tree positions. `post` is the guard image, as on the
    /// MoveUnits redo.
    FolderMoved {
        positions: Vec<FolderPosition>,
        post: Vec<FolderPosition>,
    },
    /// Folder delete: re-run the delete the snapshot
    /// describes (same root, same mode) against the current
    /// tree; core returns the fresh pre-image it consumed for
    /// the counter-entry.
    FolderDeleted { snap: FolderDeleteSnapshot },
    /// Deck folder filing: re-apply the recorded assignments
    /// (deck id, folder id) through the filing's channel.
    DeckFolderFiled {
        library: bool,
        entries: Vec<(String, String)>,
    },
    /// Index folder filing: re-apply the recorded folders
    /// (index id, folder id) through the filing's route.
    IndexFolderFiled { entries: Vec<(String, String)> },
    /// The #10 merged wall's seat reorder: re-apply the
    /// seat list (the whole list, as the undo records it).
    DeckOrderMoved {
        seats: Vec<String>,
    },
}

/// One redo stack entry: the label of the operation it
/// re-applies (the redo toast names it «已重做：{label}») plus
/// the forward payload.
pub(super) struct RedoEntry {
    pub(super) label: String,
    pub(super) action: RedoAction,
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

/// Org-trash merge result from the trash page's worker thread
/// (see App::trash_load): the generation the fetch was started
/// for, and the server's trash rows — or the call's failure,
/// whose kind the drain turns into the reachability latch
/// exactly as App::call would have.
pub(super) type TrashOrgEvent = (u64, Result<Vec<Value>, CallFail>);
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
        // no server connection at all; organization showroom rows
        // join through the same call_work path when connected.
        // This page has no not-connected state.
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
                // F6: with a local library open, the local face
                // answers GET /v1/trash by itself, so organization
                // trash rows (showroom items trashed on the
                // server) never reached this page — even though
                // their restore/purge calls already route to the
                // server by row ownership. Merge the server's
                // rows in while connected (the server filters
                // them by the caller's rights), marked "org" so
                // purge-all can route them back individually.
                // Local-first (user ruling 2026-11-30: the trash
                // is a local feature, usable with no server at
                // all): the local rows above are already on
                // screen, and the merge runs on a worker thread,
                // landing through the per-frame drain
                // (drain_trash_org) — a server that has silently
                // died can no longer park this page on a connect
                // or read timeout before the local rows show.
                // Offline, or with no local library (where
                // call_work already reads the server), nothing
                // changes.
                self.trash_org_gen += 1;
                if self.local.is_some() && self.org_online() && self.trash_org_inflight.is_none() {
                    let gen = self.trash_org_gen;
                    self.trash_org_inflight = Some(gen);
                    let server = self.server.clone();
                    let token = self.token.clone();
                    let tx = self.trash_org_tx.clone();
                    let wake = self.egui_ctx.clone();
                    std::thread::spawn(move || {
                        let res =
                            raw_call_k(&server, token.as_deref(), "GET", "/v1/trash", None, false)
                                .map(|v| {
                                    v.get("items")
                                        .and_then(|x| x.as_array())
                                        .cloned()
                                        .unwrap_or_default()
                                });
                        let _ = tx.send((gen, res));
                        if let Some(ctx) = &wake {
                            ctx.request_repaint();
                        }
                    });
                }
            }
            Err(e) => {
                // Stay loaded (no per-frame retry spin); the list
                // frame shows the error with an explicit retry.
                self.trash.loaded = true;
                self.trash.load_error = e;
            }
        }
    }

    /// Land a finished org-trash merge (worker thread, see
    /// trash_load): feed the reachability latch from the call's
    /// outcome exactly as App::call does, then merge the rows
    /// into the loaded list — dedupe by row id, server rows
    /// marked "org". A result whose generation no longer
    /// matches (a newer load, an account reset) is dropped; a
    /// list that has since been invalidated is left alone (its
    /// pending reload starts a fresh merge).
    pub(super) fn drain_trash_org(&mut self) {
        while let Ok((gen, res)) = self.trash_org_rx.try_recv() {
            if self.trash_org_inflight == Some(gen) {
                self.trash_org_inflight = None;
            }
            if gen != self.trash_org_gen {
                continue;
            }
            match res {
                Ok(rows) => {
                    self.org_unreachable.set(false);
                    if !self.trash.loaded {
                        continue;
                    }
                    for row in rows {
                        if !self.trash.items.iter().any(|x| s(x, "id") == s(&row, "id")) {
                            let mut row = row;
                            row["org"] = json!(true);
                            self.trash.items.push(row);
                        }
                    }
                }
                Err(CallFail::Http(_)) => self.org_unreachable.set(false),
                Err(CallFail::Transport(_)) => self.org_unreachable.set(true),
            }
        }
    }

    // ---------------- undo (Ctrl+Z) ----------------

    /// Record one completed operation on the undo stack.
    /// Recording is local-library-only (see UndoAction): with
    /// no local library open — or undo turned off in settings
    /// (limit 0) — nothing is ever pushed, so Ctrl+Z stays
    /// inert rather than half-working. Pushing past the limit
    /// drops the OLDEST entries: the stack is a sliding window
    /// of the most recent operations, in order.
    pub(super) fn push_undo(&mut self, label: String, action: UndoAction) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        // A new operation forks the timeline: the redo stack's
        // captured futures no longer describe reachable states.
        self.redo_stack.clear();
        self.undo_stack.push(UndoEntry { label, action });
        let limit = self.undo_limit as usize;
        while self.undo_stack.len() > limit {
            self.undo_stack.remove(0);
        }
    }

    /// Record the redo entry an undo just captured (see
    /// RedoAction). Internal counterpart of `push_undo` with
    /// the opposite stack discipline: it never touches the
    /// undo stack, and it is gated on the same conditions (a
    /// local library, undo not switched off), so a redo entry
    /// can never outlive the world it was captured from.
    pub(super) fn push_redo(&mut self, entry: RedoEntry) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        self.redo_stack.push(entry);
        let limit = self.undo_limit as usize;
        while self.redo_stack.len() > limit {
            self.redo_stack.remove(0);
        }
    }

    /// Record the counter-entry a redo just captured back onto
    /// the undo stack. Like `push_redo`, an internal push: it
    /// must NOT clear the redo stack (the entries below the
    /// one being redone stay reachable), which is exactly what
    /// distinguishes it from `push_undo`.
    pub(super) fn push_undo_counter(&mut self, label: String, action: UndoAction) {
        if self.local.is_none() || self.undo_limit <= 0 {
            return;
        }
        self.undo_stack.push(UndoEntry { label, action });
        let limit = self.undo_limit as usize;
        while self.undo_stack.len() > limit {
            self.undo_stack.remove(0);
        }
    }

    /// After a successful trash operation, gather the LOCAL
    /// trash rows it created for the given (kind, object_id)
    /// pairs and record them as one undo entry. Pairs whose
    /// rows live on the server (organization showroom items)
    /// are simply absent locally and drop out — the entry then
    /// covers exactly the part of the batch this library owns.
    /// Suspended while a composite operation (ungroup, cut) is
    /// running its own sub-steps through the trash funnel.
    pub(super) fn record_trash_undo(&mut self, label: String, pairs: &[(&str, &str)]) {
        if self.undo_suspend > 0 {
            return;
        }
        let Some(local) = self.local.clone() else {
            return;
        };
        let rows: Vec<TrashRec> = pairs
            .iter()
            .filter_map(|(kind, id)| local.undo_trash_find(kind, id))
            .collect();
        if rows.is_empty() {
            return;
        }
        self.push_undo(label, UndoAction::TrashBatch { rows });
    }

    /// The soft-delete inverse for created objects (combine /
    /// paste / ungroup leftovers): send them to the trash
    /// through the same route every delete uses. Goes through
    /// call_work directly (never the recording trash_add
    /// funnel), so an undo never records itself.
    pub(super) fn undo_trash_created(&mut self, kind: &str, ids: &[String]) -> Result<(), String> {
        let mut failed: Vec<String> = Vec::new();
        for id in ids {
            if self
                .call_work(
                    "POST",
                    "/v1/trash",
                    Some(json!({ "kind": kind, "object_id": id })),
                )
                .is_err()
            {
                failed.push(id.clone());
            }
        }
        if failed.is_empty() {
            self.trash.loaded = false;
            Ok(())
        } else {
            Err(format!("{} 项未能移入回收站", failed.len()))
        }
    }

    /// Ctrl+Z: run the newest entry's inverse. The entry is
    /// consumed either way — a guard refusal reports why and
    /// does NOT leave the entry on top (it could never succeed
    /// later, and leaving it would wall off every older entry
    /// behind it). Refresh rides the phase-1 change events,
    /// scoped to the slices the inverse touched; the folder
    /// arms reuse the folder operations' own re-reads.
    ///
    /// Each arm ALSO captures the operation's post-image from
    /// the current state before the inverse runs and returns
    /// it as a redo entry; only a successful undo pushes it
    /// (a refused undo changed nothing, so there is nothing to
    /// redo). A capture that comes back empty (the state it
    /// needed is already gone) skips the redo entry rather
    /// than blocking the undo.
    /// Write one language back onto every snap's version —
    /// the marking undo/redo body (`to` picks which of the
    /// snap's two languages is written). Every entry is
    /// attempted; the first failure is reported after the
    /// loop, so one stale version never strands the rest of
    /// the batch. The open unit's detail reloads when its own
    /// block is among the snaps.
    fn apply_version_lang_snaps(
        &mut self,
        entries: &[VersionLangSnap],
        to: bool,
    ) -> Result<Vec<Change>, String> {
        let mut first_err: Option<String> = None;
        for e in entries {
            let lang = if to { &e.to_lang } else { &e.from_lang };
            if let Err(err) = self.call_work(
                "POST",
                &format!("/v1/versions/{}/language", e.version_id),
                Some(json!({ "lang": lang })),
            ) {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        let open_unit = match self.content.stack.top() {
            ContentFrame::Unit(st) => Some(st.unit_id.clone()),
            _ => None,
        };
        if let Some(uid) = &open_unit {
            if entries.iter().any(|e| &e.unit_id == uid) {
                self.reload_unit_detail(uid);
            }
        }
        Ok(vec![Change::Units])
    }

    /// Replay an index folder filing through the route the
    /// filing itself used (POST /v1/indexes/{id}/folder —
    /// the local dispatch arm behind both the #20 overview
    /// drop and the #20.1 move dialog): one POST per entry,
    /// in entry order, stopping at the first failure. An
    /// empty folder id goes on the wire as null — the
    /// 未分类 shape the move dialog itself sends.
    pub(super) fn set_index_folders(
        &mut self,
        entries: &[(String, String)],
    ) -> Result<(), String> {
        for (id, folder_id) in entries {
            self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/folder"),
                Some(if folder_id.is_empty() {
                    json!({ "folder_id": Value::Null })
                } else {
                    json!({ "folder_id": folder_id })
                }),
            )?;
        }
        Ok(())
    }

    pub(super) fn do_undo(&mut self) {
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };
        let label = entry.label.clone();
        let result: Result<(Vec<Change>, Option<RedoEntry>), String> = match entry.action {
            UndoAction::MoveUnits { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the whole library's CURRENT
                    // positions are the move's post-image. The
                    // redo's guard image is this entry's
                    // pre-image — the state the undo leaves
                    // behind (multi-open §4.5).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MoveUnits {
                            positions: local.undo_snapshot_unit_positions(),
                            post: positions.clone(),
                        },
                    };
                    local
                        .undo_restore_unit_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Units], Some(redo)))
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MoveIndexes { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the whole library's CURRENT
                    // seats are the reseat's post-image. The
                    // redo's guard image is this entry's
                    // pre-image — the state the undo leaves
                    // behind (multi-open §4.5).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MoveIndexes {
                            positions: local.undo_snapshot_index_positions(),
                            post: positions.clone(),
                        },
                    };
                    local
                        .undo_restore_index_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Indexes], Some(redo)))
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergePage {
                target_id,
                source,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself names
                    // the merge's post-image (the pre/post rows
                    // and the source snapshot are exactly what
                    // re-applying needs), so no fresh grab is
                    // taken — the redo re-applies the recorded
                    // merge under redo_merge's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergePage {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            pre: pre.clone(),
                            post: post.clone(),
                        },
                    };
                    match local.undo_merge(&source, &pre, &post) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergeNewDraft {
                target_id,
                source,
                created,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself names
                    // the merge's whole product (the created
                    // draft row and the source snapshot are
                    // exactly what re-applying needs), so no
                    // fresh grab is taken — the redo re-applies
                    // the recorded merge under
                    // redo_merge_new_draft's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergeNewDraft {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                        },
                    };
                    match local.undo_merge_new_draft(&source, &created) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergeDualRoute {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the undo entry itself
                    // names the merge's whole product (the
                    // created version rows, the renditions
                    // the absorb route created and the
                    // source snapshot are exactly what
                    // re-applying needs), so no fresh grab
                    // is taken — the redo re-applies the
                    // recorded merge under
                    // redo_merge_dual_route's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergeDualRoute {
                            target_id: target_id.clone(),
                            source: source.clone(),
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        },
                    };
                    match local.undo_merge_dual_route(&source, &created, &created_renditions, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::SplitOutLine { record } => match &self.local {
                Some(local) => {
                    // Redo capture: the record itself names
                    // the split's whole product (the new
                    // module, the moved rows' before / after
                    // images and every re-pointed reference),
                    // so no fresh grab is taken — the redo
                    // re-applies the recorded split under
                    // redo_split_out_language_line's own
                    // guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::SplitOutLine {
                            record: record.clone(),
                        },
                    };
                    match local.undo_split_out_language_line(&record) {
                        Ok(()) => {
                            let open_source = match self.content.stack.top() {
                                ContentFrame::Unit(st) => {
                                    st.unit_id == record.source_unit_id
                                }
                                _ => false,
                            };
                            if open_source {
                                self.reload_unit_detail(&record.source_unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::MergedVersion {
                unit_id,
                src,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself names
                    // the merge's whole product (both endpoint
                    // images and the source's full capture are
                    // exactly what re-applying needs), so no
                    // fresh grab is taken — the redo re-applies
                    // the recorded merge under
                    // redo_merge_version's own guards.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::MergedVersion {
                            unit_id: unit_id.clone(),
                            src: src.clone(),
                            src_tags: src_tags.clone(),
                            src_bindings: src_bindings.clone(),
                            dst_pre: dst_pre.clone(),
                            dst_post: dst_post.clone(),
                        },
                    };
                    match local.undo_merge_version(
                        &src,
                        &src_tags,
                        &src_bindings,
                        &dst_pre,
                        &dst_post,
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == unit_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::InsertedVersionAt {
                unit_id,
                rendition_id,
                new_version_id,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself is the
                    // whole payload (both line images) — the
                    // redo re-applies the recorded insert
                    // under redo_insert_version_at's own
                    // guards, no fresh grab needed.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::InsertedVersionAt {
                            unit_id: unit_id.clone(),
                            rendition_id: rendition_id.clone(),
                            new_version_id: new_version_id.clone(),
                            pre: pre.clone(),
                            post: post.clone(),
                        },
                    };
                    match local.undo_insert_version_at(&new_version_id, &pre, &post) {
                        Ok(()) => {
                            let open_unit = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == *unit_id,
                                _ => false,
                            };
                            if open_unit {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::PageMerged { loser_id, winner_id } => match &self.local {
                Some(local) => {
                    // Redo capture: the entry itself names the
                    // merge's two ends; re-applying needs
                    // nothing else (the store re-runs its
                    // guards on the redo).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::PageMerged {
                            loser_id: loser_id.clone(),
                            winner_id: winner_id.clone(),
                        },
                    };
                    match local.page_merge_undo(&loser_id) {
                        Ok(()) => {
                            // Cached thumbs of versions whose
                            // slots pointed at the loser were
                            // rendered from the winner while the
                            // alias stood; drop them so the
                            // restored page paints its own face.
                            self.thumbs.clear();
                            Ok((vec![Change::Units], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::TrashBatch { rows } => match &self.local {
                Some(local) => {
                    // Redo capture: the rows themselves are the
                    // redo's template (kind / object / title are
                    // all it re-applies).
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::TrashBatch { rows: rows.clone() },
                    };
                    match local.undo_trash_restore(&rows) {
                        Ok(()) => {
                            self.trash.loaded = false;
                            let mut changes = vec![Change::Trash];
                            if rows.iter().any(|r| r.kind == "unit" || r.kind == "version") {
                                changes.push(Change::Units);
                            }
                            if rows.iter().any(|r| r.kind == "index") {
                                changes.push(Change::Indexes);
                            }
                            if rows.iter().any(|r| r.kind == "showroom") {
                                changes.push(Change::ShowroomLive);
                            }
                            Ok((changes, Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::RemovedDecks { rows, org_ids } => {
                // Redo capture: the rows are the redo's trash
                // template and the ids its shadow list — the
                // removal re-applies from exactly these.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::RemovedDecks {
                        rows: rows.clone(),
                        org_ids: org_ids.clone(),
                    },
                };
                let has_rows = !rows.is_empty();
                let restored = if !has_rows {
                    Ok(())
                } else {
                    match &self.local {
                        Some(local) => local.undo_trash_restore(&rows),
                        None => Err("本地库不可用".into()),
                    }
                };
                match restored {
                    Ok(()) => {
                        if has_rows {
                            self.trash.loaded = false;
                        }
                        // Lifting a shadow is client-settings
                        // state, not library state: it needs
                        // nothing but the shadow set itself.
                        for id in &org_ids {
                            self.org_shadow_remove(id);
                        }
                        let mut changes = vec![Change::ShowroomLive];
                        if has_rows {
                            changes.push(Change::Trash);
                        }
                        Ok((changes, Some(redo)))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::CreatedUnits { ids } => {
                match self.undo_trash_created("unit", &ids) {
                    Ok(()) => {
                        // Redo capture: the trash rows this undo
                        // just created are the redo's restore
                        // image. All-or-nothing — a partial set
                        // would let the redo restore a subset and
                        // misreport it, so a missing row skips
                        // the redo entry instead.
                        let redo = self.local.as_ref().and_then(|local| {
                            let rows: Vec<TrashRec> = ids
                                .iter()
                                .filter_map(|id| local.undo_trash_find("unit", id))
                                .collect();
                            (rows.len() == ids.len()).then(|| RedoEntry {
                                label: label.clone(),
                                action: RedoAction::CreatedUnits { rows },
                            })
                        });
                        Ok((vec![Change::Units, Change::Trash], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::CreatedIndex { id } => {
                match self.undo_trash_created("index", std::slice::from_ref(&id)) {
                    Ok(()) => {
                        // Redo capture: as CreatedUnits, the one
                        // trash row this undo just created.
                        let redo = self.local.as_ref().and_then(|local| {
                            local.undo_trash_find("index", &id).map(|row| RedoEntry {
                                label: label.clone(),
                                action: RedoAction::CreatedIndex { rows: vec![row] },
                            })
                        });
                        Ok((vec![Change::Indexes, Change::Trash], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::InboxFolderFiled { entries } => {
                // Redo capture: every share's CURRENT assignment
                // is the filing the redo re-applies. The restore
                // itself runs through the filing's own channel
                // setter, so undo and the original drop can
                // never disagree about where an assignment
                // lives.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::InboxFolderFiled {
                        entries: entries
                            .iter()
                            .map(|(id, _)| (id.clone(), self.inbox_folder_of(id)))
                            .collect(),
                    },
                };
                for (id, old) in &entries {
                    self.set_inbox_item_folder(id, old);
                }
                Ok((vec![Change::Inbox], Some(redo)))
            }
            UndoAction::DeckOrderMoved { seats } => {
                // Redo capture: the CURRENT seat list is the
                // arrangement the redo re-applies. The restore
                // runs through the drop's own setter, so undo
                // and the drop can never disagree about where
                // the order lives. No Change slice rides
                // along: no data list moved — the wall
                // re-derives its order from the settings on
                // the next frame (the seat list is part of
                // the merged wall's cache fingerprint).
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::DeckOrderMoved {
                        seats: self.all_wall_seats.clone(),
                    },
                };
                self.set_all_wall_seats(seats);
                Ok((vec![], Some(redo)))
            }
            UndoAction::Ungroup { created, original } => {
                match self.undo_trash_created("unit", &created) {
                    Ok(()) => match &self.local {
                        Some(local) => match local
                            .undo_trash_restore(std::slice::from_ref(&original))
                        {
                            Ok(()) => {
                                // Redo capture: the split blocks'
                                // new trash rows are the redo's
                                // restore image; the original is
                                // named by id (the redo re-trashes
                                // it and captures its fresh row).
                                let rows: Vec<TrashRec> = created
                                    .iter()
                                    .filter_map(|id| local.undo_trash_find("unit", id))
                                    .collect();
                                let redo = (rows.len() == created.len()).then(|| {
                                    RedoEntry {
                                        label: label.clone(),
                                        action: RedoAction::Ungroup {
                                            created_rows: rows,
                                            original_id: original.object_id.clone(),
                                        },
                                    }
                                });
                                Ok((vec![Change::Units, Change::Trash], redo))
                            }
                            Err(e) => Err(e),
                        },
                        None => Err("本地库不可用".into()),
                    },
                    Err(e) => Err(e),
                }
            }
            UndoAction::ReorderDraft {
                version_id,
                unit_id,
                old_page_ids,
            } => {
                // Redo capture: the draft's CURRENT page
                // sequence is the post-drag order the redo must
                // restore (the core grab parses it the same way
                // the reorder itself validates).
                let redo = self.local.as_ref().and_then(|local| {
                    local
                        .redo_snapshot_version_page_ids(&version_id)
                        .map(|new_page_ids| RedoEntry {
                            label: label.clone(),
                            action: RedoAction::ReorderDraft {
                                version_id: version_id.clone(),
                                unit_id: unit_id.clone(),
                                new_page_ids,
                            },
                        })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": old_page_ids })),
                ) {
                    Ok(_) => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::VersionLang { entries } => {
                // The relabel is its own inverse: the redo
                // re-applies the same snaps' `to_lang`.
                let redo = Some(RedoEntry {
                    label: label.clone(),
                    action: RedoAction::VersionLang {
                        entries: entries.clone(),
                    },
                });
                match self.apply_version_lang_snaps(&entries, false) {
                    Ok(changes) => Ok((changes, redo)),
                    Err(e) => Err(e),
                }
            }
            UndoAction::FolderCreated { id } => {
                // Redo capture: the folder's full row, taken
                // before the delete below removes it — the redo
                // re-inserts the row verbatim.
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|folder| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderCreated { folder },
                    })
                });
                let has_contents = self
                    .local
                    .as_ref()
                    .map(|l| l.undo_folder_has_contents(&id))
                    .unwrap_or(true);
                if has_contents {
                    Err("文件夹里已有内容，不能撤回新建；可直接删除该文件夹".into())
                } else {
                    match self.call_work(
                        "POST",
                        &format!("/v1/folders/{id}/delete"),
                        Some(json!({ "mode": "lift" })),
                    ) {
                        Ok(_) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], redo))
                        }
                        Err(e) => Err(e),
                    }
                }
            }
            UndoAction::FolderRenamed { id, old_name } => {
                // Redo capture: the folder's CURRENT name is
                // the post-rename name the redo writes back.
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderRenamed {
                            id: id.clone(),
                            new_name: row.name,
                        },
                    })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": old_name })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::FolderNote { id, old_note } => {
                // Redo capture: the folder's CURRENT note is
                // the post-edit note the redo writes back.
                let redo = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderNote {
                            id: id.clone(),
                            new_note: row.note,
                        },
                    })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/note"),
                    Some(json!({ "note": old_note })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::FolderMoved { positions, post } => match &self.local {
                Some(local) => {
                    // Redo capture: the scope's CURRENT tree
                    // positions are the move's post-image. The
                    // positions don't name their scope, so it is
                    // read off any moved folder's row first. The
                    // redo's guard image is this entry's
                    // pre-image, as on MoveUnits (multi-open
                    // §4.5).
                    let redo = positions.first().and_then(|first| {
                        local.redo_snapshot_folder_row(&first.id).map(|row| {
                            RedoEntry {
                                label: label.clone(),
                                action: RedoAction::FolderMoved {
                                    positions: local
                                        .undo_snapshot_folder_positions(&row.scope),
                                    post: positions.clone(),
                                },
                            }
                        })
                    });
                    match local.undo_restore_folder_positions_checked(&positions, &post) {
                        Ok(()) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], redo))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::DeckFolderFiled { library, entries } => {
                // Redo capture: every deck's CURRENT assignment
                // is the filing the redo re-applies. The restore
                // itself runs through the filing's own channel
                // setters, so undo and the original drop can
                // never disagree about where an assignment
                // lives.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::DeckFolderFiled {
                        library,
                        entries: entries
                            .iter()
                            .map(|(id, _)| {
                                let cur = if library {
                                    self.library_folder_of(id)
                                } else {
                                    self.plaza_folder_of(id)
                                };
                                (id.clone(), cur)
                            })
                            .collect(),
                    },
                };
                for (id, old) in &entries {
                    if library {
                        self.set_library_item_folder(id, old);
                    } else {
                        self.set_plaza_item_folder(id, old);
                    }
                }
                Ok((
                    vec![if library {
                        Change::Library
                    } else {
                        Change::ShowroomLive
                    }],
                    Some(redo),
                ))
            }
            UndoAction::IndexFolderFiled { entries } => {
                // Redo capture: every index's CURRENT folder
                // is the filing the redo re-applies. The
                // restore itself replays through the filing's
                // own route (set_index_folders), so undo and
                // the original filing can never disagree
                // about the channel; a route failure stops
                // the replay and fails the undo, as on the
                // other call_work arms.
                let redo = RedoEntry {
                    label: label.clone(),
                    action: RedoAction::IndexFolderFiled {
                        entries: entries
                            .iter()
                            .map(|(id, _)| (id.clone(), self.index_folder_of(id)))
                            .collect(),
                    },
                };
                match self.set_index_folders(&entries) {
                    Ok(()) => Ok((vec![Change::Indexes], Some(redo))),
                    Err(e) => Err(e),
                }
            }
            UndoAction::FolderDeleted { snap } => match &self.local {
                Some(local) => {
                    // Redo capture: the delete's own pre-image
                    // IS the redo's payload — re-running the
                    // delete needs only its root and mode, and
                    // core re-derives the rest from the tree it
                    // finds at redo time.
                    let redo = RedoEntry {
                        label: label.clone(),
                        action: RedoAction::FolderDeleted { snap: snap.clone() },
                    };
                    match local.undo_restore_folder_delete(&snap) {
                        Ok(()) => {
                            // The delete drain's own refresh, mirrored:
                            // folder tree + homed lists (+ trash
                            // staleness in trash mode).
                            let mode = if snap.trash_mode { "trash" } else { "lift" };
                            self.refresh_after_folder_delete(mode);
                            Ok((vec![Change::Folders], Some(redo)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            UndoAction::PageBindings {
                unit_id,
                removed,
                added_ids,
            } => {
                // Redo capture: the added rows as they currently
                // stand are the write's post-image; the swap
                // returns the ids it mints for the restored
                // rows, which the redo needs as its delete list.
                // All-or-nothing, like CreatedUnits: a partial
                // capture skips the redo entry rather than
                // letting it restore a subset and misreport it.
                let current = self.fetch_page_bindings(&unit_id).unwrap_or_default();
                let added: Vec<Value> = current
                    .iter()
                    .filter(|b| added_ids.contains(&s(b, "id")))
                    .cloned()
                    .collect();
                match self.swap_page_bindings(&unit_id, &added_ids, &removed) {
                    Ok(restored_ids) => {
                        self.reload_unit_detail_if_open(&unit_id);
                        let redo = if added.len() == added_ids.len()
                            && restored_ids.len() == removed.len()
                        {
                            Some(RedoEntry {
                                label: label.clone(),
                                action: RedoAction::PageBindings {
                                    unit_id: unit_id.clone(),
                                    added,
                                    removed_ids: restored_ids,
                                },
                            })
                        } else {
                            None
                        };
                        Ok((vec![Change::Units], redo))
                    }
                    Err(e) => Err(e),
                }
            }
            UndoAction::MovedVersionPages {
                src_version_id,
                src_unit_id,
                src_before_ids,
                moved,
                legs,
            } => {
                // Guard images: every destination must still
                // hold the list the move left it (its leg's
                // after-image), and the source its own
                // post-move list (before minus the moved
                // pages) — unless a leg targets the source
                // version itself (an in-place move), whose
                // post state the leg's own image covers.
                // Checked wherever the local library can read
                // them, the RemoveVersionPages discipline.
                let moved_ids: Vec<String> = moved.iter().map(|r| r.page_id.clone()).collect();
                let src_post_ids: Vec<String> = src_before_ids
                    .iter()
                    .filter(|id| !moved_ids.contains(id))
                    .cloned()
                    .collect();
                let in_place = legs.iter().any(|l| l.dst_version_id == src_version_id);
                let cur = |vid: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.redo_snapshot_version_page_ids(vid))
                };
                let guards_ok = legs.iter().all(|l| {
                    cur(&l.dst_version_id)
                        .map(|c| c == l.dst_after_ids)
                        .unwrap_or(true)
                }) && (in_place
                    || cur(&src_version_id)
                        .map(|c| c == src_post_ids)
                        .unwrap_or(true));
                if !guards_ok {
                    Err("相关版本的页面已变化，无法恢复移动的页面".into())
                } else {
                    // The whole-list in-place leg inverts by
                    // reorder alone: its pages are the
                    // version's entire list, and the removal
                    // step may never empty a version (stage-1
                    // contract). Every other shape inverts
                    // leg by leg: take the moved pages back
                    // out of each destination, then re-insert
                    // them into the source at their recorded
                    // slots, ascending — once every page below
                    // a slot is back, the slot is again the
                    // page's own position. A created-unit leg
                    // is the one exception to the removal
                    // step: its destination holds exactly the
                    // leg's pages, which the removal channel
                    // may never take (it may not empty a
                    // version, and it refuses the formal
                    // 1.0.0 the block was born as), so the
                    // leg inverts by retiring the whole block
                    // into the recycle bin once the pages are
                    // home — the CreatedUnits discipline for
                    // a block a gesture brought into being.
                    // Stop at the first failure: a scrambled
                    // partial restore would be worse than a
                    // short one, and the page entities
                    // persist in the store either way.
                    // Registrations never mix an in-place leg
                    // with cross-version legs.
                    let full_in_place = legs.len() == 1
                        && legs[0].dst_version_id == src_version_id
                        && legs[0].page_ids.len() == legs[0].dst_after_ids.len();
                    let mut failure: Option<String> = None;
                    let mut created_units: Vec<String> = Vec::new();
                    if full_in_place {
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{src_version_id}/reorder-pages"),
                            Some(json!({ "page_ids": src_before_ids })),
                        ) {
                            failure = Some(e);
                        }
                    } else {
                        for leg in &legs {
                            if leg.dst_created_unit {
                                created_units.push(leg.dst_unit_id.clone());
                                continue;
                            }
                            if let Err(e) = self.call_work(
                                "POST",
                                &format!("/v1/versions/{}/remove-pages", leg.dst_version_id),
                                Some(json!({ "page_ids": leg.page_ids })),
                            ) {
                                failure = Some(e);
                                break;
                            }
                        }
                        if failure.is_none() {
                            for snap in &moved {
                                if let Err(e) = self.call_work(
                                    "POST",
                                    &format!("/v1/versions/{src_version_id}/insert-pages"),
                                    Some(json!({
                                        "at": snap.slot,
                                        "data_base64": snap.frag_b64.clone(),
                                    })),
                                ) {
                                    failure = Some(e);
                                    break;
                                }
                            }
                        }
                        if failure.is_none() && !created_units.is_empty() {
                            if let Err(e) =
                                self.undo_trash_created("unit", &created_units)
                            {
                                failure = Some(e);
                            }
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&src_unit_id);
                            for leg in &legs {
                                if leg.dst_unit_id != src_unit_id {
                                    self.reload_unit_detail_if_open(&leg.dst_unit_id);
                                }
                            }
                            Ok((
                                if created_units.is_empty() {
                                    vec![Change::Units]
                                } else {
                                    vec![Change::Units, Change::Trash]
                                },
                                Some(RedoEntry {
                                    label: label.clone(),
                                    action: RedoAction::MovedVersionPages {
                                        src_version_id: src_version_id.clone(),
                                        src_unit_id: src_unit_id.clone(),
                                        src_before_ids: src_before_ids.clone(),
                                        moved: moved.clone(),
                                        legs: legs.clone(),
                                    },
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
                }
            }

            UndoAction::RemoveVersionPages {
                version_id,
                unit_id,
                before_ids,
                removed,
            } => {
                // Guard image: the version's page list as the
                // delete left it (the pre-delete list minus the
                // removed slots). When the local library holds
                // the version and its list has since moved on,
                // the recorded slots no longer address the
                // recorded pages — refuse rather than insert
                // into the wrong sequence (the MergePage guard
                // discipline). A version this library does not
                // hold skips the guard, like the reorder arm's
                // redo capture. The redo entry is the same
                // snapshot: the pair is its own inverse.
                let post_ids: Vec<String> = before_ids
                    .iter()
                    .enumerate()
                    .filter(|(idx, _)| !removed.iter().any(|r| r.slot == *idx))
                    .map(|(_, id)| id.clone())
                    .collect();
                let guard_ok = self
                    .local
                    .as_ref()
                    .and_then(|local| local.redo_snapshot_version_page_ids(&version_id))
                    .map(|cur| cur == post_ids)
                    .unwrap_or(true);
                if !guard_ok {
                    Err("该版本的页面已变化，无法恢复删除的页面".into())
                } else {
                    // Insert in ascending slot order: once
                    // every page below a slot is back, that
                    // slot is again the page's own position
                    // (the survivors never moved). Stop at the
                    // first failure — a scrambled partial
                    // restore would be worse than a short one,
                    // and the removed pages' entities persist
                    // in the store either way.
                    let mut failure: Option<String> = None;
                    for snap in &removed {
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{version_id}/insert-pages"),
                            Some(json!({
                                "at": snap.slot,
                                "data_base64": snap.frag_b64.clone(),
                            })),
                        ) {
                            failure = Some(e);
                            break;
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&unit_id);
                            Ok((
                                vec![Change::Units],
                                Some(RedoEntry {
                                    label: label.clone(),
                                    action: RedoAction::RemoveVersionPages {
                                        version_id: version_id.clone(),
                                        unit_id: unit_id.clone(),
                                        before_ids: before_ids.clone(),
                                        removed: removed.clone(),
                                    },
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
                }
            }
        };
        match result {
            Ok((changes, redo)) => {
                if let Some(redo) = redo {
                    self.push_redo(redo);
                }
                for c in changes {
                    self.changed(c);
                }
                self.say(format!("已撤回：{label}"));
            }
            Err(e) => self.say(format!("无法撤回「{label}」：{e}")),
        }
    }

    /// Ctrl+Y / Ctrl+Shift+Z: re-apply the newest redo entry.
    /// The mirror of `do_undo` in every discipline: the entry
    /// is consumed either way (a guard refusal reports why and
    /// does not wall off the entries below it), refresh rides
    /// the same phase-1 change events the matching undo arm
    /// used, and each arm first captures the CURRENT state as
    /// the counter-entry the undo stack gets back — pushed
    /// through `push_undo_counter`, never `push_undo`, so
    /// redoing does not clear the redo entries still below.
    /// Where a counter-capture comes back empty the redo still
    /// runs; only its walk-back is skipped.
    pub(super) fn do_redo(&mut self) {
        let Some(entry) = self.redo_stack.pop() else {
            return;
        };
        let label = entry.label.clone();
        let result: Result<(Vec<Change>, Option<UndoAction>), String> = match entry.action {
            RedoAction::MoveUnits { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the library's CURRENT
                    // positions — the state this redo replaces,
                    // which is what an undo of the redo restores.
                    // The counter-entry's guard image is this
                    // redo's own restore target: the state the
                    // redo leaves behind (multi-open §4.5).
                    let counter = UndoAction::MoveUnits {
                        positions: local.undo_snapshot_unit_positions(),
                        post: positions.clone(),
                    };
                    local
                        .undo_restore_unit_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Units], Some(counter)))
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MoveIndexes { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the library's CURRENT
                    // seats — the state this redo replaces,
                    // which is what an undo of the redo restores.
                    // The counter-entry's guard image is this
                    // redo's own restore target: the state the
                    // redo leaves behind (multi-open §4.5).
                    let counter = UndoAction::MoveIndexes {
                        positions: local.undo_snapshot_index_positions(),
                        post: positions.clone(),
                    };
                    local
                        .undo_restore_index_positions_checked(&positions, &post)
                        .map(|_| (vec![Change::Indexes], Some(counter)))
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergePage {
                target_id,
                source,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected source's
                    // snapshot and the target's current (pre)
                    // row, grabbed before the redo dissolves
                    // and rewrites — exactly the undo entry's
                    // payload, re-read so it names the state the
                    // redo actually found.
                    let counter = local.undo_snapshot_unit(&source.unit.id).and_then(|src| {
                        local
                            .undo_snapshot_version(&pre.id)
                            .map(|pre_now| UndoAction::MergePage {
                                target_id: target_id.clone(),
                                source: src,
                                pre: pre_now,
                                post: post.clone(),
                            })
                    });
                    match local.redo_merge(&source, &pre, &post) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergeNewDraft {
                target_id,
                source,
                created,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected source's
                    // snapshot, re-read so it names the state
                    // the redo actually found, and the entry's
                    // own `created` image — the redo re-inserts
                    // exactly those rows, so the entry's image IS
                    // the state the redo produces (the MergePage
                    // redo's discipline).
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::MergeNewDraft {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                        }
                    });
                    match local.redo_merge_new_draft(&source, &created) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergeDualRoute {
                target_id,
                source,
                created,
                created_renditions,
                rebinds,
            } => match &self.local {
                Some(local) => {
                    // Counter-capture: the resurrected
                    // source's snapshot, re-read so it names
                    // the state the redo actually found, and
                    // the entry's own `created` /
                    // `created_renditions` images — the redo
                    // re-creates exactly those renditions
                    // and re-inserts exactly those rows, so
                    // the entry's images ARE the state the
                    // redo produces (the MergeNewDraft
                    // redo's discipline).
                    let counter = local.undo_snapshot_unit(&source.unit.id).map(|src| {
                        UndoAction::MergeDualRoute {
                            target_id: target_id.clone(),
                            source: src,
                            created: created.clone(),
                            created_renditions: created_renditions.clone(),
                            rebinds: rebinds.clone(),
                        }
                    });
                    match local.redo_merge_dual_route(&source, &created, &created_renditions, &rebinds) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == target_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&target_id);
                            }
                            Ok((vec![Change::Units], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::SplitOutLine { record } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded split — the redo
                    // re-applies it only while every recorded
                    // before image still matches, so the
                    // record is exactly the state the undo
                    // must reverse (the MergedVersion redo's
                    // discipline).
                    let counter = UndoAction::SplitOutLine {
                        record: record.clone(),
                    };
                    match local.redo_split_out_language_line(&record) {
                        Ok(()) => {
                            let open_source = match self.content.stack.top() {
                                ContentFrame::Unit(st) => {
                                    st.unit_id == record.source_unit_id
                                }
                                _ => false,
                            };
                            if open_source {
                                self.reload_unit_detail(&record.source_unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::MergedVersion {
                unit_id,
                src,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded merge (both endpoint
                    // images plus the source's capture) — the
                    // redo dissolves the source only while it
                    // still equals the capture, so the recorded
                    // images are exactly the state the undo
                    // must restore (the MergeNewDraft redo's
                    // discipline).
                    let counter = UndoAction::MergedVersion {
                        unit_id: unit_id.clone(),
                        src: src.clone(),
                        src_tags: src_tags.clone(),
                        src_bindings: src_bindings.clone(),
                        dst_pre: dst_pre.clone(),
                        dst_post: dst_post.clone(),
                    };
                    match local.redo_merge_version(
                        &src,
                        &src_tags,
                        &src_bindings,
                        &dst_pre,
                        &dst_post,
                    ) {
                        Ok(()) => {
                            let open_target = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == unit_id,
                                _ => false,
                            };
                            if open_target {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::InsertedVersionAt {
                unit_id,
                rendition_id,
                new_version_id,
                pre,
                post,
            } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same recorded insert (both images).
                    let counter = UndoAction::InsertedVersionAt {
                        unit_id: unit_id.clone(),
                        rendition_id: rendition_id.clone(),
                        new_version_id: new_version_id.clone(),
                        pre: pre.clone(),
                        post: post.clone(),
                    };
                    match local.redo_insert_version_at(&new_version_id, &pre, &post) {
                        Ok(()) => {
                            let open_unit = match self.content.stack.top() {
                                ContentFrame::Unit(st) => st.unit_id == *unit_id,
                                _ => false,
                            };
                            if open_unit {
                                self.reload_unit_detail(&unit_id);
                            }
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::PageMerged { loser_id, winner_id } => match &self.local {
                Some(local) => {
                    // Counter-entry: the undo of this redo is
                    // the same alias rollback.
                    let counter = UndoAction::PageMerged {
                        loser_id: loser_id.clone(),
                        winner_id: winner_id.clone(),
                    };
                    match local.page_merge_redo(&winner_id, &loser_id) {
                        Ok(()) => {
                            self.thumbs.clear();
                            Ok((vec![Change::Units], Some(counter)))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::TrashBatch { rows } => match &self.local {
                Some(local) => match local.redo_trash_apply(&rows) {
                    Ok(fresh) => {
                        self.trash.loaded = false;
                        let mut changes = vec![Change::Trash];
                        if rows.iter().any(|r| r.kind == "unit" || r.kind == "version") {
                            changes.push(Change::Units);
                        }
                        if rows.iter().any(|r| r.kind == "index") {
                            changes.push(Change::Indexes);
                        }
                        if rows.iter().any(|r| r.kind == "showroom") {
                            changes.push(Change::ShowroomLive);
                        }
                        // Counter-entry: the fresh rows core
                        // just minted are the ones an undo of
                        // this redo must drop.
                        Ok((changes, Some(UndoAction::TrashBatch { rows: fresh })))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::RemovedDecks { rows, org_ids } => {
                // Re-apply the removal: re-trash the rows
                // (core re-mints them; the fresh rows are the
                // counter-entry's restore image) and re-shadow
                // the decks, cache bundles included — the same
                // org_remove_local the delete itself ran.
                let trashed = if rows.is_empty() {
                    Ok(Vec::new())
                } else {
                    match &self.local {
                        Some(local) => local.redo_trash_apply(&rows),
                        None => Err("本地库不可用".into()),
                    }
                };
                match trashed {
                    Ok(fresh) => {
                        if !fresh.is_empty() {
                            self.trash.loaded = false;
                        }
                        for id in &org_ids {
                            self.org_remove_local(id);
                        }
                        let mut changes = vec![Change::ShowroomLive];
                        if !fresh.is_empty() {
                            changes.push(Change::Trash);
                        }
                        let counter = UndoAction::RemovedDecks {
                            rows: fresh,
                            org_ids: org_ids.clone(),
                        };
                        Ok((changes, Some(counter)))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::CreatedUnits { rows } => match &self.local {
                Some(local) => match local.undo_trash_restore(&rows) {
                    Ok(()) => {
                        self.trash.loaded = false;
                        let counter = UndoAction::CreatedUnits {
                            ids: rows.iter().map(|r| r.object_id.clone()).collect(),
                        };
                        Ok((vec![Change::Units, Change::Trash], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::CreatedIndex { rows } => match &self.local {
                Some(local) => match local.undo_trash_restore(&rows) {
                    Ok(()) => {
                        self.trash.loaded = false;
                        let counter = UndoAction::CreatedIndex {
                            id: rows
                                .first()
                                .map(|r| r.object_id.clone())
                                .unwrap_or_default(),
                        };
                        Ok((vec![Change::Indexes, Change::Trash], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::InboxFolderFiled { entries } => {
                // Counter-capture: every share's CURRENT
                // assignment — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::InboxFolderFiled {
                    entries: entries
                        .iter()
                        .map(|(id, _)| (id.clone(), self.inbox_folder_of(id)))
                        .collect(),
                };
                for (id, folder_id) in &entries {
                    self.set_inbox_item_folder(id, folder_id);
                }
                Ok((vec![Change::Inbox], Some(counter)))
            }
            RedoAction::DeckOrderMoved { seats } => {
                // Counter-capture: the CURRENT seat list —
                // the state this redo replaces, which is what
                // an undo of the redo restores.
                let counter = UndoAction::DeckOrderMoved {
                    seats: self.all_wall_seats.clone(),
                };
                self.set_all_wall_seats(seats);
                Ok((vec![], Some(counter)))
            }
            RedoAction::Ungroup {
                created_rows,
                original_id,
            } => {
                // Two steps, mirroring the undo's own shape
                // (trash one side, restore the other): re-trash
                // the original, then restore the split blocks.
                match self.undo_trash_created("unit", std::slice::from_ref(&original_id)) {
                    Ok(()) => match &self.local {
                        Some(local) => {
                            // Counter-capture: the original's
                            // fresh trash row, minted by the
                            // re-trash just above.
                            let counter = local
                                .undo_trash_find("unit", &original_id)
                                .map(|row| UndoAction::Ungroup {
                                    created: created_rows
                                        .iter()
                                        .map(|r| r.object_id.clone())
                                        .collect(),
                                    original: row,
                                });
                            match local.undo_trash_restore(&created_rows) {
                                Ok(()) => {
                                    Ok((vec![Change::Units, Change::Trash], counter))
                                }
                                Err(e) => Err(e),
                            }
                        }
                        None => Err("本地库不可用".into()),
                    },
                    Err(e) => Err(e),
                }
            }
            RedoAction::ReorderDraft {
                version_id,
                unit_id,
                new_page_ids,
            } => {
                // Counter-capture: the draft's CURRENT page
                // sequence (the post-undo order) is what an
                // undo of this redo restores.
                let counter = self.local.as_ref().and_then(|local| {
                    local
                        .redo_snapshot_version_page_ids(&version_id)
                        .map(|old_page_ids| UndoAction::ReorderDraft {
                            version_id: version_id.clone(),
                            unit_id: unit_id.clone(),
                            old_page_ids,
                        })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": new_page_ids })),
                ) {
                    Ok(_) => {
                        let open_unit = match self.content.stack.top() {
                            ContentFrame::Unit(st) => st.unit_id == unit_id,
                            _ => false,
                        };
                        if open_unit {
                            self.reload_unit_detail(&unit_id);
                        }
                        Ok((vec![Change::Units], counter))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::VersionLang { entries } => {
                let counter = UndoAction::VersionLang {
                    entries: entries.clone(),
                };
                match self.apply_version_lang_snaps(&entries, true) {
                    Ok(changes) => Ok((changes, Some(counter))),
                    Err(e) => Err(e),
                }
            }
            RedoAction::FolderCreated { folder } => match &self.local {
                Some(local) => match local.redo_restore_folder_row(&folder) {
                    Ok(()) => {
                        self.reload_folders();
                        let counter = UndoAction::FolderCreated { id: folder.id.clone() };
                        Ok((vec![Change::Folders], Some(counter)))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::FolderRenamed { id, new_name } => {
                // Counter-capture: the folder's CURRENT name
                // (the post-undo name) is the undo's write-back.
                let counter = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| {
                        UndoAction::FolderRenamed {
                            id: id.clone(),
                            old_name: row.name,
                        }
                    })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": new_name })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], counter))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::FolderNote { id, new_note } => {
                // Counter-capture: the folder's CURRENT note.
                let counter = self.local.as_ref().and_then(|local| {
                    local.redo_snapshot_folder_row(&id).map(|row| {
                        UndoAction::FolderNote {
                            id: id.clone(),
                            old_note: row.note,
                        }
                    })
                });
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/note"),
                    Some(json!({ "note": new_note })),
                ) {
                    Ok(_) => {
                        self.reload_folders();
                        Ok((vec![Change::Folders], counter))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::FolderMoved { positions, post } => match &self.local {
                Some(local) => {
                    // Counter-capture: the scope's CURRENT tree
                    // positions (scope read off a moved folder's
                    // row, as in the undo arm). The counter-
                    // entry's guard image is this redo's restore
                    // target, as on MoveUnits (multi-open §4.5).
                    let counter = positions.first().and_then(|first| {
                        local.redo_snapshot_folder_row(&first.id).map(|row| {
                            UndoAction::FolderMoved {
                                positions: local
                                    .undo_snapshot_folder_positions(&row.scope),
                                post: positions.clone(),
                            }
                        })
                    });
                    match local.undo_restore_folder_positions_checked(&positions, &post) {
                        Ok(()) => {
                            self.reload_folders();
                            Ok((vec![Change::Folders], counter))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("本地库不可用".into()),
            },
            RedoAction::DeckFolderFiled { library, entries } => {
                // Counter-capture: every deck's CURRENT
                // assignment — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::DeckFolderFiled {
                    library,
                    entries: entries
                        .iter()
                        .map(|(id, _)| {
                            let cur = if library {
                                self.library_folder_of(id)
                            } else {
                                self.plaza_folder_of(id)
                            };
                            (id.clone(), cur)
                        })
                        .collect(),
                };
                for (id, folder_id) in &entries {
                    if library {
                        self.set_library_item_folder(id, folder_id);
                    } else {
                        self.set_plaza_item_folder(id, folder_id);
                    }
                }
                Ok((
                    vec![if library {
                        Change::Library
                    } else {
                        Change::ShowroomLive
                    }],
                    Some(counter),
                ))
            }
            RedoAction::IndexFolderFiled { entries } => {
                // Counter-capture: every index's CURRENT
                // folder — the state this redo replaces,
                // which is what an undo of the redo restores.
                let counter = UndoAction::IndexFolderFiled {
                    entries: entries
                        .iter()
                        .map(|(id, _)| (id.clone(), self.index_folder_of(id)))
                        .collect(),
                };
                match self.set_index_folders(&entries) {
                    Ok(()) => Ok((vec![Change::Indexes], Some(counter))),
                    Err(e) => Err(e),
                }
            }
            RedoAction::FolderDeleted { snap } => match &self.local {
                Some(local) => match local.redo_folder_delete(&snap) {
                    Ok(fresh) => {
                        // The delete drain's own refresh,
                        // mirrored (as in the undo arm).
                        let mode = if snap.trash_mode { "trash" } else { "lift" };
                        self.refresh_after_folder_delete(mode);
                        // Counter-entry: the fresh pre-image
                        // core captured for THIS delete.
                        Ok((
                            vec![Change::Folders],
                            Some(UndoAction::FolderDeleted { snap: fresh }),
                        ))
                    }
                    Err(e) => Err(e),
                },
                None => Err("本地库不可用".into()),
            },
            RedoAction::PageBindings {
                unit_id,
                added,
                removed_ids,
            } => {
                // Counter-capture: the rows the undo restored
                // (named by removed_ids) as they currently stand
                // are the counter-entry's `removed`; the swap's
                // minted ids for the re-created `added` rows
                // become its `added_ids`. All-or-nothing, as in
                // the undo arm.
                let current = self.fetch_page_bindings(&unit_id).unwrap_or_default();
                let removed_now: Vec<Value> = current
                    .iter()
                    .filter(|b| removed_ids.contains(&s(b, "id")))
                    .cloned()
                    .collect();
                match self.swap_page_bindings(&unit_id, &removed_ids, &added) {
                    Ok(minted) => {
                        self.reload_unit_detail_if_open(&unit_id);
                        let counter = if removed_now.len() == removed_ids.len()
                            && minted.len() == added.len()
                        {
                            Some(UndoAction::PageBindings {
                                unit_id: unit_id.clone(),
                                removed: removed_now,
                                added_ids: minted,
                            })
                        } else {
                            None
                        };
                        Ok((vec![Change::Units], counter))
                    }
                    Err(e) => Err(e),
                }
            }
            RedoAction::MovedVersionPages {
                src_version_id,
                src_unit_id,
                src_before_ids,
                moved,
                legs,
            } => {
                // Guard images, the undo arm's mirror: the
                // source still holds its pre-move list and
                // every destination its own pre-move list —
                // except a created-unit leg whose block the
                // undo retired into the recycle bin: while
                // the bin still holds it, the guard reads
                // its post-move list (the pages never left
                // its version), and the redo restores the
                // block instead of moving pages into it.
                let cur = |vid: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.redo_snapshot_version_page_ids(vid))
                };
                let in_trash = |unit_id: &str| {
                    self.local
                        .as_ref()
                        .and_then(|local| local.undo_trash_find("unit", unit_id))
                };
                let src_now = cur(&src_version_id);
                let guards_ok = src_now
                    .as_ref()
                    .map(|c| c == &src_before_ids)
                    .unwrap_or(true)
                    && legs.iter().all(|l| {
                        if l.dst_created_unit && in_trash(&l.dst_unit_id).is_some() {
                            cur(&l.dst_version_id)
                                .map(|c| c == l.dst_after_ids)
                                .unwrap_or(true)
                        } else {
                            cur(&l.dst_version_id)
                                .map(|c| c == l.dst_before_ids)
                                .unwrap_or(true)
                        }
                    });
                if !guards_ok {
                    Err("相关版本的页面已变化，无法重做移动".into())
                } else {
                    let mut failure: Option<String> = None;
                    // Restore the retired created blocks
                    // first (the CreatedUnits redo's own
                    // channel): their versions still hold
                    // the moved pages, so no move runs for
                    // their legs — their pages only leave
                    // the source again, below.
                    let mut restored_units: Vec<String> = Vec::new();
                    {
                        let rows: Vec<TrashRec> = legs
                            .iter()
                            .filter(|l| l.dst_created_unit)
                            .filter_map(|l| in_trash(&l.dst_unit_id))
                            .collect();
                        if !rows.is_empty() {
                            match &self.local {
                                Some(local) => {
                                    if let Err(e) = local.undo_trash_restore(&rows) {
                                        failure = Some(e);
                                    } else {
                                        self.trash.loaded = false;
                                        restored_units = rows
                                            .iter()
                                            .map(|r| r.object_id.clone())
                                            .collect();
                                    }
                                }
                                None => failure = Some("本地库不可用".into()),
                            }
                        }
                    }
                    // Re-apply through the same atomic
                    // primitive, leg by leg (an in-place leg
                    // re-runs the primitive's same-version
                    // form with its recorded position, which
                    // addresses the post-removal sequence —
                    // the state the guard just verified).
                    // Restored created legs are skipped:
                    // their pages are already home.
                    if failure.is_none() {
                        for leg in &legs {
                            if restored_units.contains(&leg.dst_unit_id) {
                                continue;
                            }
                            if let Err(e) = self.call_move_pages(
                                &src_version_id,
                                &leg.dst_version_id,
                                &leg.page_ids,
                                Some(leg.dst_pos),
                            ) {
                                failure = Some(e);
                                break;
                            }
                        }
                    }
                    // The restored legs' pages leave the
                    // source through the governed removal
                    // channel, one call for all of them: the
                    // source keeps at least one page (the
                    // gesture's own precondition, and the
                    // guard verified its pre-move list).
                    if failure.is_none() && !restored_units.is_empty() {
                        let page_ids: Vec<String> = legs
                            .iter()
                            .filter(|l| restored_units.contains(&l.dst_unit_id))
                            .flat_map(|l| l.page_ids.iter().cloned())
                            .collect();
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/versions/{src_version_id}/remove-pages"),
                            Some(json!({ "page_ids": page_ids })),
                        ) {
                            failure = Some(e);
                        }
                    }
                    match failure {
                        None => {
                            self.reload_unit_detail_if_open(&src_unit_id);
                            for leg in &legs {
                                if leg.dst_unit_id != src_unit_id {
                                    self.reload_unit_detail_if_open(&leg.dst_unit_id);
                                }
                            }
                            Ok((
                                if restored_units.is_empty() {
                                    vec![Change::Units]
                                } else {
                                    vec![Change::Units, Change::Trash]
                                },
                                Some(UndoAction::MovedVersionPages {
                                    src_version_id: src_version_id.clone(),
                                    src_unit_id: src_unit_id.clone(),
                                    src_before_ids: src_before_ids.clone(),
                                    moved: moved.clone(),
                                    legs: legs.clone(),
                                }),
                            ))
                        }
                        Some(e) => Err(e),
                    }
                }
            }

            RedoAction::RemoveVersionPages {
                version_id,
                unit_id,
                before_ids,
                removed,
            } => {
                // Guard image, the undo arm's mirror: the redo
                // runs only while the version's current list is
                // still the restored pre-delete list, checked
                // wherever the local library can read it.
                let guard_ok = self
                    .local
                    .as_ref()
                    .and_then(|local| local.redo_snapshot_version_page_ids(&version_id))
                    .map(|cur| cur == before_ids)
                    .unwrap_or(true);
                if !guard_ok {
                    Err("该版本的页面已变化，无法重做删除".into())
                } else {
                    let page_ids: Vec<String> =
                        removed.iter().map(|r| r.page_id.clone()).collect();
                    match self.call_work(
                        "POST",
                        &format!("/v1/versions/{version_id}/remove-pages"),
                        Some(json!({ "page_ids": page_ids })),
                    ) {
                        Ok(_) => {
                            self.reload_unit_detail_if_open(&unit_id);
                            Ok((
                                vec![Change::Units],
                                Some(UndoAction::RemoveVersionPages {
                                    version_id: version_id.clone(),
                                    unit_id: unit_id.clone(),
                                    before_ids: before_ids.clone(),
                                    removed: removed.clone(),
                                }),
                            ))
                        }
                        Err(e) => Err(e),
                    }
                }
            }
        };
        match result {
            Ok((changes, counter)) => {
                if let Some(counter) = counter {
                    self.push_undo_counter(label.clone(), counter);
                }
                for c in changes {
                    self.changed(c);
                }
                self.say(format!("已重做：{label}"));
            }
            Err(e) => self.say(format!("无法重做「{label}」：{e}")),
        }
    }

    /// Move an object to the trash (soft delete) — the producers:
    /// unit detail, index detail, showroom cards.
    pub(super) fn trash_add(&mut self, kind: &str, object_id: &str) -> bool {
        // Trashing a staged import's wrapper mid-grouping fails
        // the whole group stage after half of it already landed
        // (audit N1); refuse until the import settles.
        if kind == "unit"
            && self.importing.is_some()
            && self.import_open_units.iter().any(|u| u == object_id)
        {
            self.say("正在导入成块，暂不能移入回收站");
            return false;
        }
        // A showroom item this library does not hold is a
        // server (organization) deck, and deleting one is the
        // standing exception to the copy rule (user ruling
        // 2026-12-02 15:36): no copy is materialized — the
        // deck is REMOVED LOCALLY (org_copy.rs's
        // org_remove_local: shadowed, cache bundle dropped),
        // the server original is never written, and the
        // removal cannot fail for want of a server. The
        // inverse is lifting the shadow, recorded as this
        // delete's undo; the deck returns through the
        // server-directory sync. Local decks, and every unit
        // / index / version, go through the local face below
        // with no network at all.
        if kind == "showroom"
            && self.local.is_some()
            && !self.showroom_is_local(object_id)
        {
            let name = self
                .showroom_live
                .iter()
                .chain(self.local_showroom.iter())
                .find(|x| s(x, "id") == object_id)
                .map(|x| s(x, "title"))
                .unwrap_or_default();
            self.org_remove_local(object_id);
            if self.undo_suspend == 0 {
                self.push_undo(
                    format!("删除演示稿「{name}」"),
                    UndoAction::RemovedDecks {
                        rows: Vec::new(),
                        org_ids: vec![object_id.to_string()],
                    },
                );
            }
            self.say(tr("已从本地移除，服务器原件保留"));
            self.changed(Change::ShowroomLive);
            return true;
        }
        let trash_id = object_id.to_string();
        match self.call_work(
            "POST",
            "/v1/trash",
            Some(json!({ "kind": kind, "object_id": trash_id })),
        ) {
            Ok(_) => {
                self.say("已移入回收站，可随时恢复");
                // Undo (Ctrl+Z): every single-item delete that
                // lands in the local library records its trash
                // row, so the detail pages' and cards' delete
                // buttons are as undoable as the bottom bar's
                // batch. Composite operations suspend recording
                // while they run their sub-steps through here.
                let undo_label = match kind {
                    "unit" => format!("删除模块「{}」", self.unit_name(object_id)),
                    "index" => {
                        let name = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == object_id)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        format!("删除索引「{name}」")
                    }
                    "showroom" => {
                        let name = self
                            .showroom_live
                            .iter()
                            .chain(self.local_showroom.iter())
                            .find(|x| s(x, "id") == object_id)
                            .map(|x| s(x, "title"))
                            .unwrap_or_default();
                        format!("删除演示稿「{name}」")
                    }
                    "version" => "删除历史版本".to_string(),
                    _ => "移入回收站".to_string(),
                };
                self.record_trash_undo(undo_label, &[(kind, trash_id.as_str())]);
                self.trash.loaded = false;
                // Phase-1 (design §3.1 point 18): the source
                // slice follows the trashed kind (this funnel
                // serves the unit / index / showroom walls);
                // Trash itself is invalidated above and marked
                // here for the slice machinery's bookkeeping.
                // (The per-kind set is delete-freeze round 2's
                // narrowing, in event form.)
                match kind {
                    "unit" => self.changed(Change::Units),
                    "index" => self.changed(Change::Indexes),
                    "showroom" => self.changed(Change::ShowroomLive),
                    _ => {
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                    }
                }
                self.changed(Change::Trash);
                true
            }
            Err(e) => {
                self.say(format!("删除失败：{e}"));
                false
            }
        }
    }

    /// The batch face of trash_add for the bottom bar's delete
    /// (user ruling 2026-11-25: every selected object, of every
    /// kind, deletes in one click; failures report per item and
    /// never block the rest). Each local target goes through
    /// the same POST /v1/trash the single-item path uses — the
    /// importing guard is trash_add's own, repeated here
    /// because trash_add folds its verdict into the message
    /// bar, while the batch needs the reason per item. Server
    /// decks never reach the route at all: their delete is a
    /// local removal (the 15:36 exception in trash_add), so
    /// they cannot fail and create no trash row. Returns the
    /// failures as (target, reason) plus the ids of the server
    /// decks removed locally (for the caller's undo record and
    /// result wording); successes only mark the trash stale —
    /// the caller refreshes once, scoped to the kinds that
    /// actually went away (refresh_after_trash_delete).
    pub(super) fn trash_add_many(
        &mut self,
        targets: &[DelTarget],
    ) -> (Vec<(DelTarget, String)>, Vec<String>) {
        let mut failures = Vec::new();
        let mut removed_org: Vec<String> = Vec::new();
        let mut any_ok = false;
        for t in targets {
            if t.kind == "unit"
                && self.importing.is_some()
                && self.import_open_units.iter().any(|u| u == &t.id)
            {
                failures.push((
                    t.clone(),
                    "正在导入成块，暂不能移入回收站".to_string(),
                ));
                continue;
            }
            // The deletion exception, as in trash_add (user
            // ruling 2026-12-02 15:36): a server deck is
            // removed locally — shadowed, cache bundle
            // dropped. No materialization, no trash row, no
            // network: this arm cannot fail.
            if t.kind == "showroom"
                && self.local.is_some()
                && !self.showroom_is_local(&t.id)
            {
                self.org_remove_local(&t.id);
                removed_org.push(t.id.clone());
                any_ok = true;
                continue;
            }
            match self.call_work(
                "POST",
                "/v1/trash",
                Some(json!({ "kind": t.kind, "object_id": t.id })),
            ) {
                Ok(_) => {
                    any_ok = true;
                }
                Err(e) => failures.push((t.clone(), e)),
            }
        }
        if any_ok {
            self.trash.loaded = false;
        }
        (failures, removed_org)
    }

    /// Post-delete refresh for the bottom-bar batch, scoped to
    /// the kinds that were deleted (the delete-freeze line's
    /// rule: a delete re-reads only the slices it can have
    /// changed — never a fresh refresh_all). Units and versions
    /// share the units list (its rows carry the version strips);
    /// indexes reload their list and drop the overview graphs;
    /// showroom entries re-run refresh_org's live arm verbatim
    /// (fetch → cache staleness reconciliation → cover
    /// resolution, cache backfill when the fetch fails).
    pub(super) fn refresh_after_trash_delete(&mut self, kinds: &[&str]) {
        if kinds.iter().any(|k| *k == "unit" || *k == "version") {
            if let Some(local) = self.local.clone() {
                self.units = local.list_units();
            } else if let Ok(v) = self.call("GET", "/v1/units", None) {
                self.units = v
                    .get("units")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
            }
            self.prune_wall_selection();
        }
        if kinds.iter().any(|k| *k == "index") {
            if let Some(local) = self.local.clone() {
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.indexes = local.list_indexes();
                self.indexes_gen += 1;
            } else if let Ok(v) = self.call("GET", "/v1/indexes", None) {
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.indexes = v
                    .get("indexes")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
                self.indexes_gen += 1;
            }
        }
        if kinds.iter().any(|k| *k == "showroom") {
            // Offline, the refresh is the cache backfill below:
            // deleting a local deck must not touch the network
            // at all (user ruling 2026-11-30).
            let live = if self.org_online() {
                self.call("GET", "/v1/showroom?state=live", None).ok()
            } else {
                None
            };
            if let Some(v) = live {
                self.showroom_live = self.org_unshadowed(
                    v.get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default(),
                );
                self.reconcile_cache_staleness();
                self.index_covers.retain(|_, v| !v.is_empty());
                self.resolve_showroom_covers();
            } else {
                self.backfill_showroom_from_cache();
            }
        }
    }

    /// Is this loaded trash row one the server owns (merged in
    /// by trash_load and marked "org")? Local rows carry no mark
    /// and never need the network.
    pub(super) fn trash_row_is_org(&self, trash_id: &str) -> bool {
        self.trash
            .items
            .iter()
            .find(|t| s(t, "id") == trash_id)
            .and_then(|t| t.get("org"))
            .and_then(|v| v.as_bool())
            == Some(true)
    }

    pub(super) fn trash_restore(&mut self, trash_id: &str) {
        // Org rows live on the server: offline they cannot be
        // restored, and the answer says so plainly instead of
        // surfacing a raw transport error (user ruling
        // 2026-11-30 — the trash is a local feature; server-owned
        // rows are the declared exception).
        if self.trash_row_is_org(trash_id) && !self.org_online() {
            self.msg = "该项属于组织内容，需要连接服务器后才能恢复".into();
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/trash/{trash_id}/restore"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.msg = "已恢复".into();
                self.trash.loaded = false;
                // The restored object re-enters exactly one
                // list (delete-freeze round 2's kind precision,
                // phase-1 §3.1 point 19's event form): the row's
                // kind is known from the loaded trash items —
                // unknown kinds conservatively mark both working
                // lists.
                let kind = self
                    .trash
                    .items
                    .iter()
                    .find(|t| s(t, "id") == trash_id)
                    .map(|t| s(t, "kind"))
                    .unwrap_or_default();
                match kind.as_str() {
                    "unit" => self.changed(Change::Units),
                    "index" => self.changed(Change::Indexes),
                    "showroom" => self.changed(Change::ShowroomLive),
                    _ => {
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                    }
                }
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("恢复失败：{e}"),
        }
    }

    /// The loaded title of one trash row, for failure
    /// reports that name the rows they kept.
    pub(super) fn trash_row_title(&self, trash_id: &str) -> String {
        self.trash
            .items
            .iter()
            .find(|t| s(t, "id") == trash_id)
            .map(|t| s(t, "title"))
            .unwrap_or_default()
    }

    /// Classify one failed purge's error text for the
    /// batch / empty-bin reports, which name reason
    /// categories instead of raw errors (trash-delete
    /// diagnosis 2026-12-03). The texts matched are the
    /// stable verdicts of the layers below: core's
    /// pin-guard wording, the server's permission body,
    /// and the humanized transport sentence. A permission
    /// refusal must never be bucketed as a connection
    /// problem — that misreport is half of what made kept
    /// rows look undeletable.
    pub(super) fn purge_fail_kind(error: &str) -> &'static str {
        if error.contains("钉为正式版") {
            "pinned"
        } else if error.contains("没有权限") {
            "permission"
        } else if error.contains("服务器不可达") {
            "connection"
        } else {
            "other"
        }
    }

    /// The category counts of a set of failed purges,
    /// rendered for the status line:
    /// "2 项被演示钉版、1 项无权限" style.
    pub(super) fn purge_fail_summary(fails: &[(String, String)]) -> String {
        let (mut pinned, mut permission, mut connection, mut other) =
            (0usize, 0usize, 0usize, 0usize);
        for (_, e) in fails {
            match Self::purge_fail_kind(e) {
                "pinned" => pinned += 1,
                "permission" => permission += 1,
                "connection" => connection += 1,
                _ => other += 1,
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if pinned > 0 {
            parts.push(format!("{pinned} 项被演示钉版"));
        }
        if permission > 0 {
            parts.push(format!("{permission} 项无权限"));
        }
        if connection > 0 {
            parts.push(format!("{connection} 项连接失败"));
        }
        if other > 0 {
            parts.push(format!("{other} 项其他原因"));
        }
        parts.join("、")
    }

    pub(super) fn trash_purge(&mut self, trash_id: &str) {
        // Same org-row gate as trash_restore.
        if self.trash_row_is_org(trash_id) && !self.org_online() {
            self.msg = "该项属于组织内容，需要连接服务器后才能彻底删除".into();
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/trash/{trash_id}/purge"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.msg = "已彻底删除".into();
                self.trash.loaded = false;
                // If the preview frame shows the purged item, leave it.
                let showing = match self.trash.stack.top() {
                    TrashFrame::Preview(p) => p.trash_id == trash_id,
                    _ => false,
                };
                if showing {
                    self.trash.stack.pop();
                }
                // Phase-1 (design §3.1 point 20): a purge only
                // ever touches the bin itself — no wall refresh
                // (the purged object was already absent from
                // every list; delete-freeze round 2 deleted the
                // old refresh_all here as pure cost). The Trash
                // mark is the bin's bookkeeping; the page itself
                // also re-reads via trash.loaded above.
                self.changed(Change::Trash);
            }
            Err(e) => self.msg = format!("彻底删除失败：{e}"),
        }
    }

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

        egui::ScrollArea::vertical().show(ui, |ui| {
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
                                card_tag_row(ui, Some(page_count), |ui| {
                                    chip(
                                        ui,
                                        kind_label,
                                        palette_color(TEXT_WEAK),
                                        palette_color(CHIP_GRAY_BG),
                                    );
                                });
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
                        let click = ui.interact(
                            resp.response.rect,
                            ui.scope_id().with(("trash_card", &tid)),
                            egui::Sense::click(),
                        );
                        let click = if cover_vid.is_empty() {
                            click
                        } else {
                            click.on_hover_text(tr("双击预览"))
                        };
                        if click.double_clicked() {
                            if !cover_vid.is_empty() {
                                preview = Some(t.clone());
                            }
                        } else if click.clicked() {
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
                let mut org_blocked = 0usize;
                for id in &ids {
                    // Org rows restore through the server; offline
                    // they are counted and named in the result
                    // line, not silently failed (user ruling
                    // 2026-11-30).
                    if self.trash_row_is_org(id) && !self.org_online() {
                        org_blocked += 1;
                        continue;
                    }
                    if self
                        .call_work("POST", &format!("/v1/trash/{id}/restore"), Some(json!({})))
                        .is_ok()
                    {
                        ok += 1;
                    }
                }
                self.msg = format!("{} {} {}", tr("已恢复"), ok, tr("项"));
                if org_blocked > 0 {
                    self.msg += &format!("；{org_blocked} 项组织内容需要连接服务器后才能恢复");
                }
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
        let mut go_back = false;
        let mut new_page: Option<usize> = None;
        let mut do_restore = false;
        let mut do_purge = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(10.0);
            if let Some(d) = crumb_bar(ui, &[&title]) {
                if d == 0 {
                    go_back = true;
                }
            }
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
        if go_back {
            self.trash.stack.pop();
        }
    }
}
