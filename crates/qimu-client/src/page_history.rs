//! History Manager for canonical page-reference operations
//! (page-reference spec §9, §11.3, §12.5).
//! 
//! Name note: this is the page-reference Undo/Redo history.
//! The version-history UI walls live in `unit_version_history`
//! (#101) and `index_version_history` (#20) — a different
//! meaning behind a similar filename; do not merge the two
//! concepts.
//!
//! Application-level undo/redo covering the four
//! page-reference operation kinds — copy, cut-move, delete and
//! reorder (spec §9.1) — and, since line G9, the index-entry
//! operations of the #20.1.1 canonical face (entry insert /
//! delete / move / slot change), whose records ride the SAME
//! stacks: there is one application history, not one per face.
//! Page content edits never enter this history.
//!
//! Line YS (user ruling 2026-12-07 14:22, rebuilding what D4
//! retired with the old Undo body) extends the record domain
//! to the non-page-reference operation classes: folder create
//! / rename / move / delete, trash-overlay deletes (including
//! the local removal of server decks), canonical version and
//! module deletes into the canonical bin, and manual page
//! merges. Their replays run through core primitives — the
//! folder and trash ones live in `store_org.rs`'s undo-support
//! section, ported from the retired store_misc/undo.rs and
//! re-checked against the current forward operations. Two
//! showroom classes (wall seat order, folder filing) are
//! client-settings state rather than store state: their
//! records are marked external and the App applies them
//! itself (see `RefOpRecord::is_external`).
//! The history is global to the application: switching workspace,
//! module or version does not clear it (§9.5), and it lives only for
//! the current session (§9.6) — nothing here is persisted.
//!
//! Records are built from the accounting an operation returns after
//! it commits (spec §7.3 step 7): snapshots of the references the
//! operation created and/or removed, and the before/after order of
//! the one group a reorder touched. Undo and redo are mechanical
//! replays over core primitives, always by reference ID, never by
//! page-entity ID (§9.2):
//!
//! - copy: undo deletes the created references; redo restores them
//!   with their original IDs and positions.
//! - move: undo deletes the target references and restores the
//!   source snapshots; redo does the reverse.
//! - delete: undo restores the removed snapshots; redo deletes the
//!   same reference IDs again.
//! - reorder: undo/redo re-apply the before/after order.
//!
//! Seam (line S2): the unified operation service (`page_ref_ops` in
//! qimu-core) that produces these records from live UI operations
//! has not landed yet. This module fixes the record shapes against
//! the agreed accounting (created-reference snapshots,
//! removed-reference snapshots, order snapshots) and executes
//! undo/redo through the existing core Store primitives
//! (`delete_module_page_reference`, `reorder_module_pages`, and the
//! history restore primitive `restore_module_page_references`).
//! When S2 lands, the UI lines (D/Q/E) record through
//! [`PageRefHistory::record`] and bind Ctrl+Z / Ctrl+Y (and the
//! toolbar/menu entries, §8.3) to [`PageRefHistory::undo`] /
//! [`PageRefHistory::redo`] on [`PAGE_REF_HISTORY`].

use crate::i18n::tr;
use qimu_core::module_model::{
    IndexEntrySetRestore, ModuleIndexEntry, Page, PageReferenceSnapshot,
};
use qimu_core::store::{
    FolderDeleteMode, FolderDeleteSnapshot, FolderPosition, FolderRec, Store, TrashRec,
};

/// Capture the accounting snapshot of a live page row (as returned
/// by `list_module_pages`) for recording or for building a record
/// before a delete executes.
pub fn snapshot_of(page: &Page) -> PageReferenceSnapshot {
    PageReferenceSnapshot {
        reference_id: page.reference_id.clone(),
        group_id: page.group_id.clone(),
        page_id: page.id.clone(),
        position: page.position,
        content_hash: page.content_hash.clone(),
        title: page.title.clone(),
        description: page.description.clone(),
        // Line N1 added notes_text to the snapshot (so a
        // restore does not drop speaker notes); the live
        // page row carries it — capture it here. (Filled
        // by line L1's fix round: N1's push left this
        // initializer behind and the branch did not
        // compile.)
        notes_text: page.notes_text.clone(),
        // Line P5-1 added the three content fingerprints
        // (so a restore that resurrects the entity writes
        // them back and the entity re-enters exact
        // fingerprint reuse); the live page row carries
        // them from its content record.
        fingerprint: page.fingerprint.clone(),
        text_fp: page.text_fp.clone(),
        loose_fp: page.loose_fp.clone(),
        // Line P5-6 added the landing provenance (design V2
        // §5): the live page row carries how its reference's
        // landing was decided — capture it, so a restore does
        // not downgrade a 'manual' reference to 'auto'.
        provenance: page.provenance.clone(),
    }
}

/// One index's stored entry set before and after an entry
/// operation (line G9). Entries are the core's stored shape,
/// entry IDs riding in their payloads; the before/after pair is
/// the whole head set, so undo/redo replay is a full-set
/// restore through the core's restoring commit — the same
/// slot validation a forward commit faces applies to the
/// replay, and a colliding restore fails whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntrySetChange {
    pub index_id: String,
    pub branch: String,
    pub before: Vec<ModuleIndexEntry>,
    pub after: Vec<ModuleIndexEntry>,
}

