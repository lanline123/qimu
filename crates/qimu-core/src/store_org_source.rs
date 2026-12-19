//! Enterprise standard-module source mapping (line B3,
//! 2026-12-19; 我方新增 — the relay model has no original
//! counterpart): when a submission package lands as
//! organization content, each manifest module is recorded
//! against the source it came from — source server, source
//! module id, and per page the source page id — together
//! with the revision the organization adopted and the sync
//! state of that adoption. The mapping is what gives an
//! enterprise module a stable identity across submissions:
//! a repeat submission of the same source module reuses the
//! landed enterprise module and its version chain instead
//! of minting a fresh module every time (the duplicate
//! landing that took the module count 2 → 4 on a re-submit).
//!
//! Under the 2026-12-20 upload model this mapping is the
//! whole targeting判读: the four upload intents are
//! abolished, a local modification upload always submits a
//! new version, and the mapping decides which enterprise
//! module's chain that version joins (a legacy client's
//! intent/target fields are ignored server-side). Editing
//! means drafting locally and submitting the draft as a
//! new version; the landing refuses a same-number changed
//! version instead of editing the published one in place.
//!
//! Identity key: (submitter, source server, source module
//! id). The submitter is part of the key because source ids
//! live in the submitter's local id space — two members can
//! hold unrelated modules under the same local id. The
//! source server distinguishes the same local id arriving
//! from different source libraries/servers ('' = the
//! submitter's own local library, the only channel that
//! exists today; federation channels name their server).
//!
//! The tables are additive (CREATE TABLE IF NOT EXISTS in
//! the store schema, no canonical schema-version bump, no
//! data deleted): a library that never landed a submission
//! simply carries two empty tables.

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// One source → enterprise-module mapping row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgModuleSourceRec {
    pub id: String,
    pub submitter_id: String,
    /// '' = the submitter's local library.
    pub source_server: String,
    /// The module id in the source's id space.
    pub source_module_id: String,
    /// The enterprise module this source landed as.
    pub landed_module_id: String,
    /// The newest formal revision (version number) the
    /// organization has adopted from this source.
    pub adopted_revision: String,
    /// synced | recreated — 'recreated' when the landed
    /// module had been deleted and a re-submission had to
    /// mint its replacement under the same source identity.
    pub sync_state: String,
    pub created_ms: i64,
    pub updated_ms: i64,
}

/// Normalize a package version number to the canonical
/// formal form landing stores ("1.0" → "1.0.0", the padding
/// `formalize_version_with_number` applies), or None when
/// the number is not a valid formal number at all — the
/// landing's formalize step then refuses it by name, as
/// before.
pub fn normalize_formal_number(number: &str) -> Option<String> {
    if let Ok(v) = crate::SemVer::parse(number) {
        return Some(v.to_string());
    }
    let trimmed = number.trim();
    let core = trimmed
        .strip_prefix('V')
        .or_else(|| trimmed.strip_prefix('v'))
        .unwrap_or(trimmed);
    if core.split('.').count() == 2 {
        crate::SemVer::parse(&format!("{core}.0"))
            .ok()
            .map(|v| v.to_string())
    } else {
        None
    }
}

