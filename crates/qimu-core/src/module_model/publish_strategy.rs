//! Publish strategy model (line B2, 我方新增 — no original
//! counterpart; user order 2026-12-19): the three-tier choice
//! a publisher makes at publish time for how a published
//! face (an index's pin board, and the showroom presentation
//! anchored on it) tracks its source afterwards.
//!
//! - `Latest` （始终最新）: the standing behaviour, unchanged.
//!   The published face resolves through the unified chain
//!   exactly as it always has — pinned identities follow the
//!   consumption tombstones, a trashed or purged target lands
//!   on the module's latest active formal version, and a
//!   fixed entry whose target is deleted or consumed by a
//!   draft subject converts to follow-latest in the branch
//!   heads. This tier is the default everywhere: an index
//!   with no stored policy, a submission that names no
//!   strategy, and every pre-B2 record all read as `Latest`,
//!   so nothing that exists changes behaviour.
//! - `Reviewed` （跟随审核版）: the published face advances
//!   only when a new submission passes review and lands —
//!   unreviewed source changes do not move it.
//! - `Frozen` （完全冻结）: the published face presents the
//!   actual presented list captured at publish time; later
//!   source changes (including a fixed target being deleted
//!   or merged — the convert-to-latest rule does not apply
//!   to this tier) do not move it.
//!
//! This module is the model only: the enum, its wire/storage
//! spellings, and the per-index policy record the publish
//! doors write. Capturing the presented list and making
//! each face honour the tier are sibling lines; they read
//! the policy through `get_index_publish_strategy` here.

use super::*;

/// One publish strategy tier. The storage/wire spellings are
/// `latest` / `reviewed` / `frozen`; `Latest` is the default
/// and the standing behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PublishStrategy {
    /// 始终最新 — the standing resolution behaviour.
    #[default]
    Latest,
    /// 跟随审核版 — advances only on a reviewed landing.
    Reviewed,
    /// 完全冻结 — presents the captured presented list.
    Frozen,
}

impl PublishStrategy {
    /// Every tier, in the order the publish dialog offers
    /// them (default first).
    pub const ALL: [PublishStrategy; 3] = [
        PublishStrategy::Latest,
        PublishStrategy::Reviewed,
        PublishStrategy::Frozen,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Latest => "latest",
            Self::Reviewed => "reviewed",
            Self::Frozen => "frozen",
        }
    }

    /// The dialog/face label for the tier.
    pub fn label(self) -> &'static str {
        match self {
            Self::Latest => "始终最新",
            Self::Reviewed => "跟随审核版",
            Self::Frozen => "完全冻结",
        }
    }

    /// Parse a storage/wire spelling. An absent or empty
    /// value is the default tier (pre-B2 records and callers
    /// that name no strategy); an unknown non-empty value is
    /// refused by name, never silently downgraded — a
    /// publisher who asked for a tier this build does not
    /// know must hear so, not publish as `Latest`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "" | "latest" => Ok(Self::Latest),
            "reviewed" => Ok(Self::Reviewed),
            "frozen" => Ok(Self::Frozen),
            other => Err(format!("未知的发布策略：{other}")),
        }
    }

    /// True for the default tier — the standing behaviour.
    pub fn is_default(self) -> bool {
        self == Self::Latest
    }
}

/// One index's stored publish policy: the tier chosen at
/// its last publish, and when that choice was written. An
/// index with no row has never named a tier and reads as
/// the default (`Latest`) — the row is only ever written
/// by a publish door carrying an explicit choice, so stock
/// indexes keep the standing behaviour untouched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexPublishPolicy {
    pub index_id: String,
    pub strategy: PublishStrategy,
    pub updated_ms: i64,
}

/// Read one index's publish strategy. No stored row — and
/// a stored spelling this build cannot parse, which only a
/// hand-edited database can produce — reads as the default
/// tier rather than failing every published-face read; the
/// write doors refuse unknown spellings up front
/// (`PublishStrategy::parse`), so a bad row is never one
/// this code wrote.
pub fn get_index_publish_strategy(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<PublishStrategy> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT strategy FROM module_index_publish_policy WHERE index_id=?1",
            params![index_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|value| PublishStrategy::parse(&value).ok())
        .unwrap_or_default())
}

/// Read one index's full policy record, or None when the
/// index never named a tier (the default applies).
pub fn get_index_publish_policy(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Option<IndexPublishPolicy>> {
    conn.query_row(
        "SELECT strategy,updated_ms FROM module_index_publish_policy WHERE index_id=?1",
        params![index_id],
        |r| {
            let raw: String = r.get(0)?;
            Ok(IndexPublishPolicy {
                index_id: index_id.to_string(),
                strategy: PublishStrategy::parse(&raw).unwrap_or_default(),
                updated_ms: r.get(1)?,
            })
        },
    )
    .optional()
}

/// Write one index's publish strategy (the publish doors'
/// seat): insert-or-replace the single policy row. Runs on
/// the caller's connection without transaction management,
/// so a landing can write the policy inside its own
/// transaction beside the pin-board freeze.
pub fn set_index_publish_strategy(
    conn: &Connection,
    index_id: &str,
    strategy: PublishStrategy,
) -> rusqlite::Result<()> {
    ensure_index_active(conn, index_id)?;
    conn.execute(
        "INSERT INTO module_index_publish_policy(index_id,strategy,updated_ms)
         VALUES(?1,?2,?3)
         ON CONFLICT(index_id) DO UPDATE SET strategy=excluded.strategy,
                                             updated_ms=excluded.updated_ms",
        params![index_id, strategy.as_str(), crate::auth::now_ms()],
    )?;
    Ok(())
}
