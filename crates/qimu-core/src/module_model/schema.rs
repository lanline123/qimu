//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// The oldest canonical schema this build can migrate in place.
/// Every library a delivered package has ever written is at
/// this version or newer (the first delivered package already
/// carried schema 13), so the chain below covers every real
/// library there is.
pub(crate) const MIGRATION_BASE_VERSION: i64 = 13;

/// The in-place migration chain: one (from, to) step per schema
/// version bump, in ascending order. THE RULE (user ruling
/// 2026-12-07, line YI): SCHEMA_VERSION may only be raised
/// together with a new step appended here whose `to` is the new
/// version — `install` migrates a stored library up the chain
/// and never, under any version mismatch, discards canonical
/// tables. The `schema_version_never_outruns_the_migration_chain`
/// test pins the chain's top to SCHEMA_VERSION, so a bump
/// without its migration step fails CI instead of wiping the
/// libraries of everyone who installs the new package.
pub(crate) const MIGRATION_STEPS: &[(i64, i64)] = &[(13, 14), (14, 15), (15, 16), (16, 17), (17, 18), (18, 19), (19, 20), (20, 21), (21, 22), (22, 23), (23, 24)];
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
/// One DDL source for install and the 21→22 migration
/// step alike, so the two can never diverge.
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

/// Install the canonical normalized model. Idempotent and safe to run on every open.
///
/// A stored library older than SCHEMA_VERSION is migrated in
/// place along MIGRATION_STEPS with every row preserved; before
/// the first step runs, the database file is backed up next to
/// itself (see `backup_database_before_migration`). A stored
/// version the chain cannot reach — older than the chain base,
/// newer than this build, or unparseable — is refused with an
/// error and left exactly as found: install never drops a
/// canonical table.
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
    if installed.is_none() {
        // Data-safety (Q3): canonical tables without a version
        // stamp are NOT a fresh library. Stamping them current
        // would mask whatever columns their real version lacks
        // (CREATE TABLE IF NOT EXISTS never adds a column to an
        // existing table) and strand the data behind later
        // "no such column" failures. Refuse, untouched, exactly
        // like an out-of-range stamp; a genuinely fresh library
        // has no canonical tables yet and proceeds.
        let canonical_tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
             AND name IN ('modules','module_versions','module_indexes')",
            [],
            |r| r.get(0),
        )?;
        if canonical_tables > 0 {
            return Err(rusqlite::Error::InvalidParameterName(
                "canonical tables exist but schema_version is missing;                  library left untouched".into(),
            ));
        }
    }
    if let Some(raw) = installed.as_deref() {
        let stored = raw.trim().parse::<i64>().ok();
        if stored != Some(SCHEMA_VERSION) {
            migrate_schema_in_place(conn, raw, stored)?;
        }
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
         -- variant. The import path consults this table when a
         -- fingerprint hit lands on a loser: the winner is the
         -- reuse target, never the loser. No foreign keys, like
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
         -- listing, so the migration itself writes nothing.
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
         -- The note column rides schema 13 (line DF4, gap
         -- G4): the index wall shows it as the small text
         -- following the index name, the legacy wall's
         -- note placement. Schema 13 is the migration
         -- chain's base version, so every stored library
         -- already carries the column.
         -- The seat column rides schema 14 (line WJ): the
         -- #20 wall's drag order inside the index's folder
         -- group, written whole by reseat_indexes; 0 means
         -- never seated, and the wall keeps the incoming
         -- list order for those rows.
         CREATE TABLE IF NOT EXISTS module_indexes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
            created_ms INTEGER NOT NULL,
            seat INTEGER NOT NULL DEFAULT 0
         );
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
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
            branch TEXT NOT NULL,
            parent_commit_id TEXT,
            author TEXT NOT NULL,
            message TEXT NOT NULL,
            created_ms INTEGER NOT NULL
         );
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
         -- Perf line P7 (local-library lock/query): folder-home
         -- lookups had no index — folder_has_contents counts
         -- modules/module_indexes by folder_id and the open-time
         -- scope backfill groups both tables by folder_id, so
         -- each paid a full table scan under the store lock.
         -- Pure index additions, created idempotently on every
         -- install like every index above: no schema-version
         -- bump and no migration step (the p7_ prefix keeps
         -- these names clear of the search line's indexes).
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
    conn.execute(
        "INSERT INTO module_model_meta(key,value) VALUES('schema_version',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}

/// Bring a stored library from its recorded schema version up
/// to SCHEMA_VERSION along MIGRATION_STEPS — or refuse, leaving
/// the library exactly as found, when the chain does not cover
/// the recorded version (below the chain base, ahead of this
/// build, or not a number at all).
fn migrate_schema_in_place(
    conn: &Connection,
    raw: &str,
    stored: Option<i64>,
) -> rusqlite::Result<()> {
    let Some(from) = stored.filter(|v| (MIGRATION_BASE_VERSION..SCHEMA_VERSION).contains(v)) else {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "canonical schema_version {raw:?} is outside the migration range \
             {MIGRATION_BASE_VERSION}..{SCHEMA_VERSION}; library left untouched"
        )));
    };
    let backup = backup_database_before_migration(conn, from)?;
    let outcome = run_migration_chain(conn, from);
    if let Ok(Some(db_path)) = database_file_path(conn) {
        write_migration_log(&db_path, backup.as_ref(), from, &outcome);
    }
    outcome
}

