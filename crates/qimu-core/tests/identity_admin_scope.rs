//! Identity model (user ruling 2026-12-20): one account,
//! two identities — the local identity always exists and
//! owns the local library; the administrator identity
//! exists only for an administrator of some organisation
//! level and manages that level and below, never above
//! it and never a peer subtree outside it. A super's
//! level is the whole organisation; a member and a guest
//! hold no administrator identity at all.
//!
//! These assertions pin the level scope of every core
//! permit the server's management doors resolve through:
//! in-place showroom management by publication level,
//! member add / disable, department and folder
//! maintenance, roster coverage, the global governance
//! policy, and the department anchor a new account may
//! be minted with. Each gate is asserted both ways:
//! at-or-below the actor's level passes, above it and
//! beside it refuse.

use qimu_core::governance::{can_configure_policy, GovernanceKind};
use qimu_core::store::{Store, SCOPE_ORG_PUBLIC};
use qimu_core::store_org::OrgRole;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-id-{tag}-{}-{stamp}", std::process::id()));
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
    sup: String,
    rd_lead: String,
    fe_lead: String,
    member: String,
    mkt_lead: String,
    mkt_member: String,
}

/// company -> {R&D -> frontend, marketing}; a super, an
/// R&D head, a frontend head, a frontend member (the
/// publisher), a marketing head and member.
fn org(tag: &str) -> (std::path::PathBuf, Org) {
    let (root, store) = temp_store(tag);
    let company = store.create_department("公司", None).unwrap();
    let rd = store.create_department("研发部", Some(&company.id)).unwrap();
    let fe = store.create_department("前端组", Some(&rd.id)).unwrap();
    let mkt = store.create_department("市场部", Some(&company.id)).unwrap();
    let mk = |name: &str, dept: &str, role: &str| {
        store
            .create_user(name, name, "test-password", Some(dept), role)
            .unwrap()
            .id
    };
    let sup = mk("root", &company.id, "super");
    let rd_lead = mk("rdlead", &rd.id, "dept_admin");
    let fe_lead = mk("felead", &fe.id, "dept_admin");
    let member = mk("mem", &fe.id, "member");
    let mkt_lead = mk("mktlead", &mkt.id, "dept_admin");
    let mkt_member = mk("mktmem", &mkt.id, "member");
    (
        root,
        Org {
            store,
            company: company.id,
            rd: rd.id,
            fe: fe.id,
            mkt: mkt.id,
            sup,
            rd_lead,
            fe_lead,
            member,
            mkt_lead,
            mkt_member,
        },
    )
}

fn user(o: &Org, id: &str) -> qimu_core::store::UserRec {
    o.store.user_by_id(id).unwrap()
}

fn live_row(o: &Org, scope: &str) -> String {
    o.store
        .insert_showroom_canonical("演示", "", "fixture-index", "fixture-commit", &o.member, "live", None, scope)
        .unwrap()
        .id
}

