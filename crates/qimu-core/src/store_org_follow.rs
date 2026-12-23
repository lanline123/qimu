//! Reviewed-landing follow for subscribed faces (line B3c,
//! 2026-12-19; 我方新增 — no original counterpart): when an
//! enterprise (organization-landed) module gains a new
//! version through a review-approved landing — under the
//! 2026-12-20 upload model, the new version a local
//! modification upload adds to the module's chain, a
//! composed single-language-group version included; the
//! abolished upload intents never gated this — every face
//! subscribed to that module — showroom presentations
//! （演示） anchored on an index containing it, and products
//! （产品） whose materials reference such an index or one of
//! its versions — follows in one unified pass, respecting
//! the publish strategy chosen for the index (line B2's
//!判读点）:
//!
//! - `latest` （始终最新）: the standing behaviour — the face
//!   advances to the new version. This tier also advances
//!   on an unreviewed change, exactly as the unified
//!   resolution chain already presents it; that is what
//!   choosing `latest` means.
//! - `reviewed` （跟随审核版）: advances only on a
//!   review-approved landing. An unreviewed change does
//!   NOT move the face （未审不跟随）; it is recorded as the
//!   pending revision so the sync state stays visible.
//! - `frozen` （完全冻结）: never advances; the new revision
//!   is recorded as pending-but-held.
//! - A fixed entry (a follow-latest slot is the only
//!   advancing slot; a `module_version` product material
//!   pins one version identity) never advances under any
//!   tier — the slot semantics of the index model.
//!
//! Seam posture (B2's strategy table and B3's source
//! mapping land from sibling lines): the strategy is read
//! from `module_index_publish_policy` when that table
//! exists and reads as `latest` before it does, so this
//! line neither depends on nor duplicates B2's model; the
//! reviewed-landing entry point takes the landed module
//! identity B3's mapping produces, and the `*_for_source`
//! form resolves it through `org_module_sources` when
//! that table exists (no mapping table / no row = nothing
//! subscribed through a source identity yet, a no-op).
//! The follow ledger (`org_follow_state`) is additive and
//! created lazily by this module: one row per subscribed
//! face per module, carrying the followed version/revision,
//! any pending revision, and the sync state the faces
//! render （同步状态可见）. Advancing also moves the index's
//! pin board rows for the module (follow-latest pins only)
//! so the published face presents the followed version;
//! the working face's stored commits are never rewritten.

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// The publish-strategy spelling this seam判读s. Mirrors
/// line B2's storage spellings (`latest` / `reviewed` /
/// `frozen`); an absent or unknown spelling reads as the
/// default tier, matching B2's read posture for rows this
/// build did not write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FollowStrategy {
    #[default]
    Latest,
    Reviewed,
    Frozen,
}

impl FollowStrategy {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "reviewed" => Self::Reviewed,
            "frozen" => Self::Frozen,
            _ => Self::Latest,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Latest => "latest",
            Self::Reviewed => "reviewed",
            Self::Frozen => "frozen",
        }
    }
}

/// What one subscribed face does with a candidate new
/// version of its module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowDecision {
    /// Move the face to the candidate version now.
    Advance,
    /// Reviewed tier, candidate not review-approved yet:
    /// hold, record as pending （未审不跟随）.
    HoldPendingReview,
    /// Frozen tier: hold permanently.
    HoldFrozen,
    /// Fixed slot / pinned version identity: never moves.
    HoldFixed,
}

impl FollowDecision {
    /// The sync-state spelling stored and rendered.
    pub fn sync_state(self) -> &'static str {
        match self {
            Self::Advance => "synced",
            Self::HoldPendingReview => "pending_review",
            Self::HoldFrozen => "held_frozen",
            Self::HoldFixed => "held_fixed",
        }
    }
}