impl Store {
    /// The standing source mapping for one source module,
    /// if a previous landing already adopted it.
    pub fn org_source_mapping(
        &self,
        submitter_id: &str,
        source_server: &str,
        source_module_id: &str,
    ) -> SResult<Option<OrgModuleSourceRec>> {
        self.conn
            .query_row(
                "SELECT id, submitter_id, source_server, source_module_id, landed_module_id, adopted_revision, sync_state, created_ms, updated_ms FROM org_module_sources WHERE submitter_id=?1 AND source_server=?2 AND source_module_id=?3",
                params![submitter_id, source_server, source_module_id],
                |r| {
                    Ok(OrgModuleSourceRec {
                        id: r.get(0)?,
                        submitter_id: r.get(1)?,
                        source_server: r.get(2)?,
                        source_module_id: r.get(3)?,
                        landed_module_id: r.get(4)?,
                        adopted_revision: r.get(5)?,
                        sync_state: r.get(6)?,
                        created_ms: r.get(7)?,
                        updated_ms: r.get(8)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// Record (or refresh) the source mapping after a
    /// landing adopted `landed_module_id` for this source.
    /// One row per source identity: a re-landing updates the
    /// adopted revision and sync state in place, never a
    /// second row. Runs inside the landing transaction.
    pub fn org_source_record(
        &self,
        submitter_id: &str,
        source_server: &str,
        source_module_id: &str,
        landed_module_id: &str,
        adopted_revision: &str,
        sync_state: &str,
    ) -> SResult<()> {
        let now = now_ms();
        match self.org_source_mapping(submitter_id, source_server, source_module_id)? {
            Some(existing) => {
                // The adopted revision only ever moves
                // forward: a package carrying older versions
                // than a previous adoption does not rewind
                // the recorded revision.
                let adopted = match (
                    crate::SemVer::parse(&existing.adopted_revision),
                    crate::SemVer::parse(adopted_revision),
                ) {
                    (Ok(old), Ok(new)) if old > new => existing.adopted_revision.clone(),
                    _ => adopted_revision.to_string(),
                };
                self.conn
                    .execute(
                        "UPDATE org_module_sources SET landed_module_id=?2, adopted_revision=?3, sync_state=?4, updated_ms=?5 WHERE id=?1",
                        params![existing.id, landed_module_id, adopted, sync_state, now],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "INSERT INTO org_module_sources(id, submitter_id, source_server, source_module_id, landed_module_id, adopted_revision, sync_state, created_ms, updated_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)",
                        params![
                            new_id("oms"),
                            submitter_id,
                            source_server,
                            source_module_id,
                            landed_module_id,
                            adopted_revision,
                            sync_state,
                            now
                        ],
                    )
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Record one adopted page's source identity: which
    /// source page (in which source module version and
    /// language group) the landed page entity came from.
    /// Keyed by the source identity, refreshed in place on
    /// a re-landing — the page half of the source mapping.
    /// A package page with no source page id (an older
    /// client) records nothing: the fingerprint remains
    /// its identity, exactly as before this mapping.
    #[allow(clippy::too_many_arguments)]
    pub fn org_source_record_page(
        &self,
        submitter_id: &str,
        source_server: &str,
        source_module_id: &str,
        source_version_id: &str,
        source_page_id: &str,
        language: &str,
        landed_module_id: &str,
        landed_version_id: &str,
        landed_page_id: &str,
        adopted_revision: &str,
    ) -> SResult<()> {
        if source_page_id.is_empty() {
            return Ok(());
        }
        self.conn
            .execute(
                "INSERT INTO org_module_source_pages(id, submitter_id, source_server, source_module_id, source_version_id, source_page_id, language, landed_module_id, landed_version_id, landed_page_id, adopted_revision, sync_state, updated_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'synced',?12) ON CONFLICT(submitter_id, source_server, source_module_id, source_version_id, source_page_id, language) DO UPDATE SET landed_module_id=excluded.landed_module_id, landed_version_id=excluded.landed_version_id, landed_page_id=excluded.landed_page_id, adopted_revision=excluded.adopted_revision, sync_state='synced', updated_ms=excluded.updated_ms",
                params![
                    new_id("omp"),
                    submitter_id,
                    source_server,
                    source_module_id,
                    source_version_id,
                    source_page_id,
                    language,
                    landed_module_id,
                    landed_version_id,
                    landed_page_id,
                    adopted_revision,
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Every source mapping a submitter holds — the read
    /// face later lines (follow policy, the submitter's
    /// server-cache conversion after approval)判别 against.
    /// (The upload-intent判别 this once anticipated is
    /// abolished by the 2026-12-20 model; the mapping
    /// itself is the targeting.)
    pub fn list_org_source_mappings(
        &self,
        submitter_id: &str,
    ) -> SResult<Vec<OrgModuleSourceRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, submitter_id, source_server, source_module_id, landed_module_id, adopted_revision, sync_state, created_ms, updated_ms FROM org_module_sources WHERE submitter_id=?1 ORDER BY created_ms, id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![submitter_id], |r| {
                Ok(OrgModuleSourceRec {
                    id: r.get(0)?,
                    submitter_id: r.get(1)?,
                    source_server: r.get(2)?,
                    source_module_id: r.get(3)?,
                    landed_module_id: r.get(4)?,
                    adopted_revision: r.get(5)?,
                    sync_state: r.get(6)?,
                    created_ms: r.get(7)?,
                    updated_ms: r.get(8)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }
}
