//! Relay-model folder scoping (audit G2): folder deletion on
//! the server face is narrowed to the caller's department
//! reach. Before this fix, `delete_folder` admitted any
//! dept_admin anywhere — a department head could delete
//! another department's folders, contradicting the subtree
//! reach of create_dept / rename_dept. The contract pinned
//! here: a dept_admin deletes only folders stamped with a
//! department inside their own subtree (their department
//! and its descendants); sibling and parent departments and
//! unstamped organisation-level folders refuse; a super
//! deletes anywhere; a member deletes nothing. The check
//! lives in core (`actor_can_delete_folder` +
//! `delete_folder_as`), and the server routes call both.

use qimu_core::store::{FolderDeleteMode, Store, UserRec};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-folderscope-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

struct Org {
    store: Store,
    company: String,
    rd: String,
    fe: String,
    mkt: String,
    super_id: String,
    lead_id: String,
    member_id: String,
}

/// company → {R&D → frontend, marketing}; a super at the
/// root, a dept_admin in R&D, a member in frontend. Folders:
/// one stamped per department plus one unstamped
/// (organisation-level) folder.
fn org(tag: &str) -> (std::path::PathBuf, Org) {
    let (root, store) = temp_store(tag);
    let company = store.create_department("公司", None).unwrap();
    let rd = store.create_department("研发部", Some(&company.id)).unwrap();
    let fe = store.create_department("前端组", Some(&rd.id)).unwrap();
    let mkt = store.create_department("市场部", Some(&company.id)).unwrap();
    let sup = store
        .create_user("root", "Root", "test-password", None, "super")
        .unwrap();
    let lead = store
        .create_user("lead", "Lead", "test-password", Some(&rd.id), "dept_admin")
        .unwrap();
    let mem = store
        .create_user("mem", "Mem", "test-password", Some(&fe.id), "member")
        .unwrap();
    (
        root,
        Org {
            store,
            company: company.id,
            rd: rd.id,
            fe: fe.id,
            mkt: mkt.id,
            super_id: sup.id,
            lead_id: lead.id,
            member_id: mem.id,
        },
    )
}

/// A folder stamped with `dept` (None = organisation-level).
fn folder(o: &Org, name: &str, dept: Option<&str>) -> String {
    let f = o.store.create_folder(name, None, "library", None).unwrap();
    if let Some(d) = dept {
        o.store.set_folder_dept(&f.id, Some(d)).unwrap();
    }
    f.id
}

fn exists(o: &Org, folder_id: &str) -> bool {
    o.store
        .list_folders()
        .unwrap()
        .iter()
        .any(|f| f.id == folder_id)
}

#[test]
fn dept_admin_deletes_inside_own_subtree() {
    let (_root, o) = org("inside");
    let lead: UserRec = o.store.user_by_id(&o.lead_id).unwrap();
    // Own department and a sub-department are both in reach.
    let f_rd = folder(&o, "研发部文件夹", Some(&o.rd));
    let f_fe = folder(&o, "前端组文件夹", Some(&o.fe));
    assert!(o.store.actor_can_delete_folder(&lead, &f_rd).unwrap());
    assert!(o.store.actor_can_delete_folder(&lead, &f_fe).unwrap());
    o.store
        .delete_folder_as(&lead, &f_rd, FolderDeleteMode::Lift)
        .unwrap();
    o.store
        .delete_folder_as(&lead, &f_fe, FolderDeleteMode::Trash)
        .unwrap();
    assert!(!exists(&o, &f_rd));
    assert!(!exists(&o, &f_fe));
}

