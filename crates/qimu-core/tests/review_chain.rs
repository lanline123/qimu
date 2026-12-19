//! Two-gate review chain coverage (relay-model convergence,
//! DESIGN §2.3/§2.4): the state split, the department
//! gate's eligibility and transitions, the no-skip rule in
//! the landing itself, rejection from either gate, the
//! append-only review trail, and the stock `pending`
//! migration.
//!
//! Seeding follows the store test pattern: users and
//! departments go in through the public org APIs, review
//! subjects through the public insert APIs or raw SQL.

mod common;

use common::temp_root;

use qimu_core::store::{
    review_is_pending, scope_review_tier, CanonSubmissionCommit,
    CanonSubmissionManifest, ReviewEvent, Store, SubmissionRec,
};
use rusqlite::Connection;


/// An org fixture: root dept R with child C, an unrelated
/// root X; a member in C, heads for R / C / X, a dept-less
/// member and a super admin.
struct Org {
    store: Store,
    member_c: qimu_core::store::UserRec,
    head_r: qimu_core::store::UserRec,
    head_c: qimu_core::store::UserRec,
    head_x: qimu_core::store::UserRec,
    member_none: qimu_core::store::UserRec,
    admin: qimu_core::store::UserRec,
}

fn org(tag: &str) -> Org {
    let store = Store::open(&temp_root(tag)).unwrap();
    let r = store.create_department("总部", None).unwrap();
    let c = store
        .create_department("华东分部", Some(&r.id))
        .unwrap();
    let x = store.create_department("海外事业部", None).unwrap();
    let member_c = store
        .create_user("memc", "成员丙", "password-1", Some(&c.id), "member")
        .unwrap();
    let head_r = store
        .create_user("headr", "总监甲", "password-1", Some(&r.id), "dept_admin")
        .unwrap();
    let head_c = store
        .create_user("headc", "经理乙", "password-1", Some(&c.id), "dept_admin")
        .unwrap();
    let head_x = store
        .create_user("headx", "经理丁", "password-1", Some(&x.id), "dept_admin")
        .unwrap();
    let member_none = store
        .create_user("memn", "成员戊", "password-1", None, "member")
        .unwrap();
    let admin = store
        .create_user("root", "管理员", "password-1", None, "super")
        .unwrap();
    Org {
        store,
        member_c,
        head_r,
        head_c,
        head_x,
        member_none,
        admin,
    }
}

