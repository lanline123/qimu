//! Line YS regression coverage: the core undo-support
//! primitives for the non-page-reference operation classes
//! (folder create / move / delete, trash overlay batches).
//! Each test runs a forward operation, applies the recorded
//! inverse, and re-applies — the do → undo → redo round trip
//! the client's application history replays.

use qimu_core::store::{FolderDeleteMode, Store};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "qimu-ys-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn folder_names(store: &Store) -> Vec<String> {
    store
        .list_folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect()
}

#[test]
fn folder_move_positions_round_trip() {
    let root = temp_root("move");
    let store = Store::open(&root).unwrap();
    let a = store.create_folder("A", None, "content", None).unwrap();
    let b = store.create_folder("B", None, "content", None).unwrap();
    let c = store.create_folder("C", None, "content", None).unwrap();

    let before = store.snapshot_folder_positions("content").unwrap();
    // Move C under A.
    store.move_folder(&c.id, Some(&a.id), None).unwrap();
    let after = store.snapshot_folder_positions("content").unwrap();
    assert_ne!(before, after);

    // Undo: restore the before image, guarded on the after one.
    store
        .restore_folder_positions_checked(&before, &after)
        .unwrap();
    assert_eq!(store.snapshot_folder_positions("content").unwrap(), before);
    // Redo: restore the after image, guarded on the before one.
    store
        .restore_folder_positions_checked(&after, &before)
        .unwrap();
    assert_eq!(store.snapshot_folder_positions("content").unwrap(), after);
    // A diverged guard image refuses and writes nothing.
    let mut diverged = after.clone();
    diverged[0].sort += 100;
    assert!(store
        .restore_folder_positions_checked(&before, &diverged)
        .is_err());
    assert_eq!(store.snapshot_folder_positions("content").unwrap(), after);
    let _ = b;
}

#[test]
fn folder_created_row_restore_round_trip() {
    let root = temp_root("create");
    let store = Store::open(&root).unwrap();
    let f = store.create_folder("新建夹", None, "content", None).unwrap();
    assert!(!store.folder_has_contents(&f.id).unwrap());

    // Undo of the creation: the (still empty) folder goes away
    // through the plain lift delete; redo re-inserts the row
    // verbatim, id included.
    store
        .delete_folder(&f.id, FolderDeleteMode::Lift, "tester")
        .unwrap();
    assert!(folder_names(&store).is_empty());
    store.restore_folder_row(&f).unwrap();
    let back = store.snapshot_folder_row(&f.id).unwrap().unwrap();
    assert_eq!(back, f);
    // A second insert of the same id refuses.
    assert!(store.restore_folder_row(&f).is_err());
}

