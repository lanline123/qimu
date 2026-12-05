//! Canonical module/version/page-group model.
//!
//! This is the replacement domain model. A module version is a first-class
//! object; language content is a member of that version, and each language
//! member owns exactly one ordered page group. No legacy unit/rendition/version compatibility model is maintained.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub description: String,
    pub group_id: String,
    pub folder_id: String,
    pub created_ms: i64,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionMergeOutcome {
    pub survivor_version_id: String,
    pub consumed_version_ids: Vec<String>,
    pub merged_language_count: usize,
    pub merged_page_count: usize,
}

/// Install the canonical normalized model. Idempotent and safe to run on every open.
pub(crate) fn install(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS module_model_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );"
    )?;
    let installed: Option<String> = conn.query_row(
        "SELECT value FROM module_model_meta WHERE key='schema_version'",
        [],
        |r| r.get(0),
    ).optional()?;
    if installed.as_deref().is_some_and(|v| v.parse::<i64>().ok() != Some(SCHEMA_VERSION)) {
        // This is a development-only model. There is intentionally no
        // compatibility migration: discard the previous canonical schema
        // and rebuild it at the current version.
        conn.execute_batch(
            "DROP TABLE IF EXISTS module_index_entries;
             DROP TABLE IF EXISTS module_index_commits;
             DROP TABLE IF EXISTS module_index_branches;
             DROP TABLE IF EXISTS module_indexes;
             DROP TABLE IF EXISTS module_page_group_correspondences;
             DROP TABLE IF EXISTS module_pages;
             DROP TABLE IF EXISTS module_page_groups;
             DROP TABLE IF EXISTS module_language_contents;
             DROP TABLE IF EXISTS module_version_consumptions;
             DROP TABLE IF EXISTS module_versions;
             DROP TABLE IF EXISTS modules;"
        )?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS module_model_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS modules (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_versions (
            id TEXT PRIMARY KEY,
            module_id TEXT NOT NULL REFERENCES modules(id) ON DELETE RESTRICT,
            kind TEXT NOT NULL CHECK(kind IN ('draft','formal')),
            number TEXT,
            created_ms INTEGER NOT NULL,
            CHECK((kind='draft' AND number IS NULL) OR
                  (kind='formal' AND number IS NOT NULL AND length(number)>0))
         );
         CREATE UNIQUE INDEX IF NOT EXISTS module_versions_formal_number
            ON module_versions(module_id, number) WHERE kind='formal';
         CREATE INDEX IF NOT EXISTS module_versions_module
            ON module_versions(module_id, created_ms);
         CREATE TABLE IF NOT EXISTS module_version_consumptions (
            version_id TEXT PRIMARY KEY REFERENCES module_versions(id) ON DELETE RESTRICT,
            survivor_version_id TEXT NOT NULL REFERENCES module_versions(id) ON DELETE RESTRICT,
            consumed_ms INTEGER NOT NULL,
            CHECK(version_id<>survivor_version_id)
         );
         CREATE INDEX IF NOT EXISTS module_version_consumptions_survivor
            ON module_version_consumptions(survivor_version_id);
         CREATE TABLE IF NOT EXISTS module_language_contents (
            id TEXT PRIMARY KEY,
            version_id TEXT NOT NULL REFERENCES module_versions(id) ON DELETE CASCADE,
            language TEXT NOT NULL CHECK(length(language)>0),
            UNIQUE(version_id, language)
         );
         CREATE TABLE IF NOT EXISTS module_page_groups (
            id TEXT PRIMARY KEY,
            language_content_id TEXT NOT NULL UNIQUE
                REFERENCES module_language_contents(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS module_pages (
            id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL REFERENCES module_page_groups(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position>=0),
            content_hash TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            UNIQUE(group_id, position)
         );
         CREATE INDEX IF NOT EXISTS module_pages_order
            ON module_pages(group_id, position);
         CREATE TABLE IF NOT EXISTS module_page_group_correspondences (
            id TEXT PRIMARY KEY,
            left_group_id TEXT NOT NULL REFERENCES module_page_groups(id) ON DELETE CASCADE,
            right_group_id TEXT NOT NULL REFERENCES module_page_groups(id) ON DELETE CASCADE,
            relation TEXT NOT NULL DEFAULT 'corresponds',
            CHECK(left_group_id<>right_group_id),
            UNIQUE(left_group_id, right_group_id)
         );
         CREATE TABLE IF NOT EXISTS module_indexes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_index_branches (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            head_commit_id TEXT,
            created_ms INTEGER NOT NULL,
            PRIMARY KEY(index_id,name)
         );
         CREATE TABLE IF NOT EXISTS module_index_commits (
            id TEXT PRIMARY KEY,
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            branch TEXT NOT NULL,
            parent_commit_id TEXT,
            author TEXT NOT NULL,
            message TEXT NOT NULL,
            created_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS module_index_commits_branch
            ON module_index_commits(index_id,branch,created_ms);
         CREATE TABLE IF NOT EXISTS module_index_entries (
            commit_id TEXT NOT NULL REFERENCES module_index_commits(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position>=0),
            module_id TEXT NOT NULL,
            version_id TEXT NOT NULL REFERENCES module_versions(id) ON DELETE RESTRICT,
            language TEXT NOT NULL DEFAULT '',
            policy_json TEXT NOT NULL DEFAULT '{}',
            entry_json TEXT NOT NULL DEFAULT '{}',
            PRIMARY KEY(commit_id,position)
         );
         CREATE INDEX IF NOT EXISTS module_index_entries_version
            ON module_index_entries(version_id);
         "
    )?;
    conn.execute(
        "INSERT INTO module_model_meta(key,value) VALUES('schema_version',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}





#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndex {
    pub id: String,
    pub name: String,
    pub group_id: String,
    pub folder_id: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexEntry {
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
    pub entry_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexCommit {
    pub id: String,
    pub index_id: String,
    pub branch: String,
    pub parent_commit_id: Option<String>,
    pub author: String,
    pub message: String,
    pub created_ms: i64,
}

/// Create a module in an authorization group. Module identity is stable across versions.
pub fn create_module_in_group(
    conn: &Connection,
    name: &str,
    description: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<Module> {
    let name = name.trim();
    let group_id = group_id.trim();
    if name.is_empty() || group_id.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name and group are required".into()));
    }
    let module = Module {
        id: crate::auth::new_id("mod"),
        name: name.to_string(),
        description: description.to_string(),
        group_id: group_id.to_string(),
        folder_id: folder_id.trim().to_string(),
        created_ms: crate::auth::now_ms(),
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id,module.name,module.description,module.group_id,module.folder_id,module.created_ms],
    )?;
    Ok(module)
}

/// Convenience constructor for internal/test modules without an organization scope.
pub fn create_module(
    conn: &Connection,
    name: &str,
    description: &str,
) -> rusqlite::Result<Module> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name is required".into()));
    }
    let module = Module {
        id: crate::auth::new_id("mod"),
        name: name.to_string(),
        description: description.to_string(),
        group_id: String::new(),
        folder_id: String::new(),
        created_ms: crate::auth::now_ms(),
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id,module.name,module.description,module.group_id,module.folder_id,module.created_ms],
    )?;
    Ok(module)
}

/// Load a module by its stable identity.
pub fn get_module(conn: &Connection, module_id: &str) -> rusqlite::Result<Option<Module>> {
    conn.query_row(
        "SELECT id,name,description,group_id,folder_id,created_ms FROM modules WHERE id=?1",
        params![module_id],
        |r| Ok(Module {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            group_id: r.get(3)?,
            folder_id: r.get(4)?,
            created_ms: r.get(5)?,
        }),
    ).optional()
}

/// List modules by creation order.
pub fn list_modules(conn: &Connection) -> rusqlite::Result<Vec<Module>> {
    let mut stmt = conn.prepare(
        "SELECT id,name,description,group_id,folder_id,created_ms FROM modules ORDER BY created_ms,id"
    )?;
    let rows = stmt.query_map([], |r| Ok(Module {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        group_id: r.get(3)?,
        folder_id: r.get(4)?,
        created_ms: r.get(5)?,
    }))?;
    rows.collect()
}

/// Update the module's display metadata without changing its identity or versions.
pub fn update_module(
    conn: &Connection,
    module_id: &str,
    name: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("module name is required".into()));
    }
    let changed = conn.execute(
        "UPDATE modules SET name=?2,description=?3 WHERE id=?1",
        params![module_id,name,description],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Create an independent draft or formal module version.
pub fn create_version(
    conn: &Connection,
    module_id: &str,
    kind: VersionKind,
    number: Option<&str>,
) -> rusqlite::Result<ModuleVersion> {
    let normalized_number = match kind {
        VersionKind::Draft => {
            if number.is_some() {
                return Err(rusqlite::Error::InvalidParameterName("draft versions cannot carry a number".into()));
            }
            None
        }
        VersionKind::Formal => {
            let value = number.filter(|v| !v.trim().is_empty())
                .ok_or_else(|| rusqlite::Error::InvalidParameterName("formal versions require a number".into()))?;
            Some(value.trim().to_string())
        }
    };
    let id = crate::auth::new_id("mv");
    let created_ms = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_versions(id,module_id,kind,number,created_ms) VALUES(?1,?2,?3,?4,?5)",
        params![id,module_id,kind.as_str(),normalized_number,created_ms]
    )?;
    Ok(ModuleVersion { id,module_id:module_id.to_string(),kind,number:normalized_number,created_ms })
}

/// List the independent language contents owned by a module version.
pub fn list_languages(conn: &Connection, version_id: &str) -> rusqlite::Result<Vec<LanguageContent>> {
    let mut stmt = conn.prepare(
        "SELECT l.id,l.version_id,l.language,g.id
         FROM module_language_contents l
         JOIN module_page_groups g ON g.language_content_id=l.id
         WHERE l.version_id=?1 ORDER BY l.language"
    )?;
    let rows = stmt.query_map(params![version_id], |r| Ok(LanguageContent {
        id: r.get(0)?,
        version_id: r.get(1)?,
        language: r.get(2)?,
        page_group_id: r.get(3)?,
    }))?;
    rows.collect()
}

/// Ensure the one and only language content/page group for this version.
pub fn ensure_language_group(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<(LanguageContent,PageGroup)> {
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("language is required".into()));
    }
    if resolve_version_id(conn, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName("cannot edit a consumed version".into()));
    }
    let proposed_language_id = crate::auth::new_id("lc");
    conn.execute(
        "INSERT INTO module_language_contents(id,version_id,language) VALUES(?1,?2,?3)
         ON CONFLICT(version_id,language) DO NOTHING",
        params![proposed_language_id,version_id,language],
    )?;
    let language_id: String = conn.query_row(
        "SELECT id FROM module_language_contents WHERE version_id=?1 AND language=?2",
        params![version_id,language],
        |r| r.get(0),
    )?;
    let proposed_group_id = crate::auth::new_id("pg");
    conn.execute(
        "INSERT INTO module_page_groups(id,language_content_id) VALUES(?1,?2)
         ON CONFLICT(language_content_id) DO NOTHING",
        params![proposed_group_id,language_id],
    )?;
    let group_id: String = conn.query_row(
        "SELECT id FROM module_page_groups WHERE language_content_id=?1",
        params![language_id],
        |r| r.get(0),
    )?;
    Ok((
        LanguageContent{id:language_id.clone(),version_id:version_id.to_string(),language,page_group_id:group_id.clone()},
        PageGroup{id:group_id,language_content_id:language_id}
    ))
}

