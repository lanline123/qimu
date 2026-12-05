//! Canonical module/version/page-group model.
//!
//! This is the replacement domain model. A module version is a first-class
//! object; language content is a member of that version, and each language
//! member owns exactly one ordered page group. The old unit/rendition/version
//! tables remain readable during the staged cut-over, but new features must
//! target these tables rather than extending the legacy shape.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    Draft,
    Formal,
}

impl VersionKind {
    pub fn as_str(self) -> &'static str {
        match self { Self::Draft => "draft", Self::Formal => "formal" }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleVersion {
    pub id: String,
    pub module_id: String,
    pub kind: VersionKind,
    /// Present only for formal versions. Editing a formal version does not
    /// alter this number; formalization is a separate operation.
    pub number: Option<String>,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageContent {
    pub id: String,
    pub version_id: String,
    pub language: String,
    pub page_group_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageGroup {
    pub id: String,
    pub language_content_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// A page occurrence has its own identity. Content hashes are metadata,
    /// never identity: equal content may be independently edited or reused.
    pub id: String,
    pub group_id: String,
    pub position: i64,
    pub content_hash: String,
    pub title: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionMergeRequest {
    pub subject_version_id: String,
    pub consumed_version_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionMergePlan {
    pub module_id: String,
    pub survivor_version_id: String,
    pub consumed_version_ids: Vec<String>,
    pub result_kind: VersionKind,
    pub result_number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionMergeOutcome {
    pub survivor_version_id: String,
    pub consumed_version_ids: Vec<String>,
    pub merged_language_count: usize,
    pub merged_page_count: usize,
}

/// Install the normalized model. Idempotent and safe to run on every open.
pub(crate) fn install(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS module_model_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_versions_v2 (
            id TEXT PRIMARY KEY,
            module_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('draft','formal')),
            number TEXT,
            created_ms INTEGER NOT NULL,
            CHECK((kind='draft' AND number IS NULL) OR
                  (kind='formal' AND number IS NOT NULL AND length(number)>0))
         );
         CREATE UNIQUE INDEX IF NOT EXISTS module_versions_v2_formal_number
            ON module_versions_v2(module_id, number) WHERE kind='formal';
         CREATE INDEX IF NOT EXISTS module_versions_v2_module
            ON module_versions_v2(module_id, created_ms);
         CREATE TABLE IF NOT EXISTS module_language_contents_v2 (
            id TEXT PRIMARY KEY,
            version_id TEXT NOT NULL REFERENCES module_versions_v2(id) ON DELETE CASCADE,
            language TEXT NOT NULL CHECK(length(language)>0),
            UNIQUE(version_id, language)
         );
         CREATE TABLE IF NOT EXISTS module_page_groups_v2 (
            id TEXT PRIMARY KEY,
            language_content_id TEXT NOT NULL UNIQUE
                REFERENCES module_language_contents_v2(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS module_pages_v2 (
            id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL REFERENCES module_page_groups_v2(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position>=0),
            content_hash TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            UNIQUE(group_id, position)
         );
         CREATE INDEX IF NOT EXISTS module_pages_v2_order
            ON module_pages_v2(group_id, position);
         CREATE TABLE IF NOT EXISTS module_page_group_correspondences_v2 (
            id TEXT PRIMARY KEY,
            left_group_id TEXT NOT NULL REFERENCES module_page_groups_v2(id) ON DELETE CASCADE,
            right_group_id TEXT NOT NULL REFERENCES module_page_groups_v2(id) ON DELETE CASCADE,
            relation TEXT NOT NULL DEFAULT 'corresponds',
            CHECK(left_group_id<>right_group_id),
            UNIQUE(left_group_id, right_group_id)
         );
         CREATE TABLE IF NOT EXISTS module_index_live_refs_v2 (
            id TEXT PRIMARY KEY,
            index_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            commit_id TEXT NOT NULL,
            entry_position INTEGER NOT NULL CHECK(entry_position>=0),
            version_id TEXT NOT NULL REFERENCES module_versions_v2(id) ON DELETE RESTRICT,
            policy_json TEXT NOT NULL DEFAULT '{}',
            UNIQUE(index_id, branch, commit_id, entry_position)
         );
         CREATE INDEX IF NOT EXISTS module_index_live_refs_v2_version
            ON module_index_live_refs_v2(version_id);
         INSERT INTO module_model_meta(key,value)
            VALUES('schema_version','1')
            ON CONFLICT(key) DO NOTHING;"
    )
}

/// Load a module version and reject malformed legacy-style combinations.
pub fn get_version(conn: &Connection, id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT id,module_id,kind,number,created_ms FROM module_versions_v2 WHERE id=?1",
        params![id],
        |r| {
            let kind: String = r.get(2)?;
            Ok(ModuleVersion {
                id: r.get(0)?,
                module_id: r.get(1)?,
                kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
                number: r.get(3)?,
                created_ms: r.get(4)?,
            })
        },
    ).optional()
}

/// Build and validate a merge plan without writing anything. The subject
/// determines the resulting identity, kind and (when formal) version number.
pub fn plan_merge(conn: &Connection, request: &VersionMergeRequest) -> rusqlite::Result<VersionMergePlan> {
    let subject = get_version(conn, &request.subject_version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if request.consumed_version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("merge requires at least one source".into()));
    }
    let mut consumed = Vec::new();
    for id in &request.consumed_version_ids {
        if id == &subject.id || consumed.contains(id) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate or self merge source".into()));
        }
        let source = get_version(conn, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if source.module_id != subject.module_id {
            return Err(rusqlite::Error::InvalidParameterName("versions must belong to the same module".into()));
        }
        consumed.push(id.clone());
    }
    Ok(VersionMergePlan {
        module_id: subject.module_id,
        survivor_version_id: subject.id,
        consumed_version_ids: consumed,
        result_kind: subject.kind,
        result_number: subject.number,
    })
}

/// Atomically merge language groups into the explicit subject version.
/// Source language groups are appended in request order; existing subject
/// pages stay first. Duplicate languages are combined into the same unique
/// page group. All index references to consumed versions are re-anchored
/// before source versions are deleted. Any error rolls back every mutation.
pub fn merge_versions(
    conn: &mut Connection,
    request: &VersionMergeRequest,
) -> rusqlite::Result<VersionMergeOutcome> {
    let tx = conn.transaction()?;
    let plan = plan_merge(&tx, request)?;
    let mut languages = 0usize;
    let mut pages = 0usize;

    for source_id in &plan.consumed_version_ids {
        let mut stmt = tx.prepare(
            "SELECT id,language FROM module_language_contents_v2 WHERE version_id=?1 ORDER BY language"
        )?;
        let source_langs = stmt.query_map(params![source_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
            .collect::<Result<Vec<_>,_>>()?;
        drop(stmt);

        for (source_language_id, language) in source_langs {
            let target_language: Option<(String,String)> = tx.query_row(
                "SELECT id,(SELECT id FROM module_page_groups_v2 WHERE language_content_id=module_language_contents_v2.id)
                 FROM module_language_contents_v2 WHERE version_id=?1 AND language=?2",
                params![plan.survivor_version_id, language],
                |r| Ok((r.get(0)?,r.get(1)?))
            ).optional()?;

            let source_group: String = tx.query_row(
                "SELECT id FROM module_page_groups_v2 WHERE language_content_id=?1",
                params![source_language_id], |r| r.get(0)
            )?;
            let target_group = if let Some((_, group_id)) = target_language {
                group_id
            } else {
                let new_language_id = format!("lc_{}", uuid_like_id());
                tx.execute(
                    "INSERT INTO module_language_contents_v2(id,version_id,language) VALUES(?1,?2,?3)",
                    params![new_language_id,plan.survivor_version_id,language]
                )?;
                let group_id = format!("pg_{}", uuid_like_id());
                tx.execute(
                    "INSERT INTO module_page_groups_v2(id,language_content_id) VALUES(?1,?2)",
                    params![group_id,new_language_id]
                )?;
                languages += 1;
                group_id
            };

            let start: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM module_pages_v2 WHERE group_id=?1",
                params![target_group], |r| r.get(0)
            )?;
            let mut page_stmt = tx.prepare(
                "SELECT id,position,content_hash,title,description FROM module_pages_v2 WHERE group_id=?1 ORDER BY position"
            )?;
            let source_pages = page_stmt.query_map(params![source_group], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,String>(4)?
            )))?.collect::<Result<Vec<_>,_>>()?;
            drop(page_stmt);

            for (page_id, _, hash, title, description) in source_pages {
                tx.execute(
                    "UPDATE module_pages_v2 SET group_id=?1,position=?2 WHERE id=?3",
                    params![target_group,start+pages as i64,page_id]
                )?;
                // Metadata is deliberately retained; positions are rewritten
                // sequentially in the target group's current ordering.
                let _ = (hash,title,description);
                pages += 1;
            }

            // Preserve language-group correspondence by re-pointing endpoints
            // to the surviving group; self-links and duplicates are discarded.
            tx.execute(
                "UPDATE OR IGNORE module_page_group_correspondences_v2
                 SET left_group_id=?1 WHERE left_group_id=?2 AND right_group_id<>?1",
                params![target_group,source_group]
            )?;
            tx.execute(
                "UPDATE OR IGNORE module_page_group_correspondences_v2
                 SET right_group_id=?1 WHERE right_group_id=?2 AND left_group_id<>?1",
                params![target_group,source_group]
            )?;
            tx.execute("DELETE FROM module_page_group_correspondences_v2 WHERE left_group_id=?1 OR right_group_id=?1",
                params![source_group])?;
            tx.execute("DELETE FROM module_page_groups_v2 WHERE id=?1",params![source_group])?;
            tx.execute("DELETE FROM module_language_contents_v2 WHERE id=?1",params![source_language_id])?;
        }
    }

    // Re-anchor all normalized live references before consuming source rows.
    for source_id in &plan.consumed_version_ids {
        tx.execute(
            "UPDATE module_index_live_refs_v2 SET version_id=?1 WHERE version_id=?2",
            params![plan.survivor_version_id,source_id]
        )?;
    }
    for source_id in &plan.consumed_version_ids {
        tx.execute("DELETE FROM module_versions_v2 WHERE id=?1",params![source_id])?;
    }
    tx.commit()?;
    Ok(VersionMergeOutcome {
        survivor_version_id: plan.survivor_version_id,
        consumed_version_ids: plan.consumed_version_ids,
        merged_language_count: languages,
        merged_page_count: pages,
    })
}

fn uuid_like_id() -> String {
    use std::time::{SystemTime,UNIX_EPOCH};
    let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{:032x}",n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_identity_and_language_group_constraints_are_database_enforced() {
        let conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO module_versions_v2 VALUES('draft-a','m','draft',NULL,1)",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents_v2 VALUES('lang-a','draft-a','zh')",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_language_contents_v2 VALUES('lang-b','draft-a','zh')",[]).is_err());
        conn.execute("INSERT INTO module_page_groups_v2 VALUES('group-a','lang-a')",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_page_groups_v2 VALUES('group-b','lang-a')",[]).is_err());
        conn.execute("INSERT INTO module_versions_v2 VALUES('formal-a','m','formal','1.1',2)",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_versions_v2 VALUES('formal-b','m','formal','1.1',3)",[]).is_err());
        conn.execute("INSERT INTO module_versions_v2 VALUES('draft-b','m','draft',NULL,4)",[]).unwrap();
    }
}
