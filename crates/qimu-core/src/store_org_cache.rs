//! Local cache identity after an approved submission
//! (line C, 2026-12-20; 我方新增 — the relay model has no
//! original counterpart): the user's upload model says a
//! local edit uploads as a NEW server version through
//! review, and once that review lands, the local copy the
//! package was built from stops being an independent local
//! original — it becomes the local cache of that server
//! version, same identity, read-only. Editing it means
//! creating a draft; submitting that draft (formalized)
//! lands as the next new version of the same enterprise
//! module, because the draft stays in the same local
//! module and the server's source mapping
//! (`store_org_source`, line B3) keys the enterprise
//! module on (submitter, source server, source module id).
//!
//! How the client knows: at send time it records a
//! PENDING conversion row per manifest version (submission
//! id + the exact page-fingerprint signature of the groups
//! the package carried — a package may carry a single
//! language group, the 只上传一个页面集 form). The
//! my-submissions sweep then reports the verdict: landed
//! converts the pending rows into cache marks, rejected /
//! expired drops them (the local copy stays an editable
//! original). A version whose content moved between send
//! and approval does NOT convert — freezing diverged
//! content under the server version's identity would lie
//! about what the server holds; it is reported as
//! diverged and stays editable, and the next submission
//! re-records it.
//!
//! The mark is per version, scoped to the language groups
//! the package carried: submitting only the en page set
//! freezes the en group, the zh group of the same version
//! stays locally editable until it too is submitted and
//! approved. The read-only gate lives in core's write
//! funnels (`ensure_*_not_org_cache` below, called from
//! `module_model::store_impl` and `page_ref_ops`), so no
//! face can edit through a side door; the editor face
//! diverts its open into draft creation instead of
//! refusing at save time.
//!
//! Tables are additive and created lazily (the
//! `org_follow_state` precedent): a library that never
//! submitted carries none of them, and the server store —
//! which never records a pending conversion — never marks
//! anything, so the guards are inert there.

use crate::auth::now_ms;
use crate::module_model::{ModuleVersion, VersionKind};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// The one refusal wording every cache gate speaks: what
/// happened, and the road that stays open.
pub const ORG_CACHE_READONLY: &str =
    "该版本已转为服务器版本缓存，只读不能直接修改；请创建草稿后修改，提交将成为同一企业模块的新版本";

/// One converted local version: the cache of the server
/// version its approved submission landed as.
/// `languages` is the comma-joined page sets the package
/// carried (the frozen groups); empty = every group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgCacheVersionRec {
    pub version_id: String,
    pub module_id: String,
    pub submission_id: String,
    pub landed_index_id: String,
    pub landed_showroom_id: String,
    /// The formal number the organization adopted.
    pub adopted_revision: String,
    pub languages: String,
    pub converted_ms: i64,
}

impl OrgCacheVersionRec {
    /// Whether `language`'s page group of this version is
    /// frozen cache (an empty language list freezes all).
    pub fn covers_language(&self, language: &str) -> bool {
        let language = language.trim().to_ascii_lowercase();
        self.languages.is_empty()
            || self
                .languages
                .split(',')
                .any(|l| l.trim().eq_ignore_ascii_case(&language))
    }
}

/// What one landed submission's conversion did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrgCacheConversion {
    /// Versions converted to server-version cache.
    pub converted: usize,
    /// Versions left editable because their content moved
    /// after the package was sent (or the version is gone):
    /// the local copy no longer is what the server holds.
    pub diverged: usize,
}

