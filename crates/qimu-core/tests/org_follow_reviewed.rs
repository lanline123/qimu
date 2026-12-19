//! Reviewed-landing follow coverage (line B3c): after an
//! enterprise module's new version passes review and
//! lands, subscribed showroom presentations and products
//! follow in one pass respecting the index publish
//! strategy （判读点）; an unreviewed change never moves a
//! `reviewed`-tier face （未审不跟随）; frozen and fixed
//! faces hold; every face's sync state is recorded and
//! readable. Seeding is raw SQL over the standing tables
//! (module/index/showroom/product), plus B2's policy table
//! created in B2's shape to prove the seam判读s it when
//! present, and B3's mapping table for the source form.

mod common;

use common::temp_root;
use qimu_core::store::Store;
use qimu_core::store_org_follow::{
    decide_follow, org_follow_sync_label, FollowDecision, FollowStrategy,
};
use rusqlite::Connection;

fn seed(tag: &str) -> (Store, std::path::PathBuf) {
    let root = temp_root(tag);
    let store = Store::open(&root).unwrap();
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "INSERT INTO modules(id,name,created_ms) VALUES('mod1','企业模块',1);
         INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
           VALUES('ver1','mod1','formal','1.0.0',1,0),
                 ('ver2','mod1','formal','2.0.0',2,1),
                 ('ver3','mod1','formal','3.0.0',3,2);
         -- three indexes carrying the module in a
         -- follow-latest slot, one per strategy tier
         INSERT INTO module_indexes(id,name,created_ms)
           VALUES('idx_latest','最新索引',1),('idx_reviewed','审核索引',1),
                 ('idx_frozen','冻结索引',1),('idx_fixed','固定索引',1);
         INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms)
           VALUES('idx_latest','main','c_latest',1),('idx_reviewed','main','c_reviewed',1),
                 ('idx_frozen','main','c_frozen',1),('idx_fixed','main','c_fixed',1);
         INSERT INTO module_index_commits(id,index_id,branch,author,message,created_ms)
           VALUES('c_latest','idx_latest','main','a','m',1),
                 ('c_reviewed','idx_reviewed','main','a','m',1),
                 ('c_frozen','idx_frozen','main','a','m',1),
                 ('c_fixed','idx_fixed','main','a','m',1);
         INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
           VALUES('c_latest',0,'mod1','ver1','zh','{\"mode\":\"latest\"}','{}'),
                 ('c_reviewed',0,'mod1','ver1','zh','{\"mode\":\"latest\"}','{}'),
                 ('c_frozen',0,'mod1','ver1','zh','{\"mode\":\"latest\"}','{}'),
                 ('c_fixed',0,'mod1','ver1','zh','{\"mode\":\"fixed\"}','{}');
         -- B2's policy table in B2's shape (the判读点)
         CREATE TABLE module_index_publish_policy(
           index_id TEXT PRIMARY KEY, strategy TEXT NOT NULL DEFAULT 'latest',
           updated_ms INTEGER NOT NULL);
         INSERT INTO module_index_publish_policy(index_id,strategy,updated_ms)
           VALUES('idx_reviewed','reviewed',1),('idx_frozen','frozen',1);
         -- pin board on the reviewed index (published face)
         INSERT INTO module_index_pins(index_id,commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms)
           VALUES('idx_reviewed','c_reviewed',0,'e1','mod1','ver1','zh','{\"mode\":\"latest\"}',1),
                 ('idx_fixed','c_fixed',0,'e2','mod1','ver1','zh','{\"mode\":\"fixed\"}',1);
         -- subscribed faces: one showroom per index, a
         -- product referencing the reviewed index, and a
         -- product pinning ver1 directly (fixed identity)
         INSERT INTO showroom(id,title,submitted_by,state,created_ms,scope,canon_index_id,canon_commit_id)
           VALUES('show_latest','演示最新','u1','live',1,'org_public','idx_latest','c_latest'),
                 ('show_reviewed','演示审核','u1','live',2,'org_public','idx_reviewed','c_reviewed'),
                 ('show_frozen','演示冻结','u1','live',3,'org_public','idx_frozen','c_frozen'),
                 ('show_fixed','演示固定','u1','live',4,'org_public','idx_fixed','c_fixed');
         INSERT INTO products(id,name,created_ms) VALUES('prod1','产品甲',1),('prod2','产品乙',1);
         INSERT INTO product_materials(id,product_id,kind,ref_kind,ref_id,created_ms)
           VALUES('mat_index','prod1','ppt','module_index','idx_reviewed',1),
                 ('mat_pinned','prod2','ppt','module_version','ver1',1);",
    )
    .unwrap();
    (store, root)
}

