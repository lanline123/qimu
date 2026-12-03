//! 回收站域：回收/还原/清仓、撤销/重做与回收站页。
//!
//! Submodules (long-file split 2026-12-03): `ops` = the
//! move-in / restore / purge execution faces; `undo` = the
//! session undo/redo stacks and the do_undo / do_redo state
//! machines. Types, the trash page shell and the list/preview
//! UI stay here. Landing rule: new trash-domain duties go to
//! the matching submodule, not into this file.

use super::*;

mod ops;
mod undo;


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
        /// The merge's draft-route reference re-anchors
        /// (user ruling 2026-12-03): entries that stood on
        /// the source now follow the target, marked with
        /// the landing draft — the undo rolls them back
        /// with the merge, the redo re-applies them.
        rebinds: MergeRebinds,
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
        /// The merge's draft-route reference re-anchors
        /// (user ruling 2026-12-03), as on MergePage.
        rebinds: MergeRebinds,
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
        rebinds: MergeRebinds,
    },
    /// Whole-card merge into new drafts: re-apply — the
    /// created draft rows are re-inserted verbatim and the
    /// source unit (resurrected by the undo, verified
    /// unchanged against its snapshot) dissolves again.
    MergeNewDraft {
        target_id: String,
        source: UnitSnapshot,
        created: Vec<VersionRowSnap>,
        rebinds: MergeRebinds,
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

/// The continuation of one in-flight undo/redo replay chain
/// (async P3): everything the landing needs to run the
/// replayed arm's post-chain code — the redo/counter capture
/// that was computed at submission (several arms capture
/// BEFORE their call, from the state the call replaces), the
/// arm's identity for its local follow-ups, and the label
/// the shared finish speaks. The chain's step outcomes are
/// read from the landed report; the arm tag says how they
/// are judged (see trash/undo.rs's `on_undo_chain_landed`).
pub(super) struct UndoChainCtx {
    pub(super) label: String,
    pub(super) arm: UndoChainArm,
}

pub(super) enum UndoChainArm {
    /// A trash-only chain (the `undo_trash_created` arms):
    /// every step is one POST /v1/trash, attempted in order;
    /// any failure fails the arm with the aggregate count.
    /// What runs after a clean chain rides `follow`.
    TrashOnly { follow: TrashFollow },
    /// Redo of Ungroup: the chain re-trashes the original;
    /// the landing then captures its fresh row and restores
    /// the split blocks locally.
    UngroupRedo {
        created_rows: Vec<TrashRec>,
        original_id: String,
    },
    /// One reorder-pages step; the entry was captured at
    /// submission.
    ReorderUndo {
        unit_id: String,
        redo: Option<RedoEntry>,
    },
    ReorderRedo {
        unit_id: String,
        counter: Option<UndoAction>,
    },
    /// One language write per snap, all attempted; the first
    /// failure is the arm's failure, after every step ran.
    LangUndo {
        entries: Vec<VersionLangSnap>,
        redo: Option<RedoEntry>,
    },
    LangRedo {
        entries: Vec<VersionLangSnap>,
        counter: Option<UndoAction>,
    },
    /// One folder step (delete / rename / note); the landing
    /// reloads the folder tree and marks Folders changed.
    FolderUndo { redo: Option<RedoEntry> },
    FolderRedo { counter: Option<UndoAction> },
    /// The filing replay: one folder POST per entry,
    /// stopping at the first failure.
    IndexFiledUndo { redo: Option<RedoEntry> },
    IndexFiledRedo { counter: Option<UndoAction> },
    /// The binding swap chain: capture GET, before GET,
    /// deletes, restore POSTs, after GET. The landing
    /// recomputes the swap's minted ids and the arm's
    /// current-row capture from the step payloads.
    BindingsUndo {
        unit_id: String,
        added_ids: Vec<String>,
        removed: Vec<Value>,
    },
    BindingsRedo {
        unit_id: String,
        added: Vec<Value>,
        removed_ids: Vec<String>,
    },
    /// The moved-pages undo: `stop_steps` strict steps
    /// (removals then insertions, or the single in-place
    /// reorder), then the created blocks' trash steps.
    MovedUndo {
        redo: RedoEntry,
        src_unit_id: String,
        leg_units: Vec<String>,
        created_units: Vec<String>,
        stop_steps: usize,
    },
    /// The moved-pages redo: one move-pages step per
    /// non-restored leg, then the restored legs' removal
    /// step. (The retired blocks' local restore already ran
    /// at submission, as the synchronous seat ran it before
    /// any move.)
    MovedRedo {
        counter: UndoAction,
        src_unit_id: String,
        leg_units: Vec<String>,
        restored_units: Vec<String>,
    },
    /// The removed-pages undo: one insert-pages step per
    /// removed page, ascending, stopping at the first
    /// failure.
    RemoveUndo { redo: RedoEntry, unit_id: String },
    /// The removed-pages redo: one remove-pages step.
    RemoveRedo {
        counter: UndoAction,
        unit_id: String,
    },
}

/// What follows a clean trash-only chain (async P3).
pub(super) enum TrashFollow {
    /// do_undo CreatedUnits: capture the fresh trash rows
    /// as the redo's restore image (all-or-nothing).
    CreatedUnits { ids: Vec<String> },
    /// do_undo CreatedIndex: capture the one fresh row.
    CreatedIndex { id: String },
    /// do_undo Ungroup: restore the original block locally,
    /// then capture the split blocks' fresh rows.
    UngroupUndo {
        created: Vec<String>,
        original: TrashRec,
    },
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
