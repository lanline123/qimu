//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Schema 22 (line B2b): the complete-freeze manifest —
/// one index's actual displayed list captured at
/// publish/freeze time (entry order and landed language;
/// per page, in display sequence, the content hash and
/// speaker-notes hash referencing file-store blobs, never
/// a copied deck). Frozen resolution/export read these
/// rows alone, so source edits, reorders, new formals
/// and trashes cannot drift a fully frozen face. The
/// identity columns (module/version/page/reference)
/// deliberately carry no foreign keys, like the pin
/// board: they are the freeze-time trace and must
/// survive the sources being purged; only index_id
/// cascades, so deleting the index deletes its freeze.
pub(crate) const FROZEN_MANIFEST_DDL: &str = "
         CREATE TABLE IF NOT EXISTS module_index_frozen_manifests (
            index_id TEXT PRIMARY KEY REFERENCES module_indexes(id) ON DELETE CASCADE,
            index_name TEXT NOT NULL DEFAULT '',
            commit_id TEXT,
            requested_language TEXT,
            created_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_index_frozen_entries (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position>=0),
            entry_id TEXT NOT NULL DEFAULT '',
            module_id TEXT NOT NULL,
            module_name TEXT NOT NULL DEFAULT '',
            version_id TEXT NOT NULL,
            version_number TEXT,
            language TEXT NOT NULL DEFAULT '',
            policy_json TEXT NOT NULL DEFAULT '{}',
            entry_json TEXT NOT NULL DEFAULT '{}',
            PRIMARY KEY(index_id,position)
         );
         CREATE TABLE IF NOT EXISTS module_index_frozen_pages (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            sequence INTEGER NOT NULL CHECK(sequence>=0),
            entry_position INTEGER NOT NULL CHECK(entry_position>=0),
            page_position INTEGER NOT NULL CHECK(page_position>=0),
            page_id TEXT NOT NULL,
            reference_id TEXT NOT NULL DEFAULT '',
            language TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            fingerprint TEXT NOT NULL DEFAULT '',
            content_hash TEXT NOT NULL DEFAULT '',
            notes_hash TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(index_id,sequence)
         );
         CREATE INDEX IF NOT EXISTS module_index_frozen_pages_entry
            ON module_index_frozen_pages(index_id,entry_position,page_position);
         ";

/// The one clean wording for a rejected stamp, carried in
/// `InvalidParameterName` so callers may show it verbatim.
fn schema_version_mismatch(version: Option<i64>) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(format!(
        "数据库版本不匹配（需要 {SCHEMA_VERSION}，实际 {}），请使用当前版本创建的库或备份",
        version.map_or_else(|| "无有效版本标记".to_string(), |v| v.to_string())
    ))
}

/// Check before changing the journal mode, creating tables or restoring a backup.
/// Only a new database may have no application objects.
pub(crate) fn check_schema(conn: &Connection, allow_empty: bool) -> rusqlite::Result<()> {
    let (empty, has_meta): (bool, bool) = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE name NOT GLOB 'sqlite_*'),
                EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='module_model_meta')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if empty && allow_empty {
        return Ok(());
    }
    let stamp: Option<String> = if has_meta {
        match conn
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |row| row.get(0),
            )
            .optional()
        {
            Ok(stamp) => stamp,
            Err(e) => {
                // A malformed meta table (missing key/value
                // columns, a non-text stamp) is a version
                // mismatch, not a raw SQL error to surface:
                // callers render InvalidParameterName text
                // verbatim, so keep it clean and leave the
                // original error in the process log.
                eprintln!("[qimu] module_model_meta unreadable: {e}");
                return Err(schema_version_mismatch(None));
            }
        }
    } else {
        None
    };
    let version = stamp
        .as_deref()
        .and_then(|s| s.trim().parse::<i64>().ok());
    if version != Some(SCHEMA_VERSION) {
        return Err(schema_version_mismatch(version));
    }
    Ok(())
}

pub(crate) fn install(conn: &Connection) -> rusqlite::Result<()> {
    check_schema(conn, true)?;
    // SQLite cannot drop just the cascading FK. Keep the child tables
    // intact while rebuilding their parent, and always restore enforcement.
    let migrate: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_list('module_index_commits')
         WHERE \"table\"='module_indexes')", [], |r| r.get(0))?;
    conn.pragma_update(None, "foreign_keys", !migrate)?;
    let result = install_transaction(conn, migrate);
    conn.pragma_update(None, "foreign_keys", true)?;
    result
}