fn submission(id: &str, submitter: &str, state: &str, scope: &str) -> SubmissionRec {
    SubmissionRec {
        id: id.to_string(),
        title: "投稿".to_string(),
        intro: String::new(),
        submitter_id: submitter.to_string(),
        submitter_name: "成员丙".to_string(),
        state: state.to_string(),
        note: String::new(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: 1,
        supersedes: None,
        source_index_id: None,
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: 0,
        page_count: 0,
        land_error: String::new(),
        folder_id: None,
        scope: scope.to_string(),
        folder_name: String::new(),
        source_server: String::new(),
        publish_strategy: "latest".to_string(),
    }
}

fn empty_manifest() -> CanonSubmissionManifest {
    CanonSubmissionManifest {
        format: 2,
        index_name: "索引".to_string(),
        commit: CanonSubmissionCommit {
            branch: "main".to_string(),
            message: String::new(),
            entries: Vec::new(),
        },
        modules: Vec::new(),
        versions: Vec::new(),
    }
}

#[test]
fn tier_and_pending_classification() {
    assert_eq!(scope_review_tier("dept"), "dept");
    assert_eq!(scope_review_tier("dept_sub"), "dept");
    assert_eq!(scope_review_tier("org_public"), "org");
    assert_eq!(scope_review_tier("parent_org"), "org");
    assert_eq!(scope_review_tier("private"), "legacy");
    assert_eq!(scope_review_tier("group:g1"), "legacy");
    assert!(review_is_pending("pending_dept"));
    assert!(review_is_pending("pending_admin"));
    // The bare historical word is NOT a live state anymore.
    assert!(!review_is_pending("pending"));
    assert!(!review_is_pending("landed"));
    assert!(!review_is_pending("live"));
}

#[test]
fn initial_state_matrix() {
    let o = org("init");
    let s = &o.store;
    // A plain member of a department enters at gate one
    // for both chain tiers.
    assert_eq!(
        s.review_initial_state("org_public", &o.member_c).unwrap(),
        "pending_dept"
    );
    assert_eq!(
        s.review_initial_state("dept_sub", &o.member_c).unwrap(),
        "pending_dept"
    );
    assert_eq!(
        s.review_initial_state("dept", &o.member_c).unwrap(),
        "pending_dept"
    );
    // Legacy scopes keep the historical single gate.
    assert_eq!(
        s.review_initial_state("private", &o.member_c).unwrap(),
        "pending_admin"
    );
    assert_eq!(
        s.review_initial_state("group:g1", &o.member_c).unwrap(),
        "pending_admin"
    );
    // A head's own application skips gate one (PLAN §5),
    // as does a super's.
    assert_eq!(
        s.review_initial_state("org_public", &o.head_c).unwrap(),
        "pending_admin"
    );
    assert_eq!(
        s.review_initial_state("org_public", &o.admin).unwrap(),
        "pending_admin"
    );
    // No department → no gate one exists to staff.
    assert_eq!(
        s.review_initial_state("org_public", &o.member_none).unwrap(),
        "pending_admin"
    );
}

#[test]
fn dept_gate_eligibility_matrix() {
    let o = org("gate");
    let s = &o.store;
    // Ancestor head (subtree covers the submitter's dept).
    assert!(s.can_review_dept_gate(&o.head_r, &o.member_c.id).unwrap());
    // Same-department head.
    assert!(s.can_review_dept_gate(&o.head_c, &o.member_c.id).unwrap());
    // Unrelated department's head.
    assert!(!s.can_review_dept_gate(&o.head_x, &o.member_c.id).unwrap());
    // A descendant head does not cover an ancestor submitter.
    assert!(!s.can_review_dept_gate(&o.head_c, &o.head_r.id).unwrap());
    // Members and supers are not gate-one staff (the
    // endpoint's super fallback is separate and deliberate).
    assert!(!s.can_review_dept_gate(&o.member_c, &o.member_c.id).unwrap());
    assert!(!s.can_review_dept_gate(&o.admin, &o.member_c.id).unwrap());
    // Never oneself.
    assert!(!s.can_review_dept_gate(&o.head_c, &o.head_c.id).unwrap());
}

#[test]
fn submission_chain_transitions() {
    let o = org("trans");
    let s = &o.store;
    // Org-tier at gate one: landing is refused by the
    // no-skip rule inside the landing itself.
    s.insert_submission(&submission("sub1", &o.member_c.id, "pending_dept", "org_public"), &serde_json::to_string(&empty_manifest()).unwrap())
        .unwrap();
    let err = s
        .land_submission("sub1", &empty_manifest(), "谁")
        .unwrap_err();
    assert!(err.contains("尚未通过部门审核"), "unexpected error: {err}");
    // Gate one passes → pending_admin; a second pass is a
    // guarded no-row error, not a silent move.
    s.advance_submission_dept_gate("sub1").unwrap();
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "pending_admin"
    );
    assert!(s.advance_submission_dept_gate("sub1").is_err());
    // Rejection lands from the admin gate…
    s.set_submission_rejected("sub1", "理由", &o.admin.id).unwrap();
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "rejected"
    );
    // …and from the department gate, but never twice.
    s.insert_submission(&submission("sub2", &o.member_c.id, "pending_dept", "dept_sub"), &serde_json::to_string(&empty_manifest()).unwrap())
        .unwrap();
    s.set_submission_rejected("sub2", "部门理由", &o.head_c.id)
        .unwrap();
    assert!(s.set_submission_rejected("sub2", "再次", &o.head_c.id).is_err());
}