#[test]
fn dept_admin_cannot_delete_outside_own_subtree() {
    let (_root, o) = org("outside");
    let lead: UserRec = o.store.user_by_id(&o.lead_id).unwrap();
    // Sibling department, parent department, and an
    // unstamped organisation-level folder all refuse, in
    // both delete modes, and survive the attempts.
    let f_mkt = folder(&o, "市场部文件夹", Some(&o.mkt));
    let f_company = folder(&o, "公司文件夹", Some(&o.company));
    let f_org = folder(&o, "组织级文件夹", None);
    for fid in [&f_mkt, &f_company, &f_org] {
        assert!(!o.store.actor_can_delete_folder(&lead, fid).unwrap());
        assert!(o
            .store
            .delete_folder_as(&lead, fid, FolderDeleteMode::Lift)
            .is_err());
        assert!(o
            .store
            .delete_folder_as(&lead, fid, FolderDeleteMode::Trash)
            .is_err());
        assert!(exists(&o, fid));
    }
}

#[test]
fn super_deletes_anywhere() {
    let (_root, o) = org("super");
    let sup: UserRec = o.store.user_by_id(&o.super_id).unwrap();
    let f_mkt = folder(&o, "市场部文件夹", Some(&o.mkt));
    let f_company = folder(&o, "公司文件夹", Some(&o.company));
    let f_org = folder(&o, "组织级文件夹", None);
    for fid in [&f_mkt, &f_company, &f_org] {
        assert!(o.store.actor_can_delete_folder(&sup, fid).unwrap());
        o.store
            .delete_folder_as(&sup, fid, FolderDeleteMode::Lift)
            .unwrap();
        assert!(!exists(&o, fid));
    }
}

#[test]
fn member_deletes_nothing() {
    let (_root, o) = org("member");
    let mem: UserRec = o.store.user_by_id(&o.member_id).unwrap();
    // Not even the folder of the member's own department:
    // deletion is an admin act, never an employee's.
    let f_fe = folder(&o, "前端组文件夹", Some(&o.fe));
    assert!(!o.store.actor_can_delete_folder(&mem, &f_fe).unwrap());
    assert!(o
        .store
        .delete_folder_as(&mem, &f_fe, FolderDeleteMode::Lift)
        .is_err());
    assert!(exists(&o, &f_fe));
}

#[test]
fn missing_folder_and_deptless_admin() {
    let (_root, o) = org("missing");
    let lead: UserRec = o.store.user_by_id(&o.lead_id).unwrap();
    let sup: UserRec = o.store.user_by_id(&o.super_id).unwrap();
    // A dept_admin gets a plain refusal for a folder that
    // does not exist (no existence leak); a super passes the
    // permit and hears the folder is missing.
    assert!(!o
        .store
        .actor_can_delete_folder(&lead, "fld_nope")
        .unwrap());
    assert!(o.store.actor_can_delete_folder(&sup, "fld_nope").unwrap());
    assert!(o
        .store
        .delete_folder_as(&sup, "fld_nope", FolderDeleteMode::Lift)
        .is_err());
    // A dept_admin with no department of their own reaches
    // nothing.
    let stray = o
        .store
        .create_user("stray", "Stray", "test-password", None, "dept_admin")
        .unwrap();
    let f_rd = folder(&o, "研发部文件夹", Some(&o.rd));
    assert!(!o.store.actor_can_delete_folder(&stray, &f_rd).unwrap());
}

#[test]
fn child_folder_inherits_parent_department() {
    let (_root, o) = org("inherit");
    let lead: UserRec = o.store.user_by_id(&o.lead_id).unwrap();
    let parent = folder(&o, "研发部根", Some(&o.rd));
    let child = o
        .store
        .create_folder("研发部子夹", Some(&parent), "library", None)
        .unwrap();
    // The child is born stamped with the parent's department
    // (the same inheritance the folder's scope follows), so
    // the department head can delete it without any stamping
    // step in between.
    assert_eq!(child.dept_id.as_deref(), Some(o.rd.as_str()));
    o.store
        .delete_folder_as(&lead, &child.id, FolderDeleteMode::Lift)
        .unwrap();
    assert!(!exists(&o, &child.id));
}
