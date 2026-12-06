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

use qimu_core::module_model::{
    IndexEntrySetRestore, ModuleIndexEntry, Page, PageReferenceSnapshot,
};
use qimu_core::store::Store;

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
        }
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

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Summary of the operation the next undo would revert.
    pub fn peek_undo(&self) -> Option<String> {
        self.undo_stack.last().map(RefOpRecord::summary)
    }

    /// Summary of the operation the next redo would re-apply.
    pub fn peek_redo(&self) -> Option<String> {
        self.redo_stack.last().map(RefOpRecord::summary)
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
        apply_inverse(store, &op)?;
        self.undo_stack.pop();
        self.redo_stack.push(op);
        Ok(true)
    }

    /// Redo the most recently undone operation. Same contract as
    /// [`PageRefHistory::undo`].
    pub fn redo(&mut self, store: &mut Store) -> Result<bool, String> {
        let Some(op) = self.redo_stack.last().cloned() else {
            return Ok(false);
        };
        apply_forward(store, &op)?;
        self.redo_stack.pop();
        self.undo_stack.push(op);
        Ok(true)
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

fn apply_inverse(store: &mut Store, op: &RefOpRecord) -> Result<(), String> {
    match op {
        RefOpRecord::Copy { created } => delete_refs(store, created),
        RefOpRecord::Move { removed, created } => {
            delete_refs(store, created)?;
            store.restore_module_page_references(removed)
        }
        RefOpRecord::Delete { removed } => store.restore_module_page_references(removed),
        RefOpRecord::Reorder { version_id, language, before, .. } => {
            store.reorder_module_pages(version_id, language, before)
        }
        RefOpRecord::Entries { sets } => apply_entry_sets(store, op, sets, true),
    }
}

fn apply_forward(store: &mut Store, op: &RefOpRecord) -> Result<(), String> {
    match op {
        RefOpRecord::Copy { created } => store.restore_module_page_references(created),
        RefOpRecord::Move { removed, created } => {
            delete_refs(store, removed)?;
            store.restore_module_page_references(created)
        }
        RefOpRecord::Delete { removed } => delete_refs(store, removed),
        RefOpRecord::Reorder { version_id, language, after, .. } => {
            store.reorder_module_pages(version_id, language, after)
        }
        RefOpRecord::Entries { sets } => apply_entry_sets(store, op, sets, false),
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
            .formalize_module_version(&d1.id, qimu_core::module_model::Increment::Patch)
            .unwrap();
        let d2 = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page(&d2.id, "zh", "hash-e2", "E2", "").unwrap();
        let v2 = store
            .formalize_module_version(&d2.id, qimu_core::module_model::Increment::Patch)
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
}
