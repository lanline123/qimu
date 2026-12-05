//! History Manager for canonical page-reference operations
//! (page-reference spec §9, §11.3, §12.5).
//! 
//! Name note: this is the page-reference Undo/Redo history.
//! The version-history UI walls live in `unit_version_history`
//! (#101) and `index_version_history` (#20) — a different
//! meaning behind a similar filename; do not merge the two
//! concepts.
//!
//! Application-level undo/redo covering exactly the four
//! page-reference operation kinds — copy, cut-move, delete and
//! reorder (spec §9.1). Page content edits never enter this history.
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

use qimu_core::module_model::{Page, PageReferenceSnapshot};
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
}

impl RefOpRecord {
    /// Short human-readable summary for undo/redo affordances.
    pub fn summary(&self) -> String {
        match self {
            RefOpRecord::Copy { created } => format!("复制 {} 页", created.len()),
            RefOpRecord::Move { removed, .. } => format!("移动 {} 页", removed.len()),
            RefOpRecord::Delete { removed } => format!("删除 {} 页", removed.len()),
            RefOpRecord::Reorder { .. } => "调整页面顺序".to_string(),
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
}
