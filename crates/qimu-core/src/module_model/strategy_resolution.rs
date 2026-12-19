//! Publish-strategy resolution seam (line B2c, 我方新增 — no
//! original counterpart; user order 2026-12-19, 三发布策略）:
//! how the three presenting faces — 演示 (showroom), 产品引用
//! (product reference) and 分享 (share) — honour the tier a
//! publisher chose at publish time.
//!
//! The strategy model itself (the per-index policy record and
//! its publish doors) is sibling line B2, and capturing the
//! presented list is sibling line B2b; neither had landed when
//! this line was cut, so this module is deliberately a seam:
//!
//! - [`PublishStrategyTier`] mirrors B2's storage spellings
//!   (`latest` / `reviewed` / `frozen`) under a distinct name,
//!   so B2 landing later cannot collide with it; convergence
//!   then renames one side. Until B2 lands there is no policy
//!   table, [`index_publish_strategy_tier`] reads the default
//!   tier, and every face keeps the standing behaviour byte
//!   for byte.
//! - The reviewed / frozen presented list is read through the
//!   pin board (`module_index_pins`) — the list the last
//!   publish freeze captured. When B2b's freeze list lands it
//!   replaces that source behind
//!   `read_index_entries_resolved_for_surface` /
//!   `read_index_pins_resolved_for_surface` without the faces
//!   changing again.
//!
//! Tier semantics at resolution time, identical on all three
//! faces (the surface is carried for reporting and future
//! per-face divergence, never for a different verdict today):
//!
//! - `Latest` （始终最新）: the standing behaviour —
//!   follow-latest entries follow, fixed entries resolve
//!   through the consumption / recycle-bin chain, and a fixed
//!   target deleted or consumed by a draft subject converts
//!   to follow-latest in the branch heads.
//! - `Reviewed` （跟随审核版）: the face presents the last
//!   reviewed (published) list; unreviewed source changes —
//!   a newer formal version, a moved head — do not advance
//!   it. Only a new reviewed landing rewriting the list
//!   moves it. With no reviewed list yet, entries stand on
//!   their stored identity instead of advancing to latest.
//! - `Frozen` （完全冻结）: the face presents the captured
//!   list identities verbatim — no consumption following, no
//!   recycle-bin landing on latest, and the fixed-entry
//!   convert-to-latest rule does not apply (deletion and
//!   merge leave a frozen index's fixed entries fixed).

use super::*;

/// One publish strategy tier as resolution reads it. Storage
/// spellings match sibling line B2's model (`latest` /
/// `reviewed` / `frozen`); `Latest` is the default and the
/// standing behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PublishStrategyTier {
    /// 始终最新 — the standing resolution behaviour.
    #[default]
    Latest,
    /// 跟随审核版 — advances only on a reviewed landing.
    Reviewed,
    /// 完全冻结 — presents the captured list verbatim.
    Frozen,
}

impl PublishStrategyTier {
    /// Parse a storage/wire spelling. Absent, empty or
    /// unrecognised values read as the default tier: this is
    /// the read seam, and a face must never fail to present
    /// because a policy row names a tier this build predates
    /// (the write doors refuse unknown spellings up front).
    pub fn from_stored(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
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

/// A presenting face that must honour the publish strategy.
/// All three share one verdict today; the surface rides
/// along so a future per-face ruling lands in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategySurface {
    /// 演示 — the showroom / published face.
    Showroom,
    /// 产品引用 — a product material referencing an index.
    ProductRef,
    /// 分享 — a share snapshot / follow-latest detector.
    Share,
}

impl StrategySurface {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Showroom => "showroom",
            Self::ProductRef => "product_ref",
            Self::Share => "share",
        }
    }
}

/// What resolution should do with one entry under a tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyDirective {
    /// Standing behaviour: follow-latest follows, fixed
    /// resolves through the chain.
    Standing,
    /// Present this reviewed-list identity (through the
    /// chain: a reviewed target later deleted or consumed
    /// still lands somewhere live, as a non-frozen fixed
    /// entry does).
    ReviewedVersion(String),
    /// Present this captured identity verbatim: no chain,
    /// no recycle-bin landing, no conversion.
    FrozenVersion(String),
    /// No reviewed/frozen list covers this entry: stand on
    /// the stored identity rather than advancing to latest
    /// （未审不更新）. The chain still applies — standing
    /// still is not freezing.
    StandOnStored,
}

/// The one strategy verdict every face shares. `listed` is
/// the reviewed/frozen list's identity for this entry
/// position, when a list exists and covers it.
pub fn strategy_directive(
    tier: PublishStrategyTier,
    _surface: StrategySurface,
    listed: Option<&str>,
) -> StrategyDirective {
    match tier {
        PublishStrategyTier::Latest => StrategyDirective::Standing,
        PublishStrategyTier::Reviewed => match listed {
            Some(version_id) if !version_id.trim().is_empty() => {
                StrategyDirective::ReviewedVersion(version_id.to_string())
            }
            _ => StrategyDirective::StandOnStored,
        },
        PublishStrategyTier::Frozen => match listed {
            Some(version_id) if !version_id.trim().is_empty() => {
                StrategyDirective::FrozenVersion(version_id.to_string())
            }
            _ => StrategyDirective::StandOnStored,
        },
    }
}