fn outcome<'a>(
    outcomes: &'a [qimu_core::store_org_follow::OrgFollowOutcome],
    subscriber_id: &str,
) -> &'a qimu_core::store_org_follow::OrgFollowOutcome {
    outcomes
        .iter()
        .find(|o| o.subscriber_id == subscriber_id)
        .unwrap_or_else(|| panic!("no outcome for {subscriber_id}: {outcomes:?}"))
}

#[test]
fn decide_follow_matrix() {
    use FollowDecision::*;
    use FollowStrategy::*;
    assert_eq!(decide_follow(Latest, true, true), Advance);
    assert_eq!(decide_follow(Latest, true, false), Advance);
    assert_eq!(decide_follow(Reviewed, true, true), Advance);
    assert_eq!(decide_follow(Reviewed, true, false), HoldPendingReview);
    assert_eq!(decide_follow(Frozen, true, true), HoldFrozen);
    assert_eq!(decide_follow(Frozen, true, false), HoldFrozen);
    for strategy in [Latest, Reviewed, Frozen] {
        assert_eq!(decide_follow(strategy, false, true), HoldFixed);
        assert_eq!(decide_follow(strategy, false, false), HoldFixed);
    }
    assert_eq!(org_follow_sync_label("synced"), "已同步");
    assert_eq!(org_follow_sync_label("pending_review"), "待审核通过后跟随");
}

#[test]
fn unreviewed_change_does_not_move_reviewed_faces() {
    let (store, _root) = seed("b3c-unreviewed");
    let outcomes = store
        .org_follow_on_unreviewed_change("mod1", "ver2", "2.0.0")
        .unwrap();
    // 4 showrooms + 2 product materials, one unified pass
    assert_eq!(outcomes.len(), 6, "{outcomes:?}");
    // 未审不跟随： reviewed demo + product hold at ver1,
    // pending revision visible
    for id in ["show_reviewed", "prod1"] {
        let o = outcome(&outcomes, id);
        assert_eq!(o.decision, FollowDecision::HoldPendingReview, "{o:?}");
        assert_eq!(o.followed_version_id, "ver1");
        assert_eq!(o.pending_revision, "2.0.0");
        assert_eq!(o.sync_state, "pending_review");
    }
    // frozen / fixed hold under any event
    assert_eq!(
        outcome(&outcomes, "show_frozen").decision,
        FollowDecision::HoldFrozen
    );
    assert_eq!(
        outcome(&outcomes, "show_fixed").decision,
        FollowDecision::HoldFixed
    );
    assert_eq!(
        outcome(&outcomes, "prod2").decision,
        FollowDecision::HoldFixed
    );
    // latest tier is the standing chain: it advances
    let o = outcome(&outcomes, "show_latest");
    assert_eq!(o.decision, FollowDecision::Advance);
    assert_eq!(o.followed_version_id, "ver2");
    // sync state visible per face through the read face
    let states = store
        .list_org_follow_states(Some("showroom"), Some("show_reviewed"))
        .unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].sync_state, "pending_review");
    assert_eq!(states[0].followed_version_id, "ver1");
    assert_eq!(states[0].pending_revision, "2.0.0");
    assert_eq!(states[0].strategy, "reviewed");
}

