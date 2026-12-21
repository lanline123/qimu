//! Server takedown true channel (user ruling 2026-12-15,
//! fifth item refined; six-ability second batch, line C):
//! an approved publication belongs to the admin of its
//! level or above — org_public is super-only, parent_org
//! needs a dept_admin strictly above the submitter, dept
//! tiers a covering dept_admin, group scope the group
//! owner / covering dept_admin / super — and the
//! publisher's own delete no longer takes the approved
//! copy down. The admin-product takedown belongs to the
//! dispatching (super) level alone. Group-share withdraw
//! rides the same coverage resolution.

use qimu_core::store::{Store, SCOPE_ORG_PUBLIC};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("qimu-td-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root).unwrap();
    (root, store)
}

struct Org {
    store: Store,
    sup: String,
    rd_lead: String,
    fe_lead: String,
    member: String,
    mkt_lead: String,
    owner: String,
}

/// company -> {R&D -> frontend, marketing}; a super, an
/// R&D head, a frontend head, a frontend member (the
/// publisher), a marketing head, and a plain member who
/// owns a custom group.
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
    let owner = mk("owner", &mkt.id, "member");
    (
        root,
        Org {
            store,
            sup,
            rd_lead,
            fe_lead,
            member,
            mkt_lead,
            owner,
        },
    )
}

fn live_row(o: &Org, scope: &str) -> String {
    o.store
        .insert_showroom_canonical("演示", "", "fixture-index", "fixture-commit", &o.member, "live", None, scope)
        .unwrap()
        .id
}

fn can(o: &Org, actor: &str, row: &str) -> bool {
    let user = o.store.user_by_id(actor).unwrap();
    o.store.can_takedown_showroom(&user, row).unwrap()
}

#[test]
fn org_public_is_super_only() {
    let (root, o) = org("orgpub");
    let row = live_row(&o, SCOPE_ORG_PUBLIC);
    assert!(can(&o, &o.sup, &row));
    // Even the heads covering the publisher are below the
    // organization level.
    assert!(!can(&o, &o.rd_lead, &row));
    assert!(!can(&o, &o.fe_lead, &row));
    assert!(!can(&o, &o.mkt_lead, &row));
    // The publisher no longer holds the approved copy.
    assert!(!can(&o, &o.member, &row));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dept_tiers_answer_to_the_covering_head() {
    let (root, o) = org("dept");
    for scope in ["dept", "dept_sub"] {
        let row = live_row(&o, scope);
        assert!(can(&o, &o.sup, &row), "{scope}");
        assert!(can(&o, &o.fe_lead, &row), "{scope}");
        assert!(can(&o, &o.rd_lead, &row), "{scope}");
        assert!(!can(&o, &o.mkt_lead, &row), "{scope}");
        assert!(!can(&o, &o.member, &row), "{scope}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn parent_org_needs_a_head_strictly_above() {
    let (root, o) = org("parent");
    let row = live_row(&o, "parent_org");
    assert!(can(&o, &o.sup, &row));
    // R&D head: the parent level of the frontend member.
    assert!(can(&o, &o.rd_lead, &row));
    // The publisher's own department head is below it.
    assert!(!can(&o, &o.fe_lead, &row));
    assert!(!can(&o, &o.mkt_lead, &row));
    assert!(!can(&o, &o.member, &row));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn group_scope_answers_to_owner_and_covering_admin() {
    let (root, o) = org("group");
    let gid = o.store.create_custom_group(&o.owner, "项目组").unwrap();
    o.store.add_custom_group_member(&gid, &o.member).unwrap();
    let row = live_row(&o, &format!("group:{gid}"));
    assert!(can(&o, &o.owner, &row));
    assert!(can(&o, &o.sup, &row));
    assert!(can(&o, &o.rd_lead, &row));
    assert!(!can(&o, &o.mkt_lead, &row));
    assert!(!can(&o, &o.member, &row));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unapproved_and_private_rows_stay_the_publishers() {
    let (root, o) = org("private");
    let private = live_row(&o, "private");
    assert!(can(&o, &o.member, &private));
    let pending = o
        .store
        .insert_showroom_canonical(
            "演示",
            "",
            "fixture-index",
            "fixture-commit",
            &o.member,
            "pending_admin",
            None,
            SCOPE_ORG_PUBLIC,
        )
        .unwrap()
        .id;
    assert!(can(&o, &o.member, &pending));
    assert!(!can(&o, &o.mkt_lead, &pending));
    assert!(!can(&o, &o.sup, "shr_missing"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn takedown_state_closes_the_live_lists() {
    let (root, o) = org("state");
    let row = live_row(&o, SCOPE_ORG_PUBLIC);
    o.store.takedown_showroom(&row).unwrap();
    let live = o.store.list_showroom(Some("live")).unwrap();
    assert!(!live.iter().any(|r| r.id == row));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn group_share_withdraw_rides_the_same_coverage() {
    let (root, o) = org("share");
    let gid = o.store.create_custom_group(&o.owner, "项目组").unwrap();
    let mk_share = || {
        o.store
            .create_share("showroom", "deck1", "演示", &o.member, "group", &gid, "")
            .unwrap()
    };
    let user = |id: &str| o.store.user_by_id(id).unwrap();
    // A head outside the sender's subtree holds no right.
    let s1 = mk_share();
    assert_eq!(
        o.store.withdraw_share(&s1, &user(&o.mkt_lead)).unwrap(),
        Some(false)
    );
    // The covering head withdraws it.
    assert_eq!(
        o.store.withdraw_share(&s1, &user(&o.rd_lead)).unwrap(),
        Some(true)
    );
    // The group owner withdraws the next one.
    let s2 = mk_share();
    assert_eq!(
        o.store.withdraw_share(&s2, &user(&o.owner)).unwrap(),
        Some(true)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn admin_product_takedown_is_super_only() {
    let (root, o) = org("product");
    let admin = o
        .store
        .create_product("下发产品", "", "admin", "", None)
        .unwrap();
    let personal = o
        .store
        .create_product("个人产品", "", "personal", &o.member, None)
        .unwrap();
    let user = |id: &str| o.store.user_by_id(id).unwrap();
    assert!(o
        .store
        .can_takedown_admin_product(&user(&o.sup), &admin.id)
        .unwrap());
    assert!(!o
        .store
        .can_takedown_admin_product(&user(&o.rd_lead), &admin.id)
        .unwrap());
    assert!(!o
        .store
        .can_takedown_admin_product(&user(&o.member), &admin.id)
        .unwrap());
    assert!(!o
        .store
        .can_takedown_admin_product(&user(&o.sup), &personal.id)
        .unwrap());
    assert!(!o
        .store
        .can_takedown_admin_product(&user(&o.sup), "prd_missing")
        .unwrap());
    let _ = std::fs::remove_dir_all(&root);
}