/// Append a page to the unique page group for one version language.
pub fn append_page(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<Page> {
    let tx=conn.transaction()?;
    let (_,group)=ensure_language_group(&tx,version_id,language)?;
    let position: i64=tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_pages WHERE group_id=?1",
        params![group.id],|r|r.get(0)
    )?;
    let id=crate::auth::new_id("page");
    tx.execute(
        "INSERT INTO module_pages(id,group_id,position,content_hash,title,description)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![id,group.id,position,content_hash,title,description]
    )?;
    tx.commit()?;
    Ok(Page{id,group_id:group.id,position,content_hash:content_hash.to_string(),title:title.to_string(),description:description.to_string()})
}

/// Load a module version and reject malformed legacy-style combinations.
pub fn get_version(conn: &Connection, id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT id,module_id,kind,number,created_ms FROM module_versions WHERE id=?1",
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


/// Resolve a consumed historical version identity to its surviving version.
/// Consumption rows are tombstones, not independently manageable versions:
/// they keep immutable historical index commits resolvable without retaining
/// the consumed object as an active module version.
pub fn resolve_version_id(conn: &Connection, version_id: &str) -> rusqlite::Result<String> {
    let mut current = version_id.to_string();
    for _ in 0..64 {
        let next: Option<String> = conn.query_row(
            "SELECT survivor_version_id FROM module_version_consumptions WHERE version_id=?1",
            params![current],
            |r| r.get(0),
        ).optional()?;
        match next {
            Some(id) if id != current => current = id,
            Some(_) => return Err(rusqlite::Error::InvalidParameterName("version consumption cycle detected".into())),
            None => return Ok(current),
        }
    }
    Err(rusqlite::Error::InvalidParameterName("version consumption chain is too deep".into()))
}

/// Load the active version reached by a possibly historical version identity.
pub fn get_resolved_version(conn: &Connection, version_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    let resolved = resolve_version_id(conn, version_id)?;
    get_version(conn, &resolved)
}

/// Build and validate a merge plan without writing anything. The subject
/// determines the resulting identity, kind and (when formal) version number.
pub fn plan_merge(conn: &Connection, request: &VersionMergeRequest) -> rusqlite::Result<VersionMergePlan> {
    let subject = get_version(conn, &request.subject_version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if resolve_version_id(conn, &subject.id)? != subject.id {
        return Err(rusqlite::Error::InvalidParameterName("a consumed version cannot be a merge subject".into()));
    }
    if request.consumed_version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("merge requires at least one source".into()));
    }
    let mut consumed = Vec::new();
    for id in &request.consumed_version_ids {
        if id == &subject.id || consumed.contains(id) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate or self merge source".into()));
        }
        let source = get_version(conn, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if resolve_version_id(conn, &source.id)? != source.id {
            return Err(rusqlite::Error::InvalidParameterName("a consumed version cannot be merged again".into()));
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
/// page group. Every affected active index branch head is re-anchored with a new immutable commit;
/// consumed identities remain as redirect tombstones for historical commits. Any error rolls back every mutation.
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
            "SELECT id,language FROM module_language_contents WHERE version_id=?1 ORDER BY language"
        )?;
        let source_langs = stmt.query_map(params![source_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
            .collect::<Result<Vec<_>,_>>()?;
        drop(stmt);

        for (source_language_id, language) in source_langs {
            languages += 1;
            let target_language: Option<(String,String)> = tx.query_row(
                "SELECT id,(SELECT id FROM module_page_groups WHERE language_content_id=module_language_contents.id)
                 FROM module_language_contents WHERE version_id=?1 AND language=?2",
                params![plan.survivor_version_id, language],
                |r| Ok((r.get(0)?,r.get(1)?))
            ).optional()?;

            let source_group: String = tx.query_row(
                "SELECT id FROM module_page_groups WHERE language_content_id=?1",
                params![source_language_id], |r| r.get(0)
            )?;
            let target_group = if let Some((_, group_id)) = target_language {
                group_id
            } else {
                let new_language_id = crate::auth::new_id("lc");
                tx.execute(
                    "INSERT INTO module_language_contents(id,version_id,language) VALUES(?1,?2,?3)",
                    params![new_language_id,plan.survivor_version_id,language]
                )?;
                let group_id = crate::auth::new_id("pg");
                tx.execute(
                    "INSERT INTO module_page_groups(id,language_content_id) VALUES(?1,?2)",
                    params![group_id,new_language_id]
                )?;
                group_id
            };

            let start: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM module_pages WHERE group_id=?1",
                params![target_group], |r| r.get(0)
            )?;
            let mut page_stmt = tx.prepare(
                "SELECT id,position,content_hash,title,description FROM module_pages WHERE group_id=?1 ORDER BY position"
            )?;
            let source_pages = page_stmt.query_map(params![source_group], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,String>(4)?
            )))?.collect::<Result<Vec<_>,_>>()?;
            drop(page_stmt);

            let mut moved_in_group = 0i64;
            for (page_id, _, hash, title, description) in source_pages {
                tx.execute(
                    "UPDATE module_pages SET group_id=?1,position=?2 WHERE id=?3",
                    params![target_group,start+moved_in_group,page_id]
                )?;
                // Metadata is deliberately retained; positions are rewritten
                // sequentially in the target group's current ordering.
                let _ = (hash,title,description);
                pages += 1;
                moved_in_group += 1;
            }

            // Preserve language-group correspondence by re-pointing endpoints
            // to the surviving group; self-links and duplicates are discarded.
            tx.execute(
                "UPDATE OR IGNORE module_page_group_correspondences
                 SET left_group_id=?1 WHERE left_group_id=?2 AND right_group_id<>?1",
                params![target_group,source_group]
            )?;
            tx.execute(
                "UPDATE OR IGNORE module_page_group_correspondences
                 SET right_group_id=?1 WHERE right_group_id=?2 AND left_group_id<>?1",
                params![target_group,source_group]
            )?;
            tx.execute("DELETE FROM module_page_group_correspondences WHERE left_group_id=?1 OR right_group_id=?1",
                params![source_group])?;
            tx.execute("DELETE FROM module_page_groups WHERE id=?1",params![source_group])?;
            tx.execute("DELETE FROM module_language_contents WHERE id=?1",params![source_language_id])?;
        }
    }

    // Re-anchor every affected active branch head with a new immutable commit.
    reanchor_index_branch_heads(&tx, &plan.survivor_version_id, &plan.module_id, &plan.consumed_version_ids)?;

    for source_id in &plan.consumed_version_ids {
        tx.execute(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
             VALUES(?1,?2,?3)",
            params![source_id,plan.survivor_version_id,crate::auth::now_ms()],
        )?;
    }
    tx.commit()?;
    Ok(VersionMergeOutcome {
        survivor_version_id: plan.survivor_version_id,
        consumed_version_ids: plan.consumed_version_ids,
        merged_language_count: languages,
        merged_page_count: pages,
    })
}





