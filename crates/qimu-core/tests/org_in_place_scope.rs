//! Line ZG (user ruling 2026-12-07): the scope contract
//! of the restored admin in-place road for landed
//! showroom rows — `Store::can_manage_showroom_in_place`.
//! A super manages any row; a dept_admin manages only
//! rows whose submitter sits inside their department
//! subtree (their own submissions included); a member
//! manages none; a missing row is nobody's.

use qimu_core::store::Store;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-zg-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

struct Org {
    store: Store,
    super_id: String,
    lead_id: String,
    member_id: String,
    mkt_lead_id: String,
    mkt_member_id: String,
}

/// company → {R&D → frontend, marketing}; a super at the
/// root, a dept_admin in R&D, a member in frontend, and a
/// second dept_admin + member pair over in marketing.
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
    let mlead = store
        .create_user("mlead", "MLead", "test-password", Some(&mkt.id), "dept_admin")
        .unwrap();
    let mmem = store
        .create_user("mmem", "MMem", "test-password", Some(&mkt.id), "member")
        .unwrap();
    (
        root,
        Org {
            store,
            super_id: sup.id,
            lead_id: lead.id,
            member_id: mem.id,
            mkt_lead_id: mlead.id,
            mkt_member_id: mmem.id,
        },
    )
}

fn row_by(store: &Store, submitter: &str) -> String {
    store
        .insert_showroom_canonical("演示", "", "fixture-index", "fixture-commit", submitter, "published", None, "org")
        .unwrap()
        .id
}

#[test]
fn super_manages_any_row() {
    let (root, o) = org("super");
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    let own_dept_row = row_by(&o.store, &o.member_id);
    let other_dept_row = row_by(&o.store, &o.mkt_member_id);
    assert!(o
        .store
        .can_manage_showroom_in_place(&sup, &own_dept_row)
        .unwrap());
    assert!(o
        .store
        .can_manage_showroom_in_place(&sup, &other_dept_row)
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dept_admin_manages_only_their_subtree() {
    let (root, o) = org("dept");
    let lead = o.store.user_by_id(&o.lead_id).unwrap();
    // A member of the frontend group (inside R&D's
    // subtree): in scope.
    let in_scope = row_by(&o.store, &o.member_id);
    assert!(o
        .store
        .can_manage_showroom_in_place(&lead, &in_scope)
        .unwrap());
    // The head's own submission: in scope (no review-gate
    // self-exclusion on the management road).
    let own = row_by(&o.store, &o.lead_id);
    assert!(o.store.can_manage_showroom_in_place(&lead, &own).unwrap());
    // A marketing member's row: outside R&D's subtree.
    let out_scope = row_by(&o.store, &o.mkt_member_id);
    assert!(!o
        .store
        .can_manage_showroom_in_place(&lead, &out_scope)
        .unwrap());
    // And the marketing head cannot reach back into R&D.
    let mlead = o.store.user_by_id(&o.mkt_lead_id).unwrap();
    assert!(!o
        .store
        .can_manage_showroom_in_place(&mlead, &in_scope)
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn member_manages_nothing_and_missing_row_is_nobodys() {
    let (root, o) = org("member");
    let mem = o.store.user_by_id(&o.member_id).unwrap();
    let own = row_by(&o.store, &o.member_id);
    assert!(!o.store.can_manage_showroom_in_place(&mem, &own).unwrap());
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    assert!(!o
        .store
        .can_manage_showroom_in_place(&sup, "shr_missing")
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}