/// Run the chain's steps from `from` upward inside one
/// transaction, restamping the recorded version after each
/// step: a failure rolls the library back to exactly its
/// pre-migration shape, and the file backup taken beforehand
/// is the second line of defence.
fn run_migration_chain(conn: &Connection, from: i64) -> rusqlite::Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let outcome = (|| -> rusqlite::Result<()> {
        for &(step_from, step_to) in MIGRATION_STEPS {
            if step_from < from {
                continue;
            }
            apply_migration_step(conn, step_from)?;
            conn.execute(
                "UPDATE module_model_meta SET value=?1 WHERE key='schema_version'",
                params![step_to.to_string()],
            )?;
        }
        Ok(())
    })();
    match outcome {
        Ok(()) => conn.execute_batch("COMMIT"),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

/// One chain step, reconstructed from the schema's git history
/// — each step is exactly the delta its version bump shipped:
/// 13→14 the index wall seat (line WJ), 14→15 the module wall
/// seat (line WK), 15→16 the whole-module recycle bin (line
/// XT-1), 16→17 the pinned in-use version (line YC), 17→18 the
/// index export + lineage ledgers (line YQ), 18→19 the
/// lightweight assembly ledgers (line ZC), 19→20 the version
/// card name, 20→21 the optional page translation links
/// (line C), 21→22 the complete-freeze manifest ledgers
/// (line B2b), 22→23 the page revision ledger (line B1),
/// 23→24 the update-effect event ledger (line C). Every
/// statement is idempotent, so a library that somehow already
/// carries part of a step still migrates cleanly.
fn apply_migration_step(conn: &Connection, from: i64) -> rusqlite::Result<()> {
    match from {
        13 => add_column_if_missing(conn, "module_indexes", "seat", "INTEGER NOT NULL DEFAULT 0"),
        14 => add_column_if_missing(conn, "modules", "seat", "INTEGER NOT NULL DEFAULT 0"),
        15 => {
            add_column_if_missing(
                conn,
                "module_version_trash",
                "batch_id",
                "TEXT NOT NULL DEFAULT ''",
            )?;
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS module_trash (
                    module_id TEXT PRIMARY KEY REFERENCES modules(id) ON DELETE CASCADE,
                    batch_id TEXT NOT NULL,
                    trashed_ms INTEGER NOT NULL
                 );",
            )
        }
        16 => add_column_if_missing(conn, "modules", "pinned_in_use_version_id", "TEXT"),
        17 => {
            // The export ledger and the lineage ledger
            // (line YQ): pure additions — every existing
            // row is untouched, and a library that already
            // carries the tables (a retried migration)
            // passes through unchanged.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS module_index_exports (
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
                 );",
            )
        }
        18 => {
            // The lightweight assembly ledgers (line ZC):
            // pure additions — two new tables, every
            // existing row untouched, and a library that
            // already carries them (a retried migration)
            // passes through unchanged.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS module_assemblies (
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
                    ON module_assembly_pages(page_id);",
            )
        }
        19 => add_column_if_missing(
            conn,
            "module_versions",
            "name",
            "TEXT NOT NULL DEFAULT ''",
        ),
        20 => {
            // The optional cross-language page translation
            // links (line C): pure addition — one new table,
            // every existing row untouched, and a library
            // that already carries it (a retried migration)
            // passes through unchanged.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS module_page_translation_links (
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
                    ON module_page_translation_links(target_page_id);",
            )
        }
        // The complete-freeze manifest ledgers (line
        // B2b): pure additions — every existing row is
        // untouched, and a library that already carries
        // the tables (a retried migration) passes
        // through unchanged. The DDL is install's own
        // constant, so the two shapes cannot diverge.
        21 => conn.execute_batch(FROZEN_MANIFEST_DDL),
        22 => {
            // The page revision ledger (line B1): one new
            // table plus its indexes, every existing row
            // untouched. No backfill: a page's baseline
            // revision is snapshotted lazily at its first
            // recorded edit or listing, so the migration
            // itself writes no revision rows.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS module_page_revisions (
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
                    ON module_page_revisions(page_id, revision_no);",
            )
        }
        23 => {
            // The update-effect event ledger (line C):
            // pure addition — an empty ledger on every
            // existing library, recording only from the
            // first formalize after this build lands.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS update_effect_events (
                    id TEXT PRIMARY KEY,
                    kind TEXT NOT NULL CHECK(kind IN ('showroom','product')),
                    object_id TEXT NOT NULL,
                    module_id TEXT NOT NULL,
                    version_id TEXT NOT NULL,
                    created_ms INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS update_effect_events_by_kind_time
                    ON update_effect_events(kind, created_ms);",
            )
        }
        _ => Err(rusqlite::Error::InvalidParameterName(format!(
            "no canonical migration step from schema {from}"
        ))),
    }
}