/// Create an index repository with an empty main branch.
pub fn create_index(conn: &mut Connection, name: &str) -> rusqlite::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    let tx = conn.transaction()?;
    let id = crate::auth::new_id("idx");
    let now = crate::auth::now_ms();
    tx.execute("INSERT INTO module_indexes(id,name,created_ms) VALUES(?1,?2,?3)", params![id,name,now])?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![id,now],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Create a group-scoped index for the canonical module index model.
pub fn create_index_in_group(
    conn: &mut Connection,
    name: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<ModuleIndex> {
    let name = name.trim();
    let group_id = group_id.trim();
    if name.is_empty() || group_id.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name and group are required".into()));
    }
    let tx = conn.transaction()?;
    let index = ModuleIndex {
        id: crate::auth::new_id("idx"),
        name: name.to_string(),
        group_id: group_id.to_string(),
        folder_id: folder_id.trim().to_string(),
        created_ms: crate::auth::now_ms(),
    };
    tx.execute(
        "INSERT INTO module_indexes(id,name,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5)",
        params![index.id,index.name,index.group_id,index.folder_id,index.created_ms],
    )?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![index.id,index.created_ms],
    )?;
    tx.commit()?;
    Ok(index)
}

pub fn get_index(conn: &Connection, index_id: &str) -> rusqlite::Result<Option<ModuleIndex>> {
    conn.query_row(
        "SELECT id,name,group_id,folder_id,created_ms FROM module_indexes WHERE id=?1",
        params![index_id],
        |r| Ok(ModuleIndex {
            id:r.get(0)?, name:r.get(1)?, group_id:r.get(2)?, folder_id:r.get(3)?, created_ms:r.get(4)?
        }),
    ).optional()
}

pub fn list_indexes(conn: &Connection) -> rusqlite::Result<Vec<ModuleIndex>> {
    let mut stmt=conn.prepare("SELECT id,name,group_id,folder_id,created_ms FROM module_indexes ORDER BY created_ms DESC,id")?;
    let rows=stmt.query_map([],|r|Ok(ModuleIndex {
        id:r.get(0)?,name:r.get(1)?,group_id:r.get(2)?,folder_id:r.get(3)?,created_ms:r.get(4)?
    }))?;
    rows.collect()
}