#[test]
fn in_place_management_answers_to_the_publication_level() {
    let (root, o) = org("inplace");
    let can = |actor: &str, row: &str| {
        o.store
            .can_manage_showroom_in_place(&user(&o, actor), row)
            .unwrap()
    };
    // Organisation level: super only — even the heads
    // covering the publisher stand below it and may not
    // retitle the organisation's copy in place.
    let org_row = live_row(&o, SCOPE_ORG_PUBLIC);
    assert!(can(&o.sup, &org_row));
    assert!(!can(&o.rd_lead, &org_row));
    assert!(!can(&o.fe_lead, &org_row));
    assert!(!can(&o.mkt_lead, &org_row));
    assert!(!can(&o.member, &org_row));
    // Parent-organisation level: a head strictly above
    // the publisher (R&D over frontend), not the
    // publisher's own head, not a peer head.
    let parent_row = live_row(&o, "parent_org");
    assert!(can(&o.sup, &parent_row));
    assert!(can(&o.rd_lead, &parent_row));
    assert!(!can(&o.fe_lead, &parent_row));
    assert!(!can(&o.mkt_lead, &parent_row));
    assert!(!can(&o.member, &parent_row));
    // Department level: the covering heads (own level
    // and the level above it, for whom this row is
    // below), never a peer head or a member.
    for scope in ["dept", "dept_sub"] {
        let row = live_row(&o, scope);
        assert!(can(&o.sup, &row), "{scope}");
        assert!(can(&o.fe_lead, &row), "{scope}");
        assert!(can(&o.rd_lead, &row), "{scope}");
        assert!(!can(&o.mkt_lead, &row), "{scope}");
        assert!(!can(&o.member, &row), "{scope}");
    }
    // Not an approved publication: the covering head
    // manages it in place, a peer head does not.
    let pending = o
        .store
        .insert_showroom_canonical(
            "演示",
            "",
            "fixture-index",
            "fixture-commit",
            &o.member,
            "pending_dept",
            None,
            SCOPE_ORG_PUBLIC,
        )
        .unwrap()
        .id;
    assert!(can(&o.fe_lead, &pending));
    assert!(can(&o.rd_lead, &pending));
    assert!(!can(&o.mkt_lead, &pending));
    assert!(!can(&o.sup, "shr_missing"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn personnel_permits_stop_at_the_actors_level() {
    let (root, o) = org("people");
    let rd_lead = user(&o, &o.rd_lead);
    // Add: members at or below R&D only; never a peer
    // subtree, never above, never an administrator.
    assert!(o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.rd), OrgRole::Member)
        .unwrap());
    assert!(o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.fe), OrgRole::Member)
        .unwrap());
    assert!(!o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.mkt), OrgRole::Member)
        .unwrap());
    assert!(!o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.company), OrgRole::Member)
        .unwrap());
    assert!(!o
        .store
        .actor_can_add_member(&rd_lead, None, OrgRole::Member)
        .unwrap());
    assert!(!o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.fe), OrgRole::DeptAdmin)
        .unwrap());
    assert!(!o
        .store
        .actor_can_add_member(&rd_lead, Some(&o.fe), OrgRole::Super)
        .unwrap());
    // A member mints nobody; a super mints anywhere.
    assert!(!o
        .store
        .actor_can_add_member(&user(&o, &o.member), Some(&o.fe), OrgRole::Member)
        .unwrap());
    assert!(o
        .store
        .actor_can_add_member(&user(&o, &o.sup), Some(&o.mkt), OrgRole::DeptAdmin)
        .unwrap());
    // Disable: plain members at or below the level only —
    // never a peer member, never another administrator.
    assert!(o
        .store
        .actor_can_set_member_disabled(&rd_lead, &user(&o, &o.member))
        .unwrap());
    assert!(!o
        .store
        .actor_can_set_member_disabled(&rd_lead, &user(&o, &o.mkt_member))
        .unwrap());
    assert!(!o
        .store
        .actor_can_set_member_disabled(&rd_lead, &user(&o, &o.fe_lead))
        .unwrap());
    assert!(!o
        .store
        .actor_can_set_member_disabled(&rd_lead, &user(&o, &o.sup))
        .unwrap());
    assert!(!o
        .store
        .actor_can_set_member_disabled(&user(&o, &o.member), &user(&o, &o.mkt_member))
        .unwrap());
    // Roster coverage reads the same scope.
    assert!(o.store.actor_admin_covers_user(&rd_lead, &o.member).unwrap());
    assert!(o.store.actor_admin_covers_user(&rd_lead, &o.fe_lead).unwrap());
    assert!(!o
        .store
        .actor_admin_covers_user(&rd_lead, &o.mkt_member)
        .unwrap());
    assert!(o
        .store
        .actor_admin_covers_user(&user(&o, &o.sup), &o.mkt_member)
        .unwrap());
    assert!(!o
        .store
        .actor_admin_covers_user(&user(&o, &o.member), &o.member)
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn department_and_folder_maintenance_stop_at_the_level() {
    let (root, o) = org("tree");
    let rd_lead = user(&o, &o.rd_lead);
    // Departments: own level and below pass; the parent
    // level and a peer subtree refuse; a missing id
    // refuses like an out-of-scope one.
    assert!(o.store.actor_can_manage_dept(&rd_lead, &o.rd).unwrap());
    assert!(o.store.actor_can_manage_dept(&rd_lead, &o.fe).unwrap());
    assert!(!o.store.actor_can_manage_dept(&rd_lead, &o.company).unwrap());
    assert!(!o.store.actor_can_manage_dept(&rd_lead, &o.mkt).unwrap());
    assert!(!o
        .store
        .actor_can_manage_dept(&rd_lead, "dept_missing")
        .unwrap());
    assert!(o
        .store
        .actor_can_manage_dept(&user(&o, &o.sup), &o.mkt)
        .unwrap());
    assert!(!o
        .store
        .actor_can_manage_dept(&user(&o, &o.member), &o.fe)
        .unwrap());
    // Folders: the department stamp is the folder's level.
    let rd_folder = o.store.create_folder("研发", None, "showroom", None).unwrap();
    o.store.set_folder_dept(&rd_folder.id, Some(&o.rd)).unwrap();
    let fe_folder = o
        .store
        .create_folder("前端", Some(&rd_folder.id), "showroom", None)
        .unwrap();
    let mkt_folder = o.store.create_folder("市场", None, "showroom", None).unwrap();
    o.store.set_folder_dept(&mkt_folder.id, Some(&o.mkt)).unwrap();
    let org_folder = o.store.create_folder("全公司", None, "showroom", None).unwrap();
    assert!(o
        .store
        .actor_can_manage_folder(&rd_lead, &rd_folder.id)
        .unwrap());
    assert!(o
        .store
        .actor_can_manage_folder(&rd_lead, &fe_folder.id)
        .unwrap());
    assert!(!o
        .store
        .actor_can_manage_folder(&rd_lead, &mkt_folder.id)
        .unwrap());
    // Unstamped = organisation level = above the head.
    assert!(!o
        .store
        .actor_can_manage_folder(&rd_lead, &org_folder.id)
        .unwrap());
    assert!(!o
        .store
        .actor_can_manage_folder(&rd_lead, "fld_missing")
        .unwrap());
    assert!(o
        .store
        .actor_can_manage_folder(&user(&o, &o.sup), &org_folder.id)
        .unwrap());
    assert!(!o
        .store
        .actor_can_manage_folder(&user(&o, &o.member), &fe_folder.id)
        .unwrap());
    // The delete door is the same permit.
    assert!(o
        .store
        .actor_can_delete_folder(&rd_lead, &fe_folder.id)
        .unwrap());
    assert!(!o
        .store
        .actor_can_delete_folder(&rd_lead, &mkt_folder.id)
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn global_governance_policy_is_super_only() {
    // The policy is one organisation-wide value per kind;
    // a dept_admin writing it would reach peer and parent
    // departments — above and beside their level.
    for kind in GovernanceKind::ALL {
        assert!(can_configure_policy("super", kind));
        assert!(!can_configure_policy("dept_admin", kind));
        assert!(!can_configure_policy("member", kind));
        assert!(!can_configure_policy("", kind));
    }
}

#[test]
fn a_new_account_needs_a_real_department_anchor() {
    let (root, o) = org("anchor");
    // A dangling department id must not mint an
    // administrator of a level that does not exist.
    assert!(o
        .store
        .create_user("ghost", "Ghost", "test-password", Some("dept_missing"), "dept_admin")
        .is_err());
    assert!(o
        .store
        .create_user("real", "Real", "test-password", Some(&o.fe), "dept_admin")
        .is_ok());
    let _ = std::fs::remove_dir_all(&root);
}
