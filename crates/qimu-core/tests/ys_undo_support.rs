//! Line YS regression coverage: the core undo-support
//! primitives for the non-page-reference operation classes
//! (folder create / move / delete, trash overlay batches).
//! Each test runs a forward operation, applies the recorded
//! inverse, and re-applies — the do → undo → redo round trip
//! the client's application history replays.

mod common;

use common::temp_root;

use qimu_core::store::{FolderDeleteMode, Store};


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
fn trash_batch_undo_redo_round_trip() {
    let root = temp_root("batch");
    let store = Store::open(&root).unwrap();
    let u1 = store
        .insert_showroom_canonical("U1", "", "fixture-index", "fixture-commit", "tester", "live", None, "org_public")
        .unwrap();
    let u2 = store
        .insert_showroom_canonical("U2", "", "fixture-index", "fixture-commit", "tester", "live", None, "org_public")
        .unwrap();
    let r1 = store.trash_add("showroom", &u1.id, "U1", "演示厅", "tester").unwrap();
    let r2 = store.trash_add("showroom", &u2.id, "U2", "演示厅", "tester").unwrap();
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
    let _r = store.trash_add("showroom", &u1.id, "U1", "演示厅", "tester").unwrap();
    assert!(store.undo_trash_restore(&rows).is_err());
}

/// Retire batch 5: canonical contents ride the folder
/// delete. Lift re-homes a module and a module index to the
/// parent (and the undo takes them back); Trash bins
/// the module and the index independently into their own
/// bins (65ee4981), the undo restores and re-files both,
/// redo bins both again, and with the index moved out
/// Trash bins only the module.
#[test]
fn folder_delete_canonical_contents_lift_trash_and_undo() {
    let root = temp_root("canon");
    let mut store = Store::open(&root).unwrap();
    let parent = store.create_folder("P", None, "content", None).unwrap();
    let mid = store
        .create_folder("M", Some(&parent.id), "content", None)
        .unwrap();
    let module = store.create_module_record("模块", "").unwrap();
    store.update_module_folder(&module.id, &mid.id).unwrap();
    let index = store
        .create_module_index_in_group("索引", "g1", &mid.id)
        .unwrap();
    assert!(store.folder_has_contents(&mid.id).unwrap());

    // Lift: both canonical rows move to the parent.
    let snap = store
        .snapshot_folder_delete(&mid.id, FolderDeleteMode::Lift)
        .unwrap();
    assert_eq!(snap.lifted_modules, vec![module.id.clone()]);
    assert_eq!(snap.lifted_module_indexes, vec![index.id.clone()]);
    store
        .delete_folder(&mid.id, FolderDeleteMode::Lift, "tester")
        .unwrap();
    assert_eq!(
        store.get_module_record(&module.id).unwrap().unwrap().folder_id,
        parent.id
    );
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        parent.id
    );
    // Undo takes them back into the restored folder.
    store.restore_folder_delete(&snap).unwrap();
    assert_eq!(
        store.get_module_record(&module.id).unwrap().unwrap().folder_id,
        mid.id
    );
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        mid.id
    );

    // Trash with the index still inside bins module and
    // index independently; the snapshot records both.
    let snap = store
        .snapshot_folder_delete(&mid.id, FolderDeleteMode::Trash)
        .unwrap();
    assert!(snap
        .contents
        .iter()
        .any(|c| c.kind == "module" && c.object_id == module.id && !c.had_trash_row));
    assert!(snap
        .contents
        .iter()
        .any(|c| c.kind == "module_index" && c.object_id == index.id && !c.had_trash_row));
    store
        .delete_folder(&mid.id, FolderDeleteMode::Trash, "tester")
        .unwrap();
    assert!(!folder_names(&store).contains(&"M".to_string()));
    assert!(store
        .list_module_records()
        .unwrap()
        .iter()
        .all(|m| m.id != module.id));
    assert!(store.get_module_index(&index.id).unwrap().is_none());
    assert!(store
        .list_trashed_module_indexes()
        .unwrap()
        .iter()
        .any(|t| t.id == index.id));
    // Undo restores the folder and both contents, re-filed.
    store.restore_folder_delete(&snap).unwrap();
    assert!(folder_names(&store).contains(&"M".to_string()));
    assert_eq!(
        store.get_module_record(&module.id).unwrap().unwrap().folder_id,
        mid.id
    );
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        mid.id
    );
    assert!(store.list_trashed_module_indexes().unwrap().is_empty());
    // Redo bins both again; undo of the redo restores both.
    let snap = store.redo_folder_delete(&snap, "tester").unwrap();
    assert!(!folder_names(&store).contains(&"M".to_string()));
    assert!(store.get_module_index(&index.id).unwrap().is_none());
    assert!(store
        .list_module_records()
        .unwrap()
        .iter()
        .all(|m| m.id != module.id));
    store.restore_folder_delete(&snap).unwrap();
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        mid.id
    );

    // Move the index out to the parent, and Trash now
    // bins only the module; the
    // undo restores the folder and re-files the module,
    // while the index stays where it was moved.
    store
        .update_module_index(&index.id, "索引", &parent.id, "")
        .unwrap();
    let snap = store
        .snapshot_folder_delete(&mid.id, FolderDeleteMode::Trash)
        .unwrap();
    store
        .delete_folder(&mid.id, FolderDeleteMode::Trash, "tester")
        .unwrap();
    assert!(!folder_names(&store).contains(&"M".to_string()));
    assert!(store
        .list_module_records()
        .unwrap()
        .iter()
        .all(|m| m.id != module.id));
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        parent.id
    );
    store.restore_folder_delete(&snap).unwrap();
    assert_eq!(
        store.get_module_record(&module.id).unwrap().unwrap().folder_id,
        mid.id
    );
    assert_eq!(
        store.get_module_index(&index.id).unwrap().unwrap().folder_id,
        parent.id
    );

    // Without an index in the subtree the trash undo
    // restores the binned module and re-files it.
    let root2 = temp_root("canon2");
    let store = Store::open(&root2).unwrap();
    let top = store.create_folder("T", None, "content", None).unwrap();
    let module = store.create_module_record("模块二", "").unwrap();
    store.update_module_folder(&module.id, &top.id).unwrap();
    let snap = store
        .snapshot_folder_delete(&top.id, FolderDeleteMode::Trash)
        .unwrap();
    store
        .delete_folder(&top.id, FolderDeleteMode::Trash, "tester")
        .unwrap();
    assert!(store
        .list_module_records()
        .unwrap()
        .iter()
        .all(|m| m.id != module.id));
    store.restore_folder_delete(&snap).unwrap();
    let back = store.get_module_record(&module.id).unwrap().unwrap();
    assert_eq!(back.folder_id, top.id);
    assert!(store
        .list_module_records()
        .unwrap()
        .iter()
        .any(|m| m.id == module.id));
}