/// The判读 itself, pure: strategy tier × slot kind ×
/// whether the candidate arrived through a review-approved
/// landing. Fixed slots hold under every tier; frozen
/// holds always; reviewed advances only when reviewed;
/// latest advances either way (the standing chain).
pub fn decide_follow(
    strategy: FollowStrategy,
    entry_latest: bool,
    reviewed: bool,
) -> FollowDecision {
    if !entry_latest {
        return FollowDecision::HoldFixed;
    }
    match strategy {
        FollowStrategy::Frozen => FollowDecision::HoldFrozen,
        FollowStrategy::Reviewed if !reviewed => FollowDecision::HoldPendingReview,
        FollowStrategy::Reviewed | FollowStrategy::Latest => FollowDecision::Advance,
    }
}

/// The face label for a stored sync state.
pub fn org_follow_sync_label(sync_state: &str) -> &'static str {
    match sync_state {
        "synced" => "已同步",
        "pending_review" => "待审核通过后跟随",
        "held_frozen" => "已冻结，不跟随新版",
        "held_fixed" => "固定版本，不跟随新版",
        _ => "同步状态未知",
    }
}

/// One subscribed face's follow ledger row: which face
/// (`showroom` | `product`), through which index ('' for a
/// product material pinning a version directly), the
/// version/revision it currently follows, any newer
/// revision it is holding, and the visible sync state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgFollowStateRec {
    pub id: String,
    pub subscriber_kind: String,
    pub subscriber_id: String,
    /// Product material row, when the subscription is a
    /// product's; '' for showroom faces.
    pub material_id: String,
    pub index_id: String,
    pub module_id: String,
    pub strategy: String,
    pub followed_version_id: String,
    pub followed_revision: String,
    pub pending_version_id: String,
    pub pending_revision: String,
    pub sync_state: String,
    pub updated_ms: i64,
}

/// One face's outcome from a follow pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgFollowOutcome {
    pub subscriber_kind: String,
    pub subscriber_id: String,
    pub material_id: String,
    pub index_id: String,
    pub module_id: String,
    pub strategy: String,
    pub decision: FollowDecision,
    pub followed_version_id: String,
    pub pending_revision: String,
    pub sync_state: String,
}

struct Subscriber {
    kind: &'static str,
    subscriber_id: String,
    material_id: String,
    index_id: String,
    entry_latest: bool,
    baseline_version_id: String,
}