pub fn update_index(
    conn: &Connection,
    index_id: &str,
    name: &str,
    folder_id: &str,
) -> rusqlite::Result<()> {
    let name=name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    let changed=conn.execute(
        "UPDATE module_indexes SET name=?2,folder_id=?3 WHERE id=?1",
        params![index_id,name,folder_id.trim()],
    )?;
    if changed==0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Create a branch from another branch's current immutable commit.
pub fn create_index_branch(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    from_branch: Option<&str>,
) -> rusqlite::Result<()> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("branch name is required".into()));
    }
    let head: Option<String> = if let Some(from) = from_branch {
        conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
            params![index_id,from],
            |r| r.get(0),
        )?
    } else { None };
    conn.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,?2,?3,?4)",
        params![index_id,branch,head,crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Write an immutable commit and atomically move the branch head.
pub fn commit_index_entries(
    conn: &mut Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let parent: Option<String> = tx.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id,branch],
        |r| r.get(0),
    )?;
    let commit_id = crate::auth::new_id("ic");
    let created_ms = crate::auth::now_ms();
    tx.execute(
        "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![commit_id,index_id,branch,parent,author,message,created_ms],
    )?;
    for (position, entry) in entries.iter().enumerate() {
        let version = get_version(&tx,&entry.version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if resolve_version_id(&tx,&entry.version_id)? != entry.version_id {
            return Err(rusqlite::Error::InvalidParameterName("new commits cannot add a consumed version".into()));
        }
        let language = entry.language.trim().to_ascii_lowercase();
        if language.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName("index entries require an explicit language".into()));
        }
        let has_language: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_language_contents WHERE version_id=?1 AND language=?2)",
            params![entry.version_id,language],
            |r| r.get(0),
        )?;
        if !has_language {
            return Err(rusqlite::Error::InvalidParameterName("index entry language does not exist in the referenced version".into()));
        }
        let mut payload: serde_json::Value = serde_json::from_str(&entry.entry_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("entry_json must be valid JSON".into()))?;
        let object = payload.as_object_mut()
            .ok_or_else(|| rusqlite::Error::InvalidParameterName("entry_json must be a JSON object".into()))?;
        object.insert("module_id".into(),serde_json::Value::String(version.module_id.clone()));
        object.insert("version_id".into(),serde_json::Value::String(entry.version_id.clone()));
        object.insert("language".into(),serde_json::Value::String(language.clone()));
        let _policy: serde_json::Value = serde_json::from_str(&entry.policy_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("policy_json must be valid JSON".into()))?;
        tx.execute(
            "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![commit_id,position as i64,version.module_id,entry.version_id,language,entry.policy_json,payload.to_string()],
        )?;
    }
    tx.execute(
        "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
        params![index_id,branch,commit_id],
    )?;
    tx.commit()?;
    Ok(commit_id)
}


/// Read the current branch head. A branch without a commit returns None.
pub fn get_index_branch_head(
    conn: &Connection,
    index_id: &str,
    branch: &str,
) -> rusqlite::Result<Option<String>> {
    let head: Option<Option<String>> = conn.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id,branch],
        |r| r.get(0),
    ).optional()?;
    head.ok_or(rusqlite::Error::QueryReturnedNoRows).map(|value| value)
}

/// Read immutable commit metadata.
pub fn get_index_commit(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Option<ModuleIndexCommit>> {
    conn.query_row(
        "SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
         FROM module_index_commits WHERE id=?1",
        params![commit_id],
        |r| Ok(ModuleIndexCommit {
            id: r.get(0)?,
            index_id: r.get(1)?,
            branch: r.get(2)?,
            parent_commit_id: r.get(3)?,
            author: r.get(4)?,
            message: r.get(5)?,
            created_ms: r.get(6)?,
        }),
    ).optional()
}

/// List immutable commits for one index branch, newest first.
pub fn list_index_commits(
    conn: &Connection,
    index_id: &str,
    branch: &str,
) -> rusqlite::Result<Vec<ModuleIndexCommit>> {
    let mut stmt=conn.prepare(
        "SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
         FROM module_index_commits WHERE index_id=?1 AND branch=?2
         ORDER BY created_ms DESC,id DESC"
    )?;
    let rows=stmt.query_map(params![index_id,branch],|r|Ok(ModuleIndexCommit {
        id:r.get(0)?,index_id:r.get(1)?,branch:r.get(2)?,parent_commit_id:r.get(3)?,
        author:r.get(4)?,message:r.get(5)?,created_ms:r.get(6)?
    }))?;
    rows.collect()
}

/// List branch names and their current heads for an index.
pub fn list_index_branches(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Vec<(String,Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT name,head_commit_id FROM module_index_branches
         WHERE index_id=?1 ORDER BY name"
    )?;
    let rows = stmt.query_map(params![index_id], |r| Ok((r.get(0)?,r.get(1)?)))?;
    rows.collect()
}

/// Read the exact entry sequence stored in an immutable commit.
pub fn read_index_entries(conn: &Connection, commit_id: &str) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let mut stmt = conn.prepare(
        "SELECT version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![commit_id], |r| Ok(ModuleIndexEntry {
        version_id: r.get(0)?,
        language: r.get(1)?,
        policy_json: r.get(2)?,
        entry_json: r.get(3)?,
    }))?;
    rows.collect()
}

/// For every active branch head containing a consumed version, create a
/// replacement commit. Old commits and unrelated entry payloads stay intact.
fn reanchor_index_branch_heads(
    tx: &rusqlite::Transaction<'_>,
    survivor_version_id: &str,
    survivor_module_id: &str,
    consumed_version_ids: &[String],
) -> rusqlite::Result<usize> {
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL ORDER BY index_id,name"
    )?;
    let branches = stmt.query_map([], |r| Ok((
        r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?
    )))?.collect::<Result<Vec<_>,_>>()?;
    drop(stmt);

    let mut changed_branches = 0usize;
    for (index_id, branch, head_id) in branches {
        let mut entry_stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position"
        )?;
        let rows = entry_stmt.query_map(params![head_id], |r| Ok((
            r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?
        )))?.collect::<Result<Vec<_>,_>>()?;
        drop(entry_stmt);

        if !rows.iter().any(|row| consumed_version_ids.contains(&row.2)) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','版本合并：引用重锚定',?5)",
            params![commit_id,index_id,branch,head_id,crate::auth::now_ms()],
        )?;
        for (position,module_id,version_id,language,policy_json,entry_json) in rows {
            let (new_module,new_version,new_payload) = if consumed_version_ids.contains(&version_id) {
                let mut payload: serde_json::Value = serde_json::from_str(&entry_json)
                    .map_err(|_| rusqlite::Error::InvalidParameterName("stored index entry JSON is invalid".into()))?;
                let object = payload.as_object_mut()
                    .ok_or_else(|| rusqlite::Error::InvalidParameterName("stored index entry must be an object".into()))?;
                object.insert("module_id".into(),serde_json::Value::String(survivor_module_id.to_string()));
                object.insert("version_id".into(),serde_json::Value::String(survivor_version_id.to_string()));
                (survivor_module_id.to_string(),survivor_version_id.to_string(),payload.to_string())
            } else { (module_id,version_id,entry_json) };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id,position,new_module,new_version,language,policy_json,new_payload],
            )?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id,branch,commit_id],
        )?;
        changed_branches += 1;
    }
    Ok(changed_branches)
}