#[test]
fn review_events_roundtrip() {
    let o = org("events");
    let s = &o.store;
    let mk = |id: &str, actor: &str, name: &str, decision: &str, at: i64| ReviewEvent {
        id: id.to_string(),
        subject_kind: "submission".to_string(),
        subject_id: "sub9".to_string(),
        gate: "dept".to_string(),
        actor_id: actor.to_string(),
        actor_name: name.to_string(),
        decision: decision.to_string(),
        note: String::new(),
        scope: "org_public".to_string(),
        versions_json: "[]".to_string(),
        at_ms: at,
    };
    s.insert_review_event(&mk("ev1", "u-head", "经理乙", "approved", 100))
        .unwrap();
    s.insert_review_event(&mk("ev2", "u-admin", "管理员", "approved", 200))
        .unwrap();
    let events = s.list_review_events("submission", "sub9").unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].actor_id, "u-head");
    assert_eq!(events[1].decision, "approved");
    // The decided set is per actor — the admin's set does
    // not leak into the head's, and vice versa.
    let head_set = s.decided_subject_ids("u-head", "submission").unwrap();
    assert!(head_set.contains("sub9"));
    let other_set = s.decided_subject_ids("u-nobody", "submission").unwrap();
    assert!(other_set.is_empty());
}

#[test]
fn decision_and_event_commit_or_roll_back_together() {
    // A3: the state flip and its review_events row are one
    // transaction. A duplicate event id forces the insert to
    // fail after the flip would have run — the flip must roll
    // back with it, leaving the submission decidable again.
    let o = org("atomic");
    let s = &o.store;
    let mk = |id: &str, subject: &str, decision: &str| ReviewEvent {
        id: id.to_string(),
        subject_kind: "submission".to_string(),
        subject_id: subject.to_string(),
        gate: "dept".to_string(),
        actor_id: o.head_c.id.clone(),
        actor_name: "经理乙".to_string(),
        decision: decision.to_string(),
        note: String::new(),
        scope: "org_public".to_string(),
        versions_json: "[]".to_string(),
        at_ms: 100,
    };
    s.insert_submission(
        &submission("sub1", &o.member_c.id, "pending_dept", "org_public"),
        &serde_json::to_string(&empty_manifest()).unwrap(),
    )
    .unwrap();
    // Pre-existing row occupying the event id.
    s.insert_review_event(&mk("ev-dup", "other", "approved"))
        .unwrap();
    assert!(s
        .advance_submission_dept_gate_with_event(
            "sub1",
            &mk("ev-dup", "sub1", "approved")
        )
        .is_err());
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "pending_dept",
        "failed event insert must roll the gate flip back"
    );
    // With a fresh event id both halves land.
    s.advance_submission_dept_gate_with_event(
        "sub1",
        &mk("ev-ok", "sub1", "approved"),
    )
    .unwrap();
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "pending_admin"
    );
    assert_eq!(s.list_review_events("submission", "sub1").unwrap().len(), 1);
    // Same for rejection: a failing event insert leaves the
    // row pending, not rejected-without-a-record.
    assert!(s
        .set_submission_rejected_with_event(
            "sub1",
            "理由",
            &o.admin.id,
            &mk("ev-dup", "sub1", "rejected")
        )
        .is_err());
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "pending_admin"
    );
    s.set_submission_rejected_with_event(
        "sub1",
        "理由",
        &o.admin.id,
        &mk("ev-rej", "sub1", "rejected"),
    )
    .unwrap();
    assert_eq!(
        s.get_submission("sub1").unwrap().unwrap().state,
        "rejected"
    );
    assert_eq!(s.list_review_events("submission", "sub1").unwrap().len(), 2);
}

#[test]
fn stock_pending_rows_migrate_to_pending_admin() {
    let root = temp_root("stock");
    {
        let _store = Store::open(&root).unwrap();
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.execute(
            "INSERT INTO submissions(id, title, submitter_id, submitter_name, state, created_ms) VALUES('oldsub', 'T', 'u1', '甲', 'pending', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO showroom(id, title, submitted_by, state, created_ms) VALUES('oldshr', 'T', 'u1', 'pending', 1)",
            [],
        )
        .unwrap();
    }
    // Reopening runs the migration: stock rows were waiting
    // on super — the admin gate — so that is where they land.
    let store = Store::open(&root).unwrap();
    assert_eq!(
        store.get_submission("oldsub").unwrap().unwrap().state,
        "pending_admin"
    );
    assert_eq!(
        store
            .get_showroom_any("oldshr")
            .unwrap()
            .unwrap()
            .state,
        "pending_admin"
    );
}