/// ALTER TABLE ADD COLUMN, skipped when the column is already
/// there (a partially repaired library). Table and column are
/// always this file's own constants, never outside input.
fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    declaration: &str,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<_, _>>()?;
    if existing.iter().any(|c| c == column) {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {declaration};"
    ))
}

/// The database file behind this connection, or None for an
/// in-memory database (nothing on disk to protect).
fn database_file_path(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let mut stmt = conn.prepare("PRAGMA database_list")?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .find(|(name, _)| name == "main")
        .map(|(_, file)| file)
        .filter(|file| !file.is_empty()))
}

/// Snapshot the database file before a migration rewrites it.
/// The copy lands next to the database, named
/// `<db>.bak-v<from>-<yyyymmdd-hhmmss>`, and is taken with
/// VACUUM INTO so it is transactionally consistent even with
/// WAL mode on (Store::open enables WAL before install runs) —
/// a plain file copy could miss the transactions still sitting
/// in the -wal sidecar. Returns the backup's path, or None for
/// an in-memory database. A backup that cannot be taken aborts
/// the migration: no silent unprotected rewrite.
fn backup_database_before_migration(
    conn: &Connection,
    from: i64,
) -> rusqlite::Result<Option<PathBuf>> {
    let Some(db_path) = database_file_path(conn)? else {
        return Ok(None);
    };
    let (compact, _) = migration_timestamp(unix_now_ms());
    // Unique name (Q3): the second-resolution stamp alone made
    // a retry inside the same second collide with the previous
    // attempt's backup, and VACUUM INTO refuses an existing
    // target — the migration then aborted forever on a name,
    // not on data. Suffix until free instead.
    let backup = unique_backup_path(&format!("{db_path}.bak-v{from}-{compact}"));
    vacuum_into_verified(conn, &backup, Some(from))?;
    Ok(Some(backup))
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

/// VACUUM INTO `target`, then prove the snapshot is actually
/// restorable before anyone relies on it (Q3): open it
/// read-only, require PRAGMA integrity_check = ok, and when
/// `expect_stamp` is given require the canonical stamp inside
/// to be exactly that version (the pre-migration shape). Any
/// failure is an error the caller must treat as "no backup" —
/// for the migration chain that aborts before any rewrite.
pub(crate) fn vacuum_into_verified(
    conn: &Connection,
    target: &PathBuf,
    expect_stamp: Option<i64>,
) -> rusqlite::Result<()> {
    let escaped = target.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{escaped}'"))?;
    verify_backup_file(target, expect_stamp)
}

/// The read-only half of `vacuum_into_verified`, shared with
/// the whole-library restore path in store.rs.
pub(crate) fn verify_backup_file(
    target: &std::path::Path,
    expect_stamp: Option<i64>,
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
    if let Some(expect) = expect_stamp {
        let stamped: Option<String> = backup
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if stamped.as_deref().and_then(|v| v.trim().parse::<i64>().ok()) != Some(expect) {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "backup {} does not carry schema_version {expect}",
                target.display()
            )));
        }
    }
    Ok(())
}

/// Append the human-readable record of one migration to
/// `<db>.migration.log` next to the database: when it ran, the
/// schema step it took, where the pre-migration backup sits,
/// and how it ended. Best-effort — a log that cannot be
/// written never fails the migration it describes.
fn write_migration_log(
    db_path: &str,
    backup: Option<&PathBuf>,
    from: i64,
    outcome: &rusqlite::Result<()>,
) {
    use std::io::Write as _;
    let (_, readable) = migration_timestamp(unix_now_ms());
    let result = match outcome {
        Ok(()) => "ok".to_string(),
        Err(err) => format!("FAILED: {err}"),
    };
    let backup_line = match backup {
        Some(path) => path.display().to_string(),
        None => "(in-memory database, no file backup)".to_string(),
    };
    let line = format!(
        "[{readable}] canonical schema migration {from} -> {SCHEMA_VERSION}: {result}; \
         database: {db_path}; backup: {backup_line}\n"
    );
    let log_path = format!("{db_path}.migration.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Milliseconds since the Unix epoch (0 when the clock is
/// somehow before it).
pub(crate) fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// (compact, readable) renderings of an epoch-millisecond
/// instant, e.g. ("20261207-131500", "2026-12-07 13:15:00 UTC").
fn migration_timestamp(epoch_ms: i64) -> (String, String) {
    let days = epoch_ms.div_euclid(86_400_000);
    let tod = epoch_ms.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let (hh, mm, ss) = (tod / 3_600_000, (tod / 60_000) % 60, (tod / 1_000) % 60);
    (
        format!("{year:04}{month:02}{day:02}-{hh:02}{mm:02}{ss:02}"),
        format!("{year:04}-{month:02}-{day:02} {hh:02}:{mm:02}:{ss:02} UTC"),
    )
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
