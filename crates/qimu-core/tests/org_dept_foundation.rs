//! Relay-model foundation (PLAN §2/§5): the role determination
//! point, the member-add permit matrix, and the organisation
//! audit trail. The permit matrix is the security contract the
//! review-chain and visibility lines will build on: a dept_admin
//! adds members only, only into their own subtree; appointing a
//! dept_admin or a super is a super-only act; a member adds
//! nobody.

use qimu_core::store::Store;
use qimu_core::store_org::OrgRole;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-orgdept-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

struct Org {
    store: Store,
    rd: String,
    fe: String,
    mkt: String,
    super_id: String,
    lead_id: String,
    member_id: String,
}

/// company → {R&D → frontend, marketing}; a super at the root,
/// a dept_admin in R&D, a member in frontend.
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
            rd: rd.id,
            fe: fe.id,
            mkt: mkt.id,
            super_id: sup.id,
            lead_id: lead.id,
            member_id: mem.id,
        },
    )
}

#[test]
fn role_parse_is_fail_closed() {
    assert_eq!(OrgRole::parse("super"), OrgRole::Super);
    assert_eq!(OrgRole::parse("dept_admin"), OrgRole::DeptAdmin);
    assert_eq!(OrgRole::parse("member"), OrgRole::Member);
    // Anything unknown — a typo, a future string, empty — reads
    // as the least-privileged role, never as an administrator.
    assert_eq!(OrgRole::parse("supper"), OrgRole::Member);
    assert_eq!(OrgRole::parse(""), OrgRole::Member);
    assert!(!OrgRole::parse("bogus").can_manage_org());
    assert!(OrgRole::parse("dept_admin").can_manage_org());
    assert!(OrgRole::Super.can_mint(OrgRole::Super));
    assert!(OrgRole::DeptAdmin.can_mint(OrgRole::Member));
    assert!(!OrgRole::DeptAdmin.can_mint(OrgRole::DeptAdmin));
    assert!(!OrgRole::Member.can_mint(OrgRole::Member));
}

#[test]
fn member_add_permit_matrix() {
    let (_root, o) = org("matrix");
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    let lead = o.store.user_by_id(&o.lead_id).unwrap();
    let mem = o.store.user_by_id(&o.member_id).unwrap();
    let can = |actor: &qimu_core::store::UserRec, dept: Option<&str>, role: OrgRole| {
        o.store.actor_can_add_member(actor, dept, role).unwrap()
    };
    // Super: any role, any department, or none.
    assert!(can(&sup, Some(&o.mkt), OrgRole::Super));
    assert!(can(&sup, Some(&o.fe), OrgRole::DeptAdmin));
    assert!(can(&sup, None, OrgRole::Member));
    // Dept_admin: members only, own subtree only (R&D and its
    // child frontend are in; marketing and "no department" out).
    assert!(can(&lead, Some(&o.rd), OrgRole::Member));
    assert!(can(&lead, Some(&o.fe), OrgRole::Member));
    assert!(!can(&lead, Some(&o.mkt), OrgRole::Member));
    assert!(!can(&lead, None, OrgRole::Member));
    assert!(!can(&lead, Some(&o.fe), OrgRole::DeptAdmin));
    assert!(!can(&lead, Some(&o.fe), OrgRole::Super));
    // Member: nobody, anywhere.
    assert!(!can(&mem, Some(&o.fe), OrgRole::Member));
    // Dept management scope follows the same subtree rule.
    assert!(o.store.actor_can_manage_dept(&lead, &o.fe).unwrap());
    assert!(!o.store.actor_can_manage_dept(&lead, &o.mkt).unwrap());
    assert!(o.store.actor_can_manage_dept(&sup, &o.mkt).unwrap());
    assert!(!o.store.actor_can_manage_dept(&mem, &o.fe).unwrap());
}