#[test]
fn folder_delete_lift_restore_and_redo() {
    let root = temp_root("lift");
    let store = Store::open(&root).unwrap();
    let parent = store.create_folder("P", None, "content", None).unwrap();
    let mid = store
        .create_folder("M", Some(&parent.id), "content", None)
        .unwrap();
    let child = store
        .create_folder("K", Some(&mid.id), "content", None)
        .unwrap();
    let unit = store
        .create_unit("U", Some(&mid.id), "g1", "tester", "zh", "")
        .unwrap();

    let snap = store
        .snapshot_folder_delete(&mid.id, FolderDeleteMode::Lift)
        .unwrap();
    assert!(!snap.trash_mode);
    assert_eq!(snap.lifted_children, vec![child.id.clone()]);
    assert_eq!(snap.lifted_units, vec![unit.id.clone()]);

    store
        .delete_folder(&mid.id, FolderDeleteMode::Lift, "tester")
        .unwrap();
    // The child and the unit lifted to the parent.
    let child_now = store.snapshot_folder_row(&child.id).unwrap().unwrap();
    assert_eq!(child_now.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(
        store.get_unit(&unit.id).unwrap().folder_id.as_deref(),
        Some(parent.id.as_str())
    );

    // Undo: the folder returns and takes its contents back.
    store.restore_folder_delete(&snap).unwrap();
    let child_back = store.snapshot_folder_row(&child.id).unwrap().unwrap();
    assert_eq!(child_back.parent_id.as_deref(), Some(mid.id.as_str()));
    assert_eq!(
        store.get_unit(&unit.id).unwrap().folder_id.as_deref(),
        Some(mid.id.as_str())
    );

    // Redo: the delete re-runs and hands back a fresh snapshot
    // naming the same lift.
    let fresh = store.redo_folder_delete(&snap, "tester").unwrap();
    assert!(store.snapshot_folder_row(&mid.id).unwrap().is_none());
    assert_eq!(fresh.lifted_children, vec![child.id.clone()]);
    // And the redo itself undoes.
    store.restore_folder_delete(&fresh).unwrap();
    assert!(store.snapshot_folder_row(&mid.id).unwrap().is_some());
}

#[test]
fn folder_delete_trash_restore_and_redo() {
    let root = temp_root("trash");
    let store = Store::open(&root).unwrap();
    let top = store.create_folder("T", None, "content", None).unwrap();
    let sub = store
        .create_folder("S", Some(&top.id), "content", None)
        .unwrap();
    let unit = store
        .create_unit("U", Some(&sub.id), "g1", "tester", "zh", "")
        .unwrap();

    let snap = store
        .snapshot_folder_delete(&top.id, FolderDeleteMode::Trash)
        .unwrap();
    assert!(snap.trash_mode);
    assert_eq!(snap.subtree.len(), 1);
    assert_eq!(snap.contents.len(), 1);
    assert_eq!(snap.contents[0].object_id, unit.id);
    assert!(!snap.contents[0].had_trash_row);

    store
        .delete_folder(&top.id, FolderDeleteMode::Trash, "tester")
        .unwrap();
    assert!(store.list_folders().unwrap().is_empty());
    assert!(store.trash_find("unit", &unit.id).unwrap().is_some());

    // Undo: both folder rows return, the trash row the delete
    // created goes away, the unit keeps its (again live) home.
    store.restore_folder_delete(&snap).unwrap();
    assert_eq!(store.list_folders().unwrap().len(), 2);
    assert!(store.trash_find("unit", &unit.id).unwrap().is_none());
    assert_eq!(
        store.get_unit(&unit.id).unwrap().folder_id.as_deref(),
        Some(sub.id.as_str())
    );

    // Redo re-runs the trash delete; its fresh snapshot undoes
    // the same way.
    let fresh = store.redo_folder_delete(&snap, "tester").unwrap();
    assert!(store.list_folders().unwrap().is_empty());
    assert!(store.trash_find("unit", &unit.id).unwrap().is_some());
    store.restore_folder_delete(&fresh).unwrap();
    assert_eq!(store.list_folders().unwrap().len(), 2);
    assert!(store.trash_find("unit", &unit.id).unwrap().is_none());
}

#[test]
fn folder_delete_trash_keeps_preexisting_trash_rows() {
    let root = temp_root("keep");
    let store = Store::open(&root).unwrap();
    let top = store.create_folder("T", None, "content", None).unwrap();
    let unit = store
        .create_unit("U", Some(&top.id), "g1", "tester", "zh", "")
        .unwrap();
    // The unit was ALREADY in the bin before the folder delete.
    let own_row = store
        .trash_add("unit", &unit.id, "U", "内容页", "tester")
        .unwrap();

    let snap = store
        .snapshot_folder_delete(&top.id, FolderDeleteMode::Trash)
        .unwrap();
    assert!(snap.contents[0].had_trash_row);
    store
        .delete_folder(&top.id, FolderDeleteMode::Trash, "tester")
        .unwrap();
    // Undoing the folder delete must NOT lift the unit's own
    // earlier trash row.
    store.restore_folder_delete(&snap).unwrap();
    let row = store.trash_find("unit", &unit.id).unwrap().unwrap();
    assert_eq!(row.id, own_row.id);
}

#[test]
fn trash_batch_undo_redo_round_trip() {
    let root = temp_root("batch");
    let store = Store::open(&root).unwrap();
    let u1 = store
        .create_unit("U1", None, "g1", "tester", "zh", "")
        .unwrap();
    let u2 = store
        .create_unit("U2", None, "g1", "tester", "zh", "")
        .unwrap();
    let r1 = store.trash_add("unit", &u1.id, "U1", "页面", "tester").unwrap();
    let r2 = store.trash_add("unit", &u2.id, "U2", "页面", "tester").unwrap();
    let rows = vec![r1, r2];

    // Undo: both overlay rows drop.
    store.undo_trash_restore(&rows).unwrap();
    assert!(store.trash_list().unwrap().is_empty());

    // Redo: fresh rows (new ids) for the same objects, and the
    // fresh rows are what a later undo must name.
    let fresh = store.redo_trash_apply(&rows).unwrap();
    assert_eq!(fresh.len(), 2);
    assert_ne!(fresh[0].id, rows[0].id);
    assert_eq!(fresh[0].object_id, rows[0].object_id);
    store.undo_trash_restore(&fresh).unwrap();
    assert!(store.trash_list().unwrap().is_empty());

    // A re-trashed object refuses the undo of its earlier
    // delete (the later delete owns the state now).
    let _r = store.trash_add("unit", &u1.id, "U1", "页面", "tester").unwrap();
    assert!(store.undo_trash_restore(&rows).is_err());
}
