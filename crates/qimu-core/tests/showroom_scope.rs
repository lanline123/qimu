//! Publication scope (§7.8) and folder filing for showroom items: the
//! publish dialog's two choices have to actually decide who sees the
//! item and where it lives — a scope that silently reaches nobody, or
//! a folder id that names an index folder, would make the dialog a lie.

use qimu_core::store::{Store, SCOPE_ORG_PUBLIC};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-scope-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

/// One small org: company root → R&D → frontend, plus marketing.
struct Org {
    store: Store,
    root: String,
    rd: String,
    fe: String,
    mkt: String,
    alice: String,
    bob: String,
    carol: String,
    index_id: String,
}

fn org(tag: &str) -> (std::path::PathBuf, Org) {
    let (root, mut store) = temp_store(tag);
    let company = store.create_department("公司", None).unwrap();
    let rd = store.create_department("研发部", Some(&company.id)).unwrap();
    let fe = store.create_department("前端组", Some(&rd.id)).unwrap();
    let mkt = store.create_department("市场部", Some(&company.id)).unwrap();
    let alice = store
        .create_user("alice", "Alice", "test-password", Some(&fe.id), "member")
        .unwrap();
    let bob = store
        .create_user("bob", "Bob", "test-password", Some(&rd.id), "member")
        .unwrap();
    let carol = store
        .create_user("carol", "Carol", "test-password", Some(&mkt.id), "member")
        .unwrap();
    // The standing publish shape anchors on a real
    // canonical index. Its group is visible to Alice
    // alone, so the submitter keeps source access while
    // Bob / Carol can only be reached by the item's
    // scope — a fake anchor id would read as "source
    // gone" and refuse even the submitter.
    let group = store.create_group("源组").unwrap();
    store
        .add_grant(&group.id, "user", &alice.id, "view")
        .unwrap();
    let index = store
        .create_module_index_in_group("演示索引", &group.id, "")
        .unwrap();
    (
        root,
        Org {
            store,
            root: company.id,
            rd: rd.id,
            fe: fe.id,
            mkt: mkt.id,
            alice: alice.id,
            bob: bob.id,
            carol: carol.id,
            index_id: index.id,
        },
    )
}

fn item(org: &Org, scope: &str) -> qimu_core::store::ShowroomRec {
    org.store
        .insert_showroom_canonical(
            "季度汇报",
            "",
            &org.index_id,
            "fixture-commit",
            &org.alice,
            "live",
            None,
            scope,
        )
        .unwrap()
}

fn sees(org: &Org, scope: &str, user_id: &str) -> bool {
    let it = item(org, scope);
    let user = org.store.user_by_id(user_id).unwrap();
    org.store.showroom_item_access(&user, &it).unwrap()
}

#[test]
fn department_tiers_reach_their_own_slice_only() {
    let (root, o) = org("dept");
    // Alice sits in 前端组, so `dept` is the frontend group alone:
    // her peer Bob in the parent R&D department is outside it.
    assert!(sees(&o, "dept", &o.alice));
    assert!(!sees(&o, "dept", &o.bob));
    assert!(!sees(&o, "dept", &o.carol));

    // 本部门及子部门 covers R&D? No — anchored on the SUBMITTER's
    // department (前端组), so Bob in the parent is still outside and
    // marketing certainly is.
    assert!(sees(&o, "dept_sub", &o.alice));
    assert!(!sees(&o, "dept_sub", &o.bob));
    assert!(!sees(&o, "dept_sub", &o.carol));

    // 上级组织 = one step up Alice's chain (研发部) and its subtree,
    // which is exactly where Bob sits — marketing stays out.
    assert!(sees(&o, "parent_org", &o.alice));
    assert!(sees(&o, "parent_org", &o.bob));
    assert!(!sees(&o, "parent_org", &o.carol));

    // 全公司 reaches everyone; private reaches nobody beyond the
    // submitter and the source-group / share path.
    assert!(sees(&o, SCOPE_ORG_PUBLIC, &o.carol));
    assert!(sees(&o, "private", &o.alice)); // the submitter always keeps it
    assert!(!sees(&o, "private", &o.bob));

    drop(o.store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn custom_group_tier_reaches_members_only() {
    let (root, o) = org("group");
    let gid = o.store.create_custom_group(&o.alice, "项目组").unwrap();
    o.store.add_custom_group_member(&gid, &o.bob).unwrap();
    let scope = format!("group:{gid}");

    // Alice owns the group, Bob was added, Carol is outside.
    assert!(sees(&o, &scope, &o.alice));
    assert!(sees(&o, &scope, &o.bob));
    assert!(!sees(&o, &scope, &o.carol));

    // The scope has to validate for a submitter who is actually in it,
    // and be refused for anyone else — otherwise a guessed id would
    // publish into a group the submitter cannot even see.
    assert_eq!(
        o.store.validate_showroom_scope(&scope, &o.alice).unwrap(),
        scope
    );
    assert!(o.store.validate_showroom_scope(&scope, &o.carol).is_err());
    assert!(o
        .store
        .validate_showroom_scope("group:nonexistent", &o.alice)
        .is_err());

    drop(o.store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unknown_scope_and_department_tiers_without_a_department_are_refused() {
    let (root, o) = org("validate");
    assert_eq!(
        o.store
            .validate_showroom_scope(SCOPE_ORG_PUBLIC, &o.alice)
            .unwrap(),
        SCOPE_ORG_PUBLIC
    );
    assert!(o.store.validate_showroom_scope("scoped:1:2", &o.alice).is_err());
    assert!(o.store.validate_showroom_scope("", &o.alice).is_err());

    // A user with no department has no range to scope to: silently
    // publishing to nobody is worse than asking them to pick again.
    let loner = o
        .store
        .create_user("loner", "Loner", "test-password", None, "member")
        .unwrap();
    assert!(o.store.validate_showroom_scope("dept", &loner.id).is_err());
    assert_eq!(
        o.store
            .validate_showroom_scope("private", &loner.id)
            .unwrap(),
        "private"
    );

    drop(o.store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn folders_must_come_from_the_showroom_tree() {
    let (root, o) = org("folders");
    let showroom = o.store.create_folder("季度汇报", None, "showroom", None).unwrap();
    let index_dir = o.store.create_folder("公司介绍", None, "index", None).unwrap();

    assert!(o.store.showroom_folder_ok(&showroom.id).unwrap());
    assert!(!o.store.showroom_folder_ok(&index_dir.id).unwrap());
    assert!(!o.store.showroom_folder_ok("fold_missing").unwrap());

    // The chosen folder is part of the item, and survives a read-back
    // (the row, not a client-side decoration).
    let it = o
        .store
        .insert_showroom_canonical(
            "季度汇报",
            "",
            &o.index_id,
            "fixture-commit",
            &o.alice,
            "live",
            Some(&showroom.id),
            SCOPE_ORG_PUBLIC,
        )
        .unwrap();
    let back = o.store.get_showroom(&it.id).unwrap().unwrap();
    assert_eq!(back.folder_id.as_deref(), Some(showroom.id.as_str()));

    drop(o.store);
    std::fs::remove_dir_all(root).unwrap();
}