impl Store {
    fn org_cache_table_exists(&self, table: &str) -> SResult<bool> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                params![table],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(db_err)
    }

    fn ensure_org_cache_tables(&self) -> SResult<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS org_cache_pending(\
                   submission_id TEXT NOT NULL, version_id TEXT NOT NULL,\
                   module_id TEXT NOT NULL, number TEXT NOT NULL DEFAULT '',\
                   languages TEXT NOT NULL DEFAULT '', signature TEXT NOT NULL DEFAULT '',\
                   recorded_ms INTEGER NOT NULL DEFAULT 0,\
                   PRIMARY KEY(submission_id, version_id));\
                 CREATE TABLE IF NOT EXISTS org_cache_versions(\
                   version_id TEXT PRIMARY KEY, module_id TEXT NOT NULL,\
                   submission_id TEXT NOT NULL DEFAULT '',\
                   landed_index_id TEXT NOT NULL DEFAULT '',\
                   landed_showroom_id TEXT NOT NULL DEFAULT '',\
                   adopted_revision TEXT NOT NULL DEFAULT '',\
                   languages TEXT NOT NULL DEFAULT '',\
                   converted_ms INTEGER NOT NULL DEFAULT 0);\
                 CREATE TABLE IF NOT EXISTS org_cache_drafts(\
                   draft_version_id TEXT PRIMARY KEY,\
                   source_version_id TEXT NOT NULL, module_id TEXT NOT NULL,\
                   created_ms INTEGER NOT NULL DEFAULT 0);",
            )
            .map_err(db_err)
    }

    /// The page-fingerprint signature of the named language
    /// groups of one version, in group/page order — the
    /// identity a pending conversion compares against at
    /// approval time. `languages` empty signs every group.
    fn org_cache_signature(&self, version_id: &str, languages: &[String]) -> SResult<String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT l.language, r.position, COALESCE(c.fingerprint,'') \
                 FROM module_language_contents l \
                 JOIN module_page_groups g ON g.language_content_id=l.id \
                 JOIN module_page_references r ON r.group_id=g.id \
                 LEFT JOIN module_page_contents c ON c.page_id=r.page_id \
                 WHERE l.version_id=?1 ORDER BY l.language, r.position, r.id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![version_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut out = String::new();
        for (language, position, fingerprint) in rows {
            if !languages.is_empty()
                && !languages
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(&language))
            {
                continue;
            }
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                language.to_ascii_lowercase(),
                position,
                fingerprint
            ));
        }
        Ok(out)
    }

    /// Record the pending conversion of one just-sent
    /// submission package: every manifest version, the
    /// language groups it carried, and the fingerprint
    /// signature of exactly those groups as the manifest
    /// declares them. Called by the submitting client at
    /// send time; nothing is frozen yet — the local copy
    /// stays editable while review runs, and only the
    /// landed verdict converts it.
    pub fn record_org_cache_pending(
        &self,
        submission_id: &str,
        manifest: &CanonSubmissionManifest,
    ) -> SResult<()> {
        if submission_id.trim().is_empty() {
            return Ok(());
        }
        self.ensure_org_cache_tables()?;
        let now = now_ms();
        for v in &manifest.versions {
            let languages: Vec<String> = v
                .groups
                .iter()
                .map(|g| g.language.trim().to_ascii_lowercase())
                .collect();
            // Sign the live version over exactly the groups
            // the package carried, at send time: the
            // manifest was built from this same state
            // moments ago, and the approval-time comparison
            // then reads both sides in the one form.
            let signature = self.org_cache_signature(&v.id, &languages)?;
            self.conn
                .execute(
                    "INSERT INTO org_cache_pending(submission_id, version_id, module_id, number, languages, signature, recorded_ms) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7) \
                     ON CONFLICT(submission_id, version_id) DO UPDATE SET \
                       module_id=excluded.module_id, number=excluded.number, \
                       languages=excluded.languages, signature=excluded.signature, \
                       recorded_ms=excluded.recorded_ms",
                    params![
                        submission_id,
                        v.id,
                        v.module_id,
                        v.number,
                        languages.join(","),
                        signature,
                        now
                    ],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// The landed verdict for one submission: convert its
    /// pending versions into server-version cache marks.
    /// A version converts only while it still is what the
    /// package carried (same fingerprint signature over
    /// the submitted groups, still a formal version of the
    /// same module); a diverged or vanished version is
    /// left editable and counted, never frozen under an
    /// identity its content no longer matches. Idempotent:
    /// a second call finds no pending rows and converts
    /// nothing. An unknown submission (sent from another
    /// machine, or before this build recorded pendings)
    /// converts nothing — the caller cannot name the local
    /// versions without the manifest.
    pub fn convert_org_cache_submission(
        &self,
        submission_id: &str,
        landed_index_id: &str,
        landed_showroom_id: &str,
    ) -> SResult<OrgCacheConversion> {
        let mut outcome = OrgCacheConversion::default();
        if !self.org_cache_table_exists("org_cache_pending")? {
            return Ok(outcome);
        }
        let pending = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT version_id, module_id, number, languages, signature \
                     FROM org_cache_pending WHERE submission_id=?1",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![submission_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        if pending.is_empty() {
            return Ok(outcome);
        }
        self.ensure_org_cache_tables()?;
        let now = now_ms();
        for (version_id, module_id, number, languages, signature) in pending {
            let language_list: Vec<String> = languages
                .split(',')
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            let standing = self.get_module_version(&version_id)?;
            let matches = match &standing {
                Some(v) => {
                    v.module_id == module_id
                        && v.kind == VersionKind::Formal
                        && v.trashed_ms.is_none()
                        && self.org_cache_signature(&version_id, &language_list)? == signature
                }
                None => false,
            };
            if matches {
                // A repeat conversion (the same version
                // submitted again as a newer revision)
                // refreshes the mark in place and widens
                // the frozen groups to the union — a group
                // once adopted stays cache.
                let merged_languages = match self.org_cache_version(&version_id)? {
                    Some(prior) if !prior.languages.is_empty() && !languages.is_empty() => {
                        let mut all: Vec<String> = prior
                            .languages
                            .split(',')
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect();
                        for l in &language_list {
                            if !all.iter().any(|x| x.eq_ignore_ascii_case(l)) {
                                all.push(l.clone());
                            }
                        }
                        all.join(",")
                    }
                    Some(prior) if prior.languages.is_empty() => String::new(),
                    _ => languages.clone(),
                };
                self.conn
                    .execute(
                        "INSERT INTO org_cache_versions(version_id, module_id, submission_id, landed_index_id, landed_showroom_id, adopted_revision, languages, converted_ms) \
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8) \
                         ON CONFLICT(version_id) DO UPDATE SET \
                           module_id=excluded.module_id, submission_id=excluded.submission_id, \
                           landed_index_id=excluded.landed_index_id, \
                           landed_showroom_id=excluded.landed_showroom_id, \
                           adopted_revision=excluded.adopted_revision, \
                           languages=excluded.languages, converted_ms=excluded.converted_ms",
                        params![
                            version_id,
                            module_id,
                            submission_id,
                            landed_index_id,
                            landed_showroom_id,
                            number,
                            merged_languages,
                            now
                        ],
                    )
                    .map_err(db_err)?;
                outcome.converted += 1;
            } else {
                outcome.diverged += 1;
            }
        }
        self.conn
            .execute(
                "DELETE FROM org_cache_pending WHERE submission_id=?1",
                params![submission_id],
            )
            .map_err(db_err)?;
        Ok(outcome)
    }

    /// The rejected / expired verdict: drop the pending
    /// conversion; the local copy was never frozen and
    /// stays an editable original.
    pub fn drop_org_cache_pending(&self, submission_id: &str) -> SResult<()> {
        if self.org_cache_table_exists("org_cache_pending")? {
            self.conn
                .execute(
                    "DELETE FROM org_cache_pending WHERE submission_id=?1",
                    params![submission_id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// The cache mark of one version, if it converted.
    pub fn org_cache_version(
        &self,
        version_id: &str,
    ) -> SResult<Option<OrgCacheVersionRec>> {
        if !self.org_cache_table_exists("org_cache_versions")? {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT version_id, module_id, submission_id, landed_index_id, \
                        landed_showroom_id, adopted_revision, languages, converted_ms \
                 FROM org_cache_versions WHERE version_id=?1",
                params![version_id],
                |r| {
                    Ok(OrgCacheVersionRec {
                        version_id: r.get(0)?,
                        module_id: r.get(1)?,
                        submission_id: r.get(2)?,
                        landed_index_id: r.get(3)?,
                        landed_showroom_id: r.get(4)?,
                        adopted_revision: r.get(5)?,
                        languages: r.get(6)?,
                        converted_ms: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    pub fn is_org_cache_version(&self, version_id: &str) -> SResult<bool> {
        Ok(self.org_cache_version(version_id)?.is_some())
    }

    /// Every cache mark of one module (the #31 face's
    /// badge source).
    pub fn list_org_cache_versions(
        &self,
        module_id: &str,
    ) -> SResult<Vec<OrgCacheVersionRec>> {
        if !self.org_cache_table_exists("org_cache_versions")? {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT version_id, module_id, submission_id, landed_index_id, \
                        landed_showroom_id, adopted_revision, languages, converted_ms \
                 FROM org_cache_versions WHERE module_id=?1 ORDER BY converted_ms, version_id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![module_id], |r| {
                Ok(OrgCacheVersionRec {
                    version_id: r.get(0)?,
                    module_id: r.get(1)?,
                    submission_id: r.get(2)?,
                    landed_index_id: r.get(3)?,
                    landed_showroom_id: r.get(4)?,
                    adopted_revision: r.get(5)?,
                    languages: r.get(6)?,
                    converted_ms: r.get(7)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Create the editable draft of a cache version: an
    /// INDEPENDENT copy (page entities forked, so editing
    /// the draft can never rewrite the cache through a
    /// shared entity) in the SAME module — the identity
    /// retention the next submission depends on: the
    /// package's source module id is unchanged, so the
    /// server's source mapping lands the formalized draft
    /// as the next version of the same enterprise module.
    /// The lineage row records which cache version the
    /// draft was born from.
    pub fn create_draft_from_org_cache(
        &mut self,
        version_id: &str,
    ) -> SResult<ModuleVersion> {
        let mark = self
            .org_cache_version(version_id)?
            .ok_or_else(|| "该版本不是服务器版本缓存，不能按缓存建草稿".to_string())?;
        let draft = self.independent_version_copy(version_id, &mark.module_id)?;
        self.ensure_org_cache_tables()?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO org_cache_drafts(draft_version_id, source_version_id, module_id, created_ms) VALUES(?1,?2,?3,?4)",
                params![draft.id, version_id, mark.module_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(draft)
    }

    /// The cache version a draft was created from, if it
    /// was born through `create_draft_from_org_cache`.
    pub fn org_cache_draft_source(&self, draft_version_id: &str) -> SResult<Option<String>> {
        if !self.org_cache_table_exists("org_cache_drafts")? {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT source_version_id FROM org_cache_drafts WHERE draft_version_id=?1",
                params![draft_version_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)
    }

    /// Forget a version's cache identity (its physical
    /// purge): the mark must not outlive the version and
    /// freeze a future id reuse.
    pub fn forget_org_cache_version(&self, version_id: &str) -> SResult<()> {
        if self.org_cache_table_exists("org_cache_versions")? {
            self.conn
                .execute(
                    "DELETE FROM org_cache_versions WHERE version_id=?1",
                    params![version_id],
                )
                .map_err(db_err)?;
        }
        if self.org_cache_table_exists("org_cache_drafts")? {
            self.conn
                .execute(
                    "DELETE FROM org_cache_drafts WHERE draft_version_id=?1",
                    params![version_id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    // ---- the read-only gate (core write funnels) ----

    /// Refuse a direct edit of a cache version. `language`
    /// names the page group being edited when the funnel
    /// knows it (only that group's freeze applies); None
    /// is a whole-version edit, refused when any group is
    /// frozen.
    pub fn ensure_version_not_org_cache(
        &self,
        version_id: &str,
        language: Option<&str>,
    ) -> SResult<()> {
        if let Some(mark) = self.org_cache_version(version_id)? {
            let frozen = match language {
                Some(language) => mark.covers_language(language),
                None => true,
            };
            if frozen {
                return Err(ORG_CACHE_READONLY.to_string());
            }
        }
        Ok(())
    }

    /// Refuse an entity-level edit (content / notes /
    /// metadata) of a page a frozen group references: the
    /// shared entity IS the cache's content, so rewriting
    /// it from any referencing version rewrites the cache.
    /// A fork-scope edit that repoints a non-cache
    /// reference never reaches here (the funnel checks the
    /// reference instead).
    pub fn ensure_page_not_org_cache(&self, page_id: &str) -> SResult<()> {
        if !self.org_cache_table_exists("org_cache_versions")? {
            return Ok(());
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT cv.languages, l.language FROM org_cache_versions cv \
                 JOIN module_language_contents l ON l.version_id=cv.version_id \
                 JOIN module_page_groups g ON g.language_content_id=l.id \
                 JOIN module_page_references r ON r.group_id=g.id \
                 WHERE r.page_id=?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        for (languages, language) in rows {
            let mark = OrgCacheVersionRec {
                version_id: String::new(),
                module_id: String::new(),
                submission_id: String::new(),
                landed_index_id: String::new(),
                landed_showroom_id: String::new(),
                adopted_revision: String::new(),
                languages,
                converted_ms: 0,
            };
            if mark.covers_language(&language) {
                return Err(ORG_CACHE_READONLY.to_string());
            }
        }
        Ok(())
    }

    /// The scoped page edit's gate (line B1 scopes):
    /// UpdateAll rewrites the shared entity, so a page any
    /// frozen group references refuses; CurrentPositionOnly
    /// forks — only the named reference moves, so only a
    /// reference standing in a frozen group refuses, and
    /// editing a draft that shares the entity stays open;
    /// PendingPublish records against the entity/reference
    /// for a later publish, judged like UpdateAll unless a
    /// non-cache reference names its home.
    pub fn ensure_page_edit_not_org_cache(
        &self,
        page_id: &str,
        reference_id: Option<&str>,
        scope: crate::module_model::PageEditScope,
    ) -> SResult<()> {
        use crate::module_model::PageEditScope;
        match scope {
            PageEditScope::UpdateAll => self.ensure_page_not_org_cache(page_id),
            PageEditScope::CurrentPositionOnly => match reference_id {
                Some(reference_id) => self.ensure_reference_not_org_cache(reference_id),
                None => self.ensure_page_not_org_cache(page_id),
            },
            PageEditScope::PendingPublish => match reference_id {
                Some(reference_id) => self.ensure_reference_not_org_cache(reference_id),
                None => self.ensure_page_not_org_cache(page_id),
            },
        }
    }

    /// Refuse a reference-level edit (delete / move /
    /// reorder / fork-repoint) standing in a frozen group.
    pub fn ensure_reference_not_org_cache(&self, reference_id: &str) -> SResult<()> {
        if let Some(version) = self.get_module_version_for_page_reference(reference_id)? {
            let language = self
                .conn
                .query_row(
                    "SELECT l.language FROM module_page_references r \
                     JOIN module_page_groups g ON g.id=r.group_id \
                     JOIN module_language_contents l ON l.id=g.language_content_id \
                     WHERE r.id=?1",
                    params![reference_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(db_err)?;
            self.ensure_version_not_org_cache(&version.id, language.as_deref())?;
        }
        Ok(())
    }

    /// Refuse a group-level edit (paste into / reorder)
    /// of a frozen page group.
    pub fn ensure_group_not_org_cache(&self, group_id: &str) -> SResult<()> {
        if !self.org_cache_table_exists("org_cache_versions")? {
            return Ok(());
        }
        let row = self
            .conn
            .query_row(
                "SELECT l.version_id, l.language FROM module_page_groups g \
                 JOIN module_language_contents l ON l.id=g.language_content_id \
                 WHERE g.id=?1",
                params![group_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        if let Some((version_id, language)) = row {
            self.ensure_version_not_org_cache(&version_id, Some(&language))?;
        }
        Ok(())
    }
}