/// The stable entry ID a stored entry carries in its payload
/// (line O: the ID lives in `entry_json` next to the other
/// embedded identity fields). Empty when the payload has none.
fn entry_id_of(entry: &ModuleIndexEntry) -> String {
    serde_json::from_str::<serde_json::Value>(&entry.entry_json)
        .ok()
        .and_then(|value| {
            value
                .get("entry_id")
                .and_then(|id| id.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// Human-readable summary of an entry-set record, derived from
/// the before/after diff (by entry ID): what arrived, what
/// left, what merely changed shape (a slot/policy change keeps
/// its ID), and what only changed place.
fn entries_summary(sets: &[IndexEntrySetChange]) -> String {
    let count_diff = |set: &IndexEntrySetChange, added: bool| {
        let (from, to) = if added {
            (&set.before, &set.after)
        } else {
            (&set.after, &set.before)
        };
        let from_ids: std::collections::HashSet<String> =
            from.iter().map(entry_id_of).collect();
        to.iter().filter(|e| !from_ids.contains(&entry_id_of(e))).count()
    };
    if sets.len() > 1 {
        // The one multi-set operation is a move across indexes:
        // what left the source sets is what moved.
        let moved: usize = sets.iter().map(|s| count_diff(s, false)).sum();
        let moved = if moved == 0 {
            sets.iter().map(|s| count_diff(s, true)).sum()
        } else {
            moved
        };
        return format!("移动 {moved} 条条目");
    }
    let Some(set) = sets.first() else {
        return "条目操作".to_string();
    };
    let added = count_diff(set, true);
    let removed = count_diff(set, false);
    if added > 0 && removed == 0 {
        return format!("新增 {added} 条条目");
    }
    if removed > 0 && added == 0 {
        return format!("删除 {removed} 条条目");
    }
    if added > 0 || removed > 0 {
        return format!("更换 {} 条条目", added.max(removed));
    }
    let before_by_id: std::collections::HashMap<String, &ModuleIndexEntry> =
        set.before.iter().map(|e| (entry_id_of(e), e)).collect();
    let changed = set
        .after
        .iter()
        .filter(|e| before_by_id.get(&entry_id_of(e)).is_some_and(|b| *b != *e))
        .count();
    if changed > 0 {
        format!("调整 {changed} 条条目")
    } else {
        "调整条目顺序".to_string()
    }
}

/// One executed page-reference operation, captured for undo/redo.
/// A multi-page operation is a single record and is undone/redone
/// as one batch (spec §9.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefOpRecord {
    /// References a copy created in the target group.
    Copy { created: Vec<PageReferenceSnapshot> },
    /// References a cut-move removed from the source group, and the
    /// references it created in the target group.
    Move {
        removed: Vec<PageReferenceSnapshot>,
        created: Vec<PageReferenceSnapshot>,
    },
    /// References a delete removed.
    Delete { removed: Vec<PageReferenceSnapshot> },
    /// The full reference-ID order of one language group before and
    /// after a reorder (the permutation shape
    /// `reorder_module_pages` validates).
    Reorder {
        version_id: String,
        language: String,
        before: Vec<String>,
        after: Vec<String>,
    },
    /// An index-entry operation on the #20.1.1 canonical face
    /// (line G9): the full stored entry sets it rewrote — one
    /// set for an in-place operation (insert / delete / reorder
    /// / slot change / module or version replacement), two for
    /// a move across indexes (target and source). A multi-entry
    /// operation is a single record, like its page-reference
    /// siblings.
    Entries { sets: Vec<IndexEntrySetChange> },
    /// A folder creation (line YS): the row as created. Undo
    /// deletes the folder again, guarded on it still being
    /// empty; redo re-inserts the row verbatim.
    FolderCreated { folder: FolderRec },
    /// A folder rename (line YS): undo writes the old name
    /// back through the same rename channel (same language
    /// slot) the forward rename used.
    FolderRenamed {
        id: String,
        old_name: String,
        new_name: String,
        lang: Option<String>,
    },
    /// A sidebar folder drag (line YS): the scope's full
    /// position image before the move and after it; each
    /// direction restores one image guarded on the other.
    FolderMoved {
        positions: Vec<FolderPosition>,
        post: Vec<FolderPosition>,
    },
    /// A folder delete, either mode (line YS): the core's
    /// pre-image snapshot, captured before the delete ran.
    /// `deleted_by` rides along because the redo re-runs the
    /// delete and its fresh trash rows carry it.
    FolderDeleted {
        snap: FolderDeleteSnapshot,
        deleted_by: String,
    },
    /// A batch of soft deletes into the trash overlay (line
    /// YS): the rows the deletes wrote. Undo drops exactly
    /// those rows; redo re-applies the overlay with fresh row
    /// ids, and its counter-record names the fresh rows.
    TrashBatch { rows: Vec<TrashRec> },
    /// A delete batch that also removed server decks locally
    /// (line YS): `rows` replays like TrashBatch; `org_ids`
    /// names the decks whose local shadow the delete set —
    /// the App lifts (undo) / re-sets (redo) the shadows
    /// around the store replay, because the shadow set is
    /// client state, not store state. `rows` may be empty (a
    /// pure-removal batch).
    RemovedDecks {
        rows: Vec<TrashRec>,
        org_ids: Vec<String>,
    },
    /// A manual page merge (line YS): undo runs the core's
    /// conflict-aware unmerge for the recorded merge; redo
    /// re-merges the same pair and its counter-record names
    /// the NEW merge the redo wrote.
    PageMerged {
        merge_id: String,
        winner_id: String,
        loser_id: String,
        author: String,
        moved_refs: usize,
    },
    /// Canonical versions deleted into the canonical bin
    /// (line YS, the bottom bar's version targets): undo
    /// restores each version from the bin; redo deletes the
    /// same set again.
    VersionsTrashed { version_ids: Vec<String> },
    /// Whole modules deleted into the canonical bin (line
    /// YS, line XT-6's module delete — one confirm can carry
    /// several modules, and the batch is one record): undo
    /// restores each module with its bin batch; redo deletes
    /// the same set again.
    ModuleTrashed { module_ids: Vec<String> },
    /// A showroom wall seat reorder (line YS, EXTERNAL): the
    /// merged wall's (`all_wall` = the #10 merged wall) or
    /// the restored 全部 wall's seat list before and after.
    /// The lists are client-settings state, so the App applies
    /// this record itself.
    ShowroomSeats {
        all_wall: bool,
        before: Vec<String>,
        after: Vec<String>,
    },
    /// A showroom folder filing (line YS, EXTERNAL): every
    /// moved item's (id, previous folder, new folder) in drop
    /// order, on the channel the filing used. Applied by the
    /// App through the same setters as the forward drop.
    ShowroomFiled {
        channel: FiledChannel,
        entries: Vec<(String, String, String)>,
    },
    /// Wall shortcuts removed (EXTERNAL): each entry is
    /// (show, release, library folder, uni-wall seat,
    /// all-wall seat) as it stood before removal. Undo
    /// re-adds the shortcut and restores folder + seats;
    /// redo removes it again, clearing the same seats —
    /// the cleanup is symmetric in both directions.
    ShortcutRemoved {
        entries: Vec<(
            String,
            String,
            String,
            Option<usize>,
            Option<usize>,
        )>,
    },
}

/// The channel a showroom filing record belongs to (line YS):
/// the plaza assignment (server column first, local map as
/// fallback), the library assignment map for local decks, or
/// the inbox assignment map for shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiledChannel {
    Plaza,
    Library,
    Inbox,
}

impl RefOpRecord {
    /// Short human-readable summary for undo/redo affordances.
    pub fn summary(&self) -> String {
        match self {
            RefOpRecord::Copy { created } => format!("复制 {} 页", created.len()),
            RefOpRecord::Move { removed, .. } => format!("移动 {} 页", removed.len()),
            RefOpRecord::Delete { removed } => format!("删除 {} 页", removed.len()),
            RefOpRecord::Reorder { .. } => "调整页面顺序".to_string(),
            RefOpRecord::Entries { sets } => entries_summary(sets),
            RefOpRecord::FolderCreated { folder } => {
                format!("新建文件夹「{}」", folder.name)
            }
            RefOpRecord::FolderRenamed { .. } => "重命名文件夹".to_string(),
            RefOpRecord::FolderMoved { .. } => "移动文件夹".to_string(),
            RefOpRecord::FolderDeleted { snap, .. } => {
                format!("删除文件夹「{}」", snap.root.name)
            }
            RefOpRecord::TrashBatch { rows } => format!("删除 {} 项", rows.len()),
            RefOpRecord::RemovedDecks { rows, org_ids } => {
                format!("删除 {} 项", rows.len() + org_ids.len())
            }
            RefOpRecord::PageMerged { .. } => "合并页面".to_string(),
            RefOpRecord::VersionsTrashed { version_ids } => {
                format!("删除 {} 个版本", version_ids.len())
            }
            RefOpRecord::ModuleTrashed { module_ids } => {
                if module_ids.len() == 1 {
                    "删除模块".to_string()
                } else {
                    format!("删除 {} 个模块", module_ids.len())
                }
            }
            RefOpRecord::ShowroomSeats { .. } => "调整演示顺序".to_string(),
            RefOpRecord::ShowroomFiled { entries, .. } => {
                format!("移动 {} 份演示", entries.len())
            }
            RefOpRecord::ShortcutRemoved { entries } => {
                if entries.len() == 1 {
                    tr("删除快捷方式").to_string()
                } else {
                    craft_i18n::fmt(
                        tr("删除 {count} 个快捷方式"),
                        &[("count", &entries.len().to_string())],
                    )
                }
            }
        }
    }

    /// Whether this record's effect lives OUTSIDE the core
    /// store (line YS's showroom classes: seat lists and
    /// filing maps are client-settings state). External
    /// records are applied by the App itself; the store replay
    /// refuses them, and `PageRefHistory::commit_external`
    /// moves them between the stacks once the App's effect has
    /// landed.
    pub fn is_external(&self) -> bool {
        matches!(
            self,
            RefOpRecord::ShowroomSeats { .. }
                | RefOpRecord::ShowroomFiled { .. }
                | RefOpRecord::ShortcutRemoved { .. }
        )
    }
}

/// Application-level undo/redo stacks for page-reference
/// operations. Holds no workspace state: records carry absolute
/// reference IDs and group identities, so undo works no matter
/// where the user has navigated since (§9.5).
#[derive(Debug)]
pub struct PageRefHistory {
    undo_stack: Vec<RefOpRecord>,
    redo_stack: Vec<RefOpRecord>,
}

impl Default for PageRefHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl PageRefHistory {
    pub const fn new() -> Self {
        Self { undo_stack: Vec::new(), redo_stack: Vec::new() }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Record a freshly executed operation (§7.3 step 7). Recording
    /// a new operation clears the redo stack (§9.4).
    pub fn record(&mut self, op: RefOpRecord) {
        self.undo_stack.push(op);
        self.redo_stack.clear();
    }

    /// Drop all history (e.g. on account reset). Ordinary workspace,
    /// module or version switches must NOT call this (§9.5).
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Undo the most recent operation. Returns `Ok(false)` when
    /// there is nothing to undo. When execution fails the stacks
    /// are left untouched, so the entry is not lost.
    pub fn undo(&mut self, store: &mut Store) -> Result<bool, String> {
        let Some(op) = self.undo_stack.last().cloned() else {
            return Ok(false);
        };
        let counter = apply_inverse(store, &op)?;
        self.undo_stack.pop();
        self.redo_stack.push(counter.unwrap_or(op));
        Ok(true)
    }

    /// Redo the most recently undone operation. Same contract as
    /// [`PageRefHistory::undo`].
    pub fn redo(&mut self, store: &mut Store) -> Result<bool, String> {
        let Some(op) = self.redo_stack.last().cloned() else {
            return Ok(false);
        };
        let counter = apply_forward(store, &op)?;
        self.redo_stack.pop();
        self.undo_stack.push(counter.unwrap_or(op));
        Ok(true)
    }

    /// The record the next undo would revert (line YS): the
    /// App peeks before applying so it can route external
    /// records to its own effect code and ride the org-shadow
    /// appendage of a RemovedDecks record around the store
    /// replay.
    pub fn peek_undo_record(&self) -> Option<RefOpRecord> {
        self.undo_stack.last().cloned()
    }

    /// The record the next redo would re-apply (line YS).
    pub fn peek_redo_record(&self) -> Option<RefOpRecord> {
        self.redo_stack.last().cloned()
    }

    /// Move an EXTERNAL record between the stacks after the
    /// App applied its effect itself (line YS). Returns the
    /// record's summary, or None when the stack was empty or
    /// its top is not external (a programming error the caller
    /// surfaces as a failed undo rather than corrupting the
    /// stacks).
    pub fn commit_external(&mut self, undo: bool) -> Option<String> {
        let (from, to) = if undo {
            (&mut self.undo_stack, &mut self.redo_stack)
        } else {
            (&mut self.redo_stack, &mut self.undo_stack)
        };
        let op = from.last().cloned()?;
        if !op.is_external() {
            return None;
        }
        let summary = op.summary();
        from.pop();
        to.push(op);
        Some(summary)
    }
}

fn delete_refs(store: &mut Store, snapshots: &[PageReferenceSnapshot]) -> Result<(), String> {
    for snap in snapshots {
        store.delete_module_page_reference(&snap.reference_id)?;
    }
    Ok(())
}

/// Replay one direction of an entry-set record (line G9):
/// every set is restored in a single core transaction, so a
/// cross-index move reverts atomically. Undo restores the
/// before sets (in reverse set order, mirroring the forward
/// operation's inverse); redo restores the after sets.
///
/// Divergence guard: entry operations are set-shaped, so the
/// replay first checks that each named head still equals the
/// set the operation left behind (undo) or started from
/// (redo). A head that has since changed outside this history
/// -- a system rewrite, another session's commit, a new entry
/// taking the freed slot -- fails the replay whole, stacks
/// untouched, instead of silently overwriting the newer state;
/// that is the forward commit's whole-order failure rule
/// applied to undo (slot collisions included).
fn apply_entry_sets(
    store: &mut Store,
    op: &RefOpRecord,
    sets: &[IndexEntrySetChange],
    undo: bool,
) -> Result<(), String> {
    for set in sets {
        let current = match store.get_module_index_branch_head(&set.index_id, &set.branch)? {
            Some(head) => store.read_module_index_entries(&head)?,
            None => Vec::new(),
        };
        let expected = if undo { &set.after } else { &set.before };
        if current != *expected {
            return Err(format!(
                "索引条目已被其他更改改动，无法{}",
                if undo { "撤销" } else { "重做" }
            ));
        }
    }
    let restore: Vec<IndexEntrySetRestore> = if undo {
        sets.iter()
            .rev()
            .map(|set| IndexEntrySetRestore {
                index_id: set.index_id.clone(),
                branch: set.branch.clone(),
                entries: set.before.clone(),
            })
            .collect()
    } else {
        sets.iter()
            .map(|set| IndexEntrySetRestore {
                index_id: set.index_id.clone(),
                branch: set.branch.clone(),
                entries: set.after.clone(),
            })
            .collect()
    };
    let message = format!("{}（{}）", if undo { "撤销" } else { "重做" }, op.summary());
    store.restore_module_index_entry_sets("history", &message, &restore)?;
    Ok(())
}

/// Replay one record backwards. Returns the counter-record
/// the redo stack should carry when it differs from the
/// record itself (a replay that mints fresh state — a trash
/// redo's new overlay rows, a page re-merge's new merge
/// record, a folder re-delete's fresh snapshot); None means
/// the same record redoes the operation.
fn apply_inverse(store: &mut Store, op: &RefOpRecord) -> Result<Option<RefOpRecord>, String> {
    match op {
        RefOpRecord::Copy { created } => delete_refs(store, created).map(|_| None),
        RefOpRecord::Move { removed, created } => {
            delete_refs(store, created)?;
            store.restore_module_page_references(removed).map(|_| None)
        }
        RefOpRecord::Delete { removed } => {
            store.restore_module_page_references(removed).map(|_| None)
        }
        RefOpRecord::Reorder { version_id, language, before, .. } => store
            .reorder_module_pages(version_id, language, before)
            .map(|_| None),
        RefOpRecord::Entries { sets } => apply_entry_sets(store, op, sets, true).map(|_| None),
        // ---- line YS: the non-page-reference classes ----
        RefOpRecord::FolderCreated { folder } => {
            // Un-creating a folder that has since gained
            // content would have to move that content
            // somewhere — a different operation than this
            // undo, so it refuses (the retired system's own
            // guard, kept).
            if store.folder_has_contents(&folder.id)? {
                return Err("文件夹已有内容，无法撤销新建".to_string());
            }
            store
                .delete_folder(&folder.id, FolderDeleteMode::Lift, "")
                .map(|_| None)
        }
        RefOpRecord::FolderRenamed { id, old_name, lang, .. } => store
            .rename_folder(id, old_name, lang.as_deref())
            .map(|_| None),
        RefOpRecord::FolderMoved { positions, post } => store
            .restore_folder_positions_checked(positions, post)
            .map(|_| None),
        RefOpRecord::FolderDeleted { snap, .. } => {
            store.restore_folder_delete(snap).map(|_| None)
        }
        RefOpRecord::TrashBatch { rows } => {
            store.undo_trash_restore(rows).map(|_| None)
        }
        RefOpRecord::RemovedDecks { rows, .. } => {
            // The store half; the App lifts the org shadows
            // around this replay (see page_ref_history_apply).
            store.undo_trash_restore(rows).map(|_| None)
        }
        RefOpRecord::PageMerged { merge_id, moved_refs, .. } => {
            let outcome = store.unmerge_module_pages(merge_id)?;
            // The unmerge is conflict-aware by design (V2
            // §2.5): references later operations repointed
            // stay where they are. A merge whose references
            // ALL moved on has nothing left to undo — that
            // one refuses instead of reporting a hollow
            // success.
            if *moved_refs > 0 && outcome.restored_reference_ids.is_empty() {
                return Err("合并的页面引用已被后续操作改动，无法撤销合并".to_string());
            }
            Ok(None)
        }
        RefOpRecord::VersionsTrashed { version_ids } => {
            for version_id in version_ids {
                store.restore_module_version(version_id)?;
            }
            Ok(None)
        }
        RefOpRecord::ModuleTrashed { module_ids } => {
            for module_id in module_ids {
                store.restore_module_record(module_id)?;
            }
            Ok(None)
        }
        RefOpRecord::ShowroomSeats { .. }
        | RefOpRecord::ShowroomFiled { .. }
        | RefOpRecord::ShortcutRemoved { .. } => {
            Err("演示墙的历史记录需要在界面层应用".to_string())
        }
    }
}

/// Replay one record forwards; the counter-record contract is
/// [`apply_inverse`]'s.
fn apply_forward(store: &mut Store, op: &RefOpRecord) -> Result<Option<RefOpRecord>, String> {
    match op {
        RefOpRecord::Copy { created } => {
            store.restore_module_page_references(created).map(|_| None)
        }
        RefOpRecord::Move { removed, created } => {
            delete_refs(store, removed)?;
            store.restore_module_page_references(created).map(|_| None)
        }
        RefOpRecord::Delete { removed } => delete_refs(store, removed).map(|_| None),
        RefOpRecord::Reorder { version_id, language, after, .. } => store
            .reorder_module_pages(version_id, language, after)
            .map(|_| None),
        RefOpRecord::Entries { sets } => apply_entry_sets(store, op, sets, false).map(|_| None),
        // ---- line YS: the non-page-reference classes ----
        RefOpRecord::FolderCreated { folder } => {
            store.restore_folder_row(folder).map(|_| None)
        }
        RefOpRecord::FolderRenamed { id, new_name, lang, .. } => store
            .rename_folder(id, new_name, lang.as_deref())
            .map(|_| None),
        RefOpRecord::FolderMoved { positions, post } => store
            .restore_folder_positions_checked(post, positions)
            .map(|_| None),
        RefOpRecord::FolderDeleted { snap, deleted_by } => {
            let fresh = store.redo_folder_delete(snap, deleted_by)?;
            Ok(Some(RefOpRecord::FolderDeleted {
                snap: fresh,
                deleted_by: deleted_by.clone(),
            }))
        }
        RefOpRecord::TrashBatch { rows } => {
            let fresh = store.redo_trash_apply(rows)?;
            Ok(Some(RefOpRecord::TrashBatch { rows: fresh }))
        }
        RefOpRecord::RemovedDecks { rows, org_ids } => {
            let fresh = store.redo_trash_apply(rows)?;
            Ok(Some(RefOpRecord::RemovedDecks {
                rows: fresh,
                org_ids: org_ids.clone(),
            }))
        }
        RefOpRecord::PageMerged { winner_id, loser_id, author, .. } => {
            let outcome = store.merge_module_pages(winner_id, loser_id, author)?;
            Ok(Some(RefOpRecord::PageMerged {
                merge_id: outcome.record.id.clone(),
                winner_id: winner_id.clone(),
                loser_id: loser_id.clone(),
                author: author.clone(),
                moved_refs: outcome.record.reference_ids.len(),
            }))
        }
        RefOpRecord::VersionsTrashed { version_ids } => {
            store.delete_module_versions(version_ids).map(|_| None)
        }
        RefOpRecord::ModuleTrashed { module_ids } => {
            for module_id in module_ids {
                store.delete_module_record(module_id)?;
            }
            Ok(None)
        }
        RefOpRecord::ShowroomSeats { .. }
        | RefOpRecord::ShowroomFiled { .. }
        | RefOpRecord::ShortcutRemoved { .. } => {
            Err("演示墙的历史记录需要在界面层应用".to_string())
        }
    }
}

/// The one application-level history instance (§11.3). UI code
/// locks it around a record/undo/redo call; it is never persisted
/// and never cleared by navigation.
pub static PAGE_REF_HISTORY: std::sync::Mutex<PageRefHistory> =
    std::sync::Mutex::new(PageRefHistory::new());

#[cfg(test)]
mod tests {
    use super::*;
    use qimu_core::module_model::VersionKind;

    fn test_store() -> (Store, std::path::PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("qimu-page-history-{}-{stamp}", std::process::id()));
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    /// A module with two draft versions; v1/zh holds pages A, B, C.
    fn fixture(store: &mut Store) -> (String, String, Vec<Page>) {
        let module = store.create_module_record("M", "").unwrap();
        let v1 = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        let v2 = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        let a = store.append_module_page(&v1.id, "zh", "hash-a", "A", "").unwrap();
        let b = store.append_module_page(&v1.id, "zh", "hash-b", "B", "").unwrap();
        let c = store.append_module_page(&v1.id, "zh", "hash-c", "C", "").unwrap();
        (v1.id.clone(), v2.id, vec![a, b, c])
    }

    fn ref_ids(store: &Store, version_id: &str) -> Vec<String> {
        store
            .list_module_pages(version_id, "zh")
            .unwrap()
            .iter()
            .map(|p| p.reference_id.clone())
            .collect()
    }

    #[test]
    fn copy_undo_redo_round_trip_restores_the_same_reference() {
        let (mut store, _root) = test_store();
        let (v1, v2, pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();
        assert!(!history.can_undo());
        assert_eq!(history.undo(&mut store), Ok(false));
        assert_eq!(history.redo(&mut store), Ok(false));

        // Copy A from v1 into v2 (the operation service's forward
        // step, replayed here through the existing primitives).
        let created = store.reference_module_page(&v2, "zh", &pages[0].id).unwrap();
        history.record(RefOpRecord::Copy { created: vec![snapshot_of(&created)] });
        assert_eq!(ref_ids(&store, &v2), vec![created.reference_id.clone()]);

        assert!(history.undo(&mut store).unwrap());
        assert!(ref_ids(&store, &v2).is_empty());
        // The source reference and the shared entity survive (§9.2).
        assert_eq!(ref_ids(&store, &v1).len(), 3);
        assert!(history.can_redo());

        assert!(history.redo(&mut store).unwrap());
        let v2_pages = store.list_module_pages(&v2, "zh").unwrap();
        assert_eq!(v2_pages.len(), 1);
        assert_eq!(v2_pages[0].reference_id, created.reference_id);
        assert_eq!(v2_pages[0].id, pages[0].id);
    }

    #[test]
    fn move_undo_restores_source_order_and_redo_moves_again() {
        let (mut store, _root) = test_store();
        let (v1, v2, pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();
        let original_order = ref_ids(&store, &v1);

        // Move B from v1 to v2: snapshot the source reference,
        // delete it, create the target reference.
        let removed = snapshot_of(&pages[1]);
        store.delete_module_page_reference(&pages[1].reference_id).unwrap();
        let created = store.reference_module_page(&v2, "zh", &pages[1].id).unwrap();
        history.record(RefOpRecord::Move {
            removed: vec![removed],
            created: vec![snapshot_of(&created)],
        });
        assert_eq!(ref_ids(&store, &v1), vec![original_order[0].clone(), original_order[2].clone()]);

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), original_order);
        assert!(ref_ids(&store, &v2).is_empty());

        assert!(history.redo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), vec![original_order[0].clone(), original_order[2].clone()]);
        assert_eq!(ref_ids(&store, &v2), vec![created.reference_id.clone()]);
    }

    #[test]
    fn delete_undo_restores_the_exact_reference_and_redo_deletes_it() {
        let (mut store, _root) = test_store();
        let (v1, _v2, pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();
        let original_order = ref_ids(&store, &v1);

        let removed = snapshot_of(&pages[1]);
        store.delete_module_page_reference(&pages[1].reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed: vec![removed] });
        assert_eq!(ref_ids(&store, &v1).len(), 2);

        assert!(history.undo(&mut store).unwrap());
        let restored = store.list_module_pages(&v1, "zh").unwrap();
        assert_eq!(ref_ids(&store, &v1), original_order);
        assert_eq!(restored[1].position, 1);
        assert_eq!(restored[1].content_hash, "hash-b");

        assert!(history.redo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), vec![original_order[0].clone(), original_order[2].clone()]);
    }

    #[test]
    fn reorder_undo_and_redo_reapply_the_recorded_orders() {
        let (mut store, _root) = test_store();
        let (v1, _v2, _pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();
        let before = ref_ids(&store, &v1);
        let after = vec![before[2].clone(), before[0].clone(), before[1].clone()];
        store.reorder_module_pages(&v1, "zh", &after).unwrap();
        history.record(RefOpRecord::Reorder {
            version_id: v1.clone(),
            language: "zh".to_string(),
            before: before.clone(),
            after: after.clone(),
        });
        assert_eq!(ref_ids(&store, &v1), after);

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), before);
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), after);
    }

    #[test]
    fn multi_page_delete_is_one_history_entry_and_undoes_as_a_batch() {
        let (mut store, _root) = test_store();
        let (v1, _v2, pages) = fixture(&mut store);
        let d = store.append_module_page(&v1, "zh", "hash-d", "D", "").unwrap();
        let mut history = PageRefHistory::new();
        let original_order = ref_ids(&store, &v1);

        let removed = vec![snapshot_of(&pages[1]), snapshot_of(&d)];
        store.delete_module_page_reference(&pages[1].reference_id).unwrap();
        store.delete_module_page_reference(&d.reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed });
        assert_eq!(history.undo_len(), 1);
        assert_eq!(ref_ids(&store, &v1).len(), 2);

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1), original_order);
    }

    #[test]
    fn recording_a_new_operation_clears_the_redo_stack() {
        let (mut store, _root) = test_store();
        let (_v1, _v2, pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();

        let removed = snapshot_of(&pages[0]);
        store.delete_module_page_reference(&pages[0].reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed: vec![removed] });
        assert!(history.undo(&mut store).unwrap());
        assert!(history.can_redo());

        let removed_b = snapshot_of(&pages[1]);
        store.delete_module_page_reference(&pages[1].reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed: vec![removed_b] });
        assert!(!history.can_redo());
        assert_eq!(history.redo(&mut store), Ok(false));
    }

    #[test]
    fn history_is_global_across_modules_and_versions() {
        let (mut store, _root) = test_store();
        let (v1, _v2, pages) = fixture(&mut store);
        // A second module acts as "another workspace": its operation
        // is recorded after the first module's, and both undo in
        // reverse order without any workspace switch clearing the
        // stacks (§9.5).
        let module2 = store.create_module_record("Other", "").unwrap();
        let w1 = store.create_module_version(&module2.id, VersionKind::Draft, None).unwrap();
        let x = store.append_module_page(&w1.id, "zh", "hash-x", "X", "").unwrap();
        let mut history = PageRefHistory::new();

        let removed_a = snapshot_of(&pages[0]);
        store.delete_module_page_reference(&pages[0].reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed: vec![removed_a] });
        let removed_x = snapshot_of(&x);
        store.delete_module_page_reference(&x.reference_id).unwrap();
        history.record(RefOpRecord::Delete { removed: vec![removed_x] });
        assert_eq!(history.undo_len(), 2);

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &w1.id), vec![x.reference_id.clone()]);
        assert_eq!(ref_ids(&store, &v1).len(), 2);
        assert!(history.undo(&mut store).unwrap());
        assert_eq!(ref_ids(&store, &v1).len(), 3);
    }

    #[test]
    fn undoing_a_copy_never_deletes_the_shared_page_entity() {
        let (mut store, _root) = test_store();
        let (v1, v2, pages) = fixture(&mut store);
        let mut history = PageRefHistory::new();
        // Entity A is referenced from v1 and v2; a duplicate
        // reference to it inside v1 is then copied in (§2.5) and the
        // copy undone. Only the created reference goes away.
        let a_in_v2 = store.reference_module_page(&v2, "zh", &pages[0].id).unwrap();
        let dup = store.reference_module_page(&v1, "zh", &pages[0].id).unwrap();
        history.record(RefOpRecord::Copy { created: vec![snapshot_of(&dup)] });
        assert_eq!(store.list_module_pages(&v1, "zh").unwrap()[0].reference_count, 3);

        assert!(history.undo(&mut store).unwrap());
        let v1_pages = store.list_module_pages(&v1, "zh").unwrap();
        assert_eq!(v1_pages.len(), 3);
        assert_eq!(v1_pages[0].id, pages[0].id);
        assert_eq!(v1_pages[0].reference_count, 2);
        assert_eq!(ref_ids(&store, &v2), vec![a_in_v2.reference_id.clone()]);
    }

    // --------------------------------------------------------
    // Index-entry records (line G9)
    // --------------------------------------------------------

    /// One module with two formal versions (each carrying a zh
    /// page, so entries may name the language) and one empty
    /// index on branch "main".
    fn entry_fixture(store: &mut Store) -> (String, String, String) {
        let module = store.create_module_record("EM", "").unwrap();
        let d1 = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page(&d1.id, "zh", "hash-e1", "E1", "").unwrap();
        let v1 = store
            .formalize_module_version(&d1.id, qimu_core::semver::Increment::Patch)
            .unwrap();
        let d2 = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page(&d2.id, "zh", "hash-e2", "E2", "").unwrap();
        let v2 = store
            .formalize_module_version(&d2.id, qimu_core::semver::Increment::Patch)
            .unwrap();
        let index_id = store.create_module_index("EI").unwrap();
        (index_id, v1.id, v2.id)
    }

    fn latest_entry(version_id: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.to_string(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: "{}".to_string(),
        }
    }

    fn fixed_entry(version_id: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.to_string(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"locked\"}".to_string(),
            entry_json: "{}".to_string(),
        }
    }

    fn head_entries(store: &Store, index_id: &str) -> Vec<ModuleIndexEntry> {
        match store.get_module_index_branch_head(index_id, "main").unwrap() {
            Some(head) => store.read_module_index_entries(&head).unwrap(),
            None => Vec::new(),
        }
    }

    fn commit_entries(store: &mut Store, index_id: &str, entries: &[ModuleIndexEntry]) {
        store
            .commit_module_index_entries(index_id, "main", "test", "op", entries)
            .unwrap();
    }

    fn entry_change(
        index_id: &str,
        before: Vec<ModuleIndexEntry>,
        after: Vec<ModuleIndexEntry>,
    ) -> RefOpRecord {
        RefOpRecord::Entries {
            sets: vec![IndexEntrySetChange {
                index_id: index_id.to_string(),
                branch: "main".to_string(),
                before,
                after,
            }],
        }
    }

    #[test]
    fn entry_insert_undo_redo_round_trip_keeps_the_entry_id() {
        let (mut store, _root) = test_store();
        let (index_id, v1, v2) = entry_fixture(&mut store);
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_id, &[latest_entry(&v1)]);
        let before = head_entries(&store, &index_id);

        // The forward insert: a fixed entry for v2 arrives.
        commit_entries(&mut store, &index_id, &[latest_entry(&v1), fixed_entry(&v2)]);
        let after = head_entries(&store, &index_id);
        let inserted_id = entry_id_of(&after[1]);
        assert!(!inserted_id.is_empty());
        history.record(entry_change(&index_id, before.clone(), after.clone()));

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_id), before);
        // Redo restores the inserted entry with its OWN id --
        // the restoring commit honours the recorded ID even
        // though the entry had left the head.
        assert!(history.redo(&mut store).unwrap());
        let redone = head_entries(&store, &index_id);
        assert_eq!(redone, after);
        assert_eq!(entry_id_of(&redone[1]), inserted_id);
    }

    #[test]
    fn entry_delete_undo_restores_the_deleted_entry_with_its_own_id() {
        let (mut store, _root) = test_store();
        let (index_id, v1, v2) = entry_fixture(&mut store);
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_id, &[fixed_entry(&v1), fixed_entry(&v2)]);
        let before = head_entries(&store, &index_id);
        let deleted_id = entry_id_of(&before[0]);

        commit_entries(&mut store, &index_id, &[fixed_entry(&v2)]);
        let after = head_entries(&store, &index_id);
        history.record(entry_change(&index_id, before.clone(), after));

        assert!(history.undo(&mut store).unwrap());
        let restored = head_entries(&store, &index_id);
        assert_eq!(restored, before);
        assert_eq!(entry_id_of(&restored[0]), deleted_id);
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_id).len(), 1);
    }

    #[test]
    fn multi_entry_insert_is_one_history_entry_and_undoes_as_a_batch() {
        let (mut store, _root) = test_store();
        let (index_id, v1, v2) = entry_fixture(&mut store);
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_id, &[latest_entry(&v1)]);
        let before = head_entries(&store, &index_id);

        // One operation inserts two entries (latest + fixed:v1
        // + fixed:v2 of one module coexist, ruling 2026-12-06
        // 02:19).
        commit_entries(
            &mut store,
            &index_id,
            &[latest_entry(&v1), fixed_entry(&v1), fixed_entry(&v2)],
        );
        let after = head_entries(&store, &index_id);
        assert_eq!(after.len(), 3);
        history.record(entry_change(&index_id, before.clone(), after.clone()));
        assert_eq!(history.undo_len(), 1);

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_id), before);
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_id), after);
    }

    #[test]
    fn cross_index_move_undo_restores_both_heads() {
        let (mut store, _root) = test_store();
        let (index_a, v1, v2) = entry_fixture(&mut store);
        let index_b = store.create_module_index("EB").unwrap();
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_a, &[fixed_entry(&v1), fixed_entry(&v2)]);
        let before_a = head_entries(&store, &index_a);
        let before_b = head_entries(&store, &index_b);
        let moved_original_id = entry_id_of(&before_a[1]);

        // The forward move, in the face's own order: the target
        // commit lands first (the moved row rides verbatim; the
        // core mints it a fresh ID in B), then the source head
        // is rewritten without it.
        commit_entries(&mut store, &index_b, &[before_a[1].clone()]);
        commit_entries(&mut store, &index_a, &[fixed_entry(&v1)]);
        let after_a = head_entries(&store, &index_a);
        let after_b = head_entries(&store, &index_b);
        let moved_fresh_id = entry_id_of(&after_b[0]);
        assert_ne!(moved_fresh_id, moved_original_id);

        history.record(RefOpRecord::Entries {
            sets: vec![
                IndexEntrySetChange {
                    index_id: index_b.clone(),
                    branch: "main".to_string(),
                    before: before_b,
                    after: after_b.clone(),
                },
                IndexEntrySetChange {
                    index_id: index_a.clone(),
                    branch: "main".to_string(),
                    before: before_a.clone(),
                    after: after_a,
                },
            ],
        });
        assert_eq!(history.undo_len(), 1);

        // One undo restores BOTH heads: the entry is back in A
        // with its original ID, and B is empty again.
        assert!(history.undo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_a), before_a);
        assert_eq!(entry_id_of(&head_entries(&store, &index_a)[1]), moved_original_id);
        assert!(head_entries(&store, &index_b).is_empty());
        // Redo re-applies both: B's entry keeps the fresh ID
        // the forward move minted for it.
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(head_entries(&store, &index_b), after_b);
        assert_eq!(entry_id_of(&head_entries(&store, &index_b)[0]), moved_fresh_id);
        assert_eq!(head_entries(&store, &index_a).len(), 1);
    }

    #[test]
    fn entry_slot_change_undo_restores_the_prior_policy() {
        let (mut store, _root) = test_store();
        let (index_id, v1, _v2) = entry_fixture(&mut store);
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_id, &[latest_entry(&v1)]);
        let before = head_entries(&store, &index_id);
        let entry_id = entry_id_of(&before[0]);

        // The slot change: the same entry locks onto v1 (the
        // payload -- and with it the entry ID -- rides along,
        // only the policy flips).
        let mut locked = before[0].clone();
        locked.policy_json = "{\"mode\":\"locked\"}".to_string();
        commit_entries(&mut store, &index_id, &[locked]);
        let after = head_entries(&store, &index_id);
        assert_eq!(entry_id_of(&after[0]), entry_id);
        history.record(entry_change(&index_id, before.clone(), after));

        assert!(history.undo(&mut store).unwrap());
        let restored = head_entries(&store, &index_id);
        assert_eq!(restored, before);
        assert_eq!(restored[0].policy_json, "{\"mode\":\"latest\"}");
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(
            head_entries(&store, &index_id)[0].policy_json,
            "{\"mode\":\"locked\"}"
        );
    }

    #[test]
    fn entry_undo_fails_whole_when_the_freed_slot_was_taken_meanwhile() {
        let (mut store, _root) = test_store();
        let (index_id, v1, _v2) = entry_fixture(&mut store);
        let mut history = PageRefHistory::new();
        commit_entries(&mut store, &index_id, &[fixed_entry(&v1)]);
        let before = head_entries(&store, &index_id);

        // The recorded operation deletes the only entry...
        commit_entries(&mut store, &index_id, &[]);
        let after = head_entries(&store, &index_id);
        history.record(entry_change(&index_id, before, after));
        // ...and meanwhile a commit outside this history takes
        // the freed fixed:v1 slot with a fresh entry.
        commit_entries(&mut store, &index_id, &[fixed_entry(&v1)]);
        let meanwhile = head_entries(&store, &index_id);
        let meanwhile_id = entry_id_of(&meanwhile[0]);

        // The undo must fail whole: the head no longer equals
        // the set the operation left behind, so nothing is
        // overwritten and the record stays on the stack.
        assert!(history.undo(&mut store).is_err());
        assert!(history.can_undo());
        let now = head_entries(&store, &index_id);
        assert_eq!(now, meanwhile);
        assert_eq!(entry_id_of(&now[0]), meanwhile_id);
    }

    // --------------------------------------------------------
    // Non-page-reference records (line YS)
    // --------------------------------------------------------

    #[test]
    fn folder_created_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let folder = store.create_folder("新夹", None, "content", None).unwrap();
        history.record(RefOpRecord::FolderCreated { folder: folder.clone() });

        assert!(history.undo(&mut store).unwrap());
        assert!(store.snapshot_folder_row(&folder.id).unwrap().is_none());
        assert!(history.redo(&mut store).unwrap());
        let back = store.snapshot_folder_row(&folder.id).unwrap().unwrap();
        assert_eq!(back, folder);
    }

    #[test]
    fn folder_created_undo_refuses_a_folder_that_gained_contents() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let folder = store.create_folder("新夹", None, "content", None).unwrap();
        history.record(RefOpRecord::FolderCreated { folder: folder.clone() });
        // Content arrives after the creation: un-creating now
        // would have to re-home it, so the undo refuses and
        // the record stays.
        store
            .create_folder("子夹", Some(&folder.id), "content", None)
            .unwrap();
        assert!(history.undo(&mut store).is_err());
        assert!(history.can_undo());
        assert!(store.snapshot_folder_row(&folder.id).unwrap().is_some());
    }

    #[test]
    fn folder_renamed_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let folder = store.create_folder("旧名", None, "content", None).unwrap();
        store.rename_folder(&folder.id, "新名", None).unwrap();
        history.record(RefOpRecord::FolderRenamed {
            id: folder.id.clone(),
            old_name: "旧名".to_string(),
            new_name: "新名".to_string(),
            lang: None,
        });

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(
            store.snapshot_folder_row(&folder.id).unwrap().unwrap().name,
            "旧名"
        );
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(
            store.snapshot_folder_row(&folder.id).unwrap().unwrap().name,
            "新名"
        );
    }

    #[test]
    fn folder_moved_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let a = store.create_folder("A", None, "content", None).unwrap();
        let _b = store.create_folder("B", None, "content", None).unwrap();
        let c = store.create_folder("C", None, "content", None).unwrap();
        let before = store.snapshot_folder_positions("content").unwrap();
        store.move_folder(&c.id, Some(&a.id), None).unwrap();
        let after = store.snapshot_folder_positions("content").unwrap();
        history.record(RefOpRecord::FolderMoved {
            positions: before.clone(),
            post: after.clone(),
        });

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(store.snapshot_folder_positions("content").unwrap(), before);
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(store.snapshot_folder_positions("content").unwrap(), after);
    }

    #[test]
    fn folder_deleted_lift_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let parent = store.create_folder("P", None, "content", None).unwrap();
        let mid = store
            .create_folder("M", Some(&parent.id), "content", None)
            .unwrap();
        let child = store
            .create_folder("K", Some(&mid.id), "content", None)
            .unwrap();
        let snap = store
            .snapshot_folder_delete(&mid.id, FolderDeleteMode::Lift)
            .unwrap();
        store
            .delete_folder(&mid.id, FolderDeleteMode::Lift, "tester")
            .unwrap();
        history.record(RefOpRecord::FolderDeleted {
            snap,
            deleted_by: "tester".to_string(),
        });

        assert!(history.undo(&mut store).unwrap());
        let child_back = store.snapshot_folder_row(&child.id).unwrap().unwrap();
        assert_eq!(child_back.parent_id.as_deref(), Some(mid.id.as_str()));
        // Redo re-runs the delete (its counter-record carries
        // the fresh snapshot), and that redo undoes too.
        assert!(history.redo(&mut store).unwrap());
        assert!(store.snapshot_folder_row(&mid.id).unwrap().is_none());
        assert!(history.undo(&mut store).unwrap());
        assert!(store.snapshot_folder_row(&mid.id).unwrap().is_some());
    }

    #[test]
    fn trash_batch_undo_redo_undo_uses_the_fresh_rows() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let item = store
            .insert_showroom_canonical("U", "", "fixture-index", "fixture-commit", "tester", "live", None, "org_public")
            .unwrap();
        let row = store
            .trash_add("showroom", &item.id, "U", "演示厅", "tester")
            .unwrap();
        history.record(RefOpRecord::TrashBatch { rows: vec![row] });

        assert!(history.undo(&mut store).unwrap());
        assert!(store.trash_list().unwrap().is_empty());
        assert!(history.redo(&mut store).unwrap());
        let fresh = store.trash_list().unwrap();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].object_id, item.id);
        // The second undo names the redo's fresh row (the
        // counter-record), not the original one.
        assert!(history.undo(&mut store).unwrap());
        assert!(store.trash_list().unwrap().is_empty());
    }

    #[test]
    fn page_merged_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let module_a = store.create_module_record("MA", "").unwrap();
        let va = store
            .create_module_version(&module_a.id, VersionKind::Draft, None)
            .unwrap();
        let winner = store
            .append_module_page(&va.id, "zh", "hash-w", "W", "")
            .unwrap();
        let module_b = store.create_module_record("MB", "").unwrap();
        let vb = store
            .create_module_version(&module_b.id, VersionKind::Draft, None)
            .unwrap();
        let loser = store
            .append_module_page(&vb.id, "zh", "hash-l", "L", "")
            .unwrap();

        let outcome = store
            .merge_module_pages(&winner.id, &loser.id, "tester")
            .unwrap();
        let moved = outcome.record.reference_ids.len();
        assert_eq!(moved, 1);
        assert_eq!(ref_ids(&store, &vb.id), vec![loser.reference_id.clone()]);
        assert_eq!(
            store.list_module_pages(&vb.id, "zh").unwrap()[0].id,
            winner.id
        );
        history.record(RefOpRecord::PageMerged {
            merge_id: outcome.record.id.clone(),
            winner_id: winner.id.clone(),
            loser_id: loser.id.clone(),
            author: "tester".to_string(),
            moved_refs: moved,
        });

        assert!(history.undo(&mut store).unwrap());
        assert_eq!(
            store.list_module_pages(&vb.id, "zh").unwrap()[0].id,
            loser.id
        );
        // Redo re-merges under a NEW merge record; undoing the
        // redo works through the counter-record's merge id.
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(
            store.list_module_pages(&vb.id, "zh").unwrap()[0].id,
            winner.id
        );
        assert!(history.undo(&mut store).unwrap());
        assert_eq!(
            store.list_module_pages(&vb.id, "zh").unwrap()[0].id,
            loser.id
        );
    }

    #[test]
    fn versions_trashed_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let module = store.create_module_record("M", "").unwrap();
        let d1 = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store.append_module_page(&d1.id, "zh", "hash-1", "P1", "").unwrap();
        let v1 = store
            .formalize_module_version(&d1.id, qimu_core::semver::Increment::Patch)
            .unwrap();
        let d2 = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store.append_module_page(&d2.id, "zh", "hash-2", "P2", "").unwrap();
        let v2 = store
            .formalize_module_version(&d2.id, qimu_core::semver::Increment::Patch)
            .unwrap();

        store.delete_module_versions(&[v1.id.clone()]).unwrap();
        assert_eq!(store.list_trashed_module_versions(&module.id).unwrap().len(), 1);
        history.record(RefOpRecord::VersionsTrashed {
            version_ids: vec![v1.id.clone()],
        });

        assert!(history.undo(&mut store).unwrap());
        assert!(store.list_trashed_module_versions(&module.id).unwrap().is_empty());
        assert!(history.redo(&mut store).unwrap());
        let trashed = store.list_trashed_module_versions(&module.id).unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].id, v1.id);
        let _ = v2;
    }

    #[test]
    fn module_trashed_undo_redo_round_trip() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let module = store.create_module_record("M", "").unwrap();
        let d1 = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store.append_module_page(&d1.id, "zh", "hash-1", "P1", "").unwrap();
        store
            .formalize_module_version(&d1.id, qimu_core::semver::Increment::Patch)
            .unwrap();

        store.delete_module_record(&module.id).unwrap();
        assert_eq!(store.list_trashed_module_records().unwrap().len(), 1);
        history.record(RefOpRecord::ModuleTrashed {
            module_ids: vec![module.id.clone()],
        });

        assert!(history.undo(&mut store).unwrap());
        assert!(store.list_trashed_module_records().unwrap().is_empty());
        assert!(store.get_module_record(&module.id).unwrap().is_some());
        assert!(history.redo(&mut store).unwrap());
        assert_eq!(store.list_trashed_module_records().unwrap().len(), 1);
    }

    #[test]
    fn external_records_move_only_through_commit_external() {
        let (mut store, _root) = test_store();
        let mut history = PageRefHistory::new();
        let record = RefOpRecord::ShowroomSeats {
            all_wall: true,
            before: vec!["a".to_string(), "b".to_string()],
            after: vec!["b".to_string(), "a".to_string()],
        };
        assert!(record.is_external());
        history.record(record);
        // The store replay refuses an external record and the
        // stacks stay put.
        assert!(history.undo(&mut store).is_err());
        assert!(history.can_undo());
        assert!(!history.can_redo());
        // The App-side commit moves it after applying its own
        // effect.
        assert_eq!(
            history.commit_external(true),
            Some("调整演示顺序".to_string())
        );
        assert!(!history.can_undo());
        assert!(history.can_redo());
        assert_eq!(
            history.commit_external(false),
            Some("调整演示顺序".to_string())
        );
        assert!(history.can_undo());
    }
}