/// Whether a fixed entry whose target is deleted or consumed
/// by a draft subject may convert to follow-latest in the
/// branch heads: every tier except `Frozen` （固定条目删/合并
/// 转保持最新仅非冻结）.
pub fn fixed_conversion_allowed(tier: PublishStrategyTier) -> bool {
    tier != PublishStrategyTier::Frozen
}

/// Read one index's publish strategy tier. The policy table
/// is sibling line B2's; until it lands (or for an index
/// that never named a tier) the default tier applies, so
/// stock behaviour is untouched. The table-existence probe
/// is what lets this seam land before the model.
pub fn index_publish_strategy_tier(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<PublishStrategyTier> {
    let table_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type='table' AND name='module_index_publish_policy')",
        [],
        |r| r.get(0),
    )?;
    if !table_exists {
        return Ok(PublishStrategyTier::default());
    }
    let raw: Option<String> = conn
        .query_row(
            "SELECT strategy FROM module_index_publish_policy WHERE index_id=?1",
            params![index_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|value| PublishStrategyTier::from_stored(&value))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACES: [StrategySurface; 3] = [
        StrategySurface::Showroom,
        StrategySurface::ProductRef,
        StrategySurface::Share,
    ];

    #[test]
    fn latest_is_the_standing_behaviour_on_every_face() {
        for surface in SURFACES {
            assert_eq!(
                strategy_directive(PublishStrategyTier::Latest, surface, Some("v9")),
                StrategyDirective::Standing,
                "{}",
                surface.as_str()
            );
            assert_eq!(
                strategy_directive(PublishStrategyTier::Latest, surface, None),
                StrategyDirective::Standing
            );
        }
    }

    #[test]
    fn reviewed_presents_the_reviewed_list_and_never_advances_unreviewed() {
        for surface in SURFACES {
            assert_eq!(
                strategy_directive(PublishStrategyTier::Reviewed, surface, Some("v1")),
                StrategyDirective::ReviewedVersion("v1".to_string())
            );
            // No reviewed list yet: stand still, do not
            // advance to the unreviewed latest.
            assert_eq!(
                strategy_directive(PublishStrategyTier::Reviewed, surface, None),
                StrategyDirective::StandOnStored
            );
            assert_eq!(
                strategy_directive(PublishStrategyTier::Reviewed, surface, Some("  ")),
                StrategyDirective::StandOnStored
            );
        }
    }

    #[test]
    fn frozen_presents_the_captured_list_verbatim() {
        for surface in SURFACES {
            assert_eq!(
                strategy_directive(PublishStrategyTier::Frozen, surface, Some("v1")),
                StrategyDirective::FrozenVersion("v1".to_string())
            );
            assert_eq!(
                strategy_directive(PublishStrategyTier::Frozen, surface, None),
                StrategyDirective::StandOnStored
            );
        }
    }

    #[test]
    fn fixed_conversion_is_forbidden_only_when_frozen() {
        assert!(fixed_conversion_allowed(PublishStrategyTier::Latest));
        assert!(fixed_conversion_allowed(PublishStrategyTier::Reviewed));
        assert!(!fixed_conversion_allowed(PublishStrategyTier::Frozen));
    }

    #[test]
    fn stored_spellings_parse_and_unknown_reads_as_default() {
        assert_eq!(
            PublishStrategyTier::from_stored("reviewed"),
            PublishStrategyTier::Reviewed
        );
        assert_eq!(
            PublishStrategyTier::from_stored(" Frozen "),
            PublishStrategyTier::Frozen
        );
        assert_eq!(
            PublishStrategyTier::from_stored("latest"),
            PublishStrategyTier::Latest
        );
        assert_eq!(
            PublishStrategyTier::from_stored(""),
            PublishStrategyTier::Latest
        );
        assert_eq!(
            PublishStrategyTier::from_stored("tier-from-the-future"),
            PublishStrategyTier::Latest
        );
    }

    #[test]
    fn tier_reads_default_before_the_policy_table_lands() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        // No module_index_publish_policy table in this build:
        // every index reads as the standing tier.
        assert_eq!(
            index_publish_strategy_tier(&conn, "any-index").unwrap(),
            PublishStrategyTier::Latest
        );
        // Once B2's table exists the seam reads it, and an
        // index with no row still defaults.
        conn.execute(
            "CREATE TABLE module_index_publish_policy(
                index_id TEXT PRIMARY KEY,
                strategy TEXT NOT NULL DEFAULT 'latest',
                updated_ms INTEGER NOT NULL DEFAULT 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_index_publish_policy(index_id,strategy,updated_ms)
             VALUES('idx-frozen','frozen',1),('idx-reviewed','reviewed',1)",
            [],
        )
        .unwrap();
        assert_eq!(
            index_publish_strategy_tier(&conn, "idx-frozen").unwrap(),
            PublishStrategyTier::Frozen
        );
        assert_eq!(
            index_publish_strategy_tier(&conn, "idx-reviewed").unwrap(),
            PublishStrategyTier::Reviewed
        );
        assert_eq!(
            index_publish_strategy_tier(&conn, "idx-unlisted").unwrap(),
            PublishStrategyTier::Latest
        );
    }
}