#[test]
fn reviewed_landing_advances_subscribed_demos_and_products() {
    let (store, root) = seed("b3c-reviewed");
    // first an unreviewed change parks the reviewed faces
    store
        .org_follow_on_unreviewed_change("mod1", "ver2", "2.0.0")
        .unwrap();
    // review passes and ver2 lands: unified follow
    let outcomes = store
        .org_follow_on_reviewed_landing("mod1", "ver2", "2.0.0")
        .unwrap();
    assert_eq!(outcomes.len(), 6, "{outcomes:?}");
    for id in ["show_latest", "show_reviewed", "prod1"] {
        let o = outcome(&outcomes, id);
        assert_eq!(o.decision, FollowDecision::Advance, "{o:?}");
        assert_eq!(o.followed_version_id, "ver2");
        assert_eq!(o.pending_revision, "");
        assert_eq!(o.sync_state, "synced");
    }
    // frozen and fixed faces still hold, pending visible
    for (id, decision) in [
        ("show_frozen", FollowDecision::HoldFrozen),
        ("show_fixed", FollowDecision::HoldFixed),
        ("prod2", FollowDecision::HoldFixed),
    ] {
        let o = outcome(&outcomes, id);
        assert_eq!(o.decision, decision, "{o:?}");
        assert_eq!(o.followed_version_id, "ver1");
        assert_eq!(o.pending_revision, "2.0.0");
    }
    // the reviewed index's pin board (published face)
    // moved; the fixed pin did not
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let pin: String = conn
        .query_row(
            "SELECT version_id FROM module_index_pins WHERE index_id='idx_reviewed'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pin, "ver2");
    let fixed_pin: String = conn
        .query_row(
            "SELECT version_id FROM module_index_pins WHERE index_id='idx_fixed'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fixed_pin, "ver1");
    // a later reviewed landing advances again from the
    // recorded followed version (no rewind to baseline)
    let outcomes = store
        .org_follow_on_reviewed_landing("mod1", "ver3", "3.0.0")
        .unwrap();
    assert_eq!(outcome(&outcomes, "show_reviewed").followed_version_id, "ver3");
    let states = store.list_org_follow_states(None, None).unwrap();
    assert_eq!(states.len(), 6);
    assert!(states
        .iter()
        .filter(|s| s.sync_state == "synced")
        .all(|s| s.followed_revision == "3.0.0"));
}

#[test]
fn source_form_resolves_through_b3_mapping_when_present() {
    let (store, root) = seed("b3c-source");
    // no mapping table yet: the landing seat is a no-op
    let outcomes = store
        .org_follow_on_reviewed_landing_for_source("u1", "", "src-mod", "ver2", "2.0.0")
        .unwrap();
    assert!(outcomes.is_empty());
    // B3's mapping table in B3's shape, one adopted row
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE org_module_sources(id TEXT PRIMARY KEY, submitter_id TEXT NOT NULL,
           source_server TEXT NOT NULL DEFAULT '', source_module_id TEXT NOT NULL,
           landed_module_id TEXT NOT NULL, adopted_revision TEXT NOT NULL DEFAULT '',
           sync_state TEXT NOT NULL DEFAULT 'synced', created_ms INTEGER NOT NULL DEFAULT 0,
           updated_ms INTEGER NOT NULL DEFAULT 0,
           UNIQUE(submitter_id, source_server, source_module_id));
         INSERT INTO org_module_sources(id,submitter_id,source_server,source_module_id,landed_module_id,adopted_revision)
           VALUES('oms1','u1','','src-mod','mod1','2.0.0');",
    )
    .unwrap();
    drop(conn);
    let outcomes = store
        .org_follow_on_reviewed_landing_for_source("u1", "", "src-mod", "ver2", "2.0.0")
        .unwrap();
    assert_eq!(outcomes.len(), 6, "{outcomes:?}");
    assert_eq!(
        outcome(&outcomes, "show_reviewed").decision,
        FollowDecision::Advance
    );
    // an unknown source identity stays a no-op
    let outcomes = store
        .org_follow_on_reviewed_landing_for_source("u1", "", "nope", "ver3", "3.0.0")
        .unwrap();
    assert!(outcomes.is_empty());
}