impl Store {
    fn org_follow_ensure_table(&self) -> SResult<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS org_follow_state(\
                   id TEXT PRIMARY KEY,\
                   subscriber_kind TEXT NOT NULL,\
                   subscriber_id TEXT NOT NULL,\
                   material_id TEXT NOT NULL DEFAULT '',\
                   index_id TEXT NOT NULL DEFAULT '',\
                   module_id TEXT NOT NULL,\
                   strategy TEXT NOT NULL DEFAULT 'latest',\
                   followed_version_id TEXT NOT NULL DEFAULT '',\
                   followed_revision TEXT NOT NULL DEFAULT '',\
                   pending_version_id TEXT NOT NULL DEFAULT '',\
                   pending_revision TEXT NOT NULL DEFAULT '',\
                   sync_state TEXT NOT NULL DEFAULT 'synced',\
                   updated_ms INTEGER NOT NULL DEFAULT 0,\
                   UNIQUE(subscriber_kind, subscriber_id, material_id, index_id, module_id));\
                 CREATE INDEX IF NOT EXISTS org_follow_state_by_module \
                   ON org_follow_state(module_id);",
            )
            .map_err(db_err)
    }

    fn org_follow_table_exists(&self, table: &str) -> SResult<bool> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                params![table],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(db_err)
    }

    /// The index's publish strategy at B2's判读点： the
    /// stored tier when B2's policy table exists, the
    /// default `latest` before it lands or when the index
    /// never named a tier.
    fn org_follow_strategy(&self, index_id: &str) -> SResult<FollowStrategy> {
        if index_id.is_empty()
            || !self.org_follow_table_exists("module_index_publish_policy")?
        {
            return Ok(FollowStrategy::Latest);
        }
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT strategy FROM module_index_publish_policy WHERE index_id=?1",
                params![index_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(raw.map(|v| FollowStrategy::parse(&v)).unwrap_or_default())
    }

    /// Every face subscribed to `module_id` through the
    /// standing references: showroom items anchored on an
    /// index whose main head carries the module, product
    /// materials referencing such an index, and product
    /// materials pinning one of the module's versions
    /// (fixed by construction).
    fn org_follow_subscribers(&self, module_id: &str) -> SResult<Vec<Subscriber>> {
        // (index_id, entry_latest, baseline version) for
        // every index head carrying the module; several
        // entries of one module in one index aggregate to
        // follow-latest when any slot follows latest.
        let mut indexes: Vec<(String, bool, String)> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT b.index_id, e.policy_json, e.version_id \
                     FROM module_index_branches b \
                     JOIN module_index_entries e ON e.commit_id = b.head_commit_id \
                     WHERE b.name='main' AND e.module_id=?1 \
                       AND NOT EXISTS (SELECT 1 FROM module_index_trash t \
                                       WHERE t.index_id=b.index_id) \
                     ORDER BY b.index_id, e.position",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![module_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (index_id, policy_json, version_id) in rows {
                let latest = crate::module_model::entry_policy_is_latest(&policy_json);
                match indexes.iter_mut().find(|(id, _, _)| *id == index_id) {
                    Some(slot) => slot.1 = slot.1 || latest,
                    None => indexes.push((index_id, latest, version_id)),
                }
            }
        }
        let mut out: Vec<Subscriber> = Vec::new();
        for (index_id, entry_latest, baseline) in &indexes {
            let mut stmt = self
                .conn
                .prepare(
                    // Local showrooms anchor a release id;
                    // reach them through the release link.
                    "SELECT id,created_ms FROM showroom WHERE canon_index_id=?1
                     UNION SELECT s.id,s.created_ms FROM showroom s
                     JOIN showroom_releases sr ON sr.showroom_id=s.id
                     JOIN module_index_release_tags t ON t.id=sr.release_id
                     WHERE t.index_id=?1
                     ORDER BY created_ms, id",
                )
                .map_err(db_err)?;
            let showrooms = stmt
                .query_map(params![index_id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            drop(stmt);
            for id in showrooms {
                out.push(Subscriber {
                    kind: "showroom",
                    subscriber_id: id,
                    material_id: String::new(),
                    index_id: index_id.clone(),
                    entry_latest: *entry_latest,
                    baseline_version_id: baseline.clone(),
                });
            }
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, product_id FROM product_materials \
                     WHERE ref_kind='module_index' AND ref_id=?1 ORDER BY created_ms, id",
                )
                .map_err(db_err)?;
            let materials = stmt
                .query_map(params![index_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            drop(stmt);
            for (material_id, product_id) in materials {
                out.push(Subscriber {
                    kind: "product",
                    subscriber_id: product_id,
                    material_id,
                    index_id: index_id.clone(),
                    entry_latest: *entry_latest,
                    baseline_version_id: baseline.clone(),
                });
            }
        }
        // Product materials pinning one version of the
        // module directly: a fixed identity, held under
        // every tier, but still recorded so its sync state
        // is visible beside the advancing faces.
        let mut stmt = self
            .conn
            .prepare(
                "SELECT m.id, m.product_id, m.ref_id FROM product_materials m \
                 JOIN module_versions v ON v.id = m.ref_id \
                 WHERE m.ref_kind='module_version' AND v.module_id=?1 \
                 ORDER BY m.created_ms, m.id",
            )
            .map_err(db_err)?;
        let pinned = stmt
            .query_map(params![module_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        for (material_id, product_id, version_id) in pinned {
            out.push(Subscriber {
                kind: "product",
                subscriber_id: product_id,
                material_id,
                index_id: String::new(),
                entry_latest: false,
                baseline_version_id: version_id,
            });
        }
        Ok(out)
    }

    /// One unified follow pass over every subscribed face
    /// of `module_id` for a candidate new version.
    /// `reviewed` is true only when the candidate arrived
    /// through a review-approved landing; an unreviewed
    /// candidate moves `latest` faces (the standing chain)
    /// and is merely recorded as pending on `reviewed`
    /// faces （未审不跟随）. Returns one outcome per face so
    /// the landing seat can report exactly who moved.
    pub fn org_follow_apply(
        &self,
        module_id: &str,
        new_version_id: &str,
        new_revision: &str,
        reviewed: bool,
    ) -> SResult<Vec<OrgFollowOutcome>> {
        self.org_follow_ensure_table()?;
        let subscribers = self.org_follow_subscribers(module_id)?;
        let now = now_ms();
        let mut outcomes = Vec::with_capacity(subscribers.len());
        for sub in subscribers {
            let strategy = self.org_follow_strategy(&sub.index_id)?;
            let decision = decide_follow(strategy, sub.entry_latest, reviewed);
            let prior: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT followed_version_id, followed_revision FROM org_follow_state \
                     WHERE subscriber_kind=?1 AND subscriber_id=?2 AND material_id=?3 \
                       AND index_id=?4 AND module_id=?5",
                    params![sub.kind, sub.subscriber_id, sub.material_id, sub.index_id, module_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            let (prior_version, prior_revision) =
                prior.unwrap_or_else(|| (sub.baseline_version_id.clone(), String::new()));
            let (followed_version, followed_revision, pending_version, pending_revision) =
                match decision {
                    FollowDecision::Advance => (
                        new_version_id.to_string(),
                        new_revision.to_string(),
                        String::new(),
                        String::new(),
                    ),
                    _ => (
                        prior_version,
                        prior_revision,
                        new_version_id.to_string(),
                        new_revision.to_string(),
                    ),
                };
            self.conn
                .execute(
                    "INSERT INTO org_follow_state(id, subscriber_kind, subscriber_id, material_id, index_id, module_id, strategy, followed_version_id, followed_revision, pending_version_id, pending_revision, sync_state, updated_ms) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) \
                     ON CONFLICT(subscriber_kind, subscriber_id, material_id, index_id, module_id) \
                     DO UPDATE SET strategy=excluded.strategy, \
                       followed_version_id=excluded.followed_version_id, \
                       followed_revision=excluded.followed_revision, \
                       pending_version_id=excluded.pending_version_id, \
                       pending_revision=excluded.pending_revision, \
                       sync_state=excluded.sync_state, updated_ms=excluded.updated_ms",
                    params![
                        new_id("ofs"),
                        sub.kind,
                        sub.subscriber_id,
                        sub.material_id,
                        sub.index_id,
                        module_id,
                        strategy.as_str(),
                        followed_version,
                        followed_revision,
                        pending_version,
                        pending_revision,
                        decision.sync_state(),
                        now
                    ],
                )
                .map_err(db_err)?;
            if decision == FollowDecision::Advance && !sub.index_id.is_empty() {
                self.org_follow_advance_pins(&sub.index_id, module_id, new_version_id)?;
            }
            outcomes.push(OrgFollowOutcome {
                subscriber_kind: sub.kind.to_string(),
                subscriber_id: sub.subscriber_id,
                material_id: sub.material_id,
                index_id: sub.index_id,
                module_id: module_id.to_string(),
                strategy: strategy.as_str().to_string(),
                decision,
                followed_version_id: followed_version,
                pending_revision,
                sync_state: decision.sync_state().to_string(),
            });
        }
        Ok(outcomes)
    }

    /// Move the index's pin-board rows for the module to
    /// the followed version — follow-latest pins only; a
    /// fixed pin keeps its identity under every tier.
    fn org_follow_advance_pins(
        &self,
        index_id: &str,
        module_id: &str,
        new_version_id: &str,
    ) -> SResult<()> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT position, policy_json FROM module_index_pins \
                 WHERE index_id=?1 AND module_id=?2",
            )
            .map_err(db_err)?;
        let pins = stmt
            .query_map(params![index_id, module_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        drop(stmt);
        for (position, policy_json) in pins {
            if crate::module_model::entry_policy_is_latest(&policy_json) {
                self.conn
                    .execute(
                        "UPDATE module_index_pins SET version_id=?3 \
                         WHERE index_id=?1 AND position=?2",
                        params![index_id, position, new_version_id],
                    )
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// The review-approved landing seat: the enterprise
    /// module's new version passed review and landed, so
    /// subscribed demos and products follow in one pass
    /// (respecting each index's publish strategy).
    pub fn org_follow_on_reviewed_landing(
        &self,
        landed_module_id: &str,
        new_version_id: &str,
        new_revision: &str,
    ) -> SResult<Vec<OrgFollowOutcome>> {
        self.org_follow_apply(landed_module_id, new_version_id, new_revision, true)
    }

    /// An unreviewed change to the enterprise module:
    /// recorded for visibility, never followed by a
    /// `reviewed`-tier face （未审不跟随）.
    pub fn org_follow_on_unreviewed_change(
        &self,
        module_id: &str,
        candidate_version_id: &str,
        candidate_revision: &str,
    ) -> SResult<Vec<OrgFollowOutcome>> {
        self.org_follow_apply(module_id, candidate_version_id, candidate_revision, false)
    }

    /// The reviewed-landing seat addressed by source
    /// identity (line B3's mapping): resolves the landed
    /// enterprise module through `org_module_sources` when
    /// that table exists, then runs the unified pass. No
    /// mapping table or no row yet = no-op, so the landing
    /// can call this before B3 lands and it starts working
    /// the moment the mapping does.
    pub fn org_follow_on_reviewed_landing_for_source(
        &self,
        submitter_id: &str,
        source_server: &str,
        source_module_id: &str,
        new_version_id: &str,
        new_revision: &str,
    ) -> SResult<Vec<OrgFollowOutcome>> {
        if !self.org_follow_table_exists("org_module_sources")? {
            return Ok(Vec::new());
        }
        let landed: Option<String> = self
            .conn
            .query_row(
                "SELECT landed_module_id FROM org_module_sources \
                 WHERE submitter_id=?1 AND source_server=?2 AND source_module_id=?3",
                params![submitter_id, source_server, source_module_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        match landed {
            Some(module_id) => {
                self.org_follow_on_reviewed_landing(&module_id, new_version_id, new_revision)
            }
            None => Ok(Vec::new()),
        }
    }

    /// The visible sync states, optionally narrowed to one
    /// face (`subscriber_kind`, `subscriber_id`) — the read
    /// face demo/product surfaces render beside the item.
    pub fn list_org_follow_states(
        &self,
        subscriber_kind: Option<&str>,
        subscriber_id: Option<&str>,
    ) -> SResult<Vec<OrgFollowStateRec>> {
        self.org_follow_ensure_table()?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, subscriber_kind, subscriber_id, material_id, index_id, module_id, strategy, followed_version_id, followed_revision, pending_version_id, pending_revision, sync_state, updated_ms \
                 FROM org_follow_state \
                 WHERE (?1 IS NULL OR subscriber_kind=?1) AND (?2 IS NULL OR subscriber_id=?2) \
                 ORDER BY subscriber_kind, subscriber_id, module_id, index_id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![subscriber_kind, subscriber_id], |r| {
                Ok(OrgFollowStateRec {
                    id: r.get(0)?,
                    subscriber_kind: r.get(1)?,
                    subscriber_id: r.get(2)?,
                    material_id: r.get(3)?,
                    index_id: r.get(4)?,
                    module_id: r.get(5)?,
                    strategy: r.get(6)?,
                    followed_version_id: r.get(7)?,
                    followed_revision: r.get(8)?,
                    pending_version_id: r.get(9)?,
                    pending_revision: r.get(10)?,
                    sync_state: r.get(11)?,
                    updated_ms: r.get(12)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }
}