#[test]
fn member_disable_permit_matrix() {
    let (_root, o) = org("disable");
    // Extra cast: a second dept_admin inside R&D's subtree, a
    // member in marketing (outside), a member with no dept.
    let lead2 = o
        .store
        .create_user("lead2", "Lead2", "test-password", Some(&o.fe), "dept_admin")
        .unwrap();
    let mkt_mem = o
        .store
        .create_user("mktmem", "Mkt", "test-password", Some(&o.mkt), "member")
        .unwrap();
    let free_mem = o
        .store
        .create_user("free", "Free", "test-password", None, "member")
        .unwrap();
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    let lead = o.store.user_by_id(&o.lead_id).unwrap();
    let mem = o.store.user_by_id(&o.member_id).unwrap();
    let can = |actor: &qimu_core::store::UserRec, target: &qimu_core::store::UserRec| {
        o.store.actor_can_set_member_disabled(actor, target).unwrap()
    };
    // Super may disable anyone (self-disable is a route rule).
    assert!(can(&sup, &mem));
    assert!(can(&sup, &lead));
    // Dept_admin: plain members of the own subtree only.
    assert!(can(&lead, &mem));
    assert!(!can(&lead, &lead2)); // never another dept_admin
    assert!(!can(&lead, &sup)); // never a super
    assert!(!can(&lead, &mkt_mem)); // never outside the subtree
    assert!(!can(&lead, &free_mem)); // never the department-less
    // Member: nobody.
    assert!(!can(&mem, &mkt_mem));
}

#[test]
fn org_audit_records_who_what_when() {
    let (_root, o) = org("audit");
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    let lead = o.store.user_by_id(&o.lead_id).unwrap();
    o.store
        .record_org_audit(&lead, "user.create", "usr_x", "newhire · member · rd")
        .unwrap();
    o.store
        .record_org_audit(&sup, "dept.create", "dep_y", "市场部")
        .unwrap();
    let rows = o.store.list_org_audit(10).unwrap();
    assert_eq!(rows.len(), 2);
    // Newest first; actor identity rides the row.
    assert_eq!(rows[0].action, "dept.create");
    assert_eq!(rows[0].actor_id, o.super_id);
    assert_eq!(rows[1].action, "user.create");
    assert_eq!(rows[1].actor_id, o.lead_id);
    assert_eq!(rows[1].actor_name, "Lead");
    assert_eq!(rows[1].target_id, "usr_x");
    assert!(rows[1].created_ms > 0);
    // The limit is honoured.
    assert_eq!(o.store.list_org_audit(1).unwrap().len(), 1);
}

#[test]
fn audited_mutation_and_audit_row_commit_or_roll_back_together() {
    let (root, o) = org("audit-tx");
    let sup = o.store.user_by_id(&o.super_id).unwrap();
    // Success: the department and its audit row land together.
    let d = o
        .store
        .audited_org_mutation(&sup, "dept.create", || {
            let d = o.store.create_department("审计部", None)?;
            let target = d.id.clone();
            Ok((d, target, "审计部".to_string()))
        })
        .unwrap();
    assert!(o
        .store
        .list_departments()
        .unwrap()
        .iter()
        .any(|x| x.id == d.id));
    let rows = o.store.list_org_audit(10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, "dept.create");
    assert_eq!(rows[0].target_id, d.id);
    // Fault injection: a trigger makes every audit insert
    // fail. The mutation must roll back with it — no
    // department standing unaudited, no partial audit row —
    // and the error must surface to the caller.
    let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_org_audit BEFORE INSERT ON org_audit \
         BEGIN SELECT RAISE(ABORT, 'audit insert blocked'); END;",
    )
    .unwrap();
    let failed = o.store.audited_org_mutation(&sup, "dept.create", || {
        let d = o.store.create_department("回滚部", None)?;
        let target = d.id.clone();
        Ok((d, target, "回滚部".to_string()))
    });
    assert!(failed.is_err());
    assert!(!o
        .store
        .list_departments()
        .unwrap()
        .iter()
        .any(|x| x.name == "回滚部"));
    assert_eq!(o.store.list_org_audit(10).unwrap().len(), 1);
    // Once the fault clears the same action retries cleanly.
    conn.execute_batch("DROP TRIGGER fail_org_audit;").unwrap();
    o.store
        .audited_org_mutation(&sup, "dept.create", || {
            let d = o.store.create_department("回滚部", None)?;
            let target = d.id.clone();
            Ok((d, target, "回滚部".to_string()))
        })
        .unwrap();
    assert!(o
        .store
        .list_departments()
        .unwrap()
        .iter()
        .any(|x| x.name == "回滚部"));
    assert_eq!(o.store.list_org_audit(10).unwrap().len(), 2);
}