fn install_transaction(conn: &Connection, migrate: bool) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    if migrate {
        conn.execute_batch(
            "ALTER TABLE module_index_release_tags RENAME TO previous_release_tags;
             CREATE TABLE independent_commits (
                id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL,
                parent_commit_id TEXT, author TEXT NOT NULL, message TEXT NOT NULL,
                created_ms INTEGER NOT NULL
             );
             INSERT INTO independent_commits
                SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
                FROM module_index_commits;
             DROP TABLE module_index_commits;
             ALTER TABLE independent_commits RENAME TO module_index_commits;"
        )?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS module_model_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS purged_module_names (
            module_id TEXT PRIMARY KEY, name TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS modules (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL,
            seat INTEGER NOT NULL DEFAULT 0, -- (schema 15, line WK: the #30 wall's drag seat)
            pinned_in_use_version_id TEXT -- (schema 17, line YC: the pinned in-use version's stable ID; NULL = automatic 保持最新）
         );
         CREATE TABLE IF NOT EXISTS module_versions (
            id TEXT PRIMARY KEY,
            module_id TEXT NOT NULL REFERENCES modules(id) ON DELETE RESTRICT,
            kind TEXT NOT NULL CHECK(kind IN ('draft','formal')),
            number TEXT,
            created_ms INTEGER NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            name TEXT NOT NULL DEFAULT '', -- (schema 20: the version's user-given card name; '' = unnamed)
            CHECK((kind='draft' AND number IS NULL) OR
                  (kind='formal' AND number IS NOT NULL AND length(number)>0))
         );
         CREATE TABLE IF NOT EXISTS module_number_edits (
            version_id TEXT PRIMARY KEY REFERENCES module_versions(id) ON DELETE CASCADE,
            edited_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_number_undo (
            module_id TEXT PRIMARY KEY REFERENCES modules(id) ON DELETE CASCADE,
            snapshot TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS module_versions_formal_number
             ON module_versions(module_id, number) WHERE kind='formal';
         CREATE INDEX IF NOT EXISTS module_versions_module
            ON module_versions(module_id, position, created_ms);
         -- No foreign keys on either column: consumption rows are the
         -- historical record of a merge and must keep their stored IDs
         -- even after the survivor (or the consumed row's version) is
         -- purged from the recycle bin. Read-time resolution falls back
         -- to the module's latest active formal version when a chain end
         -- no longer exists (rulings 2026-12-05 23:43/23:47).
         CREATE TABLE IF NOT EXISTS module_version_consumptions (
            version_id TEXT PRIMARY KEY,
            survivor_version_id TEXT NOT NULL,
            consumed_ms INTEGER NOT NULL,
            CHECK(version_id<>survivor_version_id)
         );
         CREATE INDEX IF NOT EXISTS module_version_consumptions_survivor
            ON module_version_consumptions(survivor_version_id);
         -- A formal moved by module paste becomes a draft, but existing
         -- locked references can still land on that exact identity.
         CREATE TABLE IF NOT EXISTS module_pasted_formals (
            version_id TEXT PRIMARY KEY REFERENCES module_versions(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS module_version_trash (
            version_id TEXT PRIMARY KEY REFERENCES module_versions(id) ON DELETE CASCADE,
            trashed_ms INTEGER NOT NULL,
            -- The module-trash batch that carried this version
            -- into the bin (line XT-1, gap G5): empty for versions
            -- trashed on their own. A whole-module restore brings
            -- back exactly its own batch, never a version that was
            -- binned individually beforehand.
            batch_id TEXT NOT NULL DEFAULT ''
         );
         -- Whole-module recycle bin (line XT-1, gap G5): a
         -- module named here is gone for every wall listing and
         -- for resolution, while its versions sit in
         -- module_version_trash under this row's batch. The
         -- module row itself stays until purge, so a restore
         -- returns the module exactly as it left.
         CREATE TABLE IF NOT EXISTS module_trash (
            module_id TEXT PRIMARY KEY REFERENCES modules(id) ON DELETE CASCADE,
            batch_id TEXT NOT NULL,
            trashed_ms INTEGER NOT NULL
         );
         CREATE TRIGGER IF NOT EXISTS module_versions_unique_active_formal_number_insert
         BEFORE INSERT ON module_versions
         WHEN NEW.kind='formal'
           AND EXISTS (
             SELECT 1 FROM module_versions v
             WHERE v.module_id=NEW.module_id AND v.number=NEW.number AND v.kind='formal'
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
           )
         BEGIN
           SELECT RAISE(ABORT,'formal version number already in use');
         END;
         DROP TRIGGER IF EXISTS module_versions_unique_active_formal_number_update;
         CREATE TRIGGER module_versions_unique_active_formal_number_update
         BEFORE UPDATE OF module_id,kind,number ON module_versions
         WHEN NEW.kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=NEW.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=NEW.id)
           AND EXISTS (
             SELECT 1 FROM module_versions v
             WHERE v.id<>NEW.id AND v.module_id=NEW.module_id AND v.number=NEW.number AND v.kind='formal'
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
           )
         BEGIN
           SELECT RAISE(ABORT,'formal version number already in use');
         END;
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
            content_hash TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL DEFAULT 0,
            updated_ms INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS module_page_contents (
            page_id TEXT PRIMARY KEY REFERENCES module_pages(id) ON DELETE CASCADE,
            content_hash TEXT NOT NULL DEFAULT '',
            fingerprint TEXT NOT NULL DEFAULT '',
            text_fp TEXT NOT NULL DEFAULT '',
            loose_fp TEXT NOT NULL DEFAULT '',
            notes_text TEXT NOT NULL DEFAULT '',
            updated_ms INTEGER NOT NULL DEFAULT 0
         );
         -- provenance (fingerprint port design V2 §5, line
         -- P5-6): how THIS reference's landing in its language
         -- group was decided -- 'explicit' when the caller named
         -- the language, 'auto' when import detection placed it,
         -- 'manual' when a user gesture (place / move / copy)
         -- created it. It describes the reference's own landing
         -- decision, never the entity (entities carry no
         -- language). Priority: explicit / manual outrank auto
         -- detection -- the import recheck may route a new
         -- placement by detection only while no human decision
         -- stands on the entity, and no automatic flow may
         -- downgrade a manual reference back to auto. Rows
         -- written without a decision at hand take the 'auto'
         -- default; per V2 §5.4 a pre-provenance row's source is
         -- simply unknown (a heuristic, not a record of a human
         -- choice) -- what the recheck respects as fact is the
         -- group language the reference stands in, not this
         -- label alone.
         CREATE TABLE IF NOT EXISTS module_page_references (
            id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL REFERENCES module_page_groups(id) ON DELETE CASCADE,
            page_id TEXT NOT NULL REFERENCES module_pages(id) ON DELETE RESTRICT,
            position INTEGER NOT NULL CHECK(position>=0),
            created_ms INTEGER NOT NULL DEFAULT 0,
            provenance TEXT NOT NULL DEFAULT 'auto'
                CHECK(provenance IN ('explicit','auto','manual')),
            UNIQUE(group_id, position)
         );
         CREATE INDEX IF NOT EXISTS module_page_references_group_order
            ON module_page_references(group_id, position);
         CREATE INDEX IF NOT EXISTS module_page_references_page
            ON module_page_references(page_id);
         CREATE INDEX IF NOT EXISTS module_page_contents_fingerprint
            ON module_page_contents(fingerprint);
         -- Page-entity merge records (fingerprint port design
         -- §1.5): a merge repoints references from the loser to
         -- the winner; the loser entity stays as the traceable
         -- variant. The import fingerprint lookup excludes
         -- losers recorded here: a winner qualifies for reuse
         -- only through its own current content, never through
         -- the former loser's bytes. No foreign keys, like
         -- the consumption records above: a merge row is history
         -- and keeps its stored IDs even if an entity is later
         -- reclaimed. The table is created with the fingerprint
         -- reuse kernel (line P5-1); the merge operation itself
         -- lands with line P5-7.
         CREATE TABLE IF NOT EXISTS module_page_merges (
            id TEXT PRIMARY KEY,
            winner_id TEXT NOT NULL,
            loser_id TEXT NOT NULL,
            reference_ids_json TEXT NOT NULL DEFAULT '[]',
            author TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL DEFAULT 0
         );
         CREATE UNIQUE INDEX IF NOT EXISTS module_page_merges_loser
            ON module_page_merges(loser_id);
         CREATE INDEX IF NOT EXISTS module_page_merges_winner
            ON module_page_merges(winner_id);
         -- Schema 23 (line B1): the page revision ledger.
         -- One row per content state a page entity has stood
         -- in (revision number, content hash, fingerprints,
         -- titles, notes, time, source) with its standing:
         -- 'current' (exactly one per page), 'pending_publish'
         -- (at most one; a saved edit no reference presents
         -- until a publish action applies it) or 'history'
         -- (superseded, never deleted by the layer; restore
         -- records a new row). The entity identity never
         -- moves. ON DELETE CASCADE ties the ledger to the
         -- entity row, so the storage layer's orphan
         -- reclamation removes both, as it removes the
         -- canonical content record. Rows are born lazily:
         -- a page with no rows snapshots its standing state
         -- as revision 1 at its first recorded edit or
         -- listing.
         CREATE TABLE IF NOT EXISTS module_page_revisions (
            id TEXT PRIMARY KEY,
            page_id TEXT NOT NULL REFERENCES module_pages(id) ON DELETE CASCADE,
            revision_no INTEGER NOT NULL CHECK(revision_no>=1),
            status TEXT NOT NULL
                CHECK(status IN ('current','pending_publish','history')),
            source TEXT NOT NULL DEFAULT '',
            content_hash TEXT NOT NULL DEFAULT '',
            fingerprint TEXT NOT NULL DEFAULT '',
            text_fp TEXT NOT NULL DEFAULT '',
            loose_fp TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            notes_text TEXT NOT NULL DEFAULT '',
            has_content_record INTEGER NOT NULL DEFAULT 0,
            restored_from_revision_id TEXT,
            created_ms INTEGER NOT NULL DEFAULT 0,
            UNIQUE(page_id, revision_no)
         );
         CREATE UNIQUE INDEX IF NOT EXISTS module_page_revisions_one_current
            ON module_page_revisions(page_id) WHERE status='current';
         CREATE UNIQUE INDEX IF NOT EXISTS module_page_revisions_one_pending
            ON module_page_revisions(page_id) WHERE status='pending_publish';
         CREATE INDEX IF NOT EXISTS module_page_revisions_by_page
            ON module_page_revisions(page_id, revision_no);
         -- A zero seat keeps the incoming order within the folder.
         CREATE TABLE IF NOT EXISTS module_indexes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL,
            seat INTEGER NOT NULL DEFAULT 0
         );
         -- Index recycle bin (user ruling 2026-12-21: the
         -- bin is foldered by origin — 模块/索引/演示/产品 —
         -- and deleting an index moves it into the bin,
         -- restorable, superseding the old physical-delete
         -- rule). Mirrors module_trash: an index named here
         -- is gone for every active listing/search/write
         -- door, while its row, branches, commit history,
         -- pin board and export ledger stay until purge, so
         -- a restore returns it exactly as it left.
         -- Deliberately NO SCHEMA_VERSION bump: the stamp
         -- check is strict (a bump would refuse every
         -- stored v24 library), and CREATE TABLE IF NOT
         -- EXISTS makes a stored v24 library grow this
         -- empty table on open, exactly as the additive
         -- publish-policy table below already does.
         CREATE TABLE IF NOT EXISTS module_index_trash (
            index_id TEXT PRIMARY KEY REFERENCES module_indexes(id) ON DELETE CASCADE,
            trashed_ms INTEGER NOT NULL
         );
         -- Import occurrence ledger (user ruling 2026-12-21:
         -- 同稿重导不占新正式号，导入次数单独记录): one row
         -- per landed import block, whether it created a
         -- formal version or reused a standing one, so the
         -- count of imports is recorded apart from version
         -- numbers. Deliberately NO SCHEMA_VERSION bump and
         -- no foreign keys, exactly like module_index_trash
         -- above: CREATE TABLE IF NOT EXISTS grows this
         -- empty table on a stored v24 library, and the
         -- ledger is provenance that must survive the
         -- module/version it names being trashed or purged.
         -- source_key is the exactly-once key of the lazy
         -- carrier (its completion jump is re-drivable after
         -- a crash): non-empty keys are unique, one-shot
         -- commits leave it empty and always append.
         -- batch_id (ruling 2026-12-21, import records carry
         -- a batch): every block one user import operation
         -- lands shares one batch id, so 导入次数 counts
         -- operations, not blocks. Rows written before the
         -- column existed keep '' and each counts as its own
         -- batch -- their grouping is unknowable and is never
         -- guessed. The column is additive exactly like the
         -- table itself: no SCHEMA_VERSION bump, the guard
         -- below grows it on a stored library at open.
         CREATE TABLE IF NOT EXISTS module_import_occurrences (
            id TEXT PRIMARY KEY,
            module_id TEXT NOT NULL,
            version_id TEXT NOT NULL,
            reused INTEGER NOT NULL CHECK(reused IN (0,1)),
            filename TEXT NOT NULL DEFAULT '',
            source_key TEXT NOT NULL DEFAULT '',
            batch_id TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL
         );
         CREATE UNIQUE INDEX IF NOT EXISTS module_import_occurrences_source
            ON module_import_occurrences(source_key) WHERE source_key<>'';
         CREATE INDEX IF NOT EXISTS module_import_occurrences_by_module
            ON module_import_occurrences(module_id, created_ms);
         CREATE INDEX IF NOT EXISTS module_import_occurrences_by_version
            ON module_import_occurrences(version_id, created_ms);
         -- Schema 18 (line YQ): the canonical export ledger
         -- and the index lineage ledger behind the index
         -- detail header's 导出记录 / 派生关系 tabs. Exports
         -- are appended by the canonical export seat after a
         -- file is written; lineage rows name the source an
         -- index was derived from (a frozen copy's origin),
         -- one row per derived index. The lineage source id
         -- deliberately carries NO foreign key: the source
         -- may live in another library or be deleted, and
         -- the row must survive as provenance either way.
         CREATE TABLE IF NOT EXISTS module_index_exports (
            id TEXT PRIMARY KEY,
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,
            file_name TEXT NOT NULL DEFAULT '',
            byte_count INTEGER NOT NULL DEFAULT 0,
            created_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS module_index_exports_by_index
            ON module_index_exports(index_id, created_ms);
         CREATE TABLE IF NOT EXISTS module_index_lineage (
            index_id TEXT PRIMARY KEY,
            source_index_id TEXT NOT NULL DEFAULT '',
            source_index_name TEXT NOT NULL DEFAULT '',
            kind TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL
         );
         -- Schema 19 (line ZC): the lightweight assemblies —
         -- the 手工拼装 rebuilt on the canonical model. An
         -- assembly is an ordered list of page-entity
         -- references and nothing more: no version slots, no
         -- commits, no branches. Its reference rows cascade
         -- away with the assembly, while the page entities
         -- they name are RESTRICT-protected exactly as group
         -- references protect them — deleting an assembly can
         -- never delete a page (§2.6).
         CREATE TABLE IF NOT EXISTS module_assemblies (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            created_ms INTEGER NOT NULL,
            updated_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_assembly_pages (
            id TEXT PRIMARY KEY,
            assembly_id TEXT NOT NULL REFERENCES module_assemblies(id) ON DELETE CASCADE,
            page_id TEXT NOT NULL REFERENCES module_pages(id) ON DELETE RESTRICT,
            position INTEGER NOT NULL CHECK(position>=0),
            created_ms INTEGER NOT NULL DEFAULT 0,
            UNIQUE(assembly_id, position)
         );
         CREATE INDEX IF NOT EXISTS module_assembly_pages_by_assembly
            ON module_assembly_pages(assembly_id, position);
         CREATE INDEX IF NOT EXISTS module_assembly_pages_by_page
            ON module_assembly_pages(page_id);
         CREATE TABLE IF NOT EXISTS module_index_branches (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            head_commit_id TEXT,
            created_ms INTEGER NOT NULL,
            PRIMARY KEY(index_id,name)
         );
         CREATE TABLE IF NOT EXISTS module_index_commits (
            id TEXT PRIMARY KEY,
            index_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            parent_commit_id TEXT,
            author TEXT NOT NULL,
            message TEXT NOT NULL,
            created_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_index_release_tags (
            id TEXT PRIMARY KEY,
            commit_id TEXT NOT NULL REFERENCES module_index_commits(id) ON DELETE RESTRICT,
            index_id TEXT REFERENCES module_indexes(id) ON DELETE SET NULL,
            branch TEXT NOT NULL,
            tag TEXT NOT NULL COLLATE NOCASE,
            major INTEGER NOT NULL, minor INTEGER NOT NULL, patch INTEGER NOT NULL,
            UNIQUE(commit_id,branch),
            UNIQUE(index_id,branch,tag),
            UNIQUE(index_id,branch,major,minor,patch)
         );
         CREATE TABLE IF NOT EXISTS index_folder_links (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            folder_id TEXT NOT NULL, PRIMARY KEY(index_id,folder_id)
         );
         CREATE TABLE IF NOT EXISTS version_relock (
            version_id TEXT NOT NULL REFERENCES module_versions(id) ON DELETE CASCADE,
            owner_kind TEXT NOT NULL,owner_id TEXT NOT NULL,branch TEXT NOT NULL,
            converted_commit TEXT NOT NULL,position INTEGER NOT NULL,previous_policy TEXT NOT NULL,
            PRIMARY KEY(version_id,owner_kind,owner_id,branch,position)
         );
         CREATE TABLE IF NOT EXISTS product_version_fallback (
            material_id TEXT PRIMARY KEY,module_id TEXT NOT NULL,version_id TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS release_preferences (
            showroom_id TEXT PRIMARY KEY,default_release TEXT,custom_title INTEGER NOT NULL DEFAULT 0,
            cover_page_id TEXT,cover_image BLOB
         );
         CREATE TABLE IF NOT EXISTS release_repair_log (
            release_id TEXT NOT NULL REFERENCES module_index_release_tags(id) ON DELETE CASCADE,
            previous_commit TEXT NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY(release_id,previous_commit)
         );
         CREATE TABLE IF NOT EXISTS release_numbers (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            branch TEXT NOT NULL,major INTEGER NOT NULL,minor INTEGER NOT NULL,patch INTEGER NOT NULL,
            PRIMARY KEY(index_id,branch,major,minor,patch)
         );
         INSERT OR IGNORE INTO release_numbers SELECT index_id,branch,major,minor,patch
            FROM module_index_release_tags WHERE index_id IS NOT NULL;
         CREATE TABLE IF NOT EXISTS showroom_releases (
            showroom_id TEXT NOT NULL,
            release_id TEXT NOT NULL REFERENCES module_index_release_tags(id) ON DELETE RESTRICT,
            PRIMARY KEY(showroom_id,release_id)
         );
         CREATE TABLE IF NOT EXISTS showroom_release_shortcuts (
            showroom_id TEXT NOT NULL,
            release_id TEXT NOT NULL,
            PRIMARY KEY(showroom_id,release_id),
            FOREIGN KEY(showroom_id,release_id)
                REFERENCES showroom_releases(showroom_id,release_id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS showroom_release_owners ON showroom_releases(release_id);
         CREATE TABLE IF NOT EXISTS module_index_merge_parents (
            commit_id TEXT PRIMARY KEY REFERENCES module_index_commits(id) ON DELETE CASCADE,
            source_commit_id TEXT NOT NULL REFERENCES module_index_commits(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS module_index_export_snapshots (
            export_id TEXT PRIMARY KEY REFERENCES module_index_exports(id) ON DELETE CASCADE,
            snapshot_json TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS module_index_commits_branch
            ON module_index_commits(index_id,branch,created_ms);
         CREATE TABLE IF NOT EXISTS module_index_entries (
            commit_id TEXT NOT NULL REFERENCES module_index_commits(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position>=0),
            module_id TEXT NOT NULL,
            version_id TEXT NOT NULL,
            language TEXT NOT NULL DEFAULT '',
            policy_json TEXT NOT NULL DEFAULT '{}',
            entry_json TEXT NOT NULL DEFAULT '{}',
            PRIMARY KEY(commit_id,position)
         );
         CREATE INDEX IF NOT EXISTS module_index_entries_version
            ON module_index_entries(version_id);
         CREATE INDEX IF NOT EXISTS p7_modules_folder
            ON modules(folder_id);
         CREATE INDEX IF NOT EXISTS p7_module_indexes_folder
            ON module_indexes(folder_id);
         -- The canonical pin board (line E): an index's published
         -- face, frozen at publish time as one pin per entry
         -- position of the pinned commit. Like the consumption
         -- tombstones, commit_id and version_id carry no foreign
         -- keys: a pin is a historical record of an identity and
         -- must survive the pinned commit's branch moving on and
         -- the version being purged; read-time resolution runs
         -- the identity through the unified chain and falls back
         -- to the module's latest active formal version.
         CREATE TABLE IF NOT EXISTS module_index_pins (
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            commit_id TEXT NOT NULL,
            position INTEGER NOT NULL CHECK(position>=0),
            entry_id TEXT NOT NULL DEFAULT '',
            module_id TEXT NOT NULL,
            version_id TEXT NOT NULL,
            language TEXT NOT NULL DEFAULT '',
            policy_json TEXT NOT NULL DEFAULT '{}',
            created_ms INTEGER NOT NULL,
            PRIMARY KEY(index_id,position)
         );
         -- The publish strategy policy (line B2, 我方新增）: the
         -- tier chosen at an index's last publish — 'latest'
         -- （始终最新， the standing behaviour and the default),
         -- 'reviewed' （跟随审核版） or 'frozen' （完全冻结）. One row
         -- per index, written only by a publish door carrying
         -- an explicit choice; an index with no row reads as
         -- 'latest', so stock indexes are untouched. Additive
         -- table only: install creates it on any stored schema
         -- version, no migration step and no row is rewritten.
         CREATE TABLE IF NOT EXISTS module_index_publish_policy (
            index_id TEXT PRIMARY KEY REFERENCES module_indexes(id) ON DELETE CASCADE,
            strategy TEXT NOT NULL DEFAULT 'latest'
                CHECK(strategy IN ('latest','reviewed','frozen')),
            updated_ms INTEGER NOT NULL
         );
         -- Durable index_failed records (line P5-5, design V2
         -- §4.3 + amendment note 5): an import whose content
         -- landed but whose auto-index build failed leaves one
         -- row here -- the blocks payload a retry needs and the
         -- failure reason -- until a retry builds the index or
         -- the user dismisses the record. Nothing else writes
         -- this table; a row's existence IS the failed state.
         CREATE TABLE IF NOT EXISTS module_import_index_failures (
            id TEXT PRIMARY KEY,
            filename TEXT NOT NULL DEFAULT '',
            stem TEXT NOT NULL DEFAULT '',
            group_id TEXT NOT NULL DEFAULT '',
            index_folder_id TEXT NOT NULL DEFAULT '',
            blocks_json TEXT NOT NULL DEFAULT '[]',
            error TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL,
            updated_ms INTEGER NOT NULL
         );
         -- Lazy import pending records (fingerprint port design
         -- §4.2, line P5-4): a deck opened the lazy way creates
         -- its placeholder modules/drafts and this record in ONE
         -- transaction, then lands its pages one transaction at
         -- a time (entity/reference + the page row's landed mark
         -- commit or roll back together), so a crash anywhere in
         -- the pipeline resumes from exactly the recorded state.
         -- The main row is deleted when the import completes --
         -- EXCEPT that its index_failed state lives on in
         -- module_import_index_failures, which the completion
         -- step writes first and whose id is mirrored into
         -- index_failure_id here, so a crash between the failed
         -- build and this row's deletion never builds (or
         -- records) twice. blocks_json carries one object per
         -- plan block: the module and placeholder draft it
         -- created, whether the module itself is this import's
         -- creation, and the language its first page actually
         -- landed in (filled as pages land; the auto-index's
         -- entry language).
         CREATE TABLE IF NOT EXISTS module_pending_imports (
            id TEXT PRIMARY KEY,
            filename TEXT NOT NULL DEFAULT '',
            stem TEXT NOT NULL DEFAULT '',
            deck_hash TEXT NOT NULL DEFAULT '',
            target_module_id TEXT NOT NULL DEFAULT '',
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            index_folder_id TEXT NOT NULL DEFAULT '',
            plan_json TEXT NOT NULL DEFAULT '[]',
            opened_json TEXT NOT NULL DEFAULT '',
            blocks_json TEXT NOT NULL DEFAULT '[]',
            duplicate_json TEXT NOT NULL DEFAULT '',
            state TEXT NOT NULL DEFAULT 'splitting'
                CHECK(state IN ('splitting','dup_hold','failed')),
            error TEXT NOT NULL DEFAULT '',
            index_id TEXT NOT NULL DEFAULT '',
            index_failure_id TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL,
            updated_ms INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS module_pending_import_pages (
            pending_id TEXT NOT NULL,
            slide_index INTEGER NOT NULL,
            fingerprint TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            language TEXT NOT NULL DEFAULT '',
            block_ordinal INTEGER NOT NULL DEFAULT 0,
            target_position INTEGER NOT NULL DEFAULT 0,
            version_id TEXT NOT NULL DEFAULT '',
            state TEXT NOT NULL DEFAULT 'pending'
                CHECK(state IN ('pending','landed','failed','gone')),
            page_id TEXT NOT NULL DEFAULT '',
            reference_id TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(pending_id, slide_index)
         );
         -- Schema 21 (line C): the optional cross-language
         -- page translation links. A link is a user-declared
         -- association between two page ENTITIES (source =
         -- original, target = its translation), many-to-many
         -- in both directions; a page with no links is the
         -- standing language-unique default. Nothing in
         -- language resolution reads this table (zero-binding
         -- stands): its one consumer is the derived
         -- stale-translation reminder, which compares the
         -- source page's current content stamp against
         -- source_stamp, the stamp at declaration / last
         -- review. Entity deletion cascades the link away;
         -- reference removal never touches it.
         CREATE TABLE IF NOT EXISTS module_page_translation_links (
            id TEXT PRIMARY KEY,
            source_page_id TEXT NOT NULL REFERENCES module_pages(id) ON DELETE CASCADE,
            target_page_id TEXT NOT NULL REFERENCES module_pages(id) ON DELETE CASCADE,
            source_stamp TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL DEFAULT 0,
            reviewed_ms INTEGER NOT NULL DEFAULT 0,
            CHECK(source_page_id<>target_page_id),
            UNIQUE(source_page_id, target_page_id)
         );
         CREATE INDEX IF NOT EXISTS module_page_translation_links_source
            ON module_page_translation_links(source_page_id);
         CREATE INDEX IF NOT EXISTS module_page_translation_links_target
            ON module_page_translation_links(target_page_id);
         -- Schema 24 (line C): the update-effect event
         -- ledger. One row per showroom / product a new
         -- effective-latest formal version auto-updated
         -- through a follow-latest index entry, appended by
         -- the formalize paths in the landing transaction.
         -- No foreign keys: an event is history and keeps
         -- its stored IDs after the object, module or
         -- version is deleted. The deterministic id
         -- (kind:object:version) makes a retried landing
         -- idempotent. The ledger starts empty on every
         -- library that predates it — counts before its
         -- first row are honestly zero, never backfilled.
         CREATE TABLE IF NOT EXISTS update_effect_events (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL CHECK(kind IN ('showroom','product')),
            object_id TEXT NOT NULL,
            module_id TEXT NOT NULL,
            version_id TEXT NOT NULL,
            created_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS update_effect_events_by_kind_time
            ON update_effect_events(kind, created_ms);
         "
    )?;
    conn.execute_batch(FROZEN_MANIFEST_DDL)?;
    if migrate {
        releases::migrate_tags(conn)?;
        conn.execute_batch("DROP TABLE previous_release_tags")?;
        for table in ["module_index_entries", "module_index_merge_parents", "module_index_release_tags"] {
            if conn.prepare("SELECT 1 FROM pragma_foreign_key_check(?1) LIMIT 1")?
                .exists([table])? {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
    }
    // Additive column guard (batch_id, see the ledger DDL
    // above): a stored library whose occurrences table
    // predates the column grows it here, in the same
    // install transaction and with no SCHEMA_VERSION bump
    // -- the stamp check is strict, and an additive column
    // with a default is exactly what the IF NOT EXISTS
    // tables above already do to a stored library. The
    // batch index is created after the guard for the same
    // reason: on a pre-column library it cannot be built
    // inside the batch above.
    let has_batch_id: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('module_import_occurrences') \
         WHERE name='batch_id')",
        [],
        |r| r.get(0),
    )?;
    if !has_batch_id {
        conn.execute(
            "ALTER TABLE module_import_occurrences \
             ADD COLUMN batch_id TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS module_import_occurrences_by_batch \
         ON module_import_occurrences(module_id, batch_id)",
        [],
    )?;
    conn.execute(
        "INSERT INTO module_model_meta(key,value) VALUES('schema_version',?1)
         ON CONFLICT(key) DO NOTHING",
        params![SCHEMA_VERSION.to_string()],
    )?;
    tx.commit()
}

/// First free path at or after `base` (`base`, `base-2`, ...).
pub(crate) fn unique_backup_path(base: &str) -> PathBuf {
    let first = PathBuf::from(base);
    if !first.exists() {
        return first;
    }
    for n in 2.. {
        let cand = PathBuf::from(format!("{base}-{n}"));
        if !cand.exists() {
            return cand;
        }
    }
    unreachable!()
}

/// Verify the snapshot before reporting a successful backup.
pub(crate) fn vacuum_into_verified(
    conn: &Connection,
    target: &PathBuf,
) -> rusqlite::Result<()> {
    let escaped = target.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{escaped}'"))?;
    verify_backup_file(target)
}

/// The read-only half of `vacuum_into_verified`, shared with
/// the whole-library restore path in store.rs.
pub(crate) fn verify_backup_file(
    target: &std::path::Path,
) -> rusqlite::Result<()> {
    let backup = Connection::open_with_flags(
        target,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let integrity: String =
        backup.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "backup {} failed integrity_check: {integrity}",
            target.display()
        )));
    }
    check_schema(&backup, false)
}

/// Days since the Unix epoch → (year, month, day), after
/// Howard Hinnant's civil_from_days algorithm.
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

#[cfg(test)]
mod check_schema_tests {
    use super::*;

    fn conn_with_meta(ddl_and_rows: &str) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(ddl_and_rows).unwrap();
        conn
    }

    #[test]
    fn stamp_with_surrounding_whitespace_is_accepted() {
        let conn = conn_with_meta(&format!(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO module_model_meta(key, value)
             VALUES('schema_version', '  {SCHEMA_VERSION}  ');"
        ));
        check_schema(&conn, false).unwrap();
    }

    #[test]
    fn malformed_meta_table_is_a_clean_version_mismatch() {
        // Meta table exists but has no value column: the
        // caller must see the mismatch wording, never the
        // raw "no such column" SQL error.
        let conn = conn_with_meta(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY);
             INSERT INTO module_model_meta(key) VALUES('schema_version');",
        );
        match check_schema(&conn, false) {
            Err(rusqlite::Error::InvalidParameterName(msg)) => {
                assert!(msg.contains("数据库版本不匹配"), "{msg}");
                assert!(!msg.contains("no such column"), "{msg}");
            }
            other => panic!("expected clean version mismatch, got {other:?}"),
        }
    }

    #[test]
    fn wrong_stamp_is_still_a_version_mismatch() {
        let conn = conn_with_meta(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO module_model_meta(key, value) VALUES('schema_version', '1');",
        );
        match check_schema(&conn, false) {
            Err(rusqlite::Error::InvalidParameterName(msg)) => {
                assert!(msg.contains("实际 1"), "{msg}");
            }
            other => panic!("expected version mismatch, got {other:?}"),
        }
    }
}