/// Return all versions for a module, with drafts and formal versions kept
/// together as peers. Formal versions sort by their creation time only for
/// presentation; callers must not infer merge-subject identity from this order.
pub fn list_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT id,module_id,kind,number,created_ms
         FROM module_versions WHERE module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
         ORDER BY created_ms,id"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// Explicitly turn a draft into a formal version. This is the only operation
/// that assigns a formal number; editing pages never changes version identity.
pub fn formalize_version(
    conn: &mut Connection,
    version_id: &str,
    number: &str,
) -> rusqlite::Result<ModuleVersion> {
    let number = number.trim();
    if number.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("formal version number is required".into()));
    }
    let tx = conn.transaction()?;
    let current = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft || resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName("only an active draft can be formalized".into()));
    }
    tx.execute(
        "UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1",
        params![version_id, number],
    )?;
    tx.commit()?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Load the ordered pages belonging to one version-language pair.
pub fn list_pages(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<Vec<Page>> {
    let normalized = language.trim().to_ascii_lowercase();
    let mut stmt = conn.prepare(
        "SELECT p.id,p.group_id,p.position,p.content_hash,p.title,p.description
         FROM module_pages p
         JOIN module_page_groups g ON g.id=p.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2
         ORDER BY p.position"
    )?;
    let rows = stmt.query_map(params![version_id, normalized], |r| {
        Ok(Page {
            id: r.get(0)?,
            group_id: r.get(1)?,
            position: r.get(2)?,
            content_hash: r.get(3)?,
            title: r.get(4)?,
            description: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// Resolve the owning active module version for a page occurrence.
pub fn get_module_version_for_page(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms
         FROM module_pages p
         JOIN module_page_groups g ON g.id=p.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         WHERE p.id=?1",
        params![page_id],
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

/// Update page metadata in place. The page occurrence ID and its position
/// remain stable, including when its content hash changes.
pub fn update_page(
    conn: &Connection,
    page_id: &str,
    content_hash: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pages
         SET content_hash=?2,title=?3,description=?4 WHERE id=?1",
        params![page_id, content_hash, title, description],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Reorder a page group using a complete permutation. Partial lists,
/// duplicates, foreign page IDs and omitted pages are rejected.
pub fn reorder_pages(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    ordered_page_ids: &[String],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let normalized = language.trim().to_ascii_lowercase();
    let group_id: String = tx.query_row(
        "SELECT g.id FROM module_page_groups g
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2",
        params![version_id, normalized],
        |r| r.get(0),
    )?;
    let mut stmt = tx.prepare(
        "SELECT id FROM module_pages WHERE group_id=?1 ORDER BY position"
    )?;
    let current = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut requested = ordered_page_ids.to_vec();
    requested.sort();
    let mut expected = current.clone();
    expected.sort();
    if requested != expected {
        return Err(rusqlite::Error::InvalidParameterName(
            "page order must be a complete permutation of this language group".into(),
        ));
    }

    let offset = current.len() as i64 + 1;
    tx.execute(
        "UPDATE module_pages SET position=position+?2 WHERE group_id=?1",
        params![group_id, offset],
    )?;
    for (position, page_id) in ordered_page_ids.iter().enumerate() {
        tx.execute(
            "UPDATE module_pages SET position=?2 WHERE id=?1 AND group_id=?3",
            params![page_id, position as i64, group_id],
        )?;
    }
    tx.commit()
}

/// Delete one page and compact the remaining positions without changing
/// the order or identity of any other page.
pub fn delete_page(conn: &mut Connection, page_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let group_id: String = tx.query_row(
        "SELECT group_id FROM module_pages WHERE id=?1",
        params![page_id],
        |r| r.get(0),
    )?;
    tx.execute("DELETE FROM module_pages WHERE id=?1", params![page_id])?;
    let mut stmt = tx.prepare(
        "SELECT id FROM module_pages WHERE group_id=?1 ORDER BY position"
    )?;
    let ids = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let offset = ids.len() as i64 + 1;
    tx.execute(
        "UPDATE module_pages SET position=position+?2 WHERE group_id=?1",
        params![group_id, offset],
    )?;
    for (position, id) in ids.iter().enumerate() {
        tx.execute(
            "UPDATE module_pages SET position=?2 WHERE id=?1",
            params![id, position as i64],
        )?;
    }
    tx.commit()
}

/// Remove a language from a version. Its page group, pages and every
/// correspondence touching that group are removed; other languages survive.
pub fn delete_language(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let normalized = language.trim().to_ascii_lowercase();
    let changed = tx.execute(
        "DELETE FROM module_language_contents WHERE version_id=?1 AND language=?2",
        params![version_id, normalized],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.commit()
}

/// Establish a group-level cross-language correspondence. Both groups must
/// belong to different languages of the same module version.
pub fn add_group_correspondence(
    conn: &Connection,
    left_group_id: &str,
    right_group_id: &str,
    relation: &str,
) -> rusqlite::Result<()> {
    if left_group_id == right_group_id {
        return Err(rusqlite::Error::InvalidParameterName("a page group cannot correspond to itself".into()));
    }
    let left: (String, String) = conn.query_row(
        "SELECT l.version_id,l.language FROM module_page_groups g
         JOIN module_language_contents l ON l.id=g.language_content_id WHERE g.id=?1",
        params![left_group_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let right: (String, String) = conn.query_row(
        "SELECT l.version_id,l.language FROM module_page_groups g
         JOIN module_language_contents l ON l.id=g.language_content_id WHERE g.id=?1",
        params![right_group_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if left.0 != right.0 || left.1 == right.1 {
        return Err(rusqlite::Error::InvalidParameterName(
            "corresponding groups must be different languages in the same version".into(),
        ));
    }
    let (a, b) = if left_group_id < right_group_id {
        (left_group_id, right_group_id)
    } else {
        (right_group_id, left_group_id)
    };
    conn.execute(
        "INSERT INTO module_page_group_correspondences(id,left_group_id,right_group_id,relation)
         VALUES(?1,?2,?3,?4)
         ON CONFLICT(left_group_id,right_group_id) DO UPDATE SET relation=excluded.relation",
        params![crate::auth::new_id("corr"), a, b, relation],
    )?;
    Ok(())
}

/// Delete a version only when no live index reference points to it.
/// Cascades remove its language groups and pages.
pub fn delete_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_versions WHERE id=?1",
        params![version_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn disposable_schema_version_change_rebuilds_canonical_tables() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
             INSERT INTO module_model_meta(key,value) VALUES('schema_version','1');
             CREATE TABLE module_indexes(id TEXT PRIMARY KEY,name TEXT NOT NULL,created_ms INTEGER NOT NULL);"
        ).unwrap();
        install(&conn).unwrap();
        let columns = {
            let mut stmt = conn.prepare("PRAGMA table_info(module_indexes)").unwrap();
            stmt.query_map([], |r| r.get::<_,String>(1)).unwrap()
                .collect::<Result<Vec<_>,_>>().unwrap()
        };
        assert!(columns.iter().any(|c| c == "group_id"));
        assert!(columns.iter().any(|c| c == "folder_id"));
        let version: String = conn.query_row(
            "SELECT value FROM module_model_meta WHERE key='schema_version'", [], |r| r.get(0)
        ).unwrap();
        assert_eq!(version, SCHEMA_VERSION.to_string());
    }

    #[test]
    fn canonical_indexes_are_group_scoped_and_have_main_branch() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let index = create_index_in_group(&mut conn, "Roadmap", "group-a", "folder-a").unwrap();
        assert_eq!(index.group_id, "group-a");
        assert_eq!(index.folder_id, "folder-a");
        assert_eq!(get_index(&conn, &index.id).unwrap().unwrap(), index);
        assert_eq!(list_indexes(&conn).unwrap().len(), 1);
        assert_eq!(list_index_branches(&conn, &index.id).unwrap(), vec![("main".to_string(), None)]);
        assert!(create_index_in_group(&mut conn, "No group", "", "").is_err());
    }

    #[test]
    fn modules_keep_group_and_folder_ownership() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module_in_group(&conn, "  Finance  ", "desc", "group-a", "folder-7").unwrap();
        assert_eq!(module.name, "Finance");
        assert_eq!(module.group_id, "group-a");
        assert_eq!(module.folder_id, "folder-7");
        let loaded = get_module(&conn, &module.id).unwrap().unwrap();
        assert_eq!(loaded, module);
        assert!(create_module_in_group(&conn, "No group", "", "", "").is_err());
    }

    #[test]
    fn version_identity_and_language_group_constraints_are_database_enforced() {
        let conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",[]).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('draft-a','m','draft',NULL,1)",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lang-a','draft-a','zh')",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_language_contents VALUES('lang-b','draft-a','zh')",[]).is_err());
        conn.execute("INSERT INTO module_page_groups VALUES('group-a','lang-a')",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_page_groups VALUES('group-b','lang-a')",[]).is_err());
        conn.execute("INSERT INTO module_versions VALUES('formal-a','m','formal','1.1',2)",[]).unwrap();
        assert!(conn.execute("INSERT INTO module_versions VALUES('formal-b','m','formal','1.1',3)",[]).is_err());
        conn.execute("INSERT INTO module_versions VALUES('draft-b','m','draft',NULL,4)",[]).unwrap();
    }
    #[test]
    fn merge_uses_subject_identity_combines_languages_and_rebuilds_correspondence() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('module-a','A','',1),('module-b','B','',1)",[]).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('subject','module-a','formal','2.4',1)",[]).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('source','module-b','formal','8.1',2)",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('subject-zh','subject','zh')",[]).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('subject-zh-group','subject-zh')",[]).unwrap();
        conn.execute("INSERT INTO module_pages(id,group_id,position,title) VALUES('page-a','subject-zh-group',0,'A')",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('source-zh','source','zh')",[]).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('source-zh-group','source-zh')",[]).unwrap();
        conn.execute("INSERT INTO module_pages(id,group_id,position,title) VALUES('page-b','source-zh-group',0,'B')",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('source-ja','source','ja')",[]).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('source-ja-group','source-ja')",[]).unwrap();
        conn.execute("INSERT INTO module_pages(id,group_id,position,title) VALUES('page-c','source-ja-group',0,'C')",[]).unwrap();
        conn.execute(
            "INSERT INTO module_page_group_correspondences(id,left_group_id,right_group_id)
             VALUES('corr-a','source-zh-group','source-ja-group')",[]
        ).unwrap();
        let outcome=merge_versions(&mut conn,&VersionMergeRequest {
            subject_version_id:"subject".into(),
            consumed_version_ids:vec!["source".into()],
        }).unwrap();

        assert_eq!(outcome.survivor_version_id,"subject");
        assert_eq!(outcome.merged_language_count,2);
        assert_eq!(outcome.merged_page_count,2);
        let subject=get_version(&conn,"subject").unwrap().unwrap();
        assert_eq!(subject.kind,VersionKind::Formal);
        assert_eq!(subject.number.as_deref(),Some("2.4"));
        assert!(get_version(&conn,"source").unwrap().is_some());
        assert_eq!(resolve_version_id(&conn,"source").unwrap(),"subject");
        assert!(!list_versions(&conn,"module-b").unwrap().iter().any(|v| v.id=="source"));
        let zh: i64=conn.query_row(
            "SELECT COUNT(*) FROM module_pages p JOIN module_page_groups g ON g.id=p.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id='subject' AND l.language='zh'",[],|r|r.get(0)
        ).unwrap();
        let ja: i64=conn.query_row(
            "SELECT COUNT(*) FROM module_pages p JOIN module_page_groups g ON g.id=p.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id='subject' AND l.language='ja'",[],|r|r.get(0)
        ).unwrap();
        assert_eq!((zh,ja),(2,1));
        let correspondence_count: i64=conn.query_row(
            "SELECT COUNT(*) FROM module_page_group_correspondences c
             JOIN module_page_groups l ON l.id=c.left_group_id
             JOIN module_language_contents ll ON ll.id=l.language_content_id
             JOIN module_page_groups r ON r.id=c.right_group_id
             JOIN module_language_contents rr ON rr.id=r.language_content_id
             WHERE ll.version_id='subject' AND ll.language='zh'
               AND rr.version_id='subject' AND rr.language='ja'",[],|r|r.get(0)
        ).unwrap();
        assert_eq!(correspondence_count,1);
    }

    #[test]
    fn failed_merge_rolls_back_without_consuming_any_source() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",[]).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('subject','m','draft',NULL,1)",[]).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('source','m','formal','1.0',2)",[]).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('source-zh','source','zh')",[]).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('source-group','source-zh')",[]).unwrap();
        conn.execute("INSERT INTO module_pages(id,group_id,position,title) VALUES('source-page','source-group',0,'source')",[]).unwrap();
        conn.execute(
            "CREATE TRIGGER reject_source_consumption BEFORE INSERT ON module_version_consumptions
             WHEN NEW.version_id='source' BEGIN SELECT RAISE(ABORT,'injected merge failure'); END",[]
        ).unwrap();

        let result=merge_versions(&mut conn,&VersionMergeRequest {
            subject_version_id:"subject".into(),
            consumed_version_ids:vec!["source".into()],
        });
        assert!(result.is_err());
        assert!(get_version(&conn,"source").unwrap().is_some());
        assert!(get_version(&conn,"subject").unwrap().is_some());
        let source_page_owner: String=conn.query_row(
            "SELECT g.id FROM module_pages p JOIN module_page_groups g ON g.id=p.group_id
             WHERE p.id='source-page'",[],|r|r.get(0)
        ).unwrap();
        assert_eq!(source_page_owner,"source-group");
    }


    #[test]
    fn draft_formalization_is_explicit_and_numbers_remain_unique() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        assert_eq!(draft.kind, VersionKind::Draft);
        let formal = formalize_version(&mut conn, &draft.id, " 1.2 ").unwrap();
        assert_eq!(formal.kind, VersionKind::Formal);
        assert_eq!(formal.number.as_deref(), Some("1.2"));
        let second = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        assert!(formalize_version(&mut conn, &second.id, "1.2").is_err());
        assert_eq!(get_version(&conn, &second.id).unwrap().unwrap().kind, VersionKind::Draft);
    }

    #[test]
    fn page_order_is_a_complete_permutation_and_delete_compacts_positions() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','draft',NULL,1)", []).unwrap();
        for (lang_id, group_id) in [("lc","pg")] {
            conn.execute("INSERT INTO module_language_contents VALUES(?1,'v','zh')", [lang_id]).unwrap();
            conn.execute("INSERT INTO module_page_groups VALUES(?1,?2)", params![group_id,lang_id]).unwrap();
        }
        for (id, position) in [("p1",0i64),("p2",1),("p3",2)] {
            conn.execute(
                "INSERT INTO module_pages(id,group_id,position,title) VALUES(?1,'pg',?2,?1)",
                params![id,position],
            ).unwrap();
        }
        assert!(reorder_pages(&mut conn, "v", "zh", &["p1".into(),"p1".into(),"p3".into()]).is_err());
        reorder_pages(&mut conn, "v", "zh", &["p3".into(),"p1".into(),"p2".into()]).unwrap();
        let ordered = list_pages(&conn, "v", "zh").unwrap();
        assert_eq!(ordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["p3","p1","p2"]);
        delete_page(&mut conn, "p1").unwrap();
        let remaining = list_pages(&conn, "v", "zh").unwrap();
        assert_eq!(remaining.iter().map(|p| (p.id.as_str(),p.position)).collect::<Vec<_>>(), vec![("p3",0),("p2",1)]);
    }

    #[test]
    fn deleting_one_language_removes_its_correspondence_only() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','draft',NULL,1)", []).unwrap();
        for (lc, group, lang) in [("zh-lc","zh-pg","zh"),("ja-lc","ja-pg","ja"),("en-lc","en-pg","en")] {
            conn.execute("INSERT INTO module_language_contents VALUES(?1,'v',?2)", params![lc,lang]).unwrap();
            conn.execute("INSERT INTO module_page_groups VALUES(?1,?2)", params![group,lc]).unwrap();
        }
        add_group_correspondence(&conn,"zh-pg","ja-pg","translation").unwrap();
        add_group_correspondence(&conn,"ja-pg","en-pg","translation").unwrap();
        assert!(add_group_correspondence(&conn,"zh-pg","en-pg","invalid-cross-version").is_ok());
        delete_language(&mut conn,"v","ja").unwrap();
        let langs: Vec<String> = {
            let mut stmt=conn.prepare("SELECT language FROM module_language_contents WHERE version_id='v' ORDER BY language").unwrap();
            let rows=stmt.query_map([],|r|r.get(0)).unwrap();
            rows.collect::<Result<Vec<_>,_>>().unwrap()
        };
        assert_eq!(langs,vec!["en".to_string(),"zh".to_string()]);
        let links: i64=conn.query_row("SELECT COUNT(*) FROM module_page_group_correspondences",[],|r|r.get(0)).unwrap();
        assert_eq!(links,1);
    }

    #[test]
    fn merge_reanchors_all_branch_heads_without_rewriting_history_or_entry_policy() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('ma','A','',1),('mb','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('subject','ma','formal','1.0',1),('source','mb','draft',NULL,2),('other','ma','formal','2.0',3)", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('source-zh','source','zh'),('other-en','other','en')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('source-zh-group','source-zh'),('other-en-group','other-en')", []).unwrap();

        let index_id = create_index(&mut conn, "Index").unwrap();
        let initial_entries = vec![
            ModuleIndexEntry {
                version_id: "source".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked","lock":"keep"}"#.into(),
                entry_json: r#"{"caption":"source","custom":{"keep":true}}"#.into(),
            },
            ModuleIndexEntry {
                version_id: "other".into(),
                language: "en".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: r#"{"caption":"unrelated","custom":{"untouched":7}}"#.into(),
            },
        ];
        let old_main = commit_index_entries(&mut conn,&index_id,"main","tester","initial",&initial_entries).unwrap();
        create_index_branch(&conn,&index_id,"release",Some("main")).unwrap();
        let old_main_2 = commit_index_entries(&mut conn,&index_id,"main","tester","second",&initial_entries).unwrap();

        merge_versions(&mut conn,&VersionMergeRequest {
            subject_version_id:"subject".into(),
            consumed_version_ids:vec!["source".into()],
        }).unwrap();

        let main_head: String = conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name='main'",
            params![index_id],|r|r.get(0)
        ).unwrap();
        let release_head: String = conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name='release'",
            params![index_id],|r|r.get(0)
        ).unwrap();
        assert_ne!(main_head,old_main_2);
        assert_ne!(release_head,old_main);
        for head in [&main_head,&release_head] {
            let entries = read_index_entries(&conn,head).unwrap();
            assert_eq!(entries[0].version_id,"subject");
            assert_eq!(entries[0].policy_json,r#"{"mode":"locked","lock":"keep"}"#);
            let payload: serde_json::Value = serde_json::from_str(&entries[0].entry_json).unwrap();
            assert_eq!(payload["module_id"],"ma");
            assert_eq!(payload["version_id"],"subject");
            assert_eq!(payload["custom"]["keep"],true);
            assert_eq!(entries[1].version_id,"other");
            assert_eq!(entries[1].policy_json,r#"{"mode":"latest"}"#);
        }
        // The original immutable commit remains pinned to the consumed source.
        assert_eq!(read_index_entries(&conn,&old_main).unwrap()[0].version_id,"source");
        assert_eq!(read_index_entries(&conn,&old_main_2).unwrap()[0].version_id,"source");
        assert_eq!(resolve_version_id(&conn,"source").unwrap(),"subject");
    }


    #[test]
    fn all_draft_and_formal_merge_combinations_follow_the_subject() {
        for (case, subject_kind, source_kind) in [
            ("draft-draft",VersionKind::Draft,VersionKind::Draft),
            ("draft-formal",VersionKind::Draft,VersionKind::Formal),
            ("formal-draft",VersionKind::Formal,VersionKind::Draft),
            ("formal-formal",VersionKind::Formal,VersionKind::Formal),
        ] {
            let mut conn=Connection::open_in_memory().unwrap();
            install(&conn).unwrap();
            conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",[]).unwrap();
            let subject_number = if subject_kind == VersionKind::Formal { Some("3.7") } else { None };
            let source_number = if source_kind == VersionKind::Formal { Some("8.2") } else { None };
            let subject=create_version(&conn,"m",subject_kind,subject_number).unwrap().id;
            let source=create_version(&conn,"m",source_kind,source_number).unwrap().id;
            merge_versions(&mut conn,&VersionMergeRequest {
                subject_version_id:subject.clone(),
                consumed_version_ids:vec![source.clone()],
            }).unwrap();
            let result=get_version(&conn,&subject).unwrap().unwrap();
            assert_eq!(result.kind,subject_kind,"{case}");
            assert_eq!(result.number.as_deref(),subject_number,"{case}");
            assert_eq!(resolve_version_id(&conn,&source).unwrap(),subject,"{case}");
            assert_eq!(list_versions(&conn,"m").unwrap().len(),1,"{case}");
        }
    }
}


impl crate::store::Store {
    pub fn create_module_record(&self, name: &str, description: &str) -> Result<Module, String> {
        create_module(&self.conn, name, description).map_err(|e| e.to_string())
    }

    pub fn create_module_in_group(
        &self,
        name: &str,
        description: &str,
        group_id: &str,
        folder_id: &str,
    ) -> Result<Module, String> {
        create_module_in_group(&self.conn, name, description, group_id, folder_id)
            .map_err(|e| e.to_string())
    }

    pub fn get_module_record(&self, module_id: &str) -> Result<Option<Module>, String> {
        get_module(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn list_module_records(&self) -> Result<Vec<Module>, String> {
        list_modules(&self.conn).map_err(|e| e.to_string())
    }

    pub fn create_module_version(
        &self,
        module_id: &str,
        kind: VersionKind,
        number: Option<&str>,
    ) -> Result<ModuleVersion, String> {
        create_version(&self.conn, module_id, kind, number).map_err(|e| e.to_string())
    }

    pub fn list_module_versions(&self, module_id: &str) -> Result<Vec<ModuleVersion>, String> {
        list_versions(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn formalize_module_version(
        &mut self,
        version_id: &str,
        number: &str,
    ) -> Result<ModuleVersion, String> {
        formalize_version(&mut self.conn, version_id, number).map_err(|e| e.to_string())
    }

    pub fn append_module_page(
        &mut self,
        version_id: &str,
        language: &str,
        content_hash: &str,
        title: &str,
        description: &str,
    ) -> Result<Page, String> {
        append_page(&mut self.conn, version_id, language, content_hash, title, description)
            .map_err(|e| e.to_string())
    }

    pub fn reorder_module_pages(
        &mut self,
        version_id: &str,
        language: &str,
        ordered_page_ids: &[String],
    ) -> Result<(), String> {
        reorder_pages(&mut self.conn, version_id, language, ordered_page_ids)
            .map_err(|e| e.to_string())
    }

    pub fn merge_module_versions(
        &mut self,
        request: &VersionMergeRequest,
    ) -> Result<VersionMergeOutcome, String> {
        merge_versions(&mut self.conn, request).map_err(|e| e.to_string())
    }

    pub fn create_module_index(&mut self, name: &str) -> Result<String, String> {
        create_index(&mut self.conn, name).map_err(|e| e.to_string())
    }

    pub fn create_module_index_in_group(&mut self, name: &str, group_id: &str, folder_id: &str) -> Result<ModuleIndex, String> {
        create_index_in_group(&mut self.conn, name, group_id, folder_id).map_err(|e| e.to_string())
    }

    pub fn get_module_index(&self, index_id: &str) -> Result<Option<ModuleIndex>, String> {
        get_index(&self.conn, index_id).map_err(|e| e.to_string())
    }

    pub fn list_module_indexes(&self) -> Result<Vec<ModuleIndex>, String> {
        list_indexes(&self.conn).map_err(|e| e.to_string())
    }

    pub fn update_module_index(&self, index_id: &str, name: &str, folder_id: &str) -> Result<(), String> {
        update_index(&self.conn, index_id, name, folder_id).map_err(|e| e.to_string())
    }


    pub fn update_module_record(&self, module_id: &str, name: &str, description: &str) -> Result<(), String> {
        update_module(&self.conn, module_id, name, description).map_err(|e| e.to_string())
    }

    /// Return only an active version. Consumed identities are historical
    /// aliases and must not be exposed as editable module versions.
    pub fn get_module_version(&self, version_id: &str) -> Result<Option<ModuleVersion>, String> {
        let resolved = resolve_version_id(&self.conn, version_id).map_err(|e| e.to_string())?;
        if resolved != version_id {
            return Ok(None);
        }
        get_version(&self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn get_resolved_module_version(&self, version_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_resolved_version(&self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn list_module_pages(&self, version_id: &str, language: &str) -> Result<Vec<Page>, String> {
        list_pages(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn list_module_languages(&self, version_id: &str) -> Result<Vec<LanguageContent>, String> {
        list_languages(&self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn ensure_module_language(&self, version_id: &str, language: &str) -> Result<(LanguageContent, PageGroup), String> {
        ensure_language_group(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn get_module_version_for_page(&self, page_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_module_version_for_page(&self.conn, page_id).map_err(|e| e.to_string())
    }

    pub fn update_module_page(
        &self,
        page_id: &str,
        content_hash: &str,
        title: &str,
        description: &str,
    ) -> Result<(), String> {
        update_page(&self.conn, page_id, content_hash, title, description).map_err(|e| e.to_string())
    }

    pub fn delete_module_page(&mut self, page_id: &str) -> Result<(), String> {
        delete_page(&mut self.conn, page_id).map_err(|e| e.to_string())
    }

    pub fn delete_module_language(&mut self, version_id: &str, language: &str) -> Result<(), String> {
        delete_language(&mut self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn add_module_group_correspondence(
        &self,
        left_group_id: &str,
        right_group_id: &str,
        relation: &str,
    ) -> Result<(), String> {
        add_group_correspondence(&self.conn, left_group_id, right_group_id, relation)
            .map_err(|e| e.to_string())
    }

    pub fn delete_module_version(&mut self, version_id: &str) -> Result<(), String> {
        delete_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn create_module_index_branch(
        &self,
        index_id: &str,
        branch: &str,
        from_branch: Option<&str>,
    ) -> Result<(), String> {
        create_index_branch(&self.conn, index_id, branch, from_branch).map_err(|e| e.to_string())
    }

    pub fn read_module_index_entries(&self, commit_id: &str) -> Result<Vec<ModuleIndexEntry>, String> {
        read_index_entries(&self.conn, commit_id).map_err(|e| e.to_string())
    }

    pub fn get_module_index_branch_head(&self, index_id: &str, branch: &str) -> Result<Option<String>, String> {
        get_index_branch_head(&self.conn, index_id, branch).map_err(|e| e.to_string())
    }

    pub fn get_module_index_commit(&self, commit_id: &str) -> Result<Option<ModuleIndexCommit>, String> {
        get_index_commit(&self.conn, commit_id).map_err(|e| e.to_string())
    }

    pub fn list_module_index_commits(&self, index_id: &str, branch: &str) -> Result<Vec<ModuleIndexCommit>, String> {
        list_index_commits(&self.conn, index_id, branch).map_err(|e| e.to_string())
    }

    pub fn list_module_index_branches(&self, index_id: &str) -> Result<Vec<(String,Option<String>)>, String> {
        list_index_branches(&self.conn, index_id).map_err(|e| e.to_string())
    }

    pub fn commit_module_index_entries(
        &mut self,
        index_id: &str,
        branch: &str,
        author: &str,
        message: &str,
        entries: &[ModuleIndexEntry],
    ) -> Result<String, String> {
        commit_index_entries(&mut self.conn, index_id, branch, author, message, entries)
            .map_err(|e| e.to_string())
    }



}

